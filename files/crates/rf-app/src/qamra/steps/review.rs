//! The review of a recording (SC-73) and its export (SC-74). Every change is saved at once; the words and the pictures' marks are what
//! changes, the pictures as they were taken stay in the recording's folder until the review is left.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::assets::IconName as L;
use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use qamra_capture::doc::{Document, Picture};
use qamra_capture::render::Renderer;
use qamra_capture::report::{self, Format};
use qamra_capture::steps::{NoPicture, Review, Session, Shot, State as Phase, Step, Store};
use rf_core::qamra::{arabic, tr};
use rf_win::snip::model::Mode;

use super::super::cleaning::fill;
use super::super::cleaning::parts::{Look, button, card, check, head, page, row, sub, title};
use super::super::editor::canvas::{Canvas, CanvasEvent};
use super::super::editor::{Opened, canvas_to_hide, capture, choice, pick_picture};
use super::{StepsView, counted};
use crate::actions::{BackspaceBack, DeleteItems, GoUp, Undo};
use crate::fluent_menu::{self, Item, Menu, MenuIcon};
use crate::prompt;
use crate::theme::{self, Palette};
use crate::qamra::text::para;

/// The thumbnail's width on the screen.
const THUMB: f32 = 125.;

enum Showing {
    List,
    Edit(Edit),
    /// Covering a part of a step's picture.
    Hide(u64, Entity<Canvas>, #[allow(dead_code)] Subscription),
    Export(Export),
}

struct Edit {
    /// None: a new step.
    id: Option<u64>,
    title: Entity<InputState>,
    detail: Entity<TextareaState>,
}

struct Export {
    format: Format,
    title: Entity<InputState>,
    intro: Entity<TextareaState>,
    at: Arc<AtomicUsize>,
    busy: bool,
    done: Option<PathBuf>,
    failed: bool,
}

#[derive(Clone)]
struct StepDrag {
    id: u64,
    title: SharedString,
}

impl Render for StepDrag {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        div().px_3().py_2().max_w(px(320.)).truncate().rounded(theme::RADIUS_SM).bg(p.card_bg).border_1().border_color(p.selection_border).text_sm().text_color(p.text).child(self.title.clone())
    }
}

pub struct ReviewView {
    store: Store,
    review: Review,
    page: WeakEntity<StepsView>,
    mode: Showing,
    chosen: HashSet<u64>,
    thumbs: HashMap<u64, (Shot, Option<Arc<RenderImage>>)>,
    drawing: bool,
    note: Option<SharedString>,
    /// What the last change was, with its way back beside it.
    said: Option<String>,
    /// The number of the last save asked for, and of the last one written.
    saves: usize,
    written: Arc<Mutex<usize>>,
}

/// A text box of several lines with a text in it.
fn long_text(text: String, placeholder: &'static str, window: &mut Window, cx: &mut App) -> Entity<TextareaState> {
    cx.new(|cx| {
        let mut s = TextareaState::new(window, cx).auto_grow(3, 8).soft_wrap(true).placeholder(placeholder);
        s.set_value(text, window, cx);
        s
    })
}

impl ReviewView {
    pub fn new(store: Store, session: Session, page: WeakEntity<StepsView>, cx: &mut Context<Self>) -> ReviewView {
        cx.on_release(|v, cx| {
            for (_, (_, i)) in v.thumbs.drain() {
                if let Some(i) = i {
                    cx.drop_image(i, None);
                }
            }
            // The way back is gone with the view: so are the pictures only it could ask for. The list is written first: it must not
            // name a picture that is not there.
            let (store, session, written) = (v.store.clone(), v.review.session().clone(), v.written.clone());
            std::thread::spawn(move || {
                let _one = written.lock().unwrap_or_else(|p| p.into_inner());
                // (a recording that was deleted, or goes on, is not ours any more)
                if let Ok(Some(_live)) = store.go_live(&session.id)
                    && store.save(&session).is_ok()
                {
                    let _ = store.sweep(&session);
                }
            });
        })
        .detach();
        let mut v = ReviewView {
            store,
            review: Review::new(session),
            page,
            mode: Showing::List,
            chosen: HashSet::new(),
            thumbs: HashMap::new(),
            drawing: false,
            note: None,
            said: None,
            saves: 0,
            written: Arc::default(),
        };
        v.draw_thumbs(cx);
        v
    }

    fn step(&self, id: u64) -> Option<&Step> {
        self.review.session().step(id)
    }

    fn number(&self, id: u64) -> usize {
        self.review.session().steps.iter().position(|s| s.id == id).map_or(0, |i| i + 1)
    }

    /// After every change: saved, and drawn anew where a picture changed.
    fn changed(&mut self, cx: &mut Context<Self>) {
        let ids: HashSet<u64> = self.review.session().steps.iter().map(|s| s.id).collect();
        self.chosen.retain(|i| ids.contains(i));
        self.save(cx);
        self.draw_thumbs(cx);
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        self.saves += 1;
        let (store, session, n, written) = (self.store.clone(), self.review.session().clone(), self.saves, self.written.clone());
        cx.spawn(async move |this, cx| {
            let r = cx
                .background_executor()
                .spawn(async move {
                    let mut last = written.lock().unwrap_or_else(|p| p.into_inner());
                    // (workers have no order: an older list never goes over a newer one)
                    if *last < n {
                        store.save(&session)?;
                        *last = n;
                    }
                    anyhow::Ok(())
                })
                .await;
            if let Err(e) = r {
                log::warn!("steps: save: {e:#}");
                let _ = this.update(cx, |v, cx| {
                    v.note = Some(tr("آخر تعديل ما اتحفظش. ممكن المساحة خلصت.", "The last change was not saved. The disk may be full.").into());
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Draws the pictures that are not drawn yet, one after the other.
    fn draw_thumbs(&mut self, cx: &mut Context<Self>) {
        if self.drawing {
            return;
        }
        let next = self.review.session().steps.iter().find_map(|s| {
            let shot = s.shot.as_ref()?;
            (self.thumbs.get(&s.id).map(|t| &t.0) != Some(shot)).then(|| (s.id, shot.clone()))
        });
        let Some((id, shot)) = next else { return };
        self.drawing = true;
        let (store, session, wanted) = (self.store.clone(), self.review.session().id.clone(), shot.clone());
        cx.spawn(async move |this, cx| {
            let made = cx
                .background_executor()
                .spawn(async move {
                    let doc = store.document(&session, &shot)?;
                    let v = doc.view();
                    // (twice the size it is shown at, for a screen with small pixels)
                    let p = Renderer::default().draw(&doc, (THUMB * 2. / v.w).min(1.), false)?;
                    let mut bytes = p.rgba;
                    bytes.chunks_exact_mut(4).for_each(|c| c.swap(0, 2));
                    let buf = image::RgbaImage::from_raw(p.w, p.h, bytes).ok_or_else(|| anyhow::anyhow!("a wrong picture"))?;
                    anyhow::Ok(Arc::new(RenderImage::new(vec![image::Frame::new(buf)])))
                })
                .await
                .inspect_err(|e| log::warn!("steps: a step's picture: {e:#}"))
                .ok();
            let _ = this.update(cx, |v, cx| {
                v.drawing = false;
                if let Some((_, Some(old))) = v.thumbs.insert(id, (wanted, made)) {
                    cx.defer(move |cx| cx.drop_image(old, None));
                }
                v.draw_thumbs(cx);
                cx.notify();
            });
        })
        .detach();
    }

    // ---- what the list does

    fn delete(&mut self, ids: Vec<u64>, cx: &mut Context<Self>) {
        let said = match ids[..] {
            [] => return,
            [one] => fill(tr("الخطوة {n} اتمسحت", "Step {n} was deleted"), &[("{n}", &self.number(one).to_string())]),
            _ => fill(tr("{n} اتمسحت", "{n} were deleted"), &[("{n}", &counted(ids.len()))]),
        };
        self.review.delete(&ids);
        self.said = Some(said);
        self.changed(cx);
    }

    fn nudge(&mut self, id: u64, by: isize, cx: &mut Context<Self>) {
        if self.review.nudge(id, by) {
            self.said = None;
            self.changed(cx);
        }
    }

    fn merge(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<u64> = self.chosen.iter().copied().collect();
        if self.review.merge(&ids).is_some() {
            self.said = Some(fill(tr("{n} اتدمجت", "{n} were merged"), &[("{n}", &counted(ids.len()))]));
            self.chosen.clear();
            self.changed(cx);
        }
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        if self.review.undo() {
            self.said = None;
            self.changed(cx);
        }
    }

    fn menu(&mut self, id: u64, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.number(id);
        let last = self.review.session().steps.len();
        let picture = self.step(id).is_some_and(|s| s.shot.is_some());
        let me = cx.weak_entity();
        let item = |label: &'static str, icon: L, f: fn(&mut Self, u64, &mut Window, &mut Context<Self>)| {
            let me = me.clone();
            Item::action(label, MenuIcon::Lucide(icon), move |w, cx| {
                let _ = me.update(cx, |v, cx| f(v, id, w, cx));
            })
        };
        let items = vec![
            item(tr("عدّل الخطوة", "Edit step"), L::Pencil, |v, id, w, cx| v.edit(Some(id), w, cx)),
            item(tr("اخفي جزء من اللقطة", "Hide part of the picture"), L::EyeOff, |v, id, _, cx| v.hide(id, cx)).enabled(picture),
            item(tr("لفوق", "Move up"), L::ArrowUp, |v, id, _, cx| v.nudge(id, -1, cx)).hint("Alt+↑").enabled(n > 1),
            item(tr("لتحت", "Move down"), L::ArrowDown, |v, id, _, cx| v.nudge(id, 1, cx)).hint("Alt+↓").enabled(n < last),
            item(tr("امسحها", "Delete"), L::Trash, |v, id, _, cx| v.delete(vec![id], cx)).hint("Del"),
        ];
        fluent_menu::show(Menu { quick: Vec::new(), items }, at, window, cx);
    }

    // ---- one step

    fn edit(&mut self, id: Option<u64>, window: &mut Window, cx: &mut Context<Self>) {
        let (t, d) = id.and_then(|id| self.step(id)).map(|s| (s.title.clone(), s.detail.clone())).unwrap_or_default();
        let title = cx.new(|cx| InputState::new(window, cx).default_value(t).placeholder(tr("قصير وواضح", "Short and clear")));
        let detail = long_text(d, tr("اختياري", "Optional"), window, cx);
        self.note = None;
        self.mode = Showing::Edit(Edit { id, title, detail });
        cx.notify();
    }

    /// Writes the open dialog's words into their step (a new one is made) and gives its id. None: there is no title.
    fn keep_words(&mut self, cx: &mut Context<Self>) -> Option<u64> {
        let Showing::Edit(e) = &self.mode else { return None };
        let (t, d) = (e.title.read(cx).value().trim().to_string(), e.detail.read(cx).value().trim().to_string());
        if t.is_empty() {
            self.note = Some(tr("اكتب عنوان للخطوة.", "Give the step a title.").into());
            cx.notify();
            return None;
        }
        let id = match e.id {
            Some(id) => {
                self.review.rename(id, &t, &d);
                id
            }
            None => {
                // (after the last chosen step, else at the end)
                let after = self.review.session().steps.iter().rev().find(|s| self.chosen.contains(&s.id)).map(|s| s.id);
                self.review.add(after, &t, &d)
            }
        };
        self.said = None;
        self.note = None;
        self.changed(cx);
        Some(id)
    }

    fn save_edit(&mut self, cx: &mut Context<Self>) {
        if self.keep_words(cx).is_some() {
            self.mode = Showing::List;
            cx.notify();
        }
    }

    fn replace(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.weak_entity();
        let take = |label: &'static str, icon: L, mode: Mode| {
            let me = me.clone();
            Item::action(label, MenuIcon::Lucide(icon), move |w, cx| {
                let _ = me.update(cx, |v, cx| {
                    let Some(id) = v.keep_words(cx) else { return };
                    v.mode = Showing::List;
                    capture(mode, false, w, cx, move |v: &mut Self, got, cx| match got {
                        Ok(Some(p)) => v.put_picture(id, p, cx),
                        Ok(None) => {}
                        Err(e) => {
                            log::warn!("steps: {e}");
                            v.note = Some(tr("ما عرفناش ناخد اللقطة. جرّب تاني.", "The capture did not work. Try again.").into());
                            cx.notify();
                        }
                    });
                });
            })
        };
        let file = {
            let me = me.clone();
            Item::action(tr("من ملف", "From a file"), MenuIcon::Lucide(L::Image), move |_, cx| {
                let _ = me.update(cx, |v, cx| {
                    let Some(id) = v.keep_words(cx) else { return };
                    v.mode = Showing::List;
                    pick_picture(false, cx, move |v: &mut Self, got, cx| match got {
                        Ok(Opened::Picture(p)) => v.put_picture(id, p, cx),
                        _ => {
                            v.note = Some(tr("ما عرفناش نقرا الصورة دي.", "This picture could not be read.").into());
                            cx.notify();
                        }
                    });
                });
            })
        };
        let items = vec![take(tr("جزء من الشاشة", "Part of the screen"), L::SquareDashedMousePointer, Mode::Region), take(tr("نافذة", "A window"), L::AppWindow, Mode::Window), file];
        fluent_menu::show(Menu { quick: Vec::new(), items }, at, window, cx);
    }

    fn put_picture(&mut self, id: u64, p: Picture, cx: &mut Context<Self>) {
        self.keep_document(id, Document::new(p), None, cx);
    }

    fn hide(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(shot) = self.step(id).and_then(|s| s.shot.clone()) else { return };
        let (store, session) = (self.store.clone(), self.review.session().id.clone());
        cx.spawn(async move |this, cx| {
            let doc = cx.background_executor().spawn(async move { store.document(&session, &shot) }).await;
            let _ = this.update(cx, |v, cx| {
                match doc {
                    Ok(doc) => {
                        let c = canvas_to_hide(doc, cx);
                        let s = cx.subscribe(&c, |v: &mut Self, _, ev: &CanvasEvent, cx| match ev {
                            CanvasEvent::Save => v.save_hidden(cx),
                        });
                        v.mode = Showing::Hide(id, c, s);
                    }
                    Err(e) => {
                        log::warn!("steps: {e:#}");
                        v.note = Some(tr("ما عرفناش نفتح اللقطة دي.", "This picture could not be opened.").into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save_hidden(&mut self, cx: &mut Context<Self>) {
        let Showing::Hide(id, c, _) = &self.mode else { return };
        let (id, doc) = (*id, c.read(cx).document().clone());
        let was = self.step(id).and_then(|s| s.shot.clone());
        self.mode = Showing::List;
        self.keep_document(id, doc, was, cx);
        cx.notify();
    }

    fn keep_document(&mut self, id: u64, doc: Document, was: Option<Shot>, cx: &mut Context<Self>) {
        let (store, session) = (self.store.clone(), self.review.session().id.clone());
        cx.spawn(async move |this, cx| {
            let shot = cx.background_executor().spawn(async move { store.keep(&session, &doc, was.as_ref()) }).await;
            let _ = this.update(cx, |v, cx| match shot {
                Ok(shot) => {
                    v.review.set_shot(id, shot);
                    v.said = None;
                    v.changed(cx);
                }
                Err(e) => {
                    log::warn!("steps: {e:#}");
                    v.note = Some(tr("اللقطة ما اتحفظتش. القديمة لسه مكانها.", "The picture was not saved. The old one is still there.").into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // ---- export

    fn open_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let s = self.review.session();
        let (t, i) = (s.title.clone(), s.intro.clone());
        let title = cx.new(|cx| InputState::new(window, cx).default_value(t).placeholder(tr("بيظهر أول الدليل", "Shown at the top")));
        let intro = long_text(i, tr("اختيارية", "Optional"), window, cx);
        self.note = None;
        self.mode = Showing::Export(Export { format: Format::Pdf, title, intro, at: Arc::default(), busy: false, done: None, failed: false });
        cx.notify();
    }

    /// The export's words belong to the recording: they are there the next time.
    fn keep_export_words(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let Showing::Export(e) = &self.mode else { return None };
        let (t, i) = (e.title.read(cx).value().trim().to_string(), e.intro.read(cx).value().trim().to_string());
        let s = self.review.session_mut();
        (s.title, s.intro) = (t.clone(), i);
        self.save(cx);
        Some(t)
    }

    fn export(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.keep_export_words(cx) else { return };
        if name.is_empty() {
            self.note = Some(tr("اكتب عنوان للدليل.", "Give the guide a title.").into());
            return cx.notify();
        }
        self.note = None;
        let (store, session) = (self.store.clone(), self.review.session().clone());
        let Showing::Export(e) = &mut self.mode else { return };
        if e.busy {
            return;
        }
        (e.busy, e.failed, e.done) = (true, false, None);
        e.at.store(1, Ordering::Relaxed);
        let (at, format) = (e.at.clone(), e.format);
        let work = cx.background_spawn(async move {
            let dir = rf_win::known::KnownFolder::Documents.path().ok_or_else(|| anyhow::anyhow!("no Documents folder"))?;
            let guide = session.guide(&store, |n, _| at.store(n, Ordering::Relaxed))?;
            report::export(&guide, format, &dir, &name)
        });
        // (the count on the screen follows the worker's)
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(120)).await;
                let busy = this.update(cx, |v, cx| {
                    cx.notify();
                    matches!(&v.mode, Showing::Export(e) if e.busy)
                });
                if !busy.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let r = work.await;
            let _ = this.update(cx, |v, cx| {
                if r.is_ok() {
                    v.review.session_mut().become_(Phase::Exported);
                    v.save(cx);
                }
                if let Showing::Export(e) = &mut v.mode {
                    e.busy = false;
                    match r {
                        Ok(p) => e.done = Some(p),
                        Err(err) => {
                            log::warn!("steps: export: {err:#}");
                            e.failed = true;
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // ---- leaving

    fn leave(&mut self, cx: &mut Context<Self>) {
        let _ = self.page.update(cx, |v, cx| v.back(cx));
    }

    fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (page, id) = (self.page.clone(), self.review.session().id.clone());
        prompt::show(
            tr("تمسح التسجيل كله؟", "Delete the whole recording?"),
            Some(tr("الخطوات ولقطاتها هتتمسح نهائي من الجهاز. الأدلة اللي صدّرتها مش هتتأثر.", "The steps and their pictures will be deleted from this device for good. Guides you exported stay.").into()),
            None,
            vec![
                prompt::Button::new(tr("امسح نهائي", "Delete for good"), prompt::Kind::Danger, move |_, _, cx| {
                    let id = id.clone();
                    let _ = page.update(cx, |_, cx| super::discard(id, cx));
                    Ok(())
                }),
                prompt::Button::new(tr("رجوع", "Back"), prompt::Kind::Normal, |_, _, _| Ok(())),
            ],
            window,
            cx,
        );
    }

    // ---- drawing

    fn back_link(&self, id: &'static str, label: &'static str, p: &Palette) -> Stateful<Div> {
        h_flex()
            .id(id)
            .gap_2()
            .items_center()
            .min_h(px(32.))
            .cursor_pointer()
            .tab_index(0)
            .text_sm()
            .text_color(p.accent)
            .child(Icon::new(super::super::back_icon()).size(px(16.)).text_color(p.accent))
            .child(para(label))
    }

    fn told(&self, p: &Palette) -> Option<Div> {
        self.note.clone().map(|n| card(p).child(Icon::new(L::CircleAlert).size(px(16.)).text_color(p.danger)).child(div().flex_1().text_sm().child(para(n))))
    }

    fn step_card(&self, i: usize, s: &Step, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let id = s.id;
        let on = self.chosen.contains(&id);
        let line = p.accent;
        let picture = match (&s.shot, self.thumbs.get(&id)) {
            (Some(_), Some((_, Some(i)))) => gpui_kit::img(ImageSource::Render(i.clone())).size_full().object_fit(ObjectFit::Contain).into_any_element(),
            (Some(_), Some((_, None))) => Icon::new(L::ImageOff).size(px(18.)).text_color(p.danger).into_any_element(),
            (Some(_), None) => Icon::new(L::Image).size(px(18.)).text_color(p.text_tertiary).into_any_element(),
            (None, _) => div().px_2().text_xs().text_center().text_color(p.text_secondary).child(para(tr("من غير صورة", "No picture"))).into_any_element(),
        };
        let why = s.no_picture.filter(|_| s.shot.is_none()).map(|w| match w {
            NoPicture::Unsure => tr("ما أخدناش لقطة: ما قدرناش نتأكد إن مفيش باسورد ظاهر.", "No picture was taken: we could not be sure that no password was showing."),
            NoPicture::Blocked => tr("البرنامج ده مانع التصوير.", "This app blocks capture."),
            NoPicture::Late => tr("ما أخدناش لقطة: البرنامج اتأخر في الرد.", "No picture was taken: the app was slow to answer."),
        });
        h_flex()
            .id(("rv-step", id as usize))
            .w_full()
            .px_3()
            .py_3()
            .gap_3()
            .items_center()
            .rounded(theme::RADIUS_SM)
            .border_1()
            .border_color(if on { p.selection_border } else { p.border })
            .bg(if on { p.selection } else { p.card_bg })
            .tab_index(0)
            .drag_over::<StepDrag>(move |s, _, _, _| s.border_color(line))
            .on_drop(cx.listener(move |v, d: &StepDrag, _, cx| {
                v.review.drop_on(d.id, id);
                v.said = None;
                v.changed(cx);
            }))
            // (Alt+Up is "up a folder" elsewhere in the program: on a step it moves the step)
            .on_action(cx.listener(move |v, _: &GoUp, _, cx| v.nudge(id, -1, cx)))
            .on_action(cx.listener(move |v, _: &DeleteItems, _, cx| v.delete(vec![id], cx)))
            .on_action(cx.listener(move |v, _: &BackspaceBack, _, cx| v.delete(vec![id], cx)))
            .on_key_down(cx.listener(move |v, ev: &KeyDownEvent, w, cx| {
                let (k, m) = (ev.keystroke.key.as_str(), ev.keystroke.modifiers);
                match k {
                    "up" if m.alt => v.nudge(id, -1, cx),
                    "down" if m.alt => v.nudge(id, 1, cx),
                    "delete" => v.delete(vec![id], cx),
                    "f2" => v.edit(Some(id), w, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(
                div()
                    .id(("rv-grip", id as usize))
                    .cursor_grab()
                    .child(Icon::new(L::GripVertical).size(px(18.)).text_color(p.text_tertiary))
                    .on_drag(StepDrag { id, title: s.title.clone().into() }, |d, _, _, cx| cx.new(|_| d.clone())),
            )
            .child(div().id(("rv-check", id as usize)).p_1().cursor_pointer().tab_index(0).child(check(on, p)).on_click(cx.listener(move |v, _, _, cx| {
                if !v.chosen.remove(&id) {
                    v.chosen.insert(id);
                }
                cx.notify();
            })))
            .child(div().size(px(28.)).flex_shrink_0().flex().items_center().justify_center().rounded_full().bg(p.accent).text_color(p.accent_text).text_sm().font_weight(FontWeight::SEMIBOLD).child((i + 1).to_string()))
            .child(div().w(px(THUMB)).h(px(78.)).flex_shrink_0().flex().items_center().justify_center().overflow_hidden().rounded(theme::RADIUS_SM).border_1().border_color(p.border).bg(p.hover).child(picture))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(para(s.title.clone())))
                    .when(!s.detail.is_empty(), |d| d.child(div().text_sm().text_color(p.text_secondary).child(para(s.detail.clone()))))
                    .children(why.map(|w| div().text_xs().text_color(p.text_secondary).child(para(w)))),
            )
            .child(
                div()
                    .id(("rv-more", id as usize))
                    .size(px(32.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(theme::RADIUS_SM)
                    .cursor_pointer()
                    .tab_index(0)
                    .hover({
                        let h = p.hover;
                        move |s| s.bg(h)
                    })
                    .child(Icon::new(L::Ellipsis).size(px(18.)).text_color(p.text))
                    .on_click(cx.listener(move |v, ev: &ClickEvent, w, cx| v.menu(id, ev.position(), w, cx))),
            )
    }

    fn list(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let steps = &self.review.session().steps;
        let back = self.back_link("rv-back", tr("ارجع لمسجّل الخطوات", "Back to the step recorder"), p).on_click(cx.listener(|v, _, _, cx| v.leave(cx)));
        let said = self.said.clone().map(|s| {
            card(p).child(Icon::new(L::Check).size(px(16.)).text_color(p.accent)).child(div().flex_1().text_sm().child(para(s))).child(button("rv-undo", tr("تراجع", "Undo"), Look::Link, true, p).on_click(cx.listener(|v, _, _, cx| v.undo(cx))))
        });
        if steps.is_empty() {
            return v_flex()
                .gap_4()
                .child(back)
                .children(said)
                .child(head(tr("التسجيل مفيهوش خطوات", "This recording has no steps"), tr("ما حصلش أي ضغط على الشاشة.", "Nothing was clicked."), p))
                .child(
                    row()
                        .child(button("rv-again", tr("سجّل تاني", "Record again"), Look::Primary, true, p).on_click(cx.listener(|v, _, w, cx| {
                            let id = v.review.session().id.clone();
                            let _ = v.page.update(cx, |page, cx| page.start(Some(id), w, cx));
                        })))
                        .child(button("rv-add", tr("ضيف خطوة", "Add a step"), Look::Plain, true, p).on_click(cx.listener(|v, _, w, cx| v.edit(None, w, cx))))
                        .child(button("rv-discard", tr("امسح التسجيل", "Delete the recording"), Look::Danger, true, p).on_click(cx.listener(|v, _, w, cx| v.discard(w, cx)))),
                );
        }
        let cards: Vec<_> = steps.iter().enumerate().map(|(i, s)| self.step_card(i, s, p, cx)).collect();
        let n = self.chosen.len();
        let merge = if n == 2 { tr("ادمج الخطوتين", "Merge 2 steps").to_string() } else if n > 2 { fill(tr("ادمج {n}", "Merge {n}"), &[("{n}", &counted(n))]) } else { tr("ادمج المتحدد", "Merge selected").to_string() };
        v_flex()
            .gap_4()
            .child(back)
            .child(head(
                tr("راجع الخطوات", "Review the steps"),
                fill(
                    tr("{n}. اسحب من العلامة للترتيب، أو استخدم «لفوق» و«لتحت» من قايمة الخطوة.", "{n}. Drag the handle to reorder, or use Move up and Move down in the step menu."),
                    &[("{n}", &counted(steps.len()))],
                ),
                p,
            ))
            .children(self.told(p))
            .children(said)
            .child(v_flex().gap_2().children(cards))
            .child(
                row()
                    .child(button("rv-export", tr("صدّر الدليل", "Export guide"), Look::Primary, true, p).on_click(cx.listener(|v, _, w, cx| v.open_export(w, cx))))
                    .child(button("rv-add", tr("ضيف خطوة", "Add a step"), Look::Plain, true, p).on_click(cx.listener(|v, _, w, cx| v.edit(None, w, cx))))
                    .child(button("rv-merge", merge, Look::Plain, n > 1, p).when(n > 1, |d| d.on_click(cx.listener(|v, _, _, cx| v.merge(cx)))))
                    .when(n > 0, |d| {
                        d.child(button("rv-del", tr("امسحهم", "Delete them"), Look::Danger, true, p).on_click(cx.listener(|v, _, _, cx| {
                            let ids = v.chosen.iter().copied().collect();
                            v.delete(ids, cx);
                        })))
                    })
                    .child(button("rv-discard", tr("امسح التسجيل", "Delete the recording"), Look::Link, true, p).on_click(cx.listener(|v, _, w, cx| v.discard(w, cx)))),
            )
    }

    fn field(label: &'static str, input: impl IntoElement) -> Div {
        v_flex().gap_1().child(div().text_sm().child(para(label))).child(input)
    }

    fn edit_page(&self, e: &Edit, p: &Palette, cx: &mut Context<Self>) -> Div {
        let (a, b) = match e.id {
            Some(id) => (fill(tr("عدّل الخطوة {n}", "Edit step {n}"), &[("{n}", &self.number(id).to_string())]), tr("التعديل على الخطوة دي بس.", "This changes only this step.")),
            None => (tr("ضيف خطوة", "Add a step").to_string(), tr("خطوة تكتبها بنفسك، وممكن تحط لها لقطة.", "A step you write yourself. It can have a picture too.")),
        };
        let picture = e.id.and_then(|id| self.step(id)).filter(|s| s.shot.is_some()).map(|s| s.id);
        v_flex()
            .gap_4()
            .child(head(a, b, p))
            .children(self.told(p))
            .child(Self::field(tr("العنوان", "Title"), crate::text_menu::input(&e.title)))
            .child(Self::field(tr("الشرح", "Explanation"), crate::text_menu::textarea(&e.detail)))
            .child(
                row()
                    .child(button("rv-save", tr("احفظ الخطوة", "Save step"), Look::Primary, true, p).on_click(cx.listener(|v, _, _, cx| v.save_edit(cx))))
                    .child(
                        button("rv-replace", if picture.is_some() { tr("بدّل اللقطة", "Replace picture") } else { tr("حط لقطة", "Add a picture") }, Look::Plain, true, p)
                            .on_click(cx.listener(|v, ev: &ClickEvent, w, cx| v.replace(ev.position(), w, cx))),
                    )
                    .children(picture.map(|id| {
                        button("rv-hide", tr("اخفي جزء من اللقطة", "Hide part of the picture"), Look::Plain, true, p).on_click(cx.listener(move |v, _, _, cx| {
                            if v.keep_words(cx).is_some() {
                                v.hide(id, cx);
                            }
                        }))
                    }))
                    .child(button("rv-cancel", tr("رجوع", "Back"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| {
                        v.note = None;
                        v.mode = Showing::List;
                        cx.notify();
                    }))),
            )
    }

    fn hide_page(&self, id: u64, c: &Entity<Canvas>, p: &Palette, cx: &mut Context<Self>) -> Div {
        v_flex()
            .size_full()
            .p_4()
            .gap_3()
            .child(title(fill(tr("لقطة الخطوة {n}", "The picture of step {n}"), &[("{n}", &self.number(id).to_string())]), p))
            .child(sub(tr("اسحب على أي جزء عايز تخفيه. الجزء ده مش هيبقى موجود في الدليل.", "Drag over any part you want hidden. It will not be in the guide."), p))
            .child(div().flex_1().min_h_0().w_full().child(c.clone()))
            .child(
                row()
                    .child(button("rv-hidden", tr("احفظ", "Save"), Look::Primary, true, p).on_click(cx.listener(|v, _, _, cx| v.save_hidden(cx))))
                    .child(button("rv-hide-back", tr("رجوع", "Back"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| {
                        v.mode = Showing::List;
                        cx.notify();
                    }))),
            )
    }

    fn export_page(&self, e: &Export, p: &Palette, cx: &mut Context<Self>) -> Div {
        let back = |v: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
            v.keep_export_words(cx);
            v.note = None;
            v.mode = Showing::List;
            cx.notify();
        };
        let link = self.back_link("rv-steps", tr("ارجع للخطوات", "Back to the steps"), p).when(!e.busy, |d| d.on_click(cx.listener(back)));
        let steps = self.review.session().steps.len();
        if e.busy {
            let at = e.at.load(Ordering::Relaxed);
            let n = if arabic() { format!("خطوة {at} من {steps}") } else { format!("Step {at} of {steps}") };
            return v_flex().gap_4().child(head(tr("بنجهز الدليل", "Preparing the guide"), n, p)).child(
                // (it fills from the side reading begins on: the row is mirrored in Arabic)
                h_flex().w_full().h(px(6.)).rounded_full().overflow_hidden().bg(p.hover).child(div().h_full().rounded_full().bg(p.accent).w(relative(at as f32 / steps.max(1) as f32))),
            );
        }
        if let Some(path) = &e.done {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let (open, show) = (path.clone(), path.clone());
            return v_flex()
                .gap_4()
                .child(link)
                .child(head(tr("الدليل جاهز", "Your guide is ready"), fill(tr("{f} في المستندات.", "{f} is in Documents."), &[("{f}", &name)]), p))
                .child(
                    row()
                        .child(button("rv-open", tr("افتح الدليل", "Open the guide"), Look::Primary, true, p).on_click(move |_, _, cx| {
                            let path = open.clone();
                            rf_win::sta::run(move |_| {
                                if let Err(e) = rf_win::shell::open(&path) {
                                    log::warn!("steps: open the guide: {e:#}");
                                }
                            });
                            cx.stop_propagation();
                        }))
                        .child(button("rv-show", tr("وريني مكانه", "Show it in its folder"), Look::Plain, true, p).on_click(cx.listener(move |v, _, _, cx| {
                            let Some(dir) = show.parent().map(PathBuf::from) else { return };
                            let name = show.file_name().unwrap_or_default().to_string_lossy().into_owned();
                            let _ = v.page.update(cx, |page, cx| {
                                crate::qamra::window::go(&page.folder, crate::folder_view::FolderEvent::OpenInNewTabSelecting(rf_core::history::Location::Path(dir), name), cx);
                            });
                        }))),
                );
        }
        let kinds = [
            (Format::Pdf, "PDF", tr("للإرسال والطباعة", "To send and print")),
            (Format::Word, "Word", tr("تقدر تعدّل عليه بعدين", "You can edit it later")),
            (Format::Web, tr("صفحة ويب", "Web page"), tr("بتفتح في أي متصفح", "Opens in any browser")),
            (Format::Markdown, "Markdown", tr("للمستندات والريبو", "For docs and repositories")),
        ];
        let cards: Vec<_> = kinds
            .into_iter()
            .enumerate()
            .map(|(i, (f, a, b))| {
                choice(("rv-format", i), None, a, b, e.format == f, p).on_click(cx.listener(move |v, _, _, cx| {
                    if let Showing::Export(e) = &mut v.mode {
                        e.format = f;
                    }
                    cx.notify();
                }))
            })
            .collect();
        v_flex()
            .gap_4()
            .child(link)
            .child(head(tr("صدّر الدليل", "Export the guide"), tr("نفس المحتوى في كل الصيغ.", "The same content in every format."), p))
            .when(e.failed, |d| {
                d.child(card(p).border_color(p.danger).child(Icon::new(L::CircleAlert).size(px(18.)).text_color(p.danger)).child(super::super::cleaning::parts::words(
                    tr("ما عرفناش نحفظ الدليل", "We could not save the guide"),
                    tr("خطواتك محفوظة. جرّب عنوان تاني، أو اتأكد إن فيه مساحة.", "Your steps are safe. Try another title, or check that there is free space."),
                    p,
                )))
            })
            .children(self.told(p))
            .child(h_flex().w_full().gap_3().flex_wrap().children(cards))
            .child(Self::field(tr("العنوان", "Title"), crate::text_menu::input(&e.title)))
            .child(Self::field(tr("المقدمة", "Introduction"), crate::text_menu::textarea(&e.intro)))
            .child(
                row()
                    .child(button("rv-do", tr("صدّر", "Export"), Look::Primary, true, p).on_click(cx.listener(|v, _, _, cx| v.export(cx))))
                    .child(button("rv-export-back", tr("رجوع", "Back"), Look::Plain, true, p).on_click(cx.listener(back))),
            )
    }
}

impl Render for ReviewView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        let inner = match &self.mode {
            Showing::List => page("review-page", &p, v_flex().child(self.list(&p, cx))).into_any_element(),
            Showing::Edit(e) => page("review-edit", &p, v_flex().child(self.edit_page(e, &p, cx))).into_any_element(),
            Showing::Hide(id, c, _) => self.hide_page(*id, c, &p, cx).into_any_element(),
            Showing::Export(e) => page("review-export", &p, v_flex().child(self.export_page(e, &p, cx))).into_any_element(),
        };
        let list = matches!(self.mode, Showing::List);
        div().id("review").size_full().text_color(p.text).when(list, |d| d.on_action(cx.listener(|v, _: &Undo, _, cx| v.undo(cx)))).child(inner)
    }
}
