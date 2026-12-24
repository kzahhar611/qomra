//! The editor's tools and its picture, as a view of its own: the editor page shows it, and so does the review of recorded steps.
//!
//! What is on the screen is drawn by the crate that writes the file (`qamra_capture::render`), at the size it is shown, on a worker: the
//! newest state wins. Only the handles of the chosen object and the crop's frame are drawn here.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use qamra_capture::doc::{Area, COLORS, Color, Cover, Document, Editor, Handle, Object, Picture, Pt, Shape, WIDTHS, pt, straight};
use qamra_capture::{file, render};
use rf_core::qamra::tr;

use super::super::cleaning::parts::{Look, button};
use crate::actions::{BackspaceBack, ClearSelection, CopyItems, DeleteItems, PasteItems, Redo, SelectLeft, SelectNext, SelectPrev, SelectRight, Undo, ZoomIn, ZoomOut};
use crate::prompt;
use crate::theme::{self, Palette};
use crate::qamra::text::para;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Select,
    Arrow,
    Line,
    Rect,
    Ellipse,
    Pen,
    Highlighter,
    Text,
    Marker,
    Hide,
    Crop,
}

const TOOLS: [Tool; 11] = [Tool::Select, Tool::Arrow, Tool::Line, Tool::Rect, Tool::Ellipse, Tool::Pen, Tool::Highlighter, Tool::Text, Tool::Marker, Tool::Hide, Tool::Crop];

impl Tool {
    fn icon(self) -> L {
        match self {
            Tool::Select => L::MousePointer2,
            Tool::Arrow => L::ArrowUpRight,
            Tool::Line => L::Slash,
            Tool::Rect => L::Square,
            Tool::Ellipse => L::Circle,
            Tool::Pen => L::Pencil,
            Tool::Highlighter => L::Highlighter,
            Tool::Text => L::Type,
            Tool::Marker => L::Hash,
            Tool::Hide => L::Droplet,
            Tool::Crop => L::Crop,
        }
    }

    /// The name and the letter that takes the tool.
    fn about(self) -> (&'static str, &'static str) {
        match self {
            Tool::Select => (tr("اختيار وتحريك", "Select and move"), "v"),
            Tool::Arrow => (tr("سهم", "Arrow"), "a"),
            Tool::Line => (tr("خط", "Line"), "l"),
            Tool::Rect => (tr("مربع", "Rectangle"), "r"),
            Tool::Ellipse => (tr("دايرة", "Ellipse"), "o"),
            Tool::Pen => (tr("قلم", "Pen"), "p"),
            Tool::Highlighter => (tr("قلم تظليل", "Highlighter"), "h"),
            Tool::Text => (tr("نص", "Text"), "t"),
            Tool::Marker => (tr("رقم", "Number"), "n"),
            Tool::Hide => (tr("طمس", "Blur"), "b"),
            Tool::Crop => (tr("قص", "Crop"), "c"),
        }
    }
}

pub enum CanvasEvent {
    /// Ctrl+S.
    Save,
}

impl EventEmitter<CanvasEvent> for Canvas {}

#[derive(Clone)]
enum Drag {
    /// A shape being pulled out of nothing.
    New { id: u64, from: Pt },
    Stroke(u64),
    Held { handle: Handle, from: Pt, object: Object },
    Crop { from: Pt },
    Pan { from: Point<Pixels>, pan: (f32, f32) },
}

enum Note {
    Said(&'static str),
    Failed(&'static str),
    /// What was read, to be shown when asked.
    Read(String),
    /// Windows has no text reading for a language it knows.
    NoReading,
}

pub struct Canvas {
    editor: Editor,
    tool: Tool,
    color: Color,
    /// Index into `WIDTHS`.
    width: usize,
    cover: Cover,
    boxed: bool,
    /// Logical pixels to a pixel of the picture; None: as large as fits.
    zoom: Option<f32>,
    pan: (f32, f32),
    focus: FocusHandle,
    area: Rc<Cell<Bounds<Pixels>>>,
    /// Device pixels to a logical one.
    factor: f32,
    image: Option<(Arc<RenderImage>, bool)>,
    renderer: Arc<Mutex<render::Renderer>>,
    drawing: bool,
    again: bool,
    drawn: Option<(f32, bool)>,
    drag: Option<Drag>,
    crop: Option<Area>,
    note: Option<Note>,
    busy: bool,
    /// The document as it was last saved or opened; None: never saved (a new capture).
    saved: Option<Document>,
    /// An unsaved edit waits for the page when this view goes (the editor page's; the review of steps keeps its own).
    pub draft: bool,
}

impl Canvas {
    pub fn new(doc: Document, cx: &mut Context<Self>) -> Canvas {
        // (reading the system's fonts takes a moment: not at the first text)
        cx.background_spawn(async {
            render::fonts();
        })
        .detach();
        cx.on_release(|v, cx| {
            if let Some((i, _)) = v.image.take() {
                cx.drop_image(i, None);
            }
        })
        .detach();
        Canvas {
            saved: Some(doc.clone()),
            editor: Editor::new(doc),
            tool: Tool::Select,
            color: COLORS[0],
            width: 1,
            cover: Cover::Solid,
            boxed: true,
            zoom: None,
            pan: (0., 0.),
            focus: cx.focus_handle(),
            area: Rc::new(Cell::new(Bounds::default())),
            factor: 1.,
            image: None,
            renderer: Arc::default(),
            drawing: false,
            again: false,
            drawn: None,
            drag: None,
            crop: None,
            note: None,
            busy: false,
            draft: false,
        }
    }

    pub fn document(&self) -> &Document {
        self.editor.doc()
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    pub fn take_tool(&mut self, tool: Tool, cx: &mut Context<Self>) {
        self.tool = tool;
        self.crop = None;
        if tool != Tool::Select {
            self.editor.selected = None;
        }
        cx.notify();
    }

    pub fn changed(&self) -> bool {
        self.saved.as_ref() != Some(self.editor.doc())
    }

    pub fn mark_saved(&mut self) {
        self.saved = Some(self.editor.doc().clone());
    }

    pub fn never_saved(&mut self) {
        self.saved = None;
    }

    // ---- places

    /// The part of the picture on the screen: all of it while it is being cropped.
    fn shown(&self) -> Area {
        if self.tool == Tool::Crop { self.editor.doc().base.area() } else { self.editor.doc().view() }
    }

    fn fit(&self) -> f32 {
        let (b, v) = (self.area.get().size, self.shown());
        let room = |len: Pixels| (f32::from(len) - 32.).max(16.);
        (room(b.width) / v.w).min(room(b.height) / v.h).min(1. / self.factor)
    }

    fn scale(&self) -> f32 {
        self.zoom.unwrap_or_else(|| self.fit())
    }

    /// Where the shown part's corner is in the window, and the scale.
    fn placed(&self) -> (f32, f32, f32) {
        let (b, v, s) = (self.area.get(), self.shown(), self.scale());
        let c = b.center();
        let pan = if self.zoom.is_some() { self.pan } else { (0., 0.) };
        (f32::from(c.x) - v.w * s / 2. + pan.0, f32::from(c.y) - v.h * s / 2. + pan.1, s)
    }

    fn to_picture(&self, p: Point<Pixels>) -> Pt {
        let ((x, y, s), v) = (self.placed(), self.shown());
        pt(v.x + (f32::from(p.x) - x) / s, v.y + (f32::from(p.y) - y) / s)
    }

    fn zoom_to(&mut self, scale: f32, at: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let at = at.unwrap_or_else(|| self.area.get().center());
        let (fixed, v) = (self.to_picture(at), self.shown());
        let s = scale.clamp(0.05 / self.factor, 8. / self.factor);
        self.zoom = Some(s);
        // (the point under the pointer stays under it)
        let c = self.area.get().center();
        self.pan = (f32::from(at.x - c.x) - (fixed.x - v.x - v.w / 2.) * s, f32::from(at.y - c.y) - (fixed.y - v.y - v.h / 2.) * s);
        self.hold_pan();
        cx.notify();
    }

    /// The picture never leaves the view altogether.
    fn hold_pan(&mut self) {
        let (b, v, s) = (self.area.get().size, self.shown(), self.scale());
        let keep = |pan: f32, len: f32, room: Pixels| {
            let most = ((len * s - f32::from(room)) / 2. + 48.).max(0.);
            pan.clamp(-most, most)
        };
        self.pan = (keep(self.pan.0, v.w, b.width), keep(self.pan.1, v.h, b.height));
    }

    // ---- the picture

    fn redraw(&mut self, cx: &mut Context<Self>) {
        if self.drawing {
            self.again = true;
            return;
        }
        self.drawing = true;
        self.again = false;
        let (scale, whole) = ((self.scale() * self.factor).min(1.), self.tool == Tool::Crop);
        self.drawn = Some((scale, whole));
        let (doc, renderer) = (self.editor.doc().clone(), self.renderer.clone());
        cx.spawn(async move |this, cx| {
            let made = cx
                .background_executor()
                .spawn(async move {
                    let p = renderer.lock().unwrap_or_else(|p| p.into_inner()).draw(&doc, scale, whole)?;
                    let mut bytes = p.rgba;
                    bytes.chunks_exact_mut(4).for_each(|c| c.swap(0, 2));
                    let buf = image::RgbaImage::from_raw(p.w, p.h, bytes).ok_or_else(|| anyhow::anyhow!("a wrong picture"))?;
                    anyhow::Ok(Arc::new(RenderImage::new(vec![image::Frame::new(buf)])))
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.drawing = false;
                match made {
                    Ok(image) => {
                        if let Some((old, _)) = v.image.replace((image, whole)) {
                            cx.defer(move |cx| cx.drop_image(old, None));
                        }
                    }
                    Err(e) => {
                        log::warn!("editor: {e:#}");
                        v.note = Some(Note::Failed(tr("ما عرفناش نرسم الصورة.", "The picture could not be drawn.")));
                    }
                }
                if v.again {
                    v.redraw(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn changed_now(&mut self, cx: &mut Context<Self>) {
        self.note = None;
        self.redraw(cx);
        cx.notify();
    }

    // ---- what the keys and buttons do

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        if self.editor.undo() {
            self.changed_now(cx);
        }
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) {
        if self.editor.redo() {
            self.changed_now(cx);
        }
    }

    fn delete(&mut self, cx: &mut Context<Self>) {
        if self.editor.delete_selected() {
            self.changed_now(cx);
        }
    }

    fn escape(&mut self, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            self.editor.cancel_drag();
            self.crop = None;
            self.changed_now(cx);
        } else if self.crop.take().is_none() {
            if self.editor.selected.take().is_none() && self.tool != Tool::Select {
                self.take_tool(Tool::Select, cx);
            }
        }
        cx.notify();
    }

    fn nudge(&mut self, dx: f32, dy: f32, cx: &mut Context<Self>) {
        if self.editor.selected.is_some() {
            self.editor.change_selected(|o| *o = o.dragged(Handle::Body, dx, dy));
            self.changed_now(cx);
        }
    }

    fn set_color(&mut self, c: Color, cx: &mut Context<Self>) {
        self.color = c;
        self.editor.change_selected(|o| o.color = c);
        self.changed_now(cx);
    }

    fn set_width(&mut self, i: usize, cx: &mut Context<Self>) {
        self.width = i;
        let (w, factor) = (self.pen(), self.factor);
        let size = text_size(i, factor);
        let measured = self.editor.selected.and_then(|id| self.editor.doc().object(id)).and_then(|o| match &o.shape {
            Shape::Text { text, boxed, .. } => Some(render::measure(text, size, *boxed)),
            _ => None,
        });
        self.editor.change_selected(|o| {
            o.width = w;
            match &mut o.shape {
                Shape::Text { at, size: s, .. } => {
                    if let Some((tw, th)) = measured {
                        (at.w, at.h, *s) = (tw, th, size);
                    }
                }
                Shape::Marker { r, .. } => *r = marker_size(i, factor),
                _ => {}
            }
        });
        self.changed_now(cx);
    }

    fn set_cover(&mut self, c: Cover, cx: &mut Context<Self>) {
        self.cover = c;
        self.editor.change_selected(|o| {
            if let Shape::Hide { cover, .. } = &mut o.shape {
                *cover = c;
            }
        });
        self.changed_now(cx);
    }

    fn set_boxed(&mut self, on: bool, cx: &mut Context<Self>) {
        self.boxed = on;
        let measured = self.editor.selected.and_then(|id| self.editor.doc().object(id)).and_then(|o| match &o.shape {
            Shape::Text { text, size, .. } => Some(render::measure(text, *size, on)),
            _ => None,
        });
        self.editor.change_selected(|o| {
            if let (Shape::Text { at, boxed, .. }, Some((w, h))) = (&mut o.shape, measured) {
                (at.w, at.h, *boxed) = (w, h, on);
            }
        });
        self.changed_now(cx);
    }

    /// The pen in pixels of the picture: a picture of a screen at 150 % has more of them to a centimetre.
    fn pen(&self) -> f32 {
        WIDTHS[self.width] * self.factor
    }

    fn crop_now(&mut self, cx: &mut Context<Self>) {
        if let Some(a) = self.crop.take() {
            // (inside the whole picture, so that a crop can also be made larger again)
            self.editor.change(|d| d.crop = a.overlap(&d.base.area()).filter(|a| a.w >= 8. && a.h >= 8.).or(d.crop));
            self.zoom = None;
            self.take_tool(Tool::Select, cx);
            self.changed_now(cx);
        }
    }

    fn uncrop(&mut self, cx: &mut Context<Self>) {
        self.crop = None;
        self.editor.uncrop();
        self.changed_now(cx);
    }

    /// The words of a text object: a new one at `at`, or the one with `id`.
    fn ask_text(&mut self, at: Pt, id: Option<u64>, window: &mut Window, cx: &mut Context<Self>) {
        let old = id.and_then(|id| self.editor.doc().object(id)).and_then(|o| if let Shape::Text { text, .. } = &o.shape { Some(text.clone()) } else { None }).unwrap_or_default();
        let (me, new) = (cx.weak_entity(), id.is_none());
        prompt::show_multiline(
            if new { tr("نص على الصورة", "Text on the picture") } else { tr("عدّل النص", "Edit the text") },
            None,
            Some((old, tr("اكتب هنا", "Write here").to_string())),
            vec![
                prompt::Button::new(tr("تمام", "OK"), prompt::Kind::Primary, move |text, _, cx| {
                    let text = text.unwrap_or_default().trim_end().to_string();
                    let _ = me.update(cx, |v, cx| v.put_text(text, at, id, cx));
                    Ok(())
                }),
                prompt::Button::new(tr("رجوع", "Back"), prompt::Kind::Normal, |_, _, _| Ok(())),
            ],
            window,
            cx,
        );
    }

    fn put_text(&mut self, text: String, at: Pt, id: Option<u64>, cx: &mut Context<Self>) {
        let old = id.and_then(|id| self.editor.doc().object(id)).and_then(|o| if let Shape::Text { size, boxed, .. } = &o.shape { Some((*size, *boxed)) } else { None });
        let (size, boxed) = old.unwrap_or((text_size(self.width, self.factor), self.boxed));
        if text.trim().is_empty() {
            return;
        }
        let measured = text.clone();
        cx.spawn(async move |this, cx| {
            let (w, h) = cx.background_executor().spawn(async move { render::measure(&measured, size, boxed) }).await;
            let _ = this.update(cx, |v, cx| {
                // (a right-to-left text begins at the point and runs to the left)
                let rtl = qamra_capture::is_rtl(&text);
                match id {
                    Some(id) => v.editor.change(|d| {
                        if let Some(Shape::Text { at, text: t, .. }) = d.objects.iter_mut().find(|o| o.id == id).map(|o| &mut o.shape) {
                            let right = at.right();
                            (at.w, at.h, *t) = (w, h, text);
                            if rtl {
                                at.x = right - w;
                            }
                        }
                    }),
                    None => {
                        let view = v.editor.doc().view();
                        let x = if rtl { at.x - w } else { at.x };
                        let inside = |a: f32, len: f32, lo: f32, room: f32| a.min(lo + room - len).max(lo);
                        let place = Area::new(inside(x, w, view.x, view.w), inside(at.y, h, view.y, view.h), w, h);
                        let (color, width) = (v.color, v.pen());
                        v.editor.add(color, width, Shape::Text { at: place, text, size, boxed });
                        v.tool = Tool::Select;
                    }
                }
                v.changed_now(cx);
            });
        })
        .detach();
    }

    pub fn insert(&mut self, p: Picture, cx: &mut Context<Self>) {
        self.tool = Tool::Select;
        self.editor.add_picture(p);
        self.changed_now(cx);
    }

    fn pick_picture(&mut self, cx: &mut Context<Self>) {
        super::pick_picture(
            false,
            cx,
            |v: &mut Self, got, cx| match got {
                Ok(super::Opened::Picture(p)) => v.insert(p, cx),
                Ok(super::Opened::Project(_)) => {}
                Err(_) => {
                    v.note = Some(Note::Failed(tr("ما عرفناش نقرا الصورة دي.", "This picture could not be read.")));
                    cx.notify();
                }
            },
        );
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        super::pasted(cx, |v: &mut Self, p, cx| match p {
            Some(p) => v.insert(p, cx),
            None => {
                v.note = Some(Note::Said(tr("مفيش صورة منسوخة.", "There is no copied picture.")));
                cx.notify();
            }
        });
    }

    /// The finished picture on a worker: every mark on it, and what is hidden gone.
    pub fn finished(&self, cx: &App) -> Task<anyhow::Result<Picture>> {
        let doc = self.editor.doc().clone();
        cx.background_spawn(async move { render::draw(&doc) })
    }

    pub fn copy(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let picture = self.finished(cx);
        cx.spawn(async move |this, cx| {
            let ok = async {
                let p = picture.await?;
                let (tx, rx) = futures::channel::oneshot::channel();
                rf_win::sta::run_clipboard(move |owner| {
                    let _ = tx.send(file::png(&p).and_then(|png| rf_win::clipboard::set_image(owner, p.w, p.h, &p.rgba, &png)));
                });
                rx.await?
            }
            .await;
            let _ = this.update(cx, |v, cx| {
                v.busy = false;
                v.note = Some(match ok {
                    Ok(()) => Note::Said(tr("الصورة اتنسخت", "Image copied")),
                    Err(e) => {
                        log::warn!("editor: copy: {e:#}");
                        Note::Failed(tr("ما عرفناش ننسخ الصورة. جرّب تاني.", "The image could not be copied. Try again."))
                    }
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The text in the finished picture: what is hidden is not read.
    fn copy_text(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let picture = self.finished(cx);
        cx.spawn(async move |this, cx| {
            let read = match picture.await {
                Ok(p) => cx.background_executor().spawn(async move { file::png(&p).map_err(|e| rf_win::ocr::OcrError::Failed(e.to_string())).and_then(|png| rf_win::ocr::recognize_encoded(&png)) }).await,
                Err(e) => Err(rf_win::ocr::OcrError::Failed(e.to_string())),
            };
            let _ = this.update(cx, |v, cx| {
                v.busy = false;
                v.note = Some(match read {
                    Ok(t) if t.is_empty() => Note::Said(tr("مفيش نص في الصورة دي", "There is no text in this image")),
                    Ok(t) => {
                        let all = t.all();
                        cx.write_to_clipboard(ClipboardItem::new_string(all.clone()));
                        Note::Read(all)
                    }
                    Err(rf_win::ocr::OcrError::NoLanguage) => Note::NoReading,
                    Err(e) => {
                        log::warn!("editor: {e}");
                        Note::Failed(tr("ما عرفناش نقرا النص. جرّب تاني.", "The text could not be read. Try again."))
                    }
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // ---- the mouse

    fn mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        cx.stop_propagation();
        if ev.button == MouseButton::Middle {
            self.zoom = Some(self.scale());
            self.drag = Some(Drag::Pan { from: ev.position, pan: self.pan });
            return;
        }
        let p = self.to_picture(ev.position);
        let slack = 7. / self.scale();
        let (color, width, cover) = (self.color, self.pen(), self.cover);
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(7, |d| d.as_nanos() as u64);
        let start = |v: &mut Self, shape: Shape| {
            v.editor.begin_drag();
            let id = v.editor.add(color, width, shape);
            v.drag = Some(Drag::New { id, from: p });
        };
        match self.tool {
            Tool::Select => {
                let held = self.editor.selected.and_then(|id| self.editor.doc().object(id)).and_then(|o| Some((o.grab(p, slack)?, o.clone())));
                let held = held.or_else(|| {
                    let id = self.editor.doc().top_at(p, slack)?;
                    Some((Handle::Body, self.editor.doc().object(id)?.clone()))
                });
                self.editor.selected = held.as_ref().map(|(_, o)| o.id);
                match held {
                    Some((_, o)) if ev.click_count == 2 && matches!(o.shape, Shape::Text { .. }) => self.ask_text(p, Some(o.id), window, cx),
                    Some((handle, object)) => {
                        self.editor.begin_drag();
                        self.drag = Some(Drag::Held { handle, from: p, object });
                    }
                    None if self.zoom.is_some() => self.drag = Some(Drag::Pan { from: ev.position, pan: self.pan }),
                    None => {}
                }
            }
            Tool::Arrow => start(self, Shape::Arrow { a: p, b: p }),
            Tool::Line => start(self, Shape::Line { a: p, b: p }),
            Tool::Rect => start(self, Shape::Rect { at: Area::between(p, p) }),
            Tool::Ellipse => start(self, Shape::Ellipse { at: Area::between(p, p) }),
            Tool::Hide => start(self, Shape::Hide { at: Area::between(p, p), cover, seed }),
            Tool::Pen | Tool::Highlighter => {
                self.editor.begin_drag();
                let points = vec![p];
                let id = self.editor.add(color, width, if self.tool == Tool::Pen { Shape::Pen { points } } else { Shape::Highlighter { points } });
                self.drag = Some(Drag::Stroke(id));
            }
            Tool::Marker => {
                self.editor.add(color, width, Shape::Marker { at: p, r: marker_size(self.width, self.factor) });
                self.editor.selected = None;
            }
            Tool::Text => self.ask_text(p, None, window, cx),
            Tool::Crop => {
                self.drag = Some(Drag::Crop { from: p });
                self.crop = None;
            }
        }
        self.changed_now(cx);
    }

    fn mouse_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.clone() else { return };
        if ev.pressed_button.is_none() {
            // (released outside the window)
            return self.mouse_up(cx);
        }
        let p = self.to_picture(ev.position);
        let shift = ev.modifiers.shift;
        match drag {
            Drag::New { id, from } => {
                self.editor.while_dragging(|d| {
                    let Some(o) = d.objects.iter_mut().find(|o| o.id == id) else { return };
                    match &mut o.shape {
                        Shape::Arrow { b, .. } | Shape::Line { b, .. } => *b = if shift { straight(from, p, true) } else { p },
                        Shape::Rect { at } | Shape::Ellipse { at } | Shape::Hide { at, .. } => *at = Area::between(from, if shift { straight(from, p, false) } else { p }),
                        _ => {}
                    }
                });
                self.redraw(cx);
            }
            Drag::Stroke(id) => {
                self.editor.while_dragging(|d| {
                    if let Some(Shape::Pen { points } | Shape::Highlighter { points }) = d.objects.iter_mut().find(|o| o.id == id).map(|o| &mut o.shape)
                        && points.last().is_none_or(|l| (l.x - p.x).hypot(l.y - p.y) >= 1.)
                    {
                        points.push(p);
                    }
                });
                self.redraw(cx);
            }
            Drag::Held { handle, from, object } => {
                let now = object.dragged(handle, p.x - from.x, p.y - from.y);
                self.editor.while_dragging(|d| {
                    if let Some(o) = d.objects.iter_mut().find(|o| o.id == now.id) {
                        *o = now;
                    }
                });
                self.redraw(cx);
            }
            Drag::Crop { from } => self.crop = Area::between(from, p).overlap(&self.editor.doc().base.area()),
            Drag::Pan { from, pan } => {
                self.pan = (pan.0 + f32::from(ev.position.x - from.x), pan.1 + f32::from(ev.position.y - from.y));
                self.hold_pan();
            }
        }
        cx.notify();
    }

    fn mouse_up(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else { return };
        match drag {
            Drag::New { id, .. } => {
                // a click that pulled nothing leaves nothing
                let small = self.editor.doc().object(id).is_none_or(|o| {
                    let b = o.bounds();
                    b.w.max(b.h) < 4. || !matches!(o.shape, Shape::Arrow { .. } | Shape::Line { .. }) && b.w.min(b.h) < 3.
                });
                if small {
                    self.editor.cancel_drag();
                } else {
                    self.editor.end_drag();
                    self.tool = Tool::Select;
                }
            }
            Drag::Stroke(_) => {
                self.editor.end_drag();
                self.editor.selected = None;
            }
            Drag::Held { .. } => self.editor.end_drag(),
            Drag::Crop { .. } => self.crop = self.crop.filter(|c| c.w >= 8. && c.h >= 8.),
            Drag::Pan { .. } => {}
        }
        self.redraw(cx);
        cx.notify();
    }

    fn key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let (k, m) = (ev.keystroke.key.as_str(), ev.keystroke.modifiers);
        let mut used = true;
        if m.control && !m.alt {
            match k {
                "s" if !m.shift => cx.emit(CanvasEvent::Save),
                "z" if m.shift => self.redo(cx),
                "0" => {
                    self.zoom = None;
                    cx.notify();
                }
                _ => used = false,
            }
        } else if m.shift && matches!(k, "up" | "down" | "left" | "right") {
            let (dx, dy) = match k {
                "up" => (0., -10.),
                "down" => (0., 10.),
                "left" => (-10., 0.),
                _ => (10., 0.),
            };
            self.nudge(dx, dy, cx);
        } else if !m.modified() {
            if k == "enter" && self.crop.is_some() {
                self.crop_now(cx);
            } else if let Some(t) = TOOLS.into_iter().find(|t| t.about().1 == k) {
                self.take_tool(t, cx);
                self.redraw(cx);
            } else {
                used = false;
            }
        } else {
            used = false;
        }
        if used {
            cx.stop_propagation();
        }
    }

    // ---- drawing

    fn tool_button(&self, id: &'static str, icon: L, tip: String, on: bool, enabled: bool, p: &Palette, click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static, cx: &mut Context<Self>) -> AnyElement {
        let (hover, pressed) = (p.hover, p.pressed);
        div()
            .id(id)
            .size(px(32.))
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .rounded(theme::RADIUS_SM)
            .border_1()
            .border_color(if on { p.selection_border } else { transparent_black() })
            .when(on, |d| d.bg(p.selection))
            .child(Icon::new(icon).size(px(17.)).text_color(if on { p.accent } else { p.text }))
            .tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(w, cx))
            .when(!enabled, |d| d.opacity(0.4))
            .when(enabled, |d| {
                d.cursor_pointer().tab_index(0).when(!on, |d| d.hover(move |s| s.bg(hover)).active(move |s| s.bg(pressed))).on_click(cx.listener(move |v, _, w, cx| click(v, w, cx)))
            })
            .into_any_element()
    }

    fn toolbar(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let bar = || h_flex().gap_1().items_center();
        let line = || div().w(px(1.)).h(px(20.)).mx_1().bg(p.divider);
        const IDS: [&str; 11] = ["ed-select", "ed-arrow", "ed-line", "ed-rect", "ed-ellipse", "ed-pen", "ed-highlighter", "ed-text", "ed-marker", "ed-hide", "ed-crop"];
        let tools = TOOLS.into_iter().zip(IDS).map(|(t, id)| {
            let (name, key) = t.about();
            self.tool_button(id, t.icon(), format!("{name} ({})", key.to_uppercase()), self.tool == t, true, p, move |v, _, cx| {
                v.take_tool(t, cx);
                v.redraw(cx);
            }, cx)
        });
        let tools: Vec<_> = tools.collect();
        bar()
            .w_full()
            .flex_wrap()
            .p_1()
            .rounded(theme::RADIUS_SM)
            .bg(p.card_bg)
            .border_1()
            .border_color(p.border)
            .children(tools)
            .child(self.tool_button("ed-picture", L::Image, tr("ضيف صورة", "Add a picture").into(), false, true, p, |v, _, cx| v.pick_picture(cx), cx))
            .child(line())
            .child(self.tool_button("ed-undo", L::Undo2, format!("{} (Ctrl+Z)", tr("تراجع", "Undo")), false, self.editor.can_undo(), p, |v, _, cx| v.undo(cx), cx))
            .child(self.tool_button("ed-redo", L::Redo2, format!("{} (Ctrl+Y)", tr("إعادة", "Redo")), false, self.editor.can_redo(), p, |v, _, cx| v.redo(cx), cx))
            .child(self.tool_button("ed-delete", L::Trash, format!("{} (Del)", tr("امسح", "Delete")), false, self.editor.selected.is_some(), p, |v, _, cx| v.delete(cx), cx))
            .child(line())
            .child(self.tool_button("ed-zoom-out", L::ZoomOut, tr("صغّر العرض", "Zoom out").into(), false, true, p, |v, _, cx| v.zoom_to(v.scale() / 1.25, None, cx), cx))
            .child(
                div()
                    .id("ed-zoom")
                    .min_w(px(52.))
                    .text_xs()
                    .text_center()
                    .cursor_pointer()
                    .text_color(p.text_secondary)
                    .tooltip(|w, cx| gpui_kit::component::tooltip::Tooltip::new(tr("على قد الشاشة (Ctrl+0)", "Fit (Ctrl+0)")).build(w, cx))
                    .child(format!("{:.0}%", self.scale() * self.factor * 100.))
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.zoom = None;
                        cx.notify();
                    })),
            )
            .child(self.tool_button("ed-zoom-in", L::ZoomIn, tr("كبّر العرض", "Zoom in").into(), false, true, p, |v, _, cx| v.zoom_to(v.scale() * 1.25, None, cx), cx))
    }

    /// What the tool in hand, or the chosen object, can be set to.
    fn options(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let chosen = self.editor.selected.and_then(|id| self.editor.doc().object(id));
        let row = h_flex().min_h(px(34.)).gap_2().items_center().flex_wrap().text_sm().text_color(p.text_secondary);
        if self.tool == Tool::Crop {
            return row
                .child(para(tr("اسحب على الجزء اللي عايز تسيبه.", "Drag over the part to keep.")))
                .child(button("ed-crop-now", tr("قص", "Crop"), Look::Primary, self.crop.is_some(), p).when(self.crop.is_some(), |d| d.on_click(cx.listener(|v, _, _, cx| v.crop_now(cx)))))
                .when(self.editor.doc().crop.is_some(), |d| d.child(button("ed-uncrop", tr("رجّع الصورة كلها", "Show the whole picture"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| v.uncrop(cx)))));
        }
        let hide = matches!(chosen.map(|o| &o.shape), Some(Shape::Hide { .. })) || chosen.is_none() && self.tool == Tool::Hide;
        if hide {
            let now = chosen.and_then(|o| if let Shape::Hide { cover, .. } = o.shape { Some(cover) } else { None }).unwrap_or(self.cover);
            let choice = |id, label, c: Cover, cx: &mut Context<Self>| {
                button(id, label, Look::Plain, true, p).when(now == c, |d| d.bg(p.selection).border_color(p.selection_border)).on_click(cx.listener(move |v, _, _, cx| v.set_cover(c, cx)))
            };
            return row.child(choice("ed-solid", tr("لون واحد", "Solid"), Cover::Solid, cx)).child(choice("ed-mosaic", tr("مربعات", "Mosaic"), Cover::Mosaic, cx));
        }
        let inks = chosen.map_or(self.tool != Tool::Select, |o| !matches!(o.shape, Shape::Image { .. }));
        if !inks {
            return row.child(para(if chosen.is_some() { tr("اسحب الصورة لمكانها، أو كبّرها من الأركان.", "Drag the picture into place, or size it by its corners.") } else { tr("اختار أداة، أو دوس على حاجة رسمتها عشان تعدّلها.", "Take a tool, or click something you drew to change it.") }));
        }
        let color = chosen.map_or(self.color, |o| o.color);
        let ring = p.text;
        let dots = COLORS.into_iter().enumerate().map(|(i, c)| {
            div()
                .id(("ed-color", i))
                .size(px(26.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_2()
                .border_color(if c == color { ring } else { transparent_black() })
                .cursor_pointer()
                .tab_index(0)
                // (the ink itself: what the picture gets, not a colour of the interface)
                .child(div().size(px(18.)).rounded_full().border_1().border_color(p.border).bg(rgb(c.0)))
                .on_click(cx.listener(move |v, _, _, cx| v.set_color(c, cx)))
        });
        let dots: Vec<_> = dots.collect();
        let now = chosen.map_or(self.width, |o| (0..WIDTHS.len()).min_by_key(|i| ((WIDTHS[*i] * self.factor - o.width).abs() * 100.) as i32).unwrap_or(1));
        let widths: Vec<_> = (0..WIDTHS.len())
            .map(|i| {
                let on = now == i;
                div()
                    .id(("ed-width", i))
                    .w(px(34.))
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(theme::RADIUS_SM)
                    .border_1()
                    .border_color(if on { p.selection_border } else { transparent_black() })
                    .when(on, |d| d.bg(p.selection))
                    .cursor_pointer()
                    .tab_index(0)
                    .child(div().w(px(18.)).h(px(WIDTHS[i])).rounded_full().bg(p.text))
                    .on_click(cx.listener(move |v, _, _, cx| v.set_width(i, cx)))
            })
            .collect();
        let text = matches!(chosen.map(|o| &o.shape), Some(Shape::Text { .. })) || chosen.is_none() && self.tool == Tool::Text;
        let boxed = chosen.and_then(|o| if let Shape::Text { boxed, .. } = o.shape { Some(boxed) } else { None }).unwrap_or(self.boxed);
        row.children(dots)
            .child(div().w(px(1.)).h(px(20.)).bg(p.divider))
            .children(widths)
            .when(text, |d| {
                d.child(
                    h_flex()
                        .id("ed-boxed")
                        .gap_2()
                        .items_center()
                        .cursor_pointer()
                        .tab_index(0)
                        .child(super::super::cleaning::parts::check(boxed, p))
                        .child(para(tr("جوه برواز", "In a box")))
                        .on_click(cx.listener(move |v, _, _, cx| v.set_boxed(!boxed, cx))),
                )
            })
    }

    fn stage(&self, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let (x, y, s) = self.placed();
        let v = self.shown();
        let place = Bounds::new(point(px(x), px(y)), size(px(v.w * s), px(v.h * s)));
        // (the picture of the other mode would be stretched over the wrong place while the new one is drawn)
        let image = self.image.as_ref().filter(|(_, whole)| *whole == (self.tool == Tool::Crop)).map(|(i, _)| i.clone());
        let to_window = move |q: Pt| point(px(x + (q.x - v.x) * s), px(y + (q.y - v.y) * s));
        let area_to = move |a: Area| Bounds::from_corners(to_window(pt(a.x, a.y)), to_window(pt(a.right(), a.bottom())));
        let chosen = self.editor.selected.and_then(|id| self.editor.doc().object(id));
        let handles: Vec<Point<Pixels>> = chosen.map(|o| o.handles().into_iter().map(|(_, q)| to_window(q)).collect()).unwrap_or_default();
        let frame = chosen.filter(|o| !matches!(o.shape, Shape::Arrow { .. } | Shape::Line { .. })).map(|o| area_to(o.bounds()));
        let crop = (self.tool == Tool::Crop).then(|| self.crop.or(self.editor.doc().crop)).flatten().map(area_to);
        let (accent, fill_ink, dim) = (p.accent, p.accent_text, p.content_bg.opacity(0.65));
        let measured = self.area.clone();
        let me = cx.weak_entity();
        div()
            .id("ed-stage")
            .relative()
            .flex_1()
            .min_h(px(220.))
            .w_full()
            .overflow_hidden()
            .rounded(theme::RADIUS_SM)
            .bg(p.hover)
            .border_1()
            .border_color(p.border)
            .when(self.tool != Tool::Select, |d| d.cursor_crosshair())
            .child(
                canvas(
                    move |b, window, _| {
                        if measured.get() != b {
                            measured.set(b);
                            window.on_next_frame(|w, _| w.refresh());
                        }
                    },
                    move |b, _, window, _| {
                        window.with_content_mask(Some(ContentMask { bounds: b }), |window| {
                            if let Some(image) = image {
                                let _ = window.paint_image(place, place, Corners::default(), image, 0, false);
                            }
                            if let Some(c) = crop {
                                for side in [
                                    Bounds::from_corners(place.origin, point(place.right(), c.top())),
                                    Bounds::from_corners(point(place.left(), c.bottom()), point(place.right(), place.bottom())),
                                    Bounds::from_corners(point(place.left(), c.top()), point(c.left(), c.bottom())),
                                    Bounds::from_corners(point(c.right(), c.top()), point(place.right(), c.bottom())),
                                ] {
                                    window.paint_quad(fill(side, dim));
                                }
                                window.paint_quad(outline(c, accent, BorderStyle::Solid));
                            }
                            if let Some(f) = frame {
                                window.paint_quad(outline(f, accent, BorderStyle::Dashed));
                            }
                            for h in handles {
                                let b = Bounds::new(point(h.x - px(5.), h.y - px(5.)), size(px(10.), px(10.)));
                                window.paint_quad(quad(b, px(3.), fill_ink, px(1.5), accent, BorderStyle::Solid));
                            }
                        });
                        // (a drag goes on outside the picture and outside the window)
                        let v = me.clone();
                        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture {
                                let _ = v.update(cx, |this, cx| this.mouse_move(ev, cx));
                            }
                        });
                        let v = me.clone();
                        window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture {
                                let _ = v.update(cx, |this, cx| this.mouse_up(cx));
                            }
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
            .on_mouse_down(MouseButton::Left, cx.listener(|v, ev, w, cx| v.mouse_down(ev, w, cx)))
            .on_mouse_down(MouseButton::Middle, cx.listener(|v, ev, w, cx| v.mouse_down(ev, w, cx)))
            .on_scroll(cx.listener(|v, ev: &ScrollEvent, _, cx| {
                cx.stop_propagation();
                let (dx, dy) = match ev.delta {
                    ScrollDelta::Pixels(d) => (f32::from(d.x), f32::from(d.y)),
                    ScrollDelta::Lines(d) => (d.x * 20., d.y * 20.),
                };
                if ev.modifiers.control || v.zoom.is_none() {
                    if dy != 0. {
                        v.zoom_to(v.scale() * (dy / 240.).clamp(-0.5, 0.5).exp(), Some(ev.position), cx);
                    }
                } else {
                    let (dx, dy) = if ev.modifiers.shift { (dy, dx) } else { (dx, dy) };
                    v.pan = (v.pan.0 + dx, v.pan.1 + dy);
                    v.hold_pan();
                    cx.notify();
                }
            }))
    }

    fn note(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        use super::super::cleaning::parts::{badge, card, words};
        Some(match self.note.as_ref()? {
            Note::Said(s) => card(p).child(Icon::new(L::Check).size(px(16.)).text_color(p.accent)).child(div().flex_1().text_sm().child(para(*s))).into_any_element(),
            Note::Failed(s) => card(p).child(Icon::new(L::CircleAlert).size(px(16.)).text_color(p.danger)).child(div().flex_1().text_sm().child(para(*s))).into_any_element(),
            Note::Read(text) => {
                let text = text.clone();
                card(p)
                    .child(Icon::new(L::Check).size(px(16.)).text_color(p.accent))
                    .child(div().flex_1().text_sm().child(para(tr("النص اتنسخ", "Text copied"))))
                    .child(button("ed-see", tr("شوفه", "See it"), Look::Link, true, p).on_click(cx.listener(move |_, _, w, cx| prompt::notice(tr("النص اللي في الصورة", "The text in the image"), text.clone(), w, cx))))
                    .into_any_element()
            }
            Note::NoReading => card(p)
                .child(Icon::new(L::ScanText).size(px(18.)).text_color(p.text_secondary))
                .child(words(tr("قراءة العربي مش متثبتة", "Arabic text reading is not installed"), tr("بتتثبت من إعدادات اللغة في Windows، ومن غير تكلفة", "Add it from Windows language settings, at no cost"), p))
                .child(badge(tr("ناقصة", "Missing"), false, p))
                .child(button("ed-language", tr("افتح الإعدادات", "Open settings"), Look::Plain, true, p).on_click(|_, _, cx| cx.open_url("ms-settings:regionlanguage")))
                .into_any_element(),
        })
    }

    /// Copy image and copy its text: the buttons a host puts beside its own.
    pub fn copy_buttons(this: &Entity<Canvas>, p: &Palette, cx: &App) -> Vec<Stateful<Div>> {
        let free = !this.read(cx).busy;
        let (a, b) = (this.clone(), this.clone());
        vec![
            button("ed-copy", tr("انسخ الصورة", "Copy image"), Look::Plain, free, p).when(free, |d| d.on_click(move |_, _, cx| a.update(cx, |v, cx| v.copy(cx)))),
            button("ed-copy-text", tr("انسخ النص اللي فيها", "Copy its text"), Look::Plain, free, p).when(free, |d| d.on_click(move |_, _, cx| b.update(cx, |v, cx| v.copy_text(cx)))),
        ]
    }
}

fn text_size(width: usize, factor: f32) -> f32 {
    [14., 18., 26., 40.][width] * factor
}

fn marker_size(width: usize, factor: f32) -> f32 {
    [11., 15., 20., 28.][width] * factor
}

impl Drop for Canvas {
    fn drop(&mut self) {
        if self.draft && self.changed() {
            super::leave(self.editor.doc().clone());
        }
    }
}

impl Render for Canvas {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        self.factor = window.scale_factor();
        let want = ((self.scale() * self.factor).min(1.), self.tool == Tool::Crop);
        if self.drawn != Some(want) && self.area.get().size.width > px(0.) {
            self.redraw(cx);
        }
        let hides = self.editor.doc().hides();
        v_flex()
            .id("ed-canvas")
            .size_full()
            .gap_2()
            .track_focus(&self.focus)
            .on_action(cx.listener(|v, _: &Undo, _, cx| v.undo(cx)))
            .on_action(cx.listener(|v, _: &Redo, _, cx| v.redo(cx)))
            .on_action(cx.listener(|v, _: &DeleteItems, _, cx| v.delete(cx)))
            .on_action(cx.listener(|v, _: &BackspaceBack, _, cx| v.delete(cx)))
            .on_action(cx.listener(|v, _: &ClearSelection, _, cx| v.escape(cx)))
            .on_action(cx.listener(|v, _: &CopyItems, _, cx| v.copy(cx)))
            .on_action(cx.listener(|v, _: &PasteItems, _, cx| v.paste(cx)))
            .on_action(cx.listener(|v, _: &SelectPrev, _, cx| v.nudge(0., -1., cx)))
            .on_action(cx.listener(|v, _: &SelectNext, _, cx| v.nudge(0., 1., cx)))
            .on_action(cx.listener(|v, _: &SelectLeft, _, cx| v.nudge(-1., 0., cx)))
            .on_action(cx.listener(|v, _: &SelectRight, _, cx| v.nudge(1., 0., cx)))
            .on_action(cx.listener(|v, _: &ZoomIn, _, cx| v.zoom_to(v.scale() * 1.25, None, cx)))
            .on_action(cx.listener(|v, _: &ZoomOut, _, cx| v.zoom_to(v.scale() / 1.25, None, cx)))
            .on_key_down(cx.listener(|v, ev: &KeyDownEvent, _, cx| v.key(ev, cx)))
            .child(self.toolbar(&p, cx))
            .child(self.options(&p, cx))
            .child(self.stage(&p, cx))
            .when(hides, |d| {
                d.child(div().text_xs().text_color(p.text_secondary).child(para(tr(
                    "الطمس بيتطبق نهائي في الصورة اللي هتطلعها. النسخة القابلة للتعديل فيها الأصل، فما تبعتهاش.",
                    "Blurring is permanent in the exported image. The editable copy keeps the original, so do not share it.",
                ))))
            })
            .children(self.note(&p, cx))
    }
}
