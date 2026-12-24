//! A client's own screen, drawn inside the page. What is on it is the provider's: it is drawn as it comes, never read, kept or changed.
//! The keys, the mouse and pasted text go to the client; links open in the browser only on a click.

use std::ops::Range;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use gpui_kit::*;
use qamra_assistant::pty::Pane;
use qamra_assistant::screen::{Arabic, Caret, Colours, Frame, Kind, Paint};
use qamra_assistant::typed::{self, Key, Mods, Mouse};

use super::*;
use crate::qamra::text::para;

const TEXT: Pixels = px(14.);
/// Low enough for the client's lines and boxes to join from row to row.
const LINE: f32 = 1.2;
/// Before the first drawing tells the real one.
pub(super) const FIRST: (usize, usize) = (100, 30);

pub(super) enum Said {
    /// The client has ended.
    Ended,
}

/// Where the cells are on the window.
#[derive(Clone, Copy, Default)]
struct Grid {
    origin: Point<Pixels>,
    cell: Size<Pixels>,
    cols: usize,
    rows: usize,
}
impl Grid {
    /// Row, column, and whether it is the right half of the cell.
    fn at(&self, p: Point<Pixels>) -> (usize, usize, bool) {
        if self.cols == 0 || self.rows == 0 {
            return (0, 0, false);
        }
        let x = ((p.x - self.origin.x) / self.cell.width).max(0.);
        let y = ((p.y - self.origin.y) / self.cell.height).max(0.);
        ((y as usize).min(self.rows - 1), (x as usize).min(self.cols - 1), x.fract() >= 0.5 || x as usize >= self.cols)
    }
    fn spot(&self, row: usize, col: usize) -> Point<Pixels> {
        point(self.origin.x + self.cell.width * col as f32, self.origin.y + self.cell.height * row as f32)
    }
}

pub(super) struct Terminal {
    pub pane: Arc<Pane>,
    pub focus: FocusHandle,
    /// Not drawn yet: the first drawing takes the keyboard.
    fresh: bool,
    grid: Grid,
    /// What an input method is putting together.
    marked: String,
    selecting: bool,
    /// The press was a click so far: it may open a link.
    click: bool,
    /// The address under the mouse.
    link: Option<String>,
    /// The last cell that was reported to the client.
    told: Option<(usize, usize)>,
    /// Parts of a line the wheel has moved.
    wheel: f32,
    had_focus: bool,
    ended: bool,
    _listen: Task<()>,
    _held: Option<Task<()>>,
    _keys: Subscription,
}
impl EventEmitter<Said> for Terminal {}

/// For the threads of a [`Pane`]: rings when there is something new, once for many.
pub(super) fn bell() -> (impl Fn() + Send + Sync + 'static, UnboundedReceiver<()>, Arc<AtomicBool>) {
    let (tx, rx) = unbounded();
    let rung = Arc::new(AtomicBool::new(false));
    let r = rung.clone();
    let ring = move || {
        if !r.swap(true, Ordering::AcqRel) {
            let _ = tx.unbounded_send(());
        }
    };
    (ring, rx, rung)
}

/// Colours that terminals call by number (0 to 15). They stand for meanings of the client's own, not for ours.
const DARK: [u32; 16] =
    [0x2b2f3a, 0xf47c7c, 0x7fd18b, 0xe6c66a, 0x82aaff, 0xd19af0, 0x6fd3d6, 0xd5d9e2, 0x8a93a6, 0xff9c9c, 0xa3e6ac, 0xf4dc8f, 0xa9c4ff, 0xe3b8fa, 0x9be8ea, 0xf5f6fa];
const LIGHT: [u32; 16] =
    [0x1f2430, 0xb3261e, 0x1e6f34, 0x7a5600, 0x1f55b5, 0x7e3aa6, 0x0b6a70, 0xd9dce3, 0x626a7a, 0xc7372f, 0x27803f, 0x8a6400, 0x2f66cc, 0x8f49b8, 0x127a81, 0xf5f6fa];

fn three(c: Hsla) -> [u8; 3] {
    let c: Rgba = c.into();
    [c.r, c.g, c.b].map(|v| (v * 255.).round() as u8)
}
fn table(dark: bool) -> [u32; 16] {
    if dark { DARK } else { LIGHT }
}
pub(super) fn colours(p: &Palette) -> Colours {
    Colours { text: three(p.text), back: three(p.card_bg), named: table(p.dark).map(|c| [(c >> 16) as u8, (c >> 8) as u8, c as u8]) }
}
fn ink(c: Paint, p: &Palette) -> Hsla {
    match c {
        Paint::Text => p.text,
        Paint::Back => p.card_bg,
        Paint::Named(i) => rgb(table(p.dark)[usize::from(i.min(15))]).into(),
        Paint::Rgb(r, g, b) => rgb(u32::from_be_bytes([0, r, g, b])).into(),
    }
}

fn family(cx: &App) -> SharedString {
    static NAME: OnceLock<&'static str> = OnceLock::new();
    // (Cascadia comes with Windows 11, Consolas with every Windows)
    (*NAME.get_or_init(|| if cx.text_system().all_font_names().iter().any(|n| n == "Cascadia Mono") { "Cascadia Mono" } else { "Consolas" })).into()
}

fn mods(m: &Modifiers) -> Mods {
    Mods { ctrl: m.control, alt: m.alt, shift: m.shift }
}

impl Terminal {
    pub fn new(pane: Arc<Pane>, arabic: bool, mut rx: UnboundedReceiver<()>, rung: Arc<AtomicBool>, cx: &mut Context<Self>) -> Self {
        pane.screen().arabic = if arabic { Arabic::Reading } else { Arabic::Seen };
        let listen = cx.spawn(async move |this, cx| {
            while rx.next().await.is_some() {
                rung.store(false, Ordering::Release);
                if this.update(cx, |t, cx| t.hear(cx)).is_err() {
                    break;
                }
                // (a client that writes much is drawn once in a while, not for each piece)
                cx.background_executor().timer(Duration::from_millis(12)).await;
            }
        });
        let me = cx.entity().downgrade();
        // before the window's own shortcuts, so that a key typed here never reaches the files behind it
        let keys = cx.intercept_keystrokes(move |ev, window, cx| {
            let _ = me.update(cx, |t, cx| t.typed(ev, window, cx));
        });
        Terminal {
            pane,
            focus: cx.focus_handle().tab_stop(true),
            fresh: true,
            grid: Grid::default(),
            marked: String::new(),
            selecting: false,
            click: false,
            link: None,
            told: None,
            wheel: 0.,
            had_focus: false,
            ended: false,
            _listen: listen,
            _held: None,
            _keys: keys,
        }
    }

    pub fn set_arabic(&mut self, reading: bool, cx: &mut Context<Self>) {
        self.pane.screen().arabic = if reading { Arabic::Reading } else { Arabic::Seen };
        cx.notify();
    }

    fn hear(&mut self, cx: &mut Context<Self>) {
        // only while the user is in it: a program that he does not look at has no business with his clipboard
        if let Some(t) = self.pane.copied()
            && self.had_focus
        {
            cx.write_to_clipboard(ClipboardItem::new_string(t));
        }
        let held = self.pane.screen().held_until();
        self._held = held.map(|until| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(until.saturating_duration_since(Instant::now())).await;
                let _ = this.update(cx, |t, cx| {
                    let a = t.pane.screen().show_held();
                    if !a.reply.is_empty() {
                        t.pane.send(a.reply);
                    }
                    cx.notify();
                });
            })
        });
        if self.pane.ended() && !self.ended {
            self.ended = true;
            cx.emit(Said::Ended);
        }
        cx.notify();
    }

    fn send(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        {
            let mut s = self.pane.screen();
            s.to_bottom();
            s.select_nothing();
        }
        self.pane.send(bytes);
        cx.notify();
    }
    fn copy(&mut self, cx: &mut Context<Self>) {
        let text = self.pane.screen().selected();
        if let Some(t) = text {
            cx.write_to_clipboard(ClipboardItem::new_string(t));
            self.pane.screen().select_nothing();
            cx.notify();
        }
    }
    fn paste_in(&mut self, cx: &mut Context<Self>) {
        if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()).filter(|t| !t.is_empty()) {
            let asked = self.pane.screen().asked();
            self.send(typed::paste(&t, asked), cx);
        }
    }

    fn typed(&mut self, ev: &KeystrokeEvent, window: &mut Window, cx: &mut Context<Self>) {
        // (AltGr and dead keys: their text comes the way of an input method)
        if !self.focus.is_focused(window) || ev.input_preference == InputPreference::CharacterInput {
            return;
        }
        let k = &ev.keystroke;
        if k.modifiers.platform {
            return;
        }
        let (asked, selected) = {
            let s = self.pane.screen();
            (s.asked(), s.selected().is_some())
        };
        match typed::key(&k.key, k.key_char.as_deref(), mods(&k.modifiers), selected, asked) {
            Key::Window => return,
            Key::Send(b) => self.send(b, cx),
            Key::Leave => window.focus_next(cx),
            Key::Copy => self.copy(cx),
            Key::Paste => self.paste_in(cx),
            Key::Nothing => {}
        }
        cx.stop_propagation();
    }

    // -------------------------------------------------------------------------------------------- the mouse

    fn report(&mut self, what: Mouse, at: Point<Pixels>, m: &Modifiers) -> bool {
        let (row, col, _) = self.grid.at(at);
        let s = self.pane.screen();
        let asked = s.asked();
        // (Shift keeps the mouse for the user: to select while the client has it)
        if !asked.mouse() || m.shift {
            return false;
        }
        drop(s);
        if matches!(what, Mouse::Move(_)) && self.told == Some((row, col)) {
            return true;
        }
        self.told = Some((row, col));
        if let Some(b) = typed::mouse(what, col, row, mods(m), asked) {
            self.pane.send(b);
        }
        true
    }

    fn down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        let button = match ev.button {
            MouseButton::Left => 0,
            MouseButton::Middle => 1,
            MouseButton::Right => 2,
            _ => return,
        };
        self.click = button == 0 && ev.click_count == 1;
        cx.stop_propagation();
        if self.report(Mouse::Down(button), ev.position, &ev.modifiers) {
            return;
        }
        match button {
            0 => {
                let (row, col, right) = self.grid.at(ev.position);
                self.pane.screen().select_from(row, col, right, ev.click_count);
                self.selecting = true;
            }
            // as in Windows' own terminal: copies what is selected, or pastes
            2 => {
                if self.pane.screen().selected().is_some() { self.copy(cx) } else { self.paste_in(cx) }
            }
            _ => {}
        }
        cx.notify();
    }
    fn moved(&mut self, ev: &MouseMoveEvent, inside: bool, cx: &mut Context<Self>) {
        let (row, col, right) = self.grid.at(ev.position);
        if self.selecting && ev.pressed_button == Some(MouseButton::Left) {
            self.pane.screen().select_to(row, col, right);
            self.click = false;
            cx.notify();
            return;
        }
        if !inside {
            if self.link.take().is_some() {
                cx.notify();
            }
            return;
        }
        let link = self.pane.screen().link_at(row, col);
        if link != self.link {
            self.link = link;
            cx.notify();
        }
        let held = match ev.pressed_button {
            Some(MouseButton::Left) => Some(0),
            Some(MouseButton::Middle) => Some(1),
            Some(MouseButton::Right) => Some(2),
            _ => None,
        };
        if self.told != Some((row, col)) && held.is_some() {
            self.click = false;
        }
        self.report(Mouse::Move(held), ev.position, &ev.modifiers);
    }
    fn up(&mut self, ev: &MouseUpEvent, inside: bool, cx: &mut Context<Self>) {
        let button = match ev.button {
            MouseButton::Left => 0,
            MouseButton::Middle => 1,
            MouseButton::Right => 2,
            _ => return,
        };
        let was = std::mem::take(&mut self.selecting);
        let click = std::mem::take(&mut self.click) && button == 0;
        if !was && !inside {
            return;
        }
        // where the client has the mouse, a plain click is its own
        let theirs = self.pane.screen().asked().mouse() && !ev.modifiers.shift;
        if click && inside && (!theirs || ev.modifiers.control) {
            let (row, col, _) = self.grid.at(ev.position);
            let link = self.pane.screen().link_at(row, col);
            if let Some(url) = link {
                super::connect::open_url(url);
            }
        }
        if !was {
            self.report(Mouse::Up(button), ev.position, &ev.modifiers);
        }
        cx.notify();
    }
    fn wheeled(&mut self, ev: &ScrollWheelEvent, cx: &mut Context<Self>) {
        cx.stop_propagation();
        self.wheel += match ev.delta {
            ScrollDelta::Lines(d) => d.y,
            ScrollDelta::Pixels(d) => d.y / self.grid.cell.height.max(px(1.)),
        };
        let lines = self.wheel.trunc();
        self.wheel -= lines;
        if lines == 0. {
            return;
        }
        let (up, n) = (lines > 0., lines.abs().min(50.) as usize);
        let asked = self.pane.screen().asked();
        if asked.mouse() && !ev.modifiers.shift {
            for _ in 0..n {
                self.report(if up { Mouse::WheelUp } else { Mouse::WheelDown }, ev.position, &ev.modifiers);
            }
        } else if let Some(b) = typed::wheel_arrows(up, n, asked) {
            self.pane.send(b);
        } else {
            self.pane.screen().scroll(if up { n as i32 } else { -(n as i32) });
        }
        cx.notify();
    }

    /// Fits the client's screen into `b`, and says what to draw.
    fn lay(&mut self, b: Bounds<Pixels>, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> Frame {
        let text = cx.text_system().clone();
        let id = text.resolve_font(&font(family(cx)));
        let cell = size(text.ch_advance(id, TEXT).unwrap_or(TEXT * 0.55), px((f32::from(TEXT) * LINE).round()));
        let fits = |all: Pixels, one: Pixels, least: usize| ((all / one) as usize).clamp(least, 400);
        self.grid = Grid { origin: b.origin, cell, cols: fits(b.size.width, cell.width, 20), rows: fits(b.size.height, cell.height, 5) };
        self.pane.resize(self.grid.cols, self.grid.rows);
        let focused = self.focus.is_focused(window) && window.is_window_active();
        let mut s = self.pane.screen();
        s.colours = colours(p);
        let wants = s.asked().focus;
        let frame = s.frame();
        drop(s);
        if focused != self.had_focus {
            self.had_focus = focused;
            if wants {
                self.pane.send(if focused { b"\x1b[I".to_vec() } else { b"\x1b[O".to_vec() });
            }
        }
        frame
    }

    fn paint(&self, b: Bounds<Pixels>, f: &Frame, p: &Palette, window: &mut Window, cx: &mut App) {
        let (g, base) = (self.grid, font(family(cx)));
        let bar = |row: usize, r: &Range<usize>| Bounds::new(g.spot(row, r.start), size(g.cell.width * r.len() as f32, g.cell.height));
        window.paint_quad(fill(b, p.card_bg));
        let caret = f.caret.filter(|_| !self.ended && self.marked.is_empty());
        for (row, r) in f.rows.iter().enumerate() {
            for (cols, c) in &r.backs {
                window.paint_quad(fill(bar(row, cols), ink(*c, p)));
            }
            for cols in &r.selected {
                window.paint_quad(fill(bar(row, cols), p.accent.opacity(0.3)));
            }
        }
        if let Some((row, col, shape)) = caret {
            let mut c = bar(row, &(col..col + 1));
            let thin = px(2.);
            match shape {
                _ if !self.had_focus => {
                    window.paint_quad(outline(c, p.accent, BorderStyle::Solid));
                    c.size.width = px(0.);
                }
                Caret::Block => {}
                Caret::Bar => c.size.width = thin,
                Caret::Underline => {
                    c.origin.y += c.size.height - thin;
                    c.size.height = thin;
                }
            }
            window.paint_quad(fill(c, p.accent.opacity(if shape == Caret::Block { 0.55 } else { 1. })));
        }
        let run = |len: usize, font: Font, color: Hsla, under: bool, strike: bool| TextRun {
            len,
            font,
            color,
            background_color: None,
            underline: under.then(|| UnderlineStyle { thickness: px(1.), color: Some(color), wavy: false }),
            strikethrough: strike.then(|| StrikethroughStyle { thickness: px(1.), color: Some(color) }),
        };
        for (row, r) in f.rows.iter().enumerate() {
            for x in &r.pieces {
                let mut font = base.clone();
                if x.look.bold {
                    font.weight = FontWeight::BOLD;
                }
                if x.look.italic {
                    font.style = FontStyle::Italic;
                }
                let mut color = ink(x.look.text, p);
                if x.look.dim {
                    color = color.opacity(0.7);
                }
                let runs = [run(x.text.len(), font, color, x.look.underline, x.look.strike)];
                let room = g.cell.width * x.cols as f32;
                let mut at = g.spot(row, x.col);
                let shape = |size: Pixels, each: Option<Pixels>| window.text_system().shape_line(x.text.clone().into(), size, &runs, each);
                let line = match x.kind {
                    Kind::Cells => shape(TEXT, Some(g.cell.width)),
                    Kind::Sign => shape(TEXT, None),
                    // the letters of a word join and are narrower than their cells: the word stands in the middle of its place, or is
                    // made a little smaller to fit
                    Kind::Word => {
                        let mut l = shape(TEXT, None);
                        if l.width > room {
                            l = shape(TEXT * (room / l.width), None);
                        }
                        at.x += (room - l.width) / 2.;
                        l
                    }
                };
                let _ = line.paint(at, g.cell.height, TextAlign::Left, None, window, cx);
            }
        }
        if !self.marked.is_empty() {
            let (row, col) = self.pane.screen().writes_at();
            let line = window.text_system().shape_line(self.marked.clone().into(), TEXT, &[run(self.marked.len(), base, p.text, true, false)], None);
            let mut at = g.spot(row, col);
            at.x = at.x.min(b.right() - line.width).max(b.left());
            window.paint_quad(fill(Bounds::new(at, size(line.width, g.cell.height)), p.card_bg));
            let _ = line.paint(at, g.cell.height, TextAlign::Left, None, window, cx);
        }
    }
}

impl EntityInputHandler for Terminal {
    fn text_for_range(&mut self, _: Range<usize>, _: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        None
    }
    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: 0..0, reversed: false })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.marked.is_empty()).then(|| 0..self.marked.encode_utf16().count())
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked.clear();
        cx.notify();
    }
    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.marked.clear();
        // (keys are taken before: control characters do not come this way)
        let text: String = text.chars().filter(|c| !c.is_control()).collect();
        if !text.is_empty() {
            self.send(text.into_bytes(), cx);
        }
        cx.notify();
    }
    fn replace_and_mark_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: Option<Range<usize>>, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = text.chars().filter(|c| !c.is_control()).collect();
        cx.notify();
    }
    fn bounds_for_range(&mut self, _: Range<usize>, _: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let (row, col) = self.pane.screen().writes_at();
        Some(Bounds::new(self.grid.spot(row, col), self.grid.cell))
    }
    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

impl Render for Terminal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        if std::mem::take(&mut self.fresh) {
            let f = self.focus.clone();
            window.defer(cx, move |window, cx| f.focus(window, cx));
        }
        let focused = self.focus.is_focused(window);
        let theirs = self.pane.screen().asked().mouse();
        let (me, me2, p1, p2) = (cx.entity(), cx.entity(), p, p);
        let draw = canvas(
            move |b, window, cx| (window.insert_hitbox(b, HitboxBehavior::Normal), me.update(cx, |t, cx| t.lay(b, &p1, window, cx))),
            move |b, (hit, frame), window, cx| {
                window.with_content_mask(Some(ContentMask { bounds: b }), |window| {
                    let focus = me2.read(cx).focus.clone();
                    window.handle_input(&focus, ElementInputHandler::new(b, me2.clone()), cx);
                    // (drawn from a copy of what it needs: the text system wants the window and the app)
                    me2.update(cx, |t, cx| t.paint(b, &frame, &p2, window, cx));
                });
                window.set_cursor_style(if me2.read(cx).link.is_some() { CursorStyle::PointingHand } else { CursorStyle::IBeam }, &hit);
                let (t, h) = (me2.clone(), hit.clone());
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && h.is_hovered(window) {
                        t.update(cx, |t, cx| t.down(ev, window, cx));
                    }
                });
                let (t, h) = (me2.clone(), hit.clone());
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble {
                        let inside = h.is_hovered(window);
                        t.update(cx, |t, cx| t.moved(ev, inside, cx));
                    }
                });
                let (t, h) = (me2.clone(), hit.clone());
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble {
                        let inside = h.is_hovered(window);
                        t.update(cx, |t, cx| t.up(ev, inside, cx));
                    }
                });
                let (t, h) = (me2.clone(), hit);
                window.on_mouse_event(move |ev: &ScrollWheelEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && h.is_hovered(window) {
                        t.update(cx, |t, cx| t.wheeled(ev, cx));
                    }
                });
            },
        )
        .size_full();
        v_flex()
            .size_full()
            .rounded(crate::theme::RADIUS_SM)
            .border_1()
            .border_color(if focused { p.accent } else { p.border })
            .bg(p.card_bg)
            .overflow_hidden()
            .child(div().id("as-terminal").track_focus(&self.focus).flex_1().min_h_0().w_full().p_2().child(draw))
            // where a link leads is seen before it is opened
            .when_some(self.link.clone(), |d, url| {
                let how = if theirs { tr("Ctrl مع الضغط بيفتحه في المتصفح", "Ctrl+click opens it in your browser") } else { tr("الضغط بيفتحه في المتصفح", "Click to open it in your browser") };
                d.child(
                    h_flex()
                        .w_full()
                        .px_2()
                        .py_1()
                        .gap_2()
                        .border_t_1()
                        .border_color(p.divider)
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(url))
                        .child(div().flex_shrink_0().child(para(how))),
                )
            })
    }
}
