//! A picture and what is drawn on it. Objects keep being objects until the picture is saved: each can be chosen, moved, sized,
//! recoloured and deleted, and every change can be undone. Places are in pixels of the picture, y down.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

pub type Id = u64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pt {
    pub x: f32,
    pub y: f32,
}

pub fn pt(x: f32, y: f32) -> Pt {
    Pt { x, y }
}

impl Pt {
    fn dist(self, o: Pt) -> f32 {
        (self.x - o.x).hypot(self.y - o.y)
    }
    fn plus(self, dx: f32, dy: f32) -> Pt {
        pt(self.x + dx, self.y + dy)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Area {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Area {
        Area { x, y, w, h }
    }

    /// The rectangle between two corners, whichever way it was dragged.
    pub fn between(a: Pt, b: Pt) -> Area {
        Area { x: a.x.min(b.x), y: a.y.min(b.y), w: (a.x - b.x).abs(), h: (a.y - b.y).abs() }
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn center(&self) -> Pt {
        pt(self.x + self.w / 2., self.y + self.h / 2.)
    }

    pub fn grown(&self, by: f32) -> Area {
        Area { x: self.x - by, y: self.y - by, w: self.w + by * 2., h: self.h + by * 2. }
    }

    pub fn contains(&self, p: Pt) -> bool {
        p.x >= self.x && p.x <= self.right() && p.y >= self.y && p.y <= self.bottom()
    }

    pub fn overlap(&self, o: &Area) -> Option<Area> {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        let (r, b) = (self.right().min(o.right()), self.bottom().min(o.bottom()));
        (r > x && b > y).then(|| Area { x, y, w: r - x, h: b - y })
    }

    /// The whole pixels this rectangle touches, inside a `w` x `h` picture: what is covered is covered to the last pixel it reaches.
    pub fn pixels(&self, w: u32, h: u32) -> Option<(u32, u32, u32, u32)> {
        if ![self.x, self.y, self.w, self.h].iter().all(|v| v.is_finite()) {
            return None;
        }
        let (x0, y0) = (self.x.floor().max(0.) as u32, self.y.floor().max(0.) as u32);
        let (x1, y1) = ((self.right().ceil().max(0.) as u32).min(w), (self.bottom().ceil().max(0.) as u32).min(h));
        (x1 > x0 && y1 > y0).then(|| (x0, y0, x1 - x0, y1 - y0))
    }
}

/// Shift held: a line goes to the nearest of eight directions, a box becomes a square.
pub fn straight(from: Pt, to: Pt, line: bool) -> Pt {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    if line {
        let step = std::f32::consts::FRAC_PI_4;
        let a = (dy.atan2(dx) / step).round() * step;
        let len = dx * a.cos() + dy * a.sin();
        return pt(from.x + len * a.cos(), from.y + len * a.sin());
    }
    let side = dx.abs().max(dy.abs());
    pt(from.x + side.copysign(dx), from.y + side.copysign(dy))
}

/// 0xRRGGBB.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Color(pub u32);

impl Color {
    pub fn css(self) -> String {
        format!("#{:06x}", self.0 & 0xFF_FFFF)
    }

    /// Dark or light ink, whichever reads on this colour.
    pub fn ink(self) -> Color {
        let ch = |s: u32| {
            let v = ((self.0 >> s) & 255) as f32 / 255.;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        let l = 0.2126 * ch(16) + 0.7152 * ch(8) + 0.0722 * ch(0);
        if (1.05) / (l + 0.05) >= (l + 0.05) / 0.06 { Color(0xFF_FFFF) } else { Color(0x14_1A1F) }
    }
}

/// What the pen can be. The first is the one an editor starts with.
pub const COLORS: [Color; 7] = [Color(0xA3_2A22), Color(0xB4_5309), Color(0xE0_A800), Color(0x1F_7A4D), Color(0x1D_5FA8), Color(0x6B_3FA0), Color(0x14_1A1F)];
pub const WIDTHS: [f32; 4] = [2., 4., 7., 12.];

/// How a hidden part looks. Neither keeps anything the picture had there: see `render::hide`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cover {
    /// One flat colour.
    Solid,
    /// Big squares whose order is mixed.
    Mosaic,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub w: u32,
    pub h: u32,
    /// Straight RGBA, top row first.
    pub rgba: Vec<u8>,
}

impl Picture {
    pub fn new(w: u32, h: u32, rgba: Vec<u8>) -> Option<Picture> {
        (w > 0 && h > 0 && rgba.len() == w as usize * h as usize * 4).then_some(Picture { w, h, rgba })
    }

    pub fn area(&self) -> Area {
        Area::new(0., 0., self.w as f32, self.h as f32)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    Arrow { a: Pt, b: Pt },
    Line { a: Pt, b: Pt },
    Rect { at: Area },
    Ellipse { at: Area },
    Pen { points: Vec<Pt> },
    Highlighter { points: Vec<Pt> },
    /// `at` is measured from the text and its size (`render::measure`).
    Text { at: Area, text: String, size: f32, boxed: bool },
    /// The number is the marker's place among the markers: delete one and the rest count on.
    Marker { at: Pt, r: f32 },
    Hide { at: Area, cover: Cover, seed: u64 },
    /// `picture`: an index into the document's inserted pictures.
    Image { at: Area, picture: usize },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Object {
    pub id: Id,
    pub color: Color,
    pub width: f32,
    pub shape: Shape,
}

/// What of an object the pointer holds. The corners and sides are named by the compass, as the picture shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    /// The object itself.
    Body,
    Start,
    End,
    N,
    S,
    E,
    W,
    NE,
    NW,
    SE,
    SW,
}

const SIDES: [Handle; 8] = [Handle::NW, Handle::NE, Handle::SE, Handle::SW, Handle::N, Handle::E, Handle::S, Handle::W];
const CORNERS: [Handle; 4] = [Handle::NW, Handle::NE, Handle::SE, Handle::SW];

fn on_edge(at: &Area, h: Handle) -> Pt {
    let c = at.center();
    match h {
        Handle::NW => pt(at.x, at.y),
        Handle::NE => pt(at.right(), at.y),
        Handle::SE => pt(at.right(), at.bottom()),
        Handle::SW => pt(at.x, at.bottom()),
        Handle::N => pt(c.x, at.y),
        Handle::S => pt(c.x, at.bottom()),
        Handle::E => pt(at.right(), c.y),
        Handle::W => pt(at.x, c.y),
        Handle::Body | Handle::Start | Handle::End => c,
    }
}

/// The rectangle after its handle was moved by `d`, never smaller than `min` a side: the side across stays where it is.
fn sized(at: &Area, h: Handle, dx: f32, dy: f32, min: f32) -> Area {
    use Handle::*;
    let (mut l, mut t, mut r, mut b) = (at.x, at.y, at.right(), at.bottom());
    if matches!(h, W | NW | SW) {
        l = (l + dx).min(r - min);
    }
    if matches!(h, E | NE | SE) {
        r = (r + dx).max(l + min);
    }
    if matches!(h, N | NW | NE) {
        t = (t + dy).min(b - min);
    }
    if matches!(h, S | SW | SE) {
        b = (b + dy).max(t + min);
    }
    Area { x: l, y: t, w: r - l, h: b - t }
}

/// As [`sized`], keeping the proportions (a text, an inserted picture): a corner moves along its diagonal.
fn scaled(at: &Area, h: Handle, dx: f32, dy: f32, min: f32) -> Area {
    use Handle::*;
    let (gx, gy) = match h {
        SE => (dx, dy),
        NE => (dx, -dy),
        SW => (-dx, dy),
        NW => (-dx, -dy),
        _ => return *at,
    };
    if at.w <= 0. || at.h <= 0. {
        return *at;
    }
    let k = ((at.w + gx) / at.w).max((at.h + gy) / at.h).max(min / at.w.min(at.h));
    let (w, hh) = (at.w * k, at.h * k);
    Area { x: if matches!(h, NW | SW) { at.right() - w } else { at.x }, y: if matches!(h, NW | NE) { at.bottom() - hh } else { at.y }, w, h: hh }
}

fn to_segment(p: Pt, a: Pt, b: Pt) -> f32 {
    let (vx, vy) = (b.x - a.x, b.y - a.y);
    let len = vx * vx + vy * vy;
    let t = if len > 0. { (((p.x - a.x) * vx + (p.y - a.y) * vy) / len).clamp(0., 1.) } else { 0. };
    p.dist(pt(a.x + vx * t, a.y + vy * t))
}

/// The highlighter is this much wider than the pen of the same width.
pub const HIGHLIGHT: f32 = 5.;

impl Object {
    pub fn bounds(&self) -> Area {
        match &self.shape {
            Shape::Arrow { a, b } | Shape::Line { a, b } => Area::between(*a, *b),
            Shape::Rect { at } | Shape::Ellipse { at } | Shape::Text { at, .. } | Shape::Hide { at, .. } | Shape::Image { at, .. } => *at,
            Shape::Marker { at, r } => Area::new(at.x - r, at.y - r, r * 2., r * 2.),
            Shape::Pen { points } | Shape::Highlighter { points } => {
                let Some(first) = points.first() else { return Area::default() };
                let (mut l, mut t, mut r, mut b) = (first.x, first.y, first.x, first.y);
                for p in points {
                    l = l.min(p.x);
                    r = r.max(p.x);
                    t = t.min(p.y);
                    b = b.max(p.y);
                }
                Area::new(l, t, r - l, b - t)
            }
        }
    }

    pub fn handles(&self) -> Vec<(Handle, Pt)> {
        match &self.shape {
            Shape::Arrow { a, b } | Shape::Line { a, b } => vec![(Handle::Start, *a), (Handle::End, *b)],
            Shape::Text { at, .. } | Shape::Image { at, .. } => CORNERS.iter().map(|h| (*h, on_edge(at, *h))).collect(),
            Shape::Marker { .. } => {
                let at = self.bounds();
                CORNERS.iter().map(|h| (*h, on_edge(&at, *h))).collect()
            }
            _ => {
                let at = self.bounds();
                SIDES.iter().map(|h| (*h, on_edge(&at, *h))).collect()
            }
        }
    }

    /// Whether `p` is on what the object draws, give or take `slack`: a frame is taken by its line, not by the empty middle, so what is
    /// inside it can still be chosen.
    pub fn hit(&self, p: Pt, slack: f32) -> bool {
        let reach = self.width / 2. + slack;
        match &self.shape {
            Shape::Arrow { a, b } | Shape::Line { a, b } => to_segment(p, *a, *b) <= reach + if matches!(self.shape, Shape::Arrow { .. }) { self.width } else { 0. },
            Shape::Rect { at } => at.grown(reach).contains(p) && !(at.w > reach * 2. && at.h > reach * 2. && at.grown(-reach).contains(p)),
            Shape::Ellipse { at } => {
                let (c, rx, ry) = (at.center(), at.w / 2., at.h / 2.);
                let inside = |rx: f32, ry: f32| rx > 0. && ry > 0. && ((p.x - c.x) / rx).powi(2) + ((p.y - c.y) / ry).powi(2) <= 1.;
                inside(rx + reach, ry + reach) && !inside(rx - reach, ry - reach)
            }
            Shape::Pen { points } | Shape::Highlighter { points } => {
                let reach = if matches!(self.shape, Shape::Highlighter { .. }) { self.width * HIGHLIGHT / 2. + slack } else { reach };
                match points.as_slice() {
                    [one] => one.dist(p) <= reach,
                    many => many.windows(2).any(|s| to_segment(p, s[0], s[1]) <= reach),
                }
            }
            Shape::Marker { at, r } => at.dist(p) <= r + slack,
            Shape::Text { at, .. } | Shape::Hide { at, .. } | Shape::Image { at, .. } => at.grown(slack).contains(p),
        }
    }

    /// The handle under `p` (within `slack`), or the body.
    pub fn grab(&self, p: Pt, slack: f32) -> Option<Handle> {
        self.handles().into_iter().find(|(_, at)| at.dist(p) <= slack).map(|(h, _)| h).or_else(|| self.hit(p, slack / 2.).then_some(Handle::Body))
    }

    /// The object with `handle` moved by `dx`, `dy`.
    pub fn dragged(&self, handle: Handle, dx: f32, dy: f32) -> Object {
        let mut o = self.clone();
        if handle == Handle::Body {
            match &mut o.shape {
                Shape::Arrow { a, b } | Shape::Line { a, b } => {
                    *a = a.plus(dx, dy);
                    *b = b.plus(dx, dy);
                }
                Shape::Rect { at } | Shape::Ellipse { at } | Shape::Text { at, .. } | Shape::Hide { at, .. } | Shape::Image { at, .. } => {
                    at.x += dx;
                    at.y += dy;
                }
                Shape::Marker { at, .. } => *at = at.plus(dx, dy),
                Shape::Pen { points } | Shape::Highlighter { points } => points.iter_mut().for_each(|p| *p = p.plus(dx, dy)),
            }
            return o;
        }
        let from = self.bounds();
        match &mut o.shape {
            Shape::Arrow { a, b } | Shape::Line { a, b } => match handle {
                Handle::Start => *a = a.plus(dx, dy),
                Handle::End => *b = b.plus(dx, dy),
                _ => {}
            },
            Shape::Rect { at } | Shape::Ellipse { at } | Shape::Hide { at, .. } => *at = sized(at, handle, dx, dy, 4.),
            Shape::Image { at, .. } => *at = scaled(at, handle, dx, dy, 8.),
            Shape::Text { at, size, .. } => {
                let to = scaled(at, handle, dx, dy, 10.);
                if at.w > 0. {
                    *size *= to.w / at.w;
                }
                *at = to;
            }
            Shape::Marker { at, r } => {
                let to = scaled(&from, handle, dx, dy, 14.);
                *r = to.w / 2.;
                *at = to.center();
            }
            Shape::Pen { points } | Shape::Highlighter { points } => {
                let to = sized(&from, handle, dx, dy, 4.);
                let scale = |v: f32, a: f32, len: f32, b: f32, new: f32| if len > 0. { b + (v - a) / len * new } else { b };
                for p in points {
                    *p = pt(scale(p.x, from.x, from.w, to.x, to.w), scale(p.y, from.y, from.h, to.y, to.h));
                }
            }
        }
        o
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Document {
    pub base: Arc<Picture>,
    pub pictures: Vec<Arc<Picture>>,
    /// Bottom first.
    pub objects: Vec<Object>,
    pub crop: Option<Area>,
}

impl Document {
    pub fn new(base: Picture) -> Document {
        Document { base: Arc::new(base), pictures: Vec::new(), objects: Vec::new(), crop: None }
    }

    /// The part of the picture that is kept, on whole pixels.
    pub fn view(&self) -> Area {
        let whole = self.base.area();
        self.crop
            .and_then(|c| c.pixels(self.base.w, self.base.h))
            .map_or(whole, |(x, y, w, h)| Area::new(x as f32, y as f32, w as f32, h as f32))
    }

    pub fn object(&self, id: Id) -> Option<&Object> {
        self.objects.iter().find(|o| o.id == id)
    }

    pub fn top_at(&self, p: Pt, slack: f32) -> Option<Id> {
        self.objects.iter().rev().find(|o| o.hit(p, slack)).map(|o| o.id)
    }

    /// The number a marker shows.
    pub fn number(&self, id: Id) -> usize {
        self.objects.iter().filter(|o| matches!(o.shape, Shape::Marker { .. })).position(|o| o.id == id).map_or(0, |i| i + 1)
    }

    pub fn hides(&self) -> bool {
        self.objects.iter().any(|o| matches!(o.shape, Shape::Hide { .. }))
    }

    fn next_id(&self) -> Id {
        self.objects.iter().map(|o| o.id).max().unwrap_or(0) + 1
    }
}

/// Changes kept for Undo.
const UNDO_MAX: usize = 200;

/// A document being changed: the choice, and the way back and forth. The pictures are shared, so a kept state is small.
#[derive(Clone, Debug)]
pub struct Editor {
    doc: Document,
    undo: Vec<Document>,
    redo: Vec<Document>,
    pub selected: Option<Id>,
    /// The state before the drag that is going on.
    held: Option<Document>,
}

impl Editor {
    pub fn new(doc: Document) -> Editor {
        Editor { doc, undo: Vec::new(), redo: Vec::new(), selected: None, held: None }
    }

    pub fn doc(&self) -> &Document {
        &self.doc
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    fn remember(&mut self, before: Document) {
        if before == self.doc {
            return;
        }
        self.redo.clear();
        self.undo.push(before);
        if self.undo.len() > UNDO_MAX {
            self.undo.remove(0);
        }
    }

    /// One change, which Undo takes back in one step. A change that changes nothing is not kept.
    pub fn change(&mut self, f: impl FnOnce(&mut Document)) {
        self.end_drag();
        let before = self.doc.clone();
        f(&mut self.doc);
        self.remember(before);
        self.drop_lost_choice();
    }

    fn drop_lost_choice(&mut self) {
        self.selected = self.selected.filter(|id| self.doc.object(*id).is_some());
    }

    /// A drag begins: everything until [`Editor::end_drag`] is one step of Undo.
    pub fn begin_drag(&mut self) {
        self.end_drag();
        self.held = Some(self.doc.clone());
    }

    pub fn dragging(&self) -> bool {
        self.held.is_some()
    }

    /// A change of the drag that is going on.
    pub fn while_dragging(&mut self, f: impl FnOnce(&mut Document)) {
        if self.held.is_some() {
            f(&mut self.doc);
        }
    }

    pub fn end_drag(&mut self) {
        if let Some(before) = self.held.take() {
            self.remember(before);
        }
    }

    /// Escape: the picture is as it was when the drag began.
    pub fn cancel_drag(&mut self) {
        if let Some(before) = self.held.take() {
            self.doc = before;
            self.drop_lost_choice();
        }
    }

    pub fn undo(&mut self) -> bool {
        self.end_drag();
        let Some(back) = self.undo.pop() else { return false };
        self.redo.push(std::mem::replace(&mut self.doc, back));
        self.drop_lost_choice();
        true
    }

    pub fn redo(&mut self) -> bool {
        self.end_drag();
        let Some(next) = self.redo.pop() else { return false };
        self.undo.push(std::mem::replace(&mut self.doc, next));
        self.drop_lost_choice();
        true
    }

    /// Adds an object on top and chooses it. During a drag it belongs to the drag's step.
    pub fn add(&mut self, color: Color, width: f32, shape: Shape) -> Id {
        let id = self.doc.next_id();
        let object = Object { id, color, width, shape };
        if self.held.is_some() {
            self.doc.objects.push(object);
        } else {
            self.change(|d| d.objects.push(object));
        }
        self.selected = Some(id);
        id
    }

    /// Adds an inserted picture, in the middle of what is shown and no larger than most of it.
    pub fn add_picture(&mut self, picture: Picture) -> Id {
        let view = self.doc.view();
        let k = (view.w * 0.6 / picture.w as f32).min(view.h * 0.6 / picture.h as f32).min(1.);
        let (w, h) = (picture.w as f32 * k, picture.h as f32 * k);
        let c = view.center();
        let id = self.doc.next_id();
        self.change(|d| {
            d.pictures.push(Arc::new(picture));
            let shape = Shape::Image { at: Area::new(c.x - w / 2., c.y - h / 2., w, h), picture: d.pictures.len() - 1 };
            d.objects.push(Object { id, color: COLORS[0], width: 0., shape });
        });
        self.selected = Some(id);
        id
    }

    pub fn change_selected(&mut self, f: impl FnOnce(&mut Object)) {
        let Some(id) = self.selected else { return };
        self.change(|d| {
            if let Some(o) = d.objects.iter_mut().find(|o| o.id == id) {
                f(o);
            }
        });
    }

    pub fn delete_selected(&mut self) -> bool {
        let Some(id) = self.selected.take() else { return false };
        self.change(|d| d.objects.retain(|o| o.id != id));
        true
    }

    pub fn crop_to(&mut self, area: Area) -> bool {
        let Some(new) = area.overlap(&self.doc.view()).filter(|a| a.w >= 8. && a.h >= 8.) else { return false };
        self.change(|d| d.crop = Some(new));
        true
    }

    pub fn uncrop(&mut self) {
        self.change(|d| d.crop = None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor() -> Editor {
        Editor::new(Document::new(Picture::new(200, 100, vec![255; 200 * 100 * 4]).unwrap()))
    }

    fn rect(e: &mut Editor, x: f32, y: f32, w: f32, h: f32) -> Id {
        e.add(COLORS[0], 4., Shape::Rect { at: Area::new(x, y, w, h) })
    }

    #[test]
    fn a_picture_whose_bytes_are_not_its_size_is_refused() {
        assert!(Picture::new(2, 2, vec![0; 15]).is_none());
        assert!(Picture::new(0, 2, vec![]).is_none());
    }

    #[test]
    fn a_frame_is_taken_by_its_line_and_what_is_inside_it_can_be_chosen() {
        let mut e = editor();
        let inner = rect(&mut e, 60., 40., 20., 10.);
        let outer = rect(&mut e, 20., 20., 120., 60.);
        assert_eq!(e.doc().top_at(pt(20., 50.), 2.), Some(outer));
        assert_eq!(e.doc().top_at(pt(60., 45.), 2.), Some(inner));
        assert_eq!(e.doc().top_at(pt(110., 50.), 2.), None);
    }

    #[test]
    fn the_topmost_of_two_is_chosen() {
        let mut e = editor();
        e.add(COLORS[0], 1., Shape::Hide { at: Area::new(0., 0., 50., 50.), cover: Cover::Solid, seed: 1 });
        let top = e.add(COLORS[0], 1., Shape::Hide { at: Area::new(20., 20., 50., 50.), cover: Cover::Solid, seed: 1 });
        assert_eq!(e.doc().top_at(pt(30., 30.), 0.), Some(top));
    }

    #[test]
    fn lines_ellipses_and_strokes_are_hit_where_they_are_drawn() {
        let mut e = editor();
        let o = |s| Object { id: 1, color: COLORS[0], width: 4., shape: s };
        let line = o(Shape::Line { a: pt(0., 0.), b: pt(100., 100.) });
        assert!(line.hit(pt(50., 52.), 1.));
        assert!(!line.hit(pt(50., 70.), 1.));
        assert!(!line.hit(pt(120., 120.), 1.), "past its end");
        let ell = o(Shape::Ellipse { at: Area::new(0., 0., 100., 50.) });
        assert!(ell.hit(pt(50., 0.), 1.));
        assert!(!ell.hit(pt(50., 25.), 1.), "its middle is empty");
        assert!(!ell.hit(pt(2., 2.), 1.), "the corner of its box is outside");
        let pen = o(Shape::Pen { points: vec![pt(0., 0.), pt(50., 0.), pt(50., 50.)] });
        assert!(pen.hit(pt(51., 25.), 1.) && !pen.hit(pt(25., 25.), 1.));
        assert!(o(Shape::Pen { points: vec![pt(5., 5.)] }).hit(pt(6., 5.), 0.), "a dot");
        assert!(!o(Shape::Pen { points: vec![] }).hit(pt(0., 0.), 5.));
        e.undo();
    }

    #[test]
    fn a_handle_moves_its_side_only_and_a_box_never_turns_inside_out() {
        let at = Area::new(10., 10., 40., 20.);
        let o = Object { id: 1, color: COLORS[0], width: 2., shape: Shape::Rect { at } };
        assert_eq!(o.dragged(Handle::E, 10., 99.).bounds(), Area::new(10., 10., 50., 20.));
        assert_eq!(o.dragged(Handle::NW, 5., -5.).bounds(), Area::new(15., 5., 35., 25.));
        let small = o.dragged(Handle::W, 500., 0.).bounds();
        assert_eq!((small.right(), small.w), (50., 4.));
        assert_eq!(o.dragged(Handle::Body, -3., 4.).bounds(), Area::new(7., 14., 40., 20.));
        let arrow = Object { id: 2, color: COLORS[0], width: 2., shape: Shape::Arrow { a: pt(0., 0.), b: pt(10., 0.) } };
        assert_eq!(arrow.dragged(Handle::End, 5., 5.).shape, Shape::Arrow { a: pt(0., 0.), b: pt(15., 5.) });
        assert_eq!(arrow.grab(pt(10., 1.), 4.), Some(Handle::End));
        assert_eq!(arrow.grab(pt(5., 1.), 4.), Some(Handle::Body));
    }

    #[test]
    fn a_text_keeps_its_proportions_and_its_letters_grow_with_its_box() {
        let o = Object { id: 1, color: COLORS[0], width: 2., shape: Shape::Text { at: Area::new(0., 0., 100., 20.), text: "x".into(), size: 16., boxed: true } };
        let Shape::Text { at, size, .. } = o.dragged(Handle::SE, 100., 0.).shape else { panic!() };
        assert_eq!((at.w, at.h, size), (200., 40., 32.));
        let Shape::Text { at, .. } = o.dragged(Handle::NW, -100., 0.).shape else { panic!() };
        assert_eq!((at.right(), at.bottom()), (100., 20.), "the corner across stays");
    }

    #[test]
    fn a_stroke_is_stretched_point_by_point() {
        let o = Object { id: 1, color: COLORS[0], width: 2., shape: Shape::Pen { points: vec![pt(0., 0.), pt(10., 10.), pt(20., 0.)] } };
        let Shape::Pen { points } = o.dragged(Handle::E, 20., 0.).shape else { panic!() };
        assert_eq!(points, vec![pt(0., 0.), pt(20., 10.), pt(40., 0.)]);
    }

    #[test]
    fn undo_and_redo_walk_the_changes_and_a_new_change_ends_redo() {
        let mut e = editor();
        rect(&mut e, 1., 1., 20., 20.);
        rect(&mut e, 5., 5., 20., 20.);
        assert!(e.undo());
        assert_eq!(e.doc().objects.len(), 1);
        assert_eq!(e.selected, None, "the choice went with its object");
        assert!(e.redo());
        assert_eq!(e.doc().objects.len(), 2);
        e.undo();
        rect(&mut e, 9., 9., 20., 20.);
        assert!(!e.can_redo());
        e.undo();
        e.undo();
        assert!(!e.undo());
        assert!(e.doc().objects.is_empty());
    }

    #[test]
    fn a_drag_is_one_step_and_escape_puts_it_back() {
        let mut e = editor();
        let id = rect(&mut e, 0., 0., 20., 20.);
        let first = e.doc().object(id).unwrap().clone();
        e.begin_drag();
        for i in 1..=10 {
            let now = first.dragged(Handle::Body, i as f32, 0.);
            e.while_dragging(|d| d.objects[0] = now);
        }
        e.end_drag();
        assert_eq!(e.doc().objects[0].bounds().x, 10.);
        e.undo();
        assert_eq!(e.doc().objects[0].bounds().x, 0.);
        e.begin_drag();
        e.while_dragging(|d| d.objects.clear());
        e.cancel_drag();
        assert_eq!(e.doc().objects.len(), 1);
        // a drag that moved nothing leaves no step
        e.redo();
        e.begin_drag();
        e.end_drag();
        e.undo();
        assert_eq!(e.doc().objects[0].bounds().x, 0.);
    }

    #[test]
    fn a_change_that_changes_nothing_is_not_a_step() {
        let mut e = editor();
        e.change(|_| {});
        assert!(!e.can_undo());
        assert!(!e.delete_selected());
    }

    #[test]
    fn markers_count_on_when_one_is_deleted() {
        let mut e = editor();
        let ids: Vec<Id> = (0..3).map(|i| e.add(COLORS[0], 2., Shape::Marker { at: pt(i as f32 * 30., 10.), r: 10. })).collect();
        assert_eq!(e.doc().number(ids[2]), 3);
        e.selected = Some(ids[0]);
        e.delete_selected();
        assert_eq!((e.doc().number(ids[1]), e.doc().number(ids[2])), (1, 2));
    }

    #[test]
    fn a_crop_stays_inside_the_picture_and_can_be_taken_back() {
        let mut e = editor();
        assert!(e.crop_to(Area::new(-50., 10.4, 100., 500.)));
        assert_eq!(e.doc().view(), Area::new(0., 10., 50., 90.));
        assert!(e.crop_to(Area::new(10., 20., 20., 20.)), "a crop of the crop");
        assert_eq!(e.doc().view(), Area::new(10., 20., 20., 20.));
        assert!(!e.crop_to(Area::new(10., 20., 3., 3.)), "a click is not a crop");
        e.uncrop();
        assert_eq!(e.doc().view(), e.doc().base.area());
        e.undo();
        assert_eq!(e.doc().view().w, 20.);
    }

    #[test]
    fn an_inserted_picture_fits_and_keeps_its_proportions() {
        let mut e = editor();
        let id = e.add_picture(Picture::new(400, 100, vec![0; 400 * 100 * 4]).unwrap());
        let b = e.doc().object(id).unwrap().bounds();
        assert!((b.w - 120.).abs() < 0.01 && (b.h - 30.).abs() < 0.01);
        assert!(b.center().dist(pt(100., 50.)) < 0.01);
    }

    #[test]
    fn shift_makes_lines_straight_and_boxes_square() {
        let p = straight(pt(0., 0.), pt(100., 8.), true);
        assert!((p.x - 100.).abs() < 0.01 && p.y.abs() < 0.01);
        let p = straight(pt(0., 0.), pt(-50., 45.), true);
        assert!((p.x + p.y).abs() < 0.01 && p.x < 0.);
        assert_eq!(straight(pt(10., 10.), pt(40., 0.), false), pt(40., -20.));
    }

    #[test]
    fn covered_pixels_are_the_ones_the_rectangle_touches() {
        assert_eq!(Area::new(1.5, 1.5, 2., 2.).pixels(10, 10), Some((1, 1, 3, 3)));
        assert_eq!(Area::new(-5., -5., 100., 100.).pixels(10, 10), Some((0, 0, 10, 10)));
        assert_eq!(Area::new(20., 20., 5., 5.).pixels(10, 10), None);
        assert_eq!(Area::new(f32::NAN, 0., 5., 5.).pixels(10, 10), None);
    }
}
