//! The screen of a client that has one of its own: cells, scrollback, selection, links. The parser and the cells are
//! `alacritty_terminal`'s; this turns them into what is drawn, with Arabic in its place.
//!
//! Arabic in a terminal: a program that runs on Windows expects a terminal that draws the cells from left to right as they are, so
//! Claude Code puts Arabic lines in the order they are *seen* before it writes them (its change log says so). What is left to do is to
//! join the letters: each word is put back in reading order and drawn as one, in the cells it has. For a program that writes in reading
//! order ([`Arabic::Reading`]) the line is turned first. In both, every cell keeps its number, so the cursor, the selection and the
//! mouse stay exact.

use std::ops::Range;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Processor, Rgb};
use unicode_bidi::{BidiClass, BidiInfo, Level, bidi_class};

use crate::typed::Asked;

/// Lines kept above the screen.
const HISTORY: usize = 5_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Arabic {
    /// The program wrote it as it is seen.
    #[default]
    Seen,
    /// The program wrote it as it is read.
    Reading,
}

/// A colour, or which of the window's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paint {
    Text,
    Back,
    /// One of the sixteen named ones.
    Named(u8),
    Rgb(u8, u8, u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub text: Paint,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
}

/// Text that is drawn from one column on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    pub col: usize,
    pub cols: usize,
    pub text: String,
    pub look: Look,
    pub kind: Kind,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// One letter in each cell.
    Cells,
    /// A single sign, maybe wide, maybe with marks on it.
    Sign,
    /// A word in reading order whose letters join, to be fitted into its cells.
    Word,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    pub pieces: Vec<Piece>,
    pub backs: Vec<(Range<usize>, Paint)>,
    pub selected: Vec<Range<usize>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Caret {
    Block,
    Bar,
    Underline,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    pub rows: Vec<Row>,
    /// Row and column.
    pub caret: Option<(usize, usize, Caret)>,
    /// Lines scrolled up, and how many there are.
    pub up: usize,
    pub above: usize,
}

/// The window's colours, for a program that asks which they are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Colours {
    pub text: [u8; 3],
    pub back: [u8; 3],
    pub named: [[u8; 3]; 16],
}

#[derive(Default)]
struct Sink(Arc<Mutex<Vec<Event>>>);
impl EventListener for Sink {
    fn send_event(&self, e: Event) {
        if matches!(e, Event::PtyWrite(_) | Event::ColorRequest(..) | Event::TextAreaSizeRequest(_) | Event::ClipboardStore(..)) {
            self.0.lock().unwrap_or_else(|e| e.into_inner()).push(e);
        }
    }
}

struct Size {
    cols: usize,
    rows: usize,
}
impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

/// What the program's writing led to.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Answer {
    /// Back to the program: it asked the terminal something.
    pub reply: Vec<u8>,
    /// For the clipboard: the program's own "copy".
    pub copy: Option<String>,
}

pub struct Screen {
    term: Term<Sink>,
    parser: Processor,
    events: Arc<Mutex<Vec<Event>>>,
    pub arabic: Arabic,
    pub colours: Colours,
}

impl Screen {
    pub fn new(cols: usize, rows: usize) -> Screen {
        let events = Arc::<Mutex<Vec<Event>>>::default();
        let config = Config { scrolling_history: HISTORY, ..Config::default() };
        Screen { term: Term::new(config, &size(cols, rows), Sink(events.clone())), parser: Processor::new(), events, arabic: Arabic::default(), colours: Colours::default() }
    }

    pub fn size(&self) -> (usize, usize) {
        (self.term.columns(), self.term.screen_lines())
    }
    pub fn resize(&mut self, cols: usize, rows: usize) {
        self.term.resize(size(cols, rows));
    }

    pub fn feed(&mut self, bytes: &[u8]) -> Answer {
        self.parser.advance(&mut self.term, bytes);
        self.answer()
    }
    /// The program holds its drawing back until it is whole; when it forgot to say so, it is shown at this time.
    pub fn held_until(&self) -> Option<Instant> {
        use alacritty_terminal::vte::ansi::Timeout as _;
        let t = self.parser.sync_timeout();
        t.pending_timeout().then(|| t.sync_timeout()).flatten()
    }
    pub fn show_held(&mut self) -> Answer {
        self.parser.stop_sync(&mut self.term);
        self.answer()
    }

    fn answer(&mut self) -> Answer {
        let mut out = Answer::default();
        for e in std::mem::take(&mut *self.events.lock().unwrap_or_else(|e| e.into_inner())) {
            match e {
                Event::PtyWrite(t) => out.reply.extend(t.bytes()),
                Event::ColorRequest(i, write) => {
                    let c = match i {
                        0..=15 => self.colours.named[i],
                        16..=255 => cube(i as u8),
                        i if i == NamedColor::Background as usize => self.colours.back,
                        _ => self.colours.text,
                    };
                    out.reply.extend(write(Rgb { r: c[0], g: c[1], b: c[2] }).bytes());
                }
                Event::TextAreaSizeRequest(write) => {
                    let (c, r) = self.size();
                    // (the size of a cell in points is not told: no program here draws pictures)
                    out.reply.extend(write(WindowSize { num_lines: r as u16, num_cols: c as u16, cell_width: 0, cell_height: 0 }).bytes());
                }
                Event::ClipboardStore(_, t) => out.copy = Some(t),
                _ => {}
            }
        }
        out
    }

    pub fn asked(&self) -> Asked {
        let m = self.term.mode();
        let on = |f| m.contains(f);
        Asked {
            app_cursor: on(TermMode::APP_CURSOR),
            bracketed_paste: on(TermMode::BRACKETED_PASTE),
            clicks: on(TermMode::MOUSE_REPORT_CLICK),
            drag: on(TermMode::MOUSE_DRAG),
            motion: on(TermMode::MOUSE_MOTION),
            sgr_mouse: on(TermMode::SGR_MOUSE),
            alt_screen: on(TermMode::ALT_SCREEN),
            wheel_as_arrows: on(TermMode::ALTERNATE_SCROLL),
            focus: on(TermMode::FOCUS_IN_OUT),
        }
    }

    // ------------------------------------------------------------------------------------------------ moving and selecting

    /// Lines up (positive) or down.
    pub fn scroll(&mut self, lines: i32) {
        self.term.scroll_display(Scroll::Delta(lines));
    }
    pub fn to_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }

    fn line(&self, row: usize) -> Line {
        Line(row as i32 - self.term.grid().display_offset() as i32)
    }
    fn cells(&self, line: Line) -> &[Cell] {
        &self.term.grid()[line][Column(0)..Column(self.term.columns())]
    }

    /// The cell that is drawn at this column.
    pub fn cell_at(&self, row: usize, col: usize) -> usize {
        let (cols, rows) = self.size();
        let col = col.min(cols - 1);
        self.order(self.cells(self.line(row.min(rows - 1)))).map_or(col, |o| o[col])
    }
    /// `right`: in the right half of the cell. `clicks`: 1 letters, 2 words, 3 lines.
    pub fn select_from(&mut self, row: usize, col: usize, right: bool, clicks: usize) {
        let ty = match clicks {
            0 | 1 => SelectionType::Simple,
            2 => SelectionType::Semantic,
            _ => SelectionType::Lines,
        };
        let at = Point::new(self.line(row), Column(self.cell_at(row, col)));
        self.term.selection = Some(Selection::new(ty, at, side(right)));
    }
    pub fn select_to(&mut self, row: usize, col: usize, right: bool) {
        let at = Point::new(self.line(row), Column(self.cell_at(row, col)));
        if let Some(s) = &mut self.term.selection {
            s.update(at, side(right));
        }
    }
    pub fn select_nothing(&mut self) {
        self.term.selection = None;
    }
    /// The selected text in reading order.
    pub fn selected(&self) -> Option<String> {
        let t = self.term.selection_to_string().filter(|t| !t.is_empty())?;
        Some(match self.arabic {
            Arabic::Reading => t,
            Arabic::Seen => t.split('\n').map(turned).collect::<Vec<_>>().join("\n"),
        })
    }

    /// The address behind this place: a link the program made, or an address that stands there as text (also over several lines).
    pub fn link_at(&self, row: usize, col: usize) -> Option<String> {
        let (line, col) = (self.line(row), self.cell_at(row, col));
        if let Some(h) = self.cells(line)[col].hyperlink() {
            return web_address(h.uri());
        }
        let wraps = |l: Line| self.cells(l).last().is_some_and(|c| c.flags.contains(Flags::WRAPLINE));
        let (mut from, mut to) = (line, line);
        while from > self.term.topmost_line() && wraps(from - 1) {
            from -= 1;
        }
        while to < self.term.bottommost_line() && wraps(to) {
            to += 1;
        }
        let mut text = Vec::new();
        let mut at = 0;
        let mut l = from;
        while l <= to {
            if l == line {
                at = text.len() + col;
            }
            text.extend(self.cells(l).iter().map(|c| c.c));
            l += 1;
        }
        address_in(&text, at)
    }

    // ------------------------------------------------------------------------------------------------ drawing

    /// Which cell is drawn at each column; `None`: each at its own.
    fn order(&self, cells: &[Cell]) -> Option<Vec<usize>> {
        (self.arabic == Arabic::Reading).then(|| turn(&cells.iter().map(|c| c.c).collect::<Vec<_>>())).flatten()
    }

    pub fn frame(&self) -> Frame {
        let content = self.term.renderable_content();
        let up = content.display_offset;
        let (cols, rows) = self.size();
        let mut out = Frame { up, above: self.term.history_size(), ..Frame::default() };
        for row in 0..rows {
            let line = self.line(row);
            let cells = self.cells(line);
            let order = self.order(cells);
            let shown: Vec<(usize, &Cell)> = (0..cols).map(|c| order.as_ref().map_or(c, |o| o[c])).map(|c| (c, &cells[c])).collect();
            let mut r = pieces(&shown, order.is_some());
            if let Some(s) = &content.selection {
                for (col, (cell, _)) in shown.iter().enumerate() {
                    if s.contains(Point::new(line, Column(*cell))) {
                        match r.selected.last_mut() {
                            Some(l) if l.end == col => l.end = col + 1,
                            _ => r.selected.push(col..col + 1),
                        }
                    }
                }
            }
            out.rows.push(r);
        }
        let c = content.cursor;
        let row = c.point.line.0 + up as i32;
        let caret = match c.shape {
            CursorShape::Hidden => None,
            CursorShape::Beam => Some(Caret::Bar),
            CursorShape::Underline => Some(Caret::Underline),
            _ => Some(Caret::Block),
        };
        if let (Some(k), true) = (caret, (0..rows as i32).contains(&row)) {
            out.caret = Some((row as usize, self.shown_at(row as usize, c.point.column.0), k));
        }
        out
    }
    /// Where the program will write next, also when it hides its cursor: that is where the letters of an input method belong.
    pub fn writes_at(&self) -> (usize, usize) {
        let p = self.term.grid().cursor.point;
        let row = (p.line.0 + self.term.grid().display_offset() as i32).clamp(0, self.term.screen_lines() as i32 - 1) as usize;
        (row, self.shown_at(row, p.column.0))
    }
    /// The column where a cell is drawn.
    fn shown_at(&self, row: usize, cell: usize) -> usize {
        self.order(self.cells(self.line(row))).and_then(|o| o.iter().position(|c| *c == cell)).unwrap_or(cell)
    }
}

fn size(cols: usize, rows: usize) -> Size {
    // (the model needs room for a wide sign and for one line)
    Size { cols: cols.clamp(2, 1000), rows: rows.clamp(1, 500) }
}
fn side(right: bool) -> Side {
    if right { Side::Right } else { Side::Left }
}

/// One of the 256: the cube and the greys. (The first 16 are the window's own.)
fn cube(i: u8) -> [u8; 3] {
    match i {
        0..=15 => [0; 3],
        232.. => [8 + 10 * (i - 232); 3],
        _ => {
            let n = i - 16;
            [n / 36, n / 6 % 6, n % 6].map(|x| if x == 0 { 0 } else { 55 + 40 * x })
        }
    }
}

fn paint(c: Color) -> Paint {
    match c {
        Color::Spec(Rgb { r, g, b }) => Paint::Rgb(r, g, b),
        Color::Indexed(i @ 0..=15) => Paint::Named(i),
        Color::Indexed(i) => {
            let [r, g, b] = cube(i);
            Paint::Rgb(r, g, b)
        }
        Color::Named(NamedColor::Background) => Paint::Back,
        Color::Named(n) => match n as usize {
            i @ 0..=15 => Paint::Named(i as u8),
            // the dim ones: the cell says that it is dim, too
            i if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize).contains(&i) => Paint::Named((i - NamedColor::DimBlack as usize) as u8),
            _ => Paint::Text,
        },
    }
}

fn rtl(c: char) -> bool {
    matches!(bidi_class(c), BidiClass::R | BidiClass::AL)
}

/// A row of cells in the order they are drawn, put together into pieces. `turned`: the line was turned around here, and so its
/// brackets are too.
fn pieces(shown: &[(usize, &Cell)], turned: bool) -> Row {
    let mut r = Row::default();
    let look = |c: &Cell| {
        let (mut text, mut back) = (paint(c.fg), paint(c.bg));
        if c.flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut text, &mut back);
        }
        if c.flags.contains(Flags::HIDDEN) {
            text = back;
        }
        let look = Look {
            text,
            bold: c.flags.contains(Flags::BOLD),
            dim: c.flags.contains(Flags::DIM),
            italic: c.flags.contains(Flags::ITALIC),
            underline: c.flags.intersects(Flags::ALL_UNDERLINES) || c.hyperlink().is_some(),
            strike: c.flags.contains(Flags::STRIKEOUT),
        };
        (look, back)
    };
    let mut col = 0;
    while col < shown.len() {
        let c = shown[col].1;
        let (l, back) = look(c);
        if back != Paint::Back {
            match r.backs.last_mut() {
                Some((at, p)) if at.end == col && *p == back => at.end = col + 1,
                _ => r.backs.push((col..col + 1, back)),
            }
        }
        if c.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) || ((c.c == ' ' || c.c == '\t') && !l.underline && !l.strike) {
            col += 1;
            continue;
        }
        let marks = c.zerowidth().unwrap_or_default();
        if rtl(c.c) {
            // the word goes on over the next cells; its background is taken with it
            let mut end = col + 1;
            while end < shown.len() && rtl(shown[end].1.c) {
                let back = look(shown[end].1).1;
                if back != Paint::Back {
                    match r.backs.last_mut() {
                        Some((at, p)) if at.end == end && *p == back => at.end = end + 1,
                        _ => r.backs.push((end..end + 1, back)),
                    }
                }
                end += 1;
            }
            let text = shown[col..end].iter().rev().flat_map(|(_, c)| std::iter::once(c.c).chain(c.zerowidth().unwrap_or_default().iter().copied())).collect();
            r.pieces.push(Piece { col, cols: end - col, text, look: l, kind: Kind::Word });
            col = end;
            continue;
        }
        let ch = if turned { mirrored(c.c, shown, col) } else { c.c };
        let plain = ch.is_ascii() && marks.is_empty();
        if plain
            && let Some(p) = r.pieces.last_mut()
            && p.kind == Kind::Cells
            && p.look == l
            && p.col + p.cols <= col
            && col - (p.col + p.cols) <= 1
        {
            // (a single space between two words does not end the piece)
            if col > p.col + p.cols {
                p.text.push(' ');
            }
            p.text.push(ch);
            p.cols = col + 1 - p.col;
        } else {
            let cols = 1 + usize::from(c.flags.contains(Flags::WIDE_CHAR));
            let text = std::iter::once(ch).chain(marks.iter().copied()).collect();
            r.pieces.push(Piece { col, cols, text, look: l, kind: if plain { Kind::Cells } else { Kind::Sign } });
        }
        col += 1;
    }
    r
}

/// A bracket in a part that runs from right to left looks the other way.
fn mirrored(c: char, shown: &[(usize, &Cell)], col: usize) -> char {
    // (such a part was turned: its cells stand in falling order)
    let here = shown[col].0;
    let falls = col.checked_sub(1).is_some_and(|b| shown[b].0 == here + 1) || shown.get(col + 1).is_some_and(|n| n.0 + 1 == here);
    if !falls {
        return c;
    }
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '«' => '»',
        '»' => '«',
        c => c,
    }
}

/// Which letter of a line in reading order is seen at each place, for a line that starts at the left. `None`: nothing to turn.
fn turn(line: &[char]) -> Option<Vec<usize>> {
    if !line.iter().any(|c| rtl(*c)) {
        return None;
    }
    let text: String = line.iter().map(|c| if *c == '\n' { ' ' } else { *c }).collect();
    let at: Vec<usize> = text.char_indices().map(|x| x.0).collect();
    let info = BidiInfo::new(&text, Some(Level::ltr()));
    let par = info.paragraphs.first()?;
    let (levels, runs) = info.visual_runs(par, par.range.clone());
    let mut out = Vec::with_capacity(line.len());
    for run in runs {
        let cells: Vec<usize> = (0..at.len()).filter(|i| run.contains(&at[*i])).collect();
        if levels[run.start].is_rtl() { out.extend(cells.into_iter().rev()) } else { out.extend(cells) }
    }
    (out.len() == line.len()).then_some(out)
}

/// A line as it is seen, in reading order.
fn turned(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    match turn(&chars) {
        Some(o) => o.into_iter().map(|i| chars[i]).collect(),
        None => line.into(),
    }
}

/// Only addresses a browser opens, and none that hides where it leads.
pub fn web_address(a: &str) -> Option<String> {
    let rest = a.strip_prefix("https://").or_else(|| a.strip_prefix("http://"))?;
    let host = rest.split(['/', '?', '#']).next()?;
    let odd = |c: char| c.is_whitespace() || matches!(c, '"' | '<' | '>' | '\\' | '`') || crate::visible(&c.to_string()) != c.to_string();
    (!host.is_empty() && !host.contains('@') && a.len() < 8192 && !a.chars().any(odd)).then(|| a.to_string())
}

/// The web address in `line` that covers the place `at`.
fn address_in(line: &[char], at: usize) -> Option<String> {
    let inside = |c: char| c.is_ascii_graphic() && !matches!(c, '"' | '<' | '>' | '`' | '\\' | '|');
    if !inside(*line.get(at)?) {
        return None;
    }
    let from = line[..at].iter().rposition(|c| !inside(*c)).map_or(0, |i| i + 1);
    let to = line[at..].iter().position(|c| !inside(*c)).map_or(line.len(), |i| at + i);
    let word: String = line[from..to].iter().collect();
    // ("(see https://...)": the address begins inside the word)
    let start = word.rfind("https://").or_else(|| word.rfind("http://"))?;
    if at - from < start {
        return None;
    }
    let mut a = word[start..].trim_end_matches(['.', ',', ';', ':', '!', '?', '\'']);
    while a.ends_with(')') && a.matches(')').count() > a.matches('(').count() || a.ends_with(']') {
        a = &a[..a.len() - 1];
    }
    web_address(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(text: &str) -> Screen {
        let mut s = Screen::new(40, 5);
        s.feed(text.as_bytes());
        s
    }
    fn texts(s: &Screen, row: usize) -> Vec<(usize, String)> {
        s.frame().rows[row].pieces.iter().map(|p| (p.col, p.text.clone())).collect()
    }

    #[test]
    fn colours_and_styles() {
        let s = with("\x1b[1;31mred\x1b[0m \x1b[38;2;1;2;3;48;5;232mown\x1b[0m\r\n\x1b[3;4;9;2mx\x1b[0m\x1b[7my");
        let f = s.frame();
        let r = &f.rows[0];
        assert_eq!((r.pieces[0].look.text, r.pieces[0].look.bold), (Paint::Named(1), true));
        assert_eq!(r.pieces[1].look.text, Paint::Rgb(1, 2, 3));
        assert_eq!(r.backs, [(4..7, Paint::Rgb(8, 8, 8))]);
        let l = f.rows[1].pieces[0].look;
        assert!(l.italic && l.underline && l.strike && l.dim);
        assert_eq!((f.rows[1].pieces[1].look.text, f.rows[1].backs[0].1), (Paint::Back, Paint::Text));
        assert_eq!(cube(196), [255, 0, 0]);
    }
    #[test]
    fn wide_and_combined_signs_keep_their_columns() {
        let s = with("a漢b e\u{301}!");
        assert_eq!(texts(&s, 0), [(0, "a".into()), (1, "漢".into()), (3, "b".into()), (5, "e\u{301}".into()), (6, "!".into())]);
        assert_eq!(s.frame().rows[0].pieces[1].cols, 2);
    }
    #[test]
    fn arabic_that_comes_as_seen_is_joined_word_by_word() {
        // the program wrote "قل مرحبا ok" the way it is seen
        let s = with("ok ابحرم لق");
        let f = s.frame();
        assert_eq!(texts(&s, 0), [(0, "ok".into()), (3, "مرحبا".into()), (9, "قل".into())]);
        assert_eq!((f.rows[0].pieces[1].kind, f.rows[0].pieces[1].cols), (Kind::Word, 5));
        assert_eq!(f.caret.map(|c| c.1), Some(11));
    }
    #[test]
    fn arabic_in_reading_order_is_turned() {
        let mut s = with("ok قل (12) لي");
        s.arabic = Arabic::Reading;
        // seen: ok يل (12) لق
        assert_eq!(texts(&s, 0), [(0, "ok".into()), (3, "لي".into()), (6, "(12)".into()), (11, "قل".into())]);
        assert_eq!(s.cell_at(0, 3), 12);
        assert_eq!(s.cell_at(0, 12), 3);
        assert_eq!(s.cell_at(0, 0), 0);
    }
    #[test]
    fn copied_arabic_reads_right_in_both() {
        let mut s = with("ok ابحرم لق");
        s.select_from(0, 0, false, 3);
        assert_eq!(s.selected().unwrap().trim_end(), "ok قل مرحبا");
        let mut s = with("ok قل مرحبا");
        s.arabic = Arabic::Reading;
        s.select_from(0, 0, false, 3);
        assert_eq!(s.selected().unwrap().trim_end(), "ok قل مرحبا");
    }
    #[test]
    fn selecting_letters() {
        let mut s = with("hello world");
        s.select_from(0, 6, false, 1);
        assert_eq!(s.selected(), None);
        s.select_to(0, 10, true);
        assert_eq!(s.selected().as_deref(), Some("world"));
        assert_eq!(s.frame().rows[0].selected, [6..11]);
        s.select_nothing();
        assert!(s.frame().rows[0].selected.is_empty());
        s.select_from(0, 2, false, 2);
        assert_eq!(s.selected().as_deref(), Some("hello"));
    }
    #[test]
    fn lines_above_are_kept_and_the_other_screen_is_apart() {
        let mut s = with("1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7");
        assert_eq!(texts(&s, 0), [(0, "3".into())]);
        s.scroll(2);
        assert_eq!((texts(&s, 0), s.frame().up, s.frame().above), (vec![(0, "1".into())], 2, 2));
        assert_eq!(s.frame().caret, None);
        s.to_bottom();
        s.feed(b"\x1b[?1049h\x1b[Hfull");
        assert!(s.asked().alt_screen);
        assert_eq!(texts(&s, 0), [(0, "full".into())]);
        s.feed(b"\x1b[?1049l");
        assert_eq!(texts(&s, 0), [(0, "3".into())]);
    }
    #[test]
    fn a_new_size_keeps_the_text() {
        let mut s = with("one two three four five six seven");
        s.resize(20, 5);
        assert_eq!(s.size(), (20, 5));
        // (the line that no longer fits went up)
        s.scroll(9);
        assert_eq!(texts(&s, 0), [(0, "one two three four f".into())]);
        s.resize(0, 0);
        assert_eq!(s.size(), (2, 1));
    }
    #[test]
    fn questions_are_answered() {
        let mut s = Screen::new(40, 5);
        assert_eq!(s.feed(b"ab\x1b[6n").reply, b"\x1b[1;3R");
        s.colours.back = [16, 32, 48];
        let r = String::from_utf8(s.feed(b"\x1b]11;?\x07").reply).unwrap();
        assert!(r.contains("rgb:1010/2020/3030"), "{r:?}");
        // copying is the program's to ask for; reading the clipboard is not
        assert_eq!(s.feed(b"\x1b]52;c;aGk=\x07").copy.as_deref(), Some("hi"));
        assert_eq!(s.feed(b"\x1b]52;c;?\x07"), Answer::default());
    }
    #[test]
    fn what_the_program_asked_for() {
        let mut s = Screen::new(40, 5);
        s.feed(b"\x1b[?1h\x1b[?2004h\x1b[?1002h\x1b[?1006h\x1b[?25l");
        let a = s.asked();
        assert!(a.app_cursor && a.bracketed_paste && a.drag && a.sgr_mouse && !a.motion);
        assert_eq!(s.frame().caret, None);
    }
    #[test]
    fn a_drawing_that_is_held_is_shown_in_the_end() {
        let mut s = Screen::new(40, 5);
        s.feed(b"\x1b[?2026hhidden");
        assert!(s.held_until().is_some());
        assert!(texts(&s, 0).is_empty());
        s.show_held();
        assert_eq!(texts(&s, 0), [(0, "hidden".into())]);
        assert_eq!(s.held_until(), None);
    }
    #[test]
    fn links_only_lead_to_the_web() {
        let s = with("\x1b]8;;https://a.example/x\x07here\x1b]8;;\x07 \x1b]8;;file:///C:/x.exe\x07bad\x1b]8;;\x07");
        assert_eq!(s.link_at(0, 1).as_deref(), Some("https://a.example/x"));
        assert_eq!(s.link_at(0, 6), None);
        for bad in ["https://claude.ai@evil.example/", "javascript:x", "https://", "https://a/\u{202E}b", "https://a b"] {
            assert_eq!(web_address(bad), None, "{bad}");
        }
    }
    #[test]
    fn a_long_address_goes_over_the_line() {
        let a = "https://sign.example/start?code=0123456789012345678901234567890123456789";
        let s = with(&format!("(see {a})."));
        assert_eq!(s.link_at(0, 20).as_deref(), Some(a));
        assert_eq!(s.link_at(1, 3).as_deref(), Some(a));
        assert_eq!(s.link_at(0, 1), None);
    }
}
