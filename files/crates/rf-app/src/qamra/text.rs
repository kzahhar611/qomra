//! The texts of Qomra's pages: `.child(para(..))` in place of `.child(..)` with a string.
//!
//! WHY: the toolkit wraps a line by walking its letters from the left, so the first row of an Arabic text that wraps got its last
//! words. And it takes a line's side from its first letter, so an Arabic sentence that starts with "Windows" was laid out left to
//! right. Here such a text is cut into rows in reading order (`rtl_markdown::cut_rows`), and in an Arabic interface each row starts
//! from the right. A text without an Arabic letter, and one that stays on one line (a table's cell, cut with "…"), is drawn by the
//! toolkit. A screen reader gets the whole text either way.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::{Hash as _, Hasher as _};
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::*;
use rf_core::qamra::arabic;
use rf_core::qamra::text::{from_right, has_rtl, line_at, row_from_right};

use crate::look::viewers::rtl_markdown::cut_rows;

/// A text that wraps in reading order and, in an Arabic interface, starts from the right whatever its first letter is.
pub fn para(text: impl Into<Para>) -> Para {
    text.into()
}

/// A text of the settings that may wrap: Arabic in reading order ([`para`]; drawn plainly its second row stood above the first), any
/// other as it always was.
pub fn prose(text: impl Into<SharedString>) -> AnyElement {
    let text = text.into();
    if rf_core::qamra::text::has_rtl(&text) { para(text).into_any_element() } else { text.into_any_element() }
}

/// The name of a file or a program: its own first letter says which side it starts from, as in the files list.
pub fn own(text: impl Into<SharedString>) -> Para {
    Para { own: true, ..Para::new(text.into()) }
}

pub struct Para {
    id: ElementId,
    text: SharedString,
    own: bool,
}

impl Para {
    /// The words themselves, for the accessible name of what they stand in.
    pub(crate) fn words(&self) -> SharedString {
        self.text.clone()
    }

    fn new(text: SharedString) -> Self {
        Para { id: ElementId::NamedInteger("qamra-text".into(), number(&text)), text, own: false }
    }
}

impl From<SharedString> for Para {
    fn from(text: SharedString) -> Self {
        Self::new(text)
    }
}

impl From<String> for Para {
    fn from(text: String) -> Self {
        Self::new(text.into())
    }
}

impl From<&'static str> for Para {
    fn from(text: &'static str) -> Self {
        Self::new(text.into())
    }
}

// How many times each text was asked for in this frame. A screen reader's tree refuses two nodes with one id, and the same words
// can stand in every row of a table. One interface thread.
thread_local! {
    static ASKED: RefCell<HashMap<u64, u32>> = RefCell::new(HashMap::new());
    static CLEARING: Cell<bool> = const { Cell::new(false) };
}

/// The number of a text among the texts of this frame, the same from frame to frame.
fn number(text: &str) -> u64 {
    let hash = |turn: u32| {
        let mut h = std::hash::DefaultHasher::new();
        (text, turn).hash(&mut h);
        h.finish()
    };
    let turn = ASKED.with_borrow_mut(|asked| {
        let turn = asked.entry(hash(0)).or_default();
        *turn += 1;
        *turn
    });
    hash(turn)
}

/// The text's rows, cut for a width.
#[derive(Default)]
pub struct Laid {
    width: Option<Pixels>,
    rows: Vec<ShapedLine>,
}

impl Laid {
    fn widest(&self) -> Pixels {
        self.rows.iter().map(|r| r.width()).fold(px(0.), Pixels::max)
    }

    /// Whether these rows can stand in a box `width` wide: they were cut for it, or for the room its size was worked out from.
    fn fits(&self, width: Pixels) -> bool {
        !self.rows.is_empty() && (self.width == Some(width) || (self.widest() <= width + px(1.) && (self.rows.len() == 1 || self.width.is_some_and(|w| w <= width + px(1.)))))
    }
}

/// How the text is shaped where it stands.
#[derive(Clone)]
pub struct Shaping {
    text: SharedString,
    right: bool,
    run: TextRun,
    font_size: Pixels,
    line_height: Pixels,
}

impl Shaping {
    fn shape(&self, piece: String, window: &Window) -> ShapedLine {
        let run = TextRun { len: piece.len(), ..self.run.clone() };
        window.text_system().shape_line(piece.into(), self.font_size, &[run], None)
    }

    fn lay(&self, width: Option<Pixels>, window: &Window) -> Laid {
        let row = |r: Range<usize>| {
            let (line, piece) = (line_at(&self.text, r.start), &self.text[r]);
            self.shape(if self.right { row_from_right(line, piece).into_owned() } else { piece.to_owned() }, window)
        };
        // (half a pixel more: a size worked out from the text comes back rounded)
        let max = width.map_or(f32::MAX, |w| f32::from(w) + 0.5);
        let mut rows = Vec::new();
        let mut at = 0;
        for line in self.text.split('\n') {
            let whole = row(at..at + line.len());
            if f32::from(whole.width()) <= max {
                rows.push(whole);
            } else {
                let cut = cut_rows(line, max, |r| f32::from(self.shape(line[r].to_owned(), window).width()));
                rows.extend(cut.into_iter().map(|r| row(at + r.start..at + r.end)));
            }
            at += line.len() + 1;
        }
        Laid { width, rows }
    }
}

pub enum Drawn {
    /// By the toolkit.
    Plain(SharedString, <SharedString as Element>::RequestLayoutState),
    Rows(Rc<RefCell<Laid>>, Box<Shaping>),
}

impl Element for Para {
    type RequestLayoutState = Drawn;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn a11y_role(&self) -> Option<Role> {
        Some(Role::Label)
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        node.set_value(self.text.to_string());
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, inspector: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, Drawn) {
        if !CLEARING.replace(true) {
            // once this frame is drawn
            cx.defer(|_| {
                ASKED.with_borrow_mut(HashMap::clear);
                CLEARING.set(false);
            });
        }
        let style = window.text_style();
        let right = arabic() && !self.own;
        let one_line = style.white_space == WhiteSpace::Nowrap || style.text_overflow.is_some() || style.line_clamp.is_some();
        if one_line || !has_rtl(&self.text) {
            let mut text: SharedString = if right { from_right(&self.text).into_owned().into() } else { self.text.clone() };
            let (id, layout) = text.request_layout(None, inspector, window, cx);
            return (id, Drawn::Plain(text, layout));
        }
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = window.pixel_snap(style.line_height.to_pixels(font_size.into(), window.rem_size()));
        let shaping = Shaping { text: self.text.clone(), right, run: style.to_run(0), font_size, line_height };
        let laid = Rc::new(RefCell::new(Laid::default()));
        let id = window.request_measured_layout(Style::default(), {
            let (laid, shaping) = (laid.clone(), shaping.clone());
            move |known, available, window, _| {
                let width = known.width.or(match available.width {
                    AvailableSpace::Definite(w) => Some(w),
                    _ => None,
                });
                let mut laid = laid.borrow_mut();
                if laid.rows.is_empty() || laid.width != width {
                    *laid = shaping.lay(width, window);
                }
                size(known.width.unwrap_or_else(|| laid.widest().ceil()), line_height * laid.rows.len() as f32)
            }
        });
        (id, Drawn::Rows(laid, Box::new(shaping)))
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, inspector: Option<&InspectorElementId>, bounds: Bounds<Pixels>, drawn: &mut Drawn, window: &mut Window, cx: &mut App) {
        match drawn {
            Drawn::Plain(text, layout) => text.prepaint(None, inspector, bounds, layout, window, cx),
            Drawn::Rows(laid, shaping) => {
                // (the layout may have asked last about another width than the one it gave)
                if !laid.borrow().fits(bounds.size.width) {
                    let l = shaping.lay(Some(bounds.size.width), window);
                    *laid.borrow_mut() = l;
                }
            }
        }
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, inspector: Option<&InspectorElementId>, bounds: Bounds<Pixels>, drawn: &mut Drawn, _: &mut (), window: &mut Window, cx: &mut App) {
        match drawn {
            Drawn::Plain(text, layout) => text.paint(None, inspector, bounds, layout, &mut (), window, cx),
            Drawn::Rows(laid, shaping) => {
                let align = window.text_style().text_align;
                let align = if window.is_layout_rtl() { mirrored_text_align(align) } else { align };
                for (i, row) in laid.borrow().rows.iter().enumerate() {
                    let origin = point(bounds.left(), bounds.top() + shaping.line_height * i as f32);
                    let _ = row.paint(origin, shaping.line_height, align, Some(bounds.size.width), window, cx);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // (the interface library has a `test` of its own, and `super::*` brings it in)
    use core::prelude::v1::test;

    /// One unit per letter, so that the rows can be counted by hand.
    fn rows(text: &str, max: f32) -> Vec<String> {
        cut_rows(text, max, |r| text[r].chars().count() as f32).into_iter().map(|r| row_from_right(line_at(text, r.start), &text[r]).into_owned()).collect()
    }

    #[test]
    fn the_first_row_has_the_first_words() {
        let t = "النافذة دي هتنزل تحت، وهيفضل شريط صغير ظاهر";
        assert_eq!(rows(t, 21.), ["النافذة دي هتنزل تحت،", "وهيفضل شريط صغير ظاهر"]);
    }

    #[test]
    fn a_row_that_is_only_latin_still_starts_from_the_right() {
        let t = "Windows هو اللي بيمسحها. افتح Windows Settings.";
        assert_eq!(rows(t, 24.), ["\u{200F}Windows هو اللي بيمسحها.", "افتح Windows Settings."]);
        assert_eq!(rows("افتح Windows Settings.", 17.), ["افتح Windows", "\u{200F}Settings."]);
    }

    #[test]
    fn the_same_words_twice_in_a_frame_get_two_numbers() {
        ASKED.with_borrow_mut(HashMap::clear);
        let first = [number("جزء من Windows"), number("جزء من Windows")];
        assert_ne!(first[0], first[1]);
        ASKED.with_borrow_mut(HashMap::clear);
        assert_eq!(first, [number("جزء من Windows"), number("جزء من Windows")]);
    }
}
