//! The running part: the shortcuts, a worker that does the presses one after the other, and who hears of the results.

use std::sync::{Arc, Mutex, OnceLock};

use crate::flow::Outcome;
use crate::layout::Layout;
use crate::settings::{Action, Settings};

/// Why a shortcut is not held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeysProblem {
    /// Not a shortcut that works everywhere (a key without Ctrl, Alt or Win).
    Invalid,
    /// Another program, Windows, or another part of this one has it.
    Taken,
}

pub(crate) struct Shared {
    pub settings: Settings,
    pub layouts: Arc<Vec<Layout>>,
    /// The shortcuts wanted now and what became of each.
    pub held: Vec<(String, Action, Option<KeysProblem>)>,
    /// The shortcut editor is recording: none is held.
    pub recording: bool,
}

pub(crate) fn shared() -> &'static Mutex<Shared> {
    static S: OnceLock<Mutex<Shared>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(Shared { settings: Settings::default(), layouts: Arc::new(Vec::new()), held: Vec::new(), recording: false }))
}

fn lock() -> std::sync::MutexGuard<'static, Shared> {
    shared().lock().unwrap_or_else(|p| p.into_inner())
}

/// Who is told what a press came to (called on the worker's thread; the newest caller wins).
pub fn on_outcome(f: impl Fn(Outcome) + Send + 'static) {
    *listener().lock().unwrap_or_else(|p| p.into_inner()) = Some(Box::new(f));
}

type Told = Box<dyn Fn(Outcome) + Send>;

fn listener() -> &'static Mutex<Option<Told>> {
    static L: Mutex<Option<Told>> = Mutex::new(None);
    &L
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn tell(o: Outcome) {
    if let Some(f) = listener().lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
        f(o);
    }
}

/// Takes the settings and the installed layouts, and holds the shortcuts they ask for. Blocks for a moment: off the interface thread.
pub fn apply(settings: &Settings) {
    let layouts = installed_layouts();
    {
        let mut s = lock();
        s.settings = settings.clone();
        s.layouts = Arc::new(layouts);
    }
    sync();
}

/// Lets go of the shortcuts while the user records a new one (they would swallow the keys), and takes them again.
pub fn recording(on: bool) {
    lock().recording = on;
    sync();
}

/// Each shortcut's action and why it is not held, if it is not.
pub fn problems() -> Vec<(Action, Option<KeysProblem>)> {
    lock().held.iter().map(|(_, a, p)| (*a, *p)).collect()
}

/// The layouts Windows types with here, with their tables read from Windows. Input methods (Japanese, Chinese ...) are left out.
/// Blocks for a moment: off the interface thread.
pub fn installed_layouts() -> Vec<Layout> {
    #[cfg(windows)]
    return crate::win::installed_layouts();
    #[cfg(not(windows))]
    Vec::new()
}

/// Windows keeps a clipboard history of its own now. A program that only gives its text by Copy puts it there.
pub fn windows_keeps_clipboard_history() -> bool {
    #[cfg(windows)]
    return crate::win::clip::history_on();
    #[cfg(not(windows))]
    false
}

/// The Undo of the message.
pub fn undo() {
    #[cfg(windows)]
    crate::win::ask(crate::win::Job::Undo);
}

fn sync() {
    #[cfg(windows)]
    crate::win::sync_shortcuts();
    #[cfg(not(windows))]
    {
        let mut s = lock();
        s.held = Vec::new();
    }
}
