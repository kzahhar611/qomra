//! What a terminal's user does, as the bytes its program expects: keys, the mouse and pasted text (the xterm ways).

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

/// What the program asked the terminal for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Asked {
    pub app_cursor: bool,
    pub bracketed_paste: bool,
    pub clicks: bool,
    pub drag: bool,
    pub motion: bool,
    pub sgr_mouse: bool,
    pub alt_screen: bool,
    pub wheel_as_arrows: bool,
    pub focus: bool,
}
impl Asked {
    pub fn mouse(self) -> bool {
        self.clicks || self.drag || self.motion
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    /// To the program.
    Send(Vec<u8>),
    /// The window's own: another tab, closing the window.
    Window,
    /// Leaves the terminal for the panel beside it, so that the keyboard is never caught in here.
    Leave,
    Copy,
    Paste,
    /// Means nothing to a terminal, and must not reach the files behind it either.
    Nothing,
}

fn send(b: impl Into<Vec<u8>>) -> Key {
    Key::Send(b.into())
}

/// `key` is the key's name (its Latin letter also on an Arabic keyboard), `text` what it types on the layout in use.
pub fn key(key: &str, text: Option<&str>, m: Mods, selected: bool, asked: Asked) -> Key {
    let code = 1 + u8::from(m.shift) + 2 * u8::from(m.alt) + 4 * u8::from(m.ctrl);
    let cursor = |c: char| {
        send(match (code, asked.app_cursor) {
            (1, true) => format!("\x1bO{c}"),
            (1, false) => format!("\x1b[{c}"),
            _ => format!("\x1b[1;{code}{c}"),
        })
    };
    let tilde = |n: u8| send(if code == 1 { format!("\x1b[{n}~") } else { format!("\x1b[{n};{code}~") });
    let f1to4 = |c: char| send(if code == 1 { format!("\x1bO{c}") } else { format!("\x1b[1;{code}{c}") });
    match (key, m.ctrl, m.alt, m.shift) {
        ("tab", true, false, _) | ("f4" | "space", false, true, false) => return Key::Window,
        ("f6", false, false, _) => return Key::Leave,
        ("c", true, false, false) if selected => return Key::Copy,
        ("c", true, false, true) | ("insert", true, false, false) => return Key::Copy,
        ("v", true, false, _) | ("insert", false, false, true) => return Key::Paste,
        // a new line in what is typed, not "send": the way that works in every terminal
        ("enter", _, false, _) if m.ctrl || m.shift => return send("\n"),
        _ => {}
    }
    match key {
        "enter" => return send(if m.alt { "\x1b\r" } else { "\r" }),
        "tab" => return send(if m.shift { "\x1b[Z" } else { "\t" }),
        "escape" => return send("\x1b"),
        "backspace" => {
            let b = if m.ctrl { "\x08" } else { "\x7f" };
            return send(if m.alt { format!("\x1b{b}") } else { b.into() });
        }
        "up" => return cursor('A'),
        "down" => return cursor('B'),
        "right" => return cursor('C'),
        "left" => return cursor('D'),
        "home" => return cursor('H'),
        "end" => return cursor('F'),
        "insert" => return tilde(2),
        "delete" => return tilde(3),
        "pageup" => return tilde(5),
        "pagedown" => return tilde(6),
        "f1" => return f1to4('P'),
        "f2" => return f1to4('Q'),
        "f3" => return f1to4('R'),
        "f4" => return f1to4('S'),
        "f5" => return tilde(15),
        "f7" => return tilde(18),
        "f8" => return tilde(19),
        "f9" => return tilde(20),
        "f10" => return tilde(21),
        "f11" => return tilde(23),
        "f12" => return tilde(24),
        _ => {}
    }
    if m.ctrl {
        let one = match key {
            "space" | "@" | "2" => 0,
            k if k.len() == 1 => match k.as_bytes()[0].to_ascii_lowercase() {
                c @ b'a'..=b'z' => c - b'a' + 1,
                c @ b'['..=b'_' => c - b'@',
                b'-' | b'/' => 0x1f,
                _ => return Key::Nothing,
            },
            _ => return Key::Nothing,
        };
        return send(if m.alt { vec![0x1b, one] } else { vec![one] });
    }
    let typed = match (text, key) {
        (Some(t), _) if !t.is_empty() && !t.chars().any(char::is_control) => t,
        (_, "space") => " ",
        // (Alt gives no text of its own on some layouts)
        (_, k) if m.alt && k.len() == 1 => k,
        _ => return Key::Nothing,
    };
    send(if m.alt { format!("\x1b{typed}") } else { typed.to_string() })
}

/// Pasted text. What could end the paste early or press keys by itself is taken out; the program gets it marked as a paste when it asked
/// for that, so that nothing in it is taken for the Enter key.
pub fn paste(text: &str, asked: Asked) -> Vec<u8> {
    let mut t: String = text.replace("\r\n", "\n").replace('\r', "\n").chars().filter(|c| *c == '\n' || *c == '\t' || !c.is_control()).collect();
    // Claude Code runs a line that starts with `!` as a command, also a pasted one: only the user's own typing may do that
    if t.starts_with('!') {
        t.insert(0, ' ');
    }
    if asked.bracketed_paste { format!("\x1b[200~{t}\x1b[201~").into_bytes() } else { t.into_bytes() }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mouse {
    /// 0 left, 1 middle, 2 right.
    Down(u8),
    Up(u8),
    /// With the button that is held.
    Move(Option<u8>),
    WheelUp,
    WheelDown,
}

/// The report of the mouse at a cell (from 0). `None`: the program did not ask for this.
pub fn mouse(what: Mouse, col: usize, row: usize, m: Mods, asked: Asked) -> Option<Vec<u8>> {
    let (button, up) = match what {
        _ if !asked.mouse() => return None,
        Mouse::Down(b) => (b, false),
        Mouse::Up(b) => (b, true),
        Mouse::Move(Some(b)) if asked.drag || asked.motion => (b + 32, false),
        Mouse::Move(None) if asked.motion => (35, false),
        Mouse::Move(_) => return None,
        Mouse::WheelUp => (64, false),
        Mouse::WheelDown => (65, false),
    };
    let button = button + 4 * u8::from(m.shift) + 8 * u8::from(m.alt) + 16 * u8::from(m.ctrl);
    if asked.sgr_mouse {
        return Some(format!("\x1b[<{button};{};{}{}", col + 1, row + 1, if up { 'm' } else { 'M' }).into_bytes());
    }
    // the old way has one byte for each number
    let at = |n: usize| u8::try_from(n + 33).ok();
    Some(vec![0x1b, b'[', b'M', 32 + if up { 3 } else { button }, at(col)?, at(row)?])
}

/// The wheel in a full-screen program that did not ask for the mouse: arrow keys.
pub fn wheel_arrows(up: bool, lines: usize, asked: Asked) -> Option<Vec<u8>> {
    (asked.alt_screen && asked.wheel_as_arrows && !asked.mouse()).then(|| {
        let one: &[u8] = match (up, asked.app_cursor) {
            (true, true) => b"\x1bOA",
            (true, false) => b"\x1b[A",
            (false, true) => b"\x1bOB",
            (false, false) => b"\x1b[B",
        };
        one.repeat(lines)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO: Mods = Mods { ctrl: false, alt: false, shift: false };
    const CTRL: Mods = Mods { ctrl: true, ..NO };
    const SHIFT: Mods = Mods { shift: true, ..NO };
    const ALT: Mods = Mods { alt: true, ..NO };
    fn k(name: &str, text: Option<&str>, m: Mods) -> Key {
        key(name, text, m, false, Asked::default())
    }

    #[test]
    fn letters_go_as_typed_in_any_language() {
        assert_eq!(k("a", Some("a"), NO), send("a"));
        assert_eq!(k("h", Some("ا"), NO), send("ا"));
        assert_eq!(k("b", Some("لا"), NO), send("لا"));
        assert_eq!(k("space", Some(" "), NO), send(" "));
        assert_eq!(k("a", Some("A"), SHIFT), send("A"));
    }
    #[test]
    fn control_keys_work_on_an_arabic_keyboard() {
        assert_eq!(k("c", Some("ؤ"), CTRL), send([3]));
        assert_eq!(k("d", None, CTRL), send([4]));
        assert_eq!(k("[", None, CTRL), send([0x1b]));
        assert_eq!(k("space", None, CTRL), send([0]));
    }
    #[test]
    fn copy_is_a_copy_only_with_something_selected() {
        assert_eq!(key("c", None, CTRL, true, Asked::default()), Key::Copy);
        assert_eq!(key("c", None, CTRL, false, Asked::default()), send([3]));
        assert_eq!(k("v", None, CTRL), Key::Paste);
        assert_eq!(k("insert", None, SHIFT), Key::Paste);
    }
    #[test]
    fn enter_sends_and_shift_enter_makes_a_line() {
        assert_eq!(k("enter", None, NO), send("\r"));
        assert_eq!(k("enter", None, SHIFT), send("\n"));
        assert_eq!(k("enter", None, CTRL), send("\n"));
        assert_eq!(k("enter", None, ALT), send("\x1b\r"));
    }
    #[test]
    fn named_keys_carry_their_modifiers() {
        assert_eq!(k("up", None, NO), send("\x1b[A"));
        assert_eq!(key("up", None, NO, false, Asked { app_cursor: true, ..Asked::default() }), send("\x1bOA"));
        assert_eq!(k("left", None, CTRL), send("\x1b[1;5D"));
        assert_eq!(k("delete", None, NO), send("\x1b[3~"));
        assert_eq!(k("tab", None, SHIFT), send("\x1b[Z"));
        assert_eq!(k("f5", None, SHIFT), send("\x1b[15;2~"));
    }
    #[test]
    fn nothing_leaks_to_the_files_and_the_window_keeps_its_own() {
        // (a shortcut of the files window that means nothing here)
        assert_eq!(k("=", Some("="), CTRL), Key::Nothing);
        assert_eq!(k("f13", None, NO), Key::Nothing);
        assert_eq!(k("tab", None, CTRL), Key::Window);
        assert_eq!(k("f4", None, ALT), Key::Window);
        assert_eq!(k("f6", None, NO), Key::Leave);
    }
    #[test]
    fn a_paste_cannot_press_keys() {
        let asked = Asked { bracketed_paste: true, ..Asked::default() };
        assert_eq!(paste("a\r\nb", asked), b"\x1b[200~a\nb\x1b[201~");
        assert_eq!(paste("x\x1b[201~\rdel", asked), b"\x1b[200~x[201~\ndel\x1b[201~");
        assert_eq!(paste("a\nb\x03", Asked::default()), b"a\nb");
    }
    #[test]
    fn a_pasted_command_line_is_only_text() {
        assert_eq!(paste("!del x", Asked::default()), b" !del x");
        assert_eq!(paste("hi!", Asked::default()), b"hi!");
    }
    #[test]
    fn the_mouse_is_told_only_when_asked_for() {
        assert_eq!(mouse(Mouse::Down(0), 1, 2, NO, Asked::default()), None);
        let a = Asked { clicks: true, sgr_mouse: true, ..Asked::default() };
        assert_eq!(mouse(Mouse::Down(0), 1, 2, NO, a).unwrap(), b"\x1b[<0;2;3M");
        assert_eq!(mouse(Mouse::Up(0), 1, 2, NO, a).unwrap(), b"\x1b[<0;2;3m");
        assert_eq!(mouse(Mouse::Move(Some(0)), 1, 2, NO, a), None);
        assert_eq!(mouse(Mouse::Move(Some(0)), 1, 2, CTRL, Asked { drag: true, ..a }).unwrap(), b"\x1b[<48;2;3M");
        assert_eq!(mouse(Mouse::WheelUp, 0, 0, NO, a).unwrap(), b"\x1b[<64;1;1M");
        // the old report cannot name a far column: nothing is better than a wrong place
        assert_eq!(mouse(Mouse::Down(0), 300, 0, NO, Asked { clicks: true, ..Asked::default() }), None);
    }
    #[test]
    fn the_wheel_is_arrows_in_a_full_screen_program() {
        let a = Asked { alt_screen: true, wheel_as_arrows: true, ..Asked::default() };
        assert_eq!(wheel_arrows(true, 2, a).unwrap(), b"\x1b[A\x1b[A");
        assert_eq!(wheel_arrows(true, 2, Asked::default()), None);
        assert_eq!(wheel_arrows(true, 2, Asked { clicks: true, ..a }), None);
    }
}
