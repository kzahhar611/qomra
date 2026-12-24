//! Windows' side: the layouts' tables, the global shortcuts, and the real steps of a press.

pub mod clip;

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{
    CUIAutomation8, HWINEVENTHOOK, IUIAutomation, IUIAutomation2, IUIAutomationElement, IUIAutomationTextPattern, IUIAutomationTextRange, SetWinEventHook,
    TextPatternRangeEndpoint_End, TextPatternRangeEndpoint_Start, TextUnit_Character, UIA_TextPatternId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, HKL, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, MAPVK_VSC_TO_VK_EX,
    MOD_NOREPEAT, MapVirtualKeyExW, MapVirtualKeyW, RegisterHotKey, SendInput, ToUnicodeEx, UnregisterHotKey, VIRTUAL_KEY, VK_CONTROL, VK_INSERT, VK_LWIN, VK_MENU, VK_RWIN,
    VK_SHIFT, VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, EVENT_SYSTEM_FOREGROUND, GWL_STYLE, GetClassNameW, GetForegroundWindow, GetMessageW, GetWindowLongPtrW,
    GetWindowThreadProcessId, HWND_MESSAGE, MSG, PostMessageW, RegisterClassW, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WINEVENT_OUTOFCONTEXT, WM_APP, WM_HOTKEY,
    WM_INPUTLANGCHANGEREQUEST, WNDCLASSW,
};
use windows::core::{Interface, w};

use crate::engine::{self, KeysProblem};
use crate::flow::{self, Copied, Desk, Last, Outcome, Selected, Target};
use crate::layout::{ALTGR, Key, Layout, SHIFT};
use crate::settings::Action;

// ------------------------------------------------------------ layouts

/// What Windows types for each key of a layout. The keyboard's own state is not touched (flag 4 of `ToUnicodeEx`, Windows 10 1607).
pub fn table_of(layout: isize) -> Layout {
    let hkl = HKL(layout as *mut _);
    let lang = rf_win::inputlang::lang_id(layout);
    let name = rf_win::inputlang::layout_name(layout);
    let mut table = Layout::build(layout as u32, lang, name, |k: Key| unsafe {
        let vk = MapVirtualKeyExW(u32::from(k.scan), MAPVK_VSC_TO_VK_EX, Some(hkl));
        if vk == 0 {
            return None;
        }
        let mut down = [0u8; 256];
        if k.state & SHIFT != 0 {
            down[VK_SHIFT.0 as usize] = 0x80;
        }
        if k.state & ALTGR != 0 {
            down[VK_CONTROL.0 as usize] = 0x80;
            down[VK_MENU.0 as usize] = 0x80;
        }
        let mut buf = [0u16; 16];
        let n = ToUnicodeEx(vk, u32::from(k.scan), &down, &mut buf, 4, Some(hkl));
        // (below zero: a dead key, whose sign is in the buffer)
        let n = if n < 0 { 1 } else { n as usize };
        String::from_utf16(&buf[..n.min(buf.len())]).ok()
    });
    table.language = rf_win::inputlang::language_name(lang);
    table
}

pub fn installed_layouts() -> Vec<Layout> {
    rf_win::inputlang::layouts().into_iter().filter(|l| !rf_win::inputlang::is_ime_language(*l)).map(table_of).filter(Layout::usable).collect()
}

// ------------------------------------------------------------ shortcuts

const FIRST_ID: i32 = 0x5154; // "QT"
const MOST: usize = 12;
const WM_SYNC: u32 = WM_APP + 41;

/// The thread that holds the shortcuts: they belong to the thread that registered them.
fn keys_window() -> isize {
    static W: OnceLock<isize> = OnceLock::new();
    *W.get_or_init(|| {
        let (tx, rx) = channel();
        let spawned = std::thread::Builder::new().name("qamra-typing-keys".into()).spawn(move || unsafe {
            let hwnd = message_window(w!("Qomra.TypingKeys"), Some(keys_proc));
            // (an excluded program gets the shortcut itself: it is let go while that program is in front)
            let _hook = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT);
            let _ = tx.send(hwnd);
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        });
        if spawned.is_err() { 0 } else { rx.recv().unwrap_or(0) }
    })
}

type Proc = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

unsafe fn message_window(class: windows::core::PCWSTR, proc_: Option<Proc>) -> isize {
    unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default();
        RegisterClassW(&WNDCLASSW { lpfnWndProc: proc_, hInstance: inst.into(), lpszClassName: class, ..Default::default() });
        CreateWindowExW(WINDOW_EX_STYLE(0), class, w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(inst.into()), None).map_or(0, |h| h.0 as isize)
    }
}

unsafe extern "system" fn keys_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_HOTKEY => {
            let action = HELD.with(|h| h.borrow().get((wp.0 as i32 - FIRST_ID) as usize).copied().flatten());
            if let Some(a) = action {
                ask(Job::Press(a));
            }
            LRESULT(0)
        }
        WM_SYNC => {
            hold(hwnd);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

thread_local! {
    /// What each registered id does (on the keys' thread only).
    static HELD: std::cell::RefCell<Vec<Option<Action>>> = const { std::cell::RefCell::new(Vec::new()) };
    /// An excluded program is in front.
    static AWAY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

unsafe extern "system" fn on_foreground(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    let any = !engine::shared().lock().unwrap_or_else(|p| p.into_inner()).settings.excluded.is_empty();
    if any || AWAY.get() {
        hold(HWND(keys_window_if_made() as *mut _));
    }
}

static KEYS_WINDOW: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

fn keys_window_if_made() -> isize {
    KEYS_WINDOW.load(std::sync::atomic::Ordering::Acquire)
}

/// Registers what is wanted now, on the keys' thread.
fn hold(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    let front = target_now();
    let (wanted, away) = {
        let s = engine::shared().lock().unwrap_or_else(|p| p.into_inner());
        (if s.recording { Vec::new() } else { s.settings.shortcuts() }, s.settings.is_excluded(&front.exe))
    };
    if away && AWAY.get() {
        return;
    }
    AWAY.set(away);
    for i in 0..HELD.with(|h| h.borrow().len()) {
        let _ = unsafe { UnregisterHotKey(Some(hwnd), FIRST_ID + i as i32) };
    }
    let mut actions = Vec::new();
    let mut result = Vec::new();
    for (i, (keys, action)) in wanted.into_iter().take(MOST).enumerate() {
        let problem = match rf_win::hotkey::parse(&keys) {
            None => Some(KeysProblem::Invalid),
            Some(_) if away => None,
            Some((mods, vk)) => unsafe { RegisterHotKey(Some(hwnd), FIRST_ID + i as i32, mods | MOD_NOREPEAT, vk) }.is_err().then_some(KeysProblem::Taken),
        };
        if let Some(p) = problem {
            log::info!("typing: a shortcut is not held: {p:?}");
        }
        actions.push((problem.is_none() && !away).then_some(action));
        result.push((keys, action, problem));
    }
    HELD.with(|h| *h.borrow_mut() = actions);
    // (while the program is let go for an excluded one, what the page says about the keys stays)
    if !away {
        engine::shared().lock().unwrap_or_else(|p| p.into_inner()).held = result;
    }
}

/// Registers the shortcuts again and waits for it. Nothing is started while the feature is off and was never on.
pub fn sync_shortcuts() {
    let wanted = !engine::shared().lock().unwrap_or_else(|p| p.into_inner()).settings.shortcuts().is_empty();
    if !wanted && keys_window_if_made() == 0 {
        engine::shared().lock().unwrap_or_else(|p| p.into_inner()).held = Vec::new();
        return;
    }
    let hwnd = keys_window();
    KEYS_WINDOW.store(hwnd, std::sync::atomic::Ordering::Release);
    if hwnd != 0 {
        use windows::Win32::UI::WindowsAndMessaging::{SMTO_ABORTIFHUNG, SendMessageTimeoutW};
        unsafe { SendMessageTimeoutW(HWND(hwnd as *mut _), WM_SYNC, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 2_000, None) };
    }
}

// ------------------------------------------------------------ the worker

pub enum Job {
    Press(Action),
    Undo,
}

/// Hands a press to the worker (started with the first one).
pub fn ask(job: Job) {
    static W: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();
    let tx = W.get_or_init(|| {
        let (tx, rx) = channel();
        if let Err(e) = std::thread::Builder::new().name("qamra-typing".into()).spawn(move || work(&rx)) {
            log::error!("typing: the worker did not start: {e}");
        }
        Mutex::new(tx)
    });
    let _ = tx.lock().unwrap_or_else(|p| p.into_inner()).send(job);
}

fn work(rx: &Receiver<Job>) {
    let Some(desk) = Windows::new() else {
        log::error!("typing: the worker has no window");
        return;
    };
    let mut last: Option<Last> = None;
    loop {
        // (the last fix leaves the memory when Undo is over, also when nothing more is pressed)
        let job = if last.is_some() { rx.recv_timeout(flow::UNDO_FOR + Duration::from_secs(1)) } else { rx.recv().map_err(|_| RecvTimeoutError::Disconnected) };
        let (settings, layouts) = {
            let s = engine::shared().lock().unwrap_or_else(|p| p.into_inner());
            (s.settings.clone(), s.layouts.clone())
        };
        let outcome = match job {
            Err(RecvTimeoutError::Timeout) => {
                last = None;
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
            Ok(Job::Press(a)) => flow::press(&desk, &settings, &layouts, a, &mut last),
            Ok(Job::Undo) => flow::undo(&desk, &settings, &mut last),
        };
        // (presses made while this one ran would each work on what the one before left)
        while let Ok(Job::Press(_)) = rx.try_recv() {}
        engine::tell(outcome);
    }
}

fn target_now() -> Target {
    unsafe {
        let h = GetForegroundWindow();
        if h.0.is_null() {
            return Target::default();
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let exe = rf_win::tasklist::process_exe_path(pid).and_then(|p| Some(p.file_name()?.to_string_lossy().to_lowercase())).unwrap_or_default();
        Target { window: h.0 as isize, exe, class: class_of(h) }
    }
}

fn class_of(h: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut buf) }.max(0) as usize;
    String::from_utf16_lossy(&buf[..n])
}

/// The real desk. Lives on the worker's thread, which owns the window the clipboard is offered from.
pub struct Windows {
    owner: isize,
    uia: Option<IUIAutomation>,
}

impl Windows {
    pub fn new() -> Option<Windows> {
        use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let owner = message_window(w!("Qomra.TypingClip"), Some(clip::offer_proc));
            if owner == 0 {
                return None;
            }
            let uia: Option<IUIAutomation> = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).ok();
            // (a program that hangs costs a second, not Windows' twenty)
            if let Some(two) = uia.as_ref().and_then(|u| u.cast::<IUIAutomation2>().ok()) {
                let _ = two.SetConnectionTimeout(800);
                let _ = two.SetTransactionTimeout(1_000);
            }
            Some(Windows { owner, uia })
        }
    }

    fn focused(&self) -> Option<IUIAutomationElement> {
        unsafe { self.uia.as_ref()?.GetFocusedElement() }.ok()
    }

    /// The one selected range of the focused element, when it is an element with a text.
    fn range(&self) -> Option<IUIAutomationTextRange> {
        unsafe {
            let p: IUIAutomationTextPattern = self.focused()?.GetCurrentPatternAs(UIA_TextPatternId).ok()?;
            let all = p.GetSelection().ok()?;
            (all.Length().ok()? == 1).then(|| all.GetElement(0).ok()).flatten()
        }
    }

    /// Our own window is in front: its boxes know Ctrl+C.
    fn is_own(t: &Target) -> bool {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(HWND(t.window as *mut _), Some(&mut pid)) };
        pid == std::process::id()
    }
}

/// Ctrl with one key, as one call of four events.
fn press_ctrl(vk: VIRTUAL_KEY, extended: bool) -> bool {
    let key = |vk: VIRTUAL_KEY, up: bool, ext: bool| {
        let mut flags = KEYBD_EVENT_FLAGS(0);
        if up {
            flags |= KEYEVENTF_KEYUP;
        }
        if ext {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        let scan = unsafe { MapVirtualKeyW(u32::from(vk.0), MAPVK_VK_TO_VSC) } as u16;
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 } } }
    };
    let all = [key(VK_CONTROL, false, false), key(vk, false, extended), key(vk, true, extended), key(VK_CONTROL, true, false)];
    unsafe { SendInput(&all, size_of::<INPUT>() as i32) == all.len() as u32 }
}

const VK_C: VIRTUAL_KEY = VIRTUAL_KEY(0x43);
const VK_V: VIRTUAL_KEY = VIRTUAL_KEY(0x56);
const VK_Z: VIRTUAL_KEY = VIRTUAL_KEY(0x5A);

impl Desk for Windows {
    type Saved = clip::Saved;

    fn target(&self) -> Target {
        target_now()
    }

    fn is_elevated(&self, t: &Target) -> bool {
        rf_win::cliphist::paste::target_is_higher_integrity(t.window)
    }

    fn is_password(&self, _: &Target) -> bool {
        // the element says it; the classic box also by its style, which is there when UI Automation is not
        if self.focused().is_some_and(|e| unsafe { e.CurrentIsPassword() }.is_ok_and(|b| b.as_bool())) {
            return true;
        }
        const ES_PASSWORD: isize = 0x20;
        rf_win::inputlang::of_foreground().is_some_and(|(focus, _)| {
            let h = HWND(focus as *mut _);
            let class = class_of(h).to_lowercase();
            (class == "edit" || class.contains(".edit.") || class.starts_with("richedit")) && unsafe { GetWindowLongPtrW(h, GWL_STYLE) } & ES_PASSWORD != 0
        })
    }

    fn selected(&self, _: &Target) -> Selected {
        match self.range().map(|r| unsafe { r.GetText(-1) }) {
            Some(Ok(s)) if s.is_empty() => Selected::Nothing,
            Some(Ok(s)) => Selected::Text(s.to_string()),
            _ => Selected::Unknown,
        }
    }

    fn keys_down(&self) -> bool {
        [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN, VK_SPACE].into_iter().any(|k| unsafe { GetAsyncKeyState(i32::from(k.0)) } as u16 & 0x8000 != 0)
    }

    fn sleep(&self, ms: u64) {
        clip::pump(ms, || false);
    }

    fn current_layout(&self) -> Option<u32> {
        rf_win::inputlang::of_foreground().map(|(_, l)| l as u32)
    }

    fn set_layout(&self, id: u32) {
        let Some((focus, now)) = rf_win::inputlang::of_foreground() else { return };
        if now as u32 == id {
            return;
        }
        if let Some(l) = rf_win::inputlang::layouts().into_iter().find(|l| *l as u32 == id) {
            let _ = unsafe { PostMessageW(Some(HWND(focus as *mut _)), WM_INPUTLANGCHANGEREQUEST, WPARAM(0), LPARAM(l)) };
        }
    }

    fn save_clipboard(&self) -> Option<(clip::Saved, bool)> {
        clip::save(self.owner).map(|s| {
            let whole = s.lost == 0;
            (s, whole)
        })
    }

    fn restore_clipboard(&self, saved: &clip::Saved) -> bool {
        let ok = clip::restore(self.owner, saved);
        // (long enough for the news of this change to arrive; what the user copies next is recorded again)
        rf_win::cliphist::listener::quiet_for(200);
        ok
    }

    fn clipboard_number(&self) -> u32 {
        rf_win::clipboard::sequence()
    }

    fn press_copy(&self, t: &Target) -> bool {
        // (the history of the files window must not keep what this press puts on the clipboard)
        rf_win::cliphist::listener::quiet_for(3_000);
        if Self::is_own(t) { press_ctrl(VK_C, false) } else { press_ctrl(VK_INSERT, true) }
    }

    fn read_copied(&self) -> Copied {
        clip::read_copied(self.owner)
    }

    fn offer(&self, text: &str) -> bool {
        rf_win::cliphist::listener::quiet_for(3_000);
        clip::offer(self.owner, text)
    }

    fn press_paste(&self, _: &Target) -> bool {
        press_ctrl(VK_V, false) && clip::wait_until_taken()
    }

    fn select_before_cursor(&self, text: &str) -> bool {
        let plain = |s: &str| s.chars().filter(|c| !matches!(c, '\r' | '\n' | '\u{B}')).collect::<String>();
        let want = plain(text);
        let Some(r) = self.range() else { return false };
        unsafe {
            // (from the cursor back; programs count a line end as one or as two, so a few more are tried)
            let most = text.chars().count() as i32;
            let lines = text.matches('\n').count() as i32;
            if r.MoveEndpointByRange(TextPatternRangeEndpoint_Start, &r, TextPatternRangeEndpoint_End).is_err() || r.MoveEndpointByUnit(TextPatternRangeEndpoint_Start, TextUnit_Character, -(most - lines)).is_err() {
                return false;
            }
            for _ in 0..=(lines.min(200) + 2) {
                match r.GetText(-1) {
                    Ok(s) if plain(&s.to_string()) == want => return r.Select().is_ok(),
                    Ok(_) => {}
                    Err(_) => return false,
                }
                if r.MoveEndpointByUnit(TextPatternRangeEndpoint_Start, TextUnit_Character, -1).unwrap_or(0) == 0 {
                    return false;
                }
            }
        }
        false
    }

    fn press_undo(&self, _: &Target) -> bool {
        press_ctrl(VK_Z, false)
    }
}

/// Runs one press on the window in front with these layouts (for the check on a real Windows).
pub fn press_once(settings: &crate::settings::Settings, layouts: &[Layout], action: Action) -> Outcome {
    match Windows::new() {
        Some(d) => flow::press(&d, settings, layouts, action, &mut None),
        None => Outcome::NotTaken,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The built-in tables say what Windows' own layouts say. (Loads the layouts for this thread only.)
    #[test]
    #[ignore = "needs a real Windows"]
    fn windows_tables_match_the_built_in_ones() {
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayoutList, KLF_NOTELLSHELL, LoadKeyboardLayoutW, UnloadKeyboardLayout};
        unsafe {
            let before = {
                let mut v = vec![HKL::default(); GetKeyboardLayoutList(None).max(0) as usize];
                GetKeyboardLayoutList(Some(&mut v));
                v
            };
            let us = LoadKeyboardLayoutW(w!("00000409"), KLF_NOTELLSHELL).unwrap();
            let ar = LoadKeyboardLayoutW(w!("00000401"), KLF_NOTELLSHELL).unwrap();
            let (wus, war) = (table_of(us.0 as isize), table_of(ar.0 as isize));
            for (typed, meant) in [("hgsbl ugd;l", "السلام عليكم"), ("lEpQl~Q]R", "م\u{64F}ح\u{64E}م\u{651}\u{64E}د\u{64C}"), ("Hpl] G T B b", "أحمد لأ لإ لآ لا"), ("(kulK a;vh>)?", ")نعم، شكرا.(؟")] {
                assert_eq!(crate::layout::convert(typed, &wus, &war), meant);
                assert_eq!(crate::layout::convert(meant, &war, &wus), typed);
                assert_eq!(crate::layout::convert(typed, &Layout::us(), &Layout::arabic_101()), meant, "the built-in tables");
            }
            for l in [us, ar] {
                if !before.contains(&l) {
                    let _ = UnloadKeyboardLayout(l);
                }
            }
        }
    }
}
