//! One press of the shortcut: read what is selected, turn it, put it back in place, and leave the clipboard as it was.
//!
//! Written against [`Desk`], so the order of the steps, every refusal and "the clipboard is put back" are tested without a screen.

use std::time::{Duration, Instant};

use crate::layout::{self, Layout};
use crate::settings::{Action, Settings};

/// How long Undo, and the shortcut pressed again, bring the original back.
pub const UNDO_FOR: Duration = Duration::from_secs(30);
/// Without a way to look at the text again, the second press undoes only right after the first: later the program's own undo could
/// take back something the user typed since.
const BLIND_UNDO_FOR: Duration = Duration::from_secs(8);
const KEYS_UP_MS: u64 = 1_500;
const STEP_MS: u64 = 10;
/// How long a program gets to copy its selection.
const COPY_MS: u64 = 500;

/// What one press came to. Never holds the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Turned into the language of this layout.
    Fixed { to: u32, clipboard: Clipboard },
    /// The original is back.
    Undone,
    /// The original cannot be brought back any more: the program or its text changed.
    CannotUndo,
    NothingSelected,
    /// The selected text has no letters of the other language.
    NothingToFix,
    /// The selection holds a picture or another object, which a text would replace.
    HasObjects,
    /// A password field: never read.
    Password,
    /// The program runs with more rights than we do.
    Elevated,
    /// A terminal: its text is not a field, and its keys do other things.
    Terminal,
    /// The user has excluded the program.
    Excluded,
    /// The shortcut's keys stayed down.
    KeysHeld,
    /// Another program holds the clipboard, or what is on it cannot be put back.
    ClipboardKept,
    /// The program in front changed on the way, or did not take the text.
    NotTaken,
    /// Fewer than two keyboard languages.
    OneLanguage,
}

/// How the clipboard was left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clipboard {
    /// As it was, or never touched.
    Same,
    /// Its text, pictures and files are back; a private format of the program they came from is not.
    Partly,
    /// The user copied something meanwhile: that stays.
    Newer,
}

/// The program in front.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Target {
    pub window: isize,
    /// Its file name ("winword.exe"), lower case.
    pub exe: String,
    pub class: String,
}

/// The selection as the program itself tells it (UI Automation), which touches no clipboard.
#[derive(Clone, PartialEq, Eq)]
pub enum Selected {
    Text(String),
    /// It says that nothing is selected.
    Nothing,
    /// It does not say.
    Unknown,
}

/// What came of asking the program to copy.
#[derive(Clone, PartialEq, Eq)]
pub enum Copied {
    Text(String),
    /// Nothing, not a text, or a whole line that an editor copies when nothing is selected.
    Nothing,
}

/// What a press needs from Windows.
pub trait Desk {
    /// The clipboard's content, kept to be put back.
    type Saved;

    fn target(&self) -> Target;
    fn is_elevated(&self, t: &Target) -> bool;
    fn is_password(&self, t: &Target) -> bool;
    fn selected(&self, t: &Target) -> Selected;
    fn keys_down(&self) -> bool;
    fn sleep(&self, ms: u64);
    fn current_layout(&self) -> Option<u32>;
    fn set_layout(&self, id: u32);

    /// Copies everything on the clipboard; `None` when it cannot be read or could not be put back. The flag: all of it was kept.
    fn save_clipboard(&self) -> Option<(Self::Saved, bool)>;
    /// Puts it back. False when the clipboard could not be opened.
    fn restore_clipboard(&self, saved: &Self::Saved) -> bool;
    /// Grows with every change of the clipboard.
    fn clipboard_number(&self) -> u32;
    /// Presses Copy in the target.
    fn press_copy(&self, t: &Target) -> bool;
    fn read_copied(&self) -> Copied;
    /// Puts a text on the clipboard, marked so that no clipboard history keeps it.
    fn offer(&self, text: &str) -> bool;
    /// Presses Paste, and waits until the target has taken the text. False when it did not.
    fn press_paste(&self, t: &Target) -> bool;

    /// Selects `text` again where it stands just before the cursor. False when it is not there or the program does not tell.
    fn select_before_cursor(&self, text: &str) -> bool;
    /// Presses Ctrl+Z.
    fn press_undo(&self, t: &Target) -> bool;
}

/// The last fix, in memory only.
pub struct Last {
    window: isize,
    original: String,
    fixed: String,
    from: u32,
    to: u32,
    at: Instant,
}

impl Last {
    pub fn expired(&self, now: Instant) -> bool {
        now.duration_since(self.at) > UNDO_FOR
    }
}

/// Programs whose window is a terminal. (An editor's terminal is safe as well: Copy is sent as Ctrl+Insert, never as Ctrl+C, which
/// would stop what runs there.)
fn is_terminal(t: &Target) -> bool {
    matches!(t.class.as_str(), "ConsoleWindowClass" | "CASCADIA_HOSTING_WINDOW_CLASS" | "mintty" | "PuTTY" | "VirtualConsoleClass")
        || matches!(
            t.exe.as_str(),
            "windowsterminal.exe" | "conhost.exe" | "openconsole.exe" | "mintty.exe" | "putty.exe" | "alacritty.exe" | "wezterm-gui.exe" | "kitty.exe" | "conemu64.exe" | "conemu.exe" | "hyper.exe" | "tabby.exe"
        )
}

/// Every line end as Windows' clipboard text has it. (Word gives a lone carriage return for a paragraph.)
fn windows_lines(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\r' => {
                it.next_if_eq(&'\n');
                out.push_str("\r\n");
            }
            '\n' | '\u{B}' => out.push_str("\r\n"),
            c => out.push(c),
        }
    }
    out
}

fn wait_for_keys<D: Desk>(desk: &D) -> bool {
    let mut waited = 0;
    while desk.keys_down() {
        if waited >= KEYS_UP_MS {
            return false;
        }
        desk.sleep(STEP_MS);
        waited += STEP_MS;
    }
    true
}

/// What the text becomes: the layouts it goes from and to, and the new text.
fn turn(text: &str, action: Action, pair: Option<(u32, u32)>, layouts: &[Layout], current: Option<u32>) -> Option<(u32, u32, String)> {
    let get = |id: u32| layouts.iter().find(|l| l.id == id);
    let (from, to) = match action {
        Action::Swap => {
            let (a, b) = pair?;
            let (a, b) = (get(a)?, get(b)?);
            if layout::typed_on_first(text, a, b, current) { (a, b) } else { (b, a) }
        }
        Action::Into(id) => {
            let to = get(id)?;
            (layout::source_for(text, to, layouts, current)?, to)
        }
    };
    Some((from.id, to.id, layout::convert(text, from, to)))
}

/// Puts `text` in the place of the selection and the clipboard back. `saved`: the clipboard, when it was kept earlier in this press.
fn replace<D: Desk>(desk: &D, t: &Target, text: &str, saved: Option<(D::Saved, bool)>) -> Result<Clipboard, Outcome> {
    let Some((saved, whole)) = saved.or_else(|| desk.save_clipboard()) else { return Err(Outcome::ClipboardKept) };
    if !desk.offer(&windows_lines(text)) {
        // (a half-made change is taken back too)
        desk.restore_clipboard(&saved);
        return Err(Outcome::ClipboardKept);
    }
    let ours = desk.clipboard_number();
    // (the user may have clicked elsewhere while we worked: the text must not land in another program)
    let taken = desk.target().window == t.window && desk.press_paste(t);
    let left = put_back(desk, &saved, whole, ours);
    if taken { Ok(left) } else { Err(Outcome::NotTaken) }
}

/// The clipboard as it was, unless someone copied something since `ours`.
fn put_back<D: Desk>(desk: &D, saved: &D::Saved, whole: bool, ours: u32) -> Clipboard {
    if desk.clipboard_number() != ours {
        return Clipboard::Newer;
    }
    if desk.restore_clipboard(saved) && whole { Clipboard::Same } else { Clipboard::Partly }
}

/// One press of a shortcut.
pub fn press<D: Desk>(desk: &D, settings: &Settings, layouts: &[Layout], action: Action, last: &mut Option<Last>) -> Outcome {
    let t = desk.target();
    if settings.is_excluded(&t.exe) {
        return Outcome::Excluded;
    }
    let ids: Vec<(u32, u16)> = layouts.iter().map(|l| (l.id, l.lang)).collect();
    let pair = settings.pair(&ids);
    if layouts.len() < 2 || (action == Action::Swap && pair.is_none()) {
        return Outcome::OneLanguage;
    }
    // (asked before any key is sent: Windows drops our keys for such a program and tells nobody)
    if desk.is_elevated(&t) {
        return Outcome::Elevated;
    }
    if is_terminal(&t) {
        return Outcome::Terminal;
    }
    if desk.is_password(&t) {
        return Outcome::Password;
    }
    if !wait_for_keys(desk) {
        return Outcome::KeysHeld;
    }
    if last.as_ref().is_some_and(|l| l.expired(Instant::now())) {
        *last = None;
    }

    let told = desk.selected(&t);
    let again = last.as_ref().is_some_and(|l| l.window == t.window && l.at.elapsed() < BLIND_UNDO_FOR);
    if told == Selected::Nothing && again {
        return undo(desk, settings, last);
    }
    let mut saved = None;
    let text = match told {
        Selected::Text(s) => s,
        // (a program that says "nothing" is asked by Copy too: some draw their text themselves and tell about an empty box)
        Selected::Nothing | Selected::Unknown => {
            let Some((kept, whole)) = desk.save_clipboard() else { return Outcome::ClipboardKept };
            let before = desk.clipboard_number();
            let mut waited = 0;
            let sent = desk.press_copy(&t);
            while sent && desk.clipboard_number() == before && waited < COPY_MS {
                desk.sleep(STEP_MS);
                waited += STEP_MS;
            }
            let changed = desk.clipboard_number() != before;
            let copied = if changed {
                // (a program that fills the clipboard in steps)
                desk.sleep(40);
                desk.read_copied()
            } else {
                Copied::Nothing
            };
            let ours = desk.clipboard_number();
            match copied {
                Copied::Text(s) if !s.is_empty() => {
                    saved = Some((kept, whole));
                    s
                }
                _ => {
                    if changed {
                        put_back(desk, &kept, whole, ours);
                    }
                    return if again { undo(desk, settings, last) } else { Outcome::NothingSelected };
                }
            }
        }
    };

    let finish_untouched = |saved: Option<(D::Saved, bool)>, o: Outcome| {
        if let Some((kept, whole)) = saved {
            put_back(desk, &kept, whole, desk.clipboard_number());
        }
        o
    };
    if text.contains('\u{FFFC}') {
        return finish_untouched(saved, Outcome::HasObjects);
    }
    // the fixed text, selected again: the original comes back exactly, also where the way back is not certain ("لا" is one key or two)
    if let Some(l) = last.as_ref().filter(|l| windows_lines(&l.fixed) == windows_lines(&text)) {
        let (original, from) = (l.original.clone(), l.from);
        return match replace(desk, &t, &original, saved) {
            Ok(_) => {
                *last = None;
                if settings.switch_keyboard {
                    desk.set_layout(from);
                }
                Outcome::Undone
            }
            Err(o) => o,
        };
    }
    let Some((from, to, fixed)) = turn(&text, action, pair, layouts, desk.current_layout()) else { return finish_untouched(saved, Outcome::OneLanguage) };
    if fixed == text {
        return finish_untouched(saved, Outcome::NothingToFix);
    }
    match replace(desk, &t, &fixed, saved) {
        Ok(clipboard) => {
            *last = Some(Last { window: t.window, original: text, fixed, from, to, at: Instant::now() });
            if settings.switch_keyboard {
                desk.set_layout(to);
            }
            Outcome::Fixed { to, clipboard }
        }
        Err(o) => o,
    }
}

/// Undo, from the message or by the shortcut pressed again.
pub fn undo<D: Desk>(desk: &D, settings: &Settings, last: &mut Option<Last>) -> Outcome {
    let Some(l) = last.take().filter(|l| !l.expired(Instant::now())) else { return Outcome::CannotUndo };
    let t = desk.target();
    if t.window != l.window {
        return Outcome::CannotUndo;
    }
    let done = if desk.select_before_cursor(&l.fixed) { replace(desk, &t, &l.original, None).is_ok() } else { desk.press_undo(&t) };
    if !done {
        return Outcome::CannotUndo;
    }
    if settings.switch_keyboard && l.from != l.to {
        desk.set_layout(l.from);
    }
    Outcome::Undone
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{ID_ARABIC_101, ID_US};
    use std::cell::{Cell, RefCell};

    /// A clipboard as formats and their bytes, a field with a selection, and a program that answers or not.
    struct Fake {
        clip: RefCell<Vec<(u32, Vec<u8>)>>,
        number: Cell<u32>,
        field: RefCell<String>,
        selection: RefCell<Option<(usize, usize)>>,
        tells: bool,
        target: RefCell<Target>,
        elevated: bool,
        password: bool,
        keys_for: Cell<u64>,
        layout: Cell<u32>,
        takes: bool,
        can_save: bool,
        user_copies: bool,
        moves_away: bool,
        copies: Cell<u32>,
        pastes: Cell<u32>,
        undone: Cell<u32>,
    }

    const OLD: &[u8] = b"what the user had copied";

    impl Fake {
        fn with(field: &str, tells: bool) -> Fake {
            let n = field.len();
            Fake {
                clip: RefCell::new(vec![(13, OLD.to_vec()), (0xC001, b"{\\rtf1 rich}".to_vec()), (15, vec![7; 9])]),
                number: Cell::new(5),
                field: RefCell::new(field.into()),
                selection: RefCell::new((n > 0).then_some((0, n))),
                tells,
                target: RefCell::new(Target { window: 7, exe: "notepad.exe".into(), class: "Notepad".into() }),
                elevated: false,
                password: false,
                keys_for: Cell::new(0),
                layout: Cell::new(ID_US),
                takes: true,
                can_save: true,
                user_copies: false,
                moves_away: false,
                copies: Cell::new(0),
                pastes: Cell::new(0),
                undone: Cell::new(0),
            }
        }
        fn set_clip(&self, v: Vec<(u32, Vec<u8>)>) {
            *self.clip.borrow_mut() = v;
            self.number.set(self.number.get() + 1);
        }
        fn clean(&self) {
            assert_eq!(*self.clip.borrow(), vec![(13, OLD.to_vec()), (0xC001, b"{\\rtf1 rich}".to_vec()), (15, vec![7; 9])], "the clipboard is exactly as it was");
        }
        fn press(&self, last: &mut Option<Last>) -> Outcome {
            press(self, &on(), &[Layout::us(), Layout::arabic_101()], Action::Swap, last)
        }
    }

    fn on() -> Settings {
        Settings { enabled: true, ..Default::default() }
    }

    impl Desk for Fake {
        type Saved = Vec<(u32, Vec<u8>)>;
        fn target(&self) -> Target {
            self.target.borrow().clone()
        }
        fn is_elevated(&self, _: &Target) -> bool {
            self.elevated
        }
        fn is_password(&self, _: &Target) -> bool {
            self.password
        }
        fn selected(&self, _: &Target) -> Selected {
            match (self.tells, *self.selection.borrow()) {
                (false, _) => Selected::Unknown,
                (true, None) => Selected::Nothing,
                (true, Some((a, b))) => Selected::Text(self.field.borrow()[a..b].into()),
            }
        }
        fn keys_down(&self) -> bool {
            self.keys_for.get() > 0
        }
        fn sleep(&self, ms: u64) {
            self.keys_for.set(self.keys_for.get().saturating_sub(ms));
        }
        fn current_layout(&self) -> Option<u32> {
            Some(self.layout.get())
        }
        fn set_layout(&self, id: u32) {
            self.layout.set(id);
        }
        fn save_clipboard(&self) -> Option<(Self::Saved, bool)> {
            self.can_save.then(|| (self.clip.borrow().clone(), true))
        }
        fn restore_clipboard(&self, saved: &Self::Saved) -> bool {
            self.set_clip(saved.clone());
            true
        }
        fn clipboard_number(&self) -> u32 {
            self.number.get()
        }
        fn press_copy(&self, _: &Target) -> bool {
            self.copies.set(self.copies.get() + 1);
            if let Some((a, b)) = *self.selection.borrow() {
                self.set_clip(vec![(13, self.field.borrow()[a..b].as_bytes().to_vec())]);
            }
            true
        }
        fn read_copied(&self) -> Copied {
            self.clip.borrow().iter().find(|(f, _)| *f == 13).map_or(Copied::Nothing, |(_, b)| Copied::Text(String::from_utf8(b.clone()).unwrap()))
        }
        fn offer(&self, text: &str) -> bool {
            self.set_clip(vec![(13, text.as_bytes().to_vec()), (0xC002, vec![0; 4])]);
            if self.moves_away {
                self.target.borrow_mut().window = 99;
            }
            true
        }
        fn press_paste(&self, _: &Target) -> bool {
            self.pastes.set(self.pastes.get() + 1);
            if self.takes {
                let Copied::Text(s) = self.read_copied() else { panic!("no text to paste") };
                if let Some((a, b)) = self.selection.take() {
                    self.field.borrow_mut().replace_range(a..b, &s);
                }
            }
            if self.user_copies {
                self.set_clip(vec![(13, b"copied by the user just now".to_vec())]);
            }
            self.takes
        }
        fn select_before_cursor(&self, text: &str) -> bool {
            if self.tells && self.field.borrow().ends_with(text) {
                let n = self.field.borrow().len();
                *self.selection.borrow_mut() = Some((n - text.len(), n));
                return true;
            }
            false
        }
        fn press_undo(&self, _: &Target) -> bool {
            self.undone.set(self.undone.get() + 1);
            true
        }
    }

    #[test]
    fn a_program_that_tells_its_selection_is_not_asked_to_copy() {
        let f = Fake::with("hgsghl ugd;l", true);
        let mut last = None;
        assert_eq!(f.press(&mut last), Outcome::Fixed { to: ID_ARABIC_101, clipboard: Clipboard::Same });
        assert_eq!(*f.field.borrow(), "السلام عليكم");
        assert_eq!((f.copies.get(), f.pastes.get()), (0, 1));
        assert_eq!(f.layout.get(), ID_ARABIC_101, "the keyboard follows the text");
        f.clean();
    }

    #[test]
    fn a_program_that_does_not_tell_is_asked_to_copy_and_the_clipboard_comes_back() {
        let f = Fake::with("اثممخ صخقمي", false);
        let mut last = None;
        assert_eq!(f.press(&mut last), Outcome::Fixed { to: ID_US, clipboard: Clipboard::Same });
        assert_eq!(*f.field.borrow(), "hello world");
        assert_eq!(f.copies.get(), 1);
        f.clean();
    }

    #[test]
    fn the_shortcut_again_brings_the_original_back() {
        // ("gh" becomes "لا", which alone would come back as "b")
        let f = Fake::with("light", true);
        let mut last = None;
        f.press(&mut last);
        assert_eq!(*f.field.borrow(), "مهلاف");
        assert_eq!(f.press(&mut last), Outcome::Undone, "nothing is selected after the paste");
        assert_eq!(*f.field.borrow(), "light");
        assert_eq!(f.layout.get(), ID_US);
        assert!(last.is_none());
        f.clean();
        // the same with the fixed text selected by hand
        *f.selection.borrow_mut() = Some((0, 5));
        f.press(&mut last);
        let n = f.field.borrow().len();
        *f.selection.borrow_mut() = Some((0, n));
        assert_eq!(f.press(&mut last), Outcome::Undone);
        assert_eq!(*f.field.borrow(), "light");
        f.clean();
    }

    #[test]
    fn undo_uses_the_programs_own_when_it_does_not_tell_and_never_in_another_window() {
        let f = Fake::with("hgsghl", false);
        let mut last = None;
        f.press(&mut last);
        assert_eq!(undo(&f, &on(), &mut last), Outcome::Undone);
        assert_eq!(f.undone.get(), 1);
        assert_eq!(undo(&f, &on(), &mut last), Outcome::CannotUndo, "only once");
        *f.field.borrow_mut() = "hgsghl".into();
        *f.selection.borrow_mut() = Some((0, 6));
        f.press(&mut last);
        f.target.borrow_mut().window = 8;
        assert_eq!(undo(&f, &on(), &mut last), Outcome::CannotUndo);
        assert_eq!(f.undone.get(), 1);
        f.clean();
    }

    #[test]
    fn nothing_selected_changes_nothing() {
        for tells in [true, false] {
            let f = Fake::with("", tells);
            assert_eq!(f.press(&mut None), Outcome::NothingSelected);
            assert_eq!(f.pastes.get(), 0);
            f.clean();
            assert_eq!(f.layout.get(), ID_US);
        }
    }

    #[test]
    fn password_fields_admin_programs_and_terminals_are_never_touched() {
        let untouched = |f: Fake, want: Outcome| {
            assert_eq!(f.press(&mut None), want);
            assert_eq!((f.copies.get(), f.pastes.get(), f.number.get()), (0, 0, 5));
            f.clean();
        };
        untouched(Fake { password: true, ..Fake::with("hgsghl", false) }, Outcome::Password);
        untouched(Fake { elevated: true, ..Fake::with("hgsghl", false) }, Outcome::Elevated);
        let term = Fake::with("hgsghl", false);
        term.target.borrow_mut().exe = "windowsterminal.exe".into();
        untouched(term, Outcome::Terminal);
        untouched(Fake { can_save: false, ..Fake::with("hgsghl", true) }, Outcome::ClipboardKept);
        let held = Fake::with("hgsghl", true);
        held.keys_for.set(60_000);
        untouched(held, Outcome::KeysHeld);
    }

    #[test]
    fn an_excluded_program_and_one_keyboard_language() {
        let f = Fake::with("hgsghl", true);
        let mut s = on();
        s.exclude("Notepad", "notepad.exe");
        let both = [Layout::us(), Layout::arabic_101()];
        assert_eq!(press(&f, &s, &both, Action::Swap, &mut None), Outcome::Excluded);
        assert_eq!(press(&f, &on(), &both[..1], Action::Swap, &mut None), Outcome::OneLanguage);
        f.clean();
    }

    #[test]
    fn the_clipboard_comes_back_when_the_paste_fails() {
        for f in [Fake { takes: false, ..Fake::with("hgsghl", false) }, Fake { moves_away: true, ..Fake::with("hgsghl", false) }] {
            assert_eq!(f.press(&mut None), Outcome::NotTaken);
            assert_eq!(*f.field.borrow(), "hgsghl");
            assert_eq!(f.layout.get(), ID_US);
            f.clean();
        }
    }

    #[test]
    fn what_the_user_copies_meanwhile_wins() {
        let f = Fake { user_copies: true, ..Fake::with("hgsghl", true) };
        assert_eq!(f.press(&mut None), Outcome::Fixed { to: ID_ARABIC_101, clipboard: Clipboard::Newer });
        assert_eq!(f.clip.borrow()[0].1, b"copied by the user just now");
    }

    #[test]
    fn a_selection_with_a_picture_or_without_letters_stays() {
        let f = Fake::with("hgsghl \u{FFFC}", false);
        assert_eq!(f.press(&mut None), Outcome::HasObjects);
        f.clean();
        let f = Fake::with("123 + 5", false);
        assert_eq!(f.press(&mut None), Outcome::NothingToFix);
        assert_eq!(f.pastes.get(), 0);
        f.clean();
    }

    #[test]
    fn a_shortcut_for_one_language_and_the_keyboard_left_alone() {
        let f = Fake::with("hgsghl", true);
        let s = Settings { switch_keyboard: false, ..on() };
        let all = [Layout::us(), Layout::arabic_101()];
        assert_eq!(press(&f, &s, &all, Action::Into(ID_US), &mut None), Outcome::NothingToFix, "it is English already");
        assert_eq!(press(&f, &s, &all, Action::Into(ID_ARABIC_101), &mut None), Outcome::Fixed { to: ID_ARABIC_101, clipboard: Clipboard::Same });
        assert_eq!(f.layout.get(), ID_US);
    }

    #[test]
    fn line_ends_are_windows_own() {
        assert_eq!(windows_lines("a\rb\nc\r\nd\u{B}e\r"), "a\r\nb\r\nc\r\nd\r\ne\r\n");
    }
}
