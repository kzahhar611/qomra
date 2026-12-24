//! The step recorder on Windows: a mouse hook, and one thread that turns each click into a step.
//!
//! WHAT IS NEVER TAKEN. There is no keyboard hook here. Of an element, UI Automation is asked for its kind, its name, its place and
//! whether it is a password box; never for its value. Password boxes in a picture are painted over before the picture is written
//! anywhere, and when it cannot be learnt whether there are any, there is no picture. Programs the user chose to leave out give no
//! step, and are painted over where they can be seen in another program's picture.
//!
//! Limits of Windows: a click in a program that runs as administrator is not told to a program that does not, and a picture shows a
//! box whose password the user chose to reveal unless it was seen as a password box first (it then stays covered).
//!
//! ONE THREAD, IN ORDER. The picture is copied first, within milliseconds of the button going down (programs act when it comes up),
//! then the element is asked for. A click that was looked at late (a program that did not answer held the one before it up) keeps its
//! words and gets no picture: it would show what came after.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use rf_core::desktop::geom::Rect;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, ES_PASSWORD, EnumChildWindows, GA_ROOT, GWL_STYLE, GetAncestor, GetClassNameW, GetMessageW, GetWindowDisplayAffinity, GetWindowLongW, GetWindowRect,
    GetWindowTextW, GetWindowThreadProcessId, IsWindow, IsWindowVisible, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, WH_MOUSE_LL,
    WM_LBUTTONDOWN, WM_QUIT, WM_RBUTTONDOWN, WindowFromPoint,
};
use windows::core::BOOL;

use crate::doc::{Area, Picture};
use crate::framing;
use crate::steps::{Click, Live, MouseButton, NoPicture, Role, Session, Shot, State, Store};

struct Raw {
    at: (i32, i32),
    button: MouseButton,
    when: Instant,
}

/// What the hook reads. (A hook's callback has no data of its own.)
static CLICKS: Mutex<Option<Sender<Raw>>> = Mutex::new(None);
static PAUSED: AtomicBool = AtomicBool::new(false);
static BAR: AtomicIsize = AtomicIsize::new(0);

fn hwnd(h: isize) -> HWND {
    HWND(h as *mut _)
}

fn root_at(at: (i32, i32)) -> isize {
    unsafe { GetAncestor(WindowFromPoint(POINT { x: at.0, y: at.1 }), GA_ROOT).0 as isize }
}

unsafe extern "system" fn hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let button = match wp.0 as u32 {
        WM_LBUTTONDOWN => Some(MouseButton::Left),
        WM_RBUTTONDOWN => Some(MouseButton::Right),
        _ => None,
    };
    if let Some(button) = button.filter(|_| code >= 0 && lp.0 != 0 && !PAUSED.load(Ordering::Relaxed)) {
        // SAFETY: what the system gives a low-level mouse hook
        let p = unsafe { (*(lp.0 as *const MSLLHOOKSTRUCT)).pt };
        if let Some(tx) = CLICKS.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
            let _ = tx.send(Raw { at: (p.x, p.y), button, when: Instant::now() });
        }
    }
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

/// The hook with a thread of its own; dropping it takes the hook off.
struct Hook {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl Hook {
    fn start() -> anyhow::Result<Hook> {
        let (tx, rx) = std::sync::mpsc::channel();
        let thread = std::thread::Builder::new().name("qamra-steps-hook".into()).spawn(move || {
            rf_win::switcher::hook::hook_thread_priority();
            let hook = match unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(hook), None, 0) } {
                Ok(h) => h,
                Err(e) => {
                    let _ = tx.send(Err(e));
                    return;
                }
            };
            let mut msg = MSG::default();
            unsafe {
                // (the queue is there before the id is handed out, so a WM_QUIT posted at once is not lost)
                let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                let _ = tx.send(Ok(GetCurrentThreadId()));
                while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                    DispatchMessageW(&msg);
                }
                let _ = UnhookWindowsHookEx(hook);
            }
        })?;
        let thread_id = rx.recv().context("the hook's thread ended")?.context("the mouse hook")?;
        Ok(Hook { thread_id, thread: Some(thread) })
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Time that stands still while the recording is paused.
struct Clock {
    before: Duration,
    since: Option<Instant>,
}

impl Clock {
    fn now(&self) -> Duration {
        self.before + self.since.map_or(Duration::ZERO, |s| s.elapsed())
    }
}

struct Shared {
    steps: AtomicUsize,
    clock: Mutex<Clock>,
    error: Mutex<Option<String>>,
}

pub struct Options {
    /// Program file names, any case.
    pub ignored: Vec<String>,
    pub arabic: bool,
    /// Unix seconds.
    pub now: u64,
}

pub struct Recorder {
    shared: Arc<Shared>,
    hook: Option<Hook>,
    worker: Option<JoinHandle<Session>>,
    commands: Sender<State>,
    store: Store,
    _live: Live,
}

impl Recorder {
    /// Begins a recording, or goes on with one (`resume`). One at a time: the hook has one listener. Blocks for some milliseconds.
    pub fn start(store: Store, options: Options, resume: Option<Session>) -> anyhow::Result<Recorder> {
        anyhow::ensure!(CLICKS.lock().unwrap_or_else(|p| p.into_inner()).is_none(), "a recording is already running");
        let (session, live) = match resume {
            Some(mut s) => {
                let live = store.go_live(&s.id)?.context("this recording is already running")?;
                s.become_(State::Recording);
                store.save(&s)?;
                (s, live)
            }
            None => store.create(options.arabic, options.now)?,
        };
        let shared = Arc::new(Shared {
            steps: AtomicUsize::new(session.steps.len()),
            clock: Mutex::new(Clock { before: Duration::from_millis(session.millis), since: Some(Instant::now()) }),
            error: Mutex::new(None),
        });
        let (tx, rx) = std::sync::mpsc::channel();
        let (commands, orders) = std::sync::mpsc::channel();
        PAUSED.store(false, Ordering::Relaxed);
        BAR.store(0, Ordering::Relaxed);
        *CLICKS.lock().unwrap_or_else(|p| p.into_inner()) = Some(tx);
        let worker = std::thread::Builder::new().name("qamra-steps".into()).spawn({
            let (shared, store) = (shared.clone(), store.clone());
            let ignored = options.ignored.iter().map(|s| s.to_lowercase()).collect();
            move || Worker { store, session, shared, ignored, seen: HashMap::new(), uia: None }.run(rx, orders)
        });
        let hook = worker.map_err(anyhow::Error::from).and_then(|w| Hook::start().map(|h| (w, h)));
        match hook {
            Ok((worker, hook)) => Ok(Recorder { shared, hook: Some(hook), worker: Some(worker), commands, store, _live: live }),
            Err(e) => {
                *CLICKS.lock().unwrap_or_else(|p| p.into_inner()) = None;
                Err(e)
            }
        }
    }

    /// The recorder's own bar: clicks on it are not steps.
    pub fn set_bar(&self, hwnd: isize) {
        BAR.store(hwnd, Ordering::Relaxed);
    }

    pub fn steps(&self) -> usize {
        self.shared.steps.load(Ordering::Relaxed)
    }

    pub fn elapsed(&self) -> Duration {
        self.shared.clock.lock().unwrap_or_else(|p| p.into_inner()).now()
    }

    pub fn paused(&self) -> bool {
        PAUSED.load(Ordering::Relaxed)
    }

    pub fn pause(&self, on: bool) {
        PAUSED.store(on, Ordering::Relaxed);
        let mut c = self.shared.clock.lock().unwrap_or_else(|p| p.into_inner());
        c.before = c.now();
        c.since = (!on).then(Instant::now);
        let _ = self.commands.send(if on { State::Paused } else { State::Recording });
    }

    /// A step could not be written (a full disk): said once.
    pub fn take_error(&self) -> Option<String> {
        self.shared.error.lock().unwrap_or_else(|p| p.into_inner()).take()
    }

    fn stop(&mut self) -> Option<Session> {
        drop(self.hook.take());
        // (the worker ends when the last sender is gone, after the clicks it still has)
        *CLICKS.lock().unwrap_or_else(|p| p.into_inner()) = None;
        self.worker.take()?.join().ok()
    }

    /// Ends the recording and gives it for the review. Blocks until the last clicks are written.
    pub fn finish(mut self) -> anyhow::Result<Session> {
        let millis = self.elapsed().as_millis() as u64;
        let mut s = self.stop().context("the recorder's thread ended badly; the steps before that are saved")?;
        s.millis = millis;
        s.become_(State::Review);
        self.store.save(&s)?;
        Ok(s)
    }
}

impl Drop for Recorder {
    /// Dropped without [`Recorder::finish`] (the program closes): the session stays `Recording` on the disk and is offered again.
    fn drop(&mut self) {
        self.stop();
    }
}

/// How long one program may take to answer a question.
const ANSWER_MS: u32 = 900;
const LATE: Duration = Duration::from_millis(700);

/// The password boxes of a window as they were last seen.
struct Seen {
    boxes: Vec<Area>,
    /// The elements themselves: a box whose password was revealed stops saying that it is one.
    known: Vec<IUIAutomationElement>,
    window: Area,
    when: Instant,
    took: Duration,
}

struct Worker {
    store: Store,
    session: Session,
    shared: Arc<Shared>,
    ignored: Vec<String>,
    seen: HashMap<isize, Seen>,
    uia: Option<(IUIAutomation, IUIAutomationCondition)>,
}

fn area_of(r: RECT) -> Area {
    Area::new(r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32)
}

fn from_rect(r: Rect) -> Area {
    Area::new(r.left as f32, r.top as f32, r.width() as f32, r.height() as f32)
}

fn window_area(h: isize) -> Option<Area> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd(h), &mut r) }.ok()?;
    Some(area_of(r))
}

fn pid_of(h: isize) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd(h), Some(&mut pid)) };
    pid
}

fn app_of(h: isize) -> String {
    rf_win::tasklist::process_exe_path(pid_of(h)).and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned())).unwrap_or_default()
}

/// The window's caption, as the system keeps it for a window of another program (no message is sent, so nothing can hang).
fn caption(h: isize) -> String {
    let mut buf = [0u16; 300];
    let n = unsafe { GetWindowTextW(hwnd(h), &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn class_of(h: isize) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(hwnd(h), &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// The classic password boxes: edit controls that show dots.
fn classic_boxes(root: isize) -> Vec<Area> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        let out = unsafe { &mut *(l.0 as *mut Vec<Area>) };
        let h = h.0 as isize;
        if class_of(h).to_ascii_lowercase().contains("edit") && unsafe { GetWindowLongW(hwnd(h), GWL_STYLE) } & ES_PASSWORD != 0 && unsafe { IsWindowVisible(hwnd(h)) }.as_bool() {
            out.extend(window_area(h));
        }
        BOOL(1)
    }
    let mut out: Vec<Area> = Vec::new();
    unsafe {
        let _ = EnumChildWindows(Some(hwnd(root)), Some(each), LPARAM(&mut out as *mut Vec<Area> as isize));
    }
    out
}

fn role_of(kind: UIA_CONTROLTYPE_ID) -> Option<Role> {
    Some(match kind {
        k if k == UIA_ButtonControlTypeId || k == UIA_SplitButtonControlTypeId => Role::Button,
        k if k == UIA_MenuItemControlTypeId => Role::MenuItem,
        k if k == UIA_TabItemControlTypeId => Role::Tab,
        k if k == UIA_CheckBoxControlTypeId => Role::CheckBox,
        k if k == UIA_RadioButtonControlTypeId => Role::Radio,
        k if k == UIA_ListItemControlTypeId || k == UIA_TreeItemControlTypeId || k == UIA_DataItemControlTypeId => Role::Item,
        k if k == UIA_HyperlinkControlTypeId => Role::Link,
        k if k == UIA_EditControlTypeId => Role::Box,
        k if k == UIA_ComboBoxControlTypeId => Role::Combo,
        _ => return None,
    })
}

struct Element {
    role: Role,
    name: String,
    at: Option<Area>,
}

impl Worker {
    fn run(mut self, clicks: Receiver<Raw>, orders: Receiver<State>) -> Session {
        // SAFETY: this thread's own apartment, left at its end
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        self.uia = self.open_uia().inspect_err(|e| log::warn!("steps: UI Automation: {e}")).ok();
        loop {
            while let Ok(s) = orders.try_recv() {
                self.session.become_(s);
                self.save();
            }
            match clicks.recv_timeout(Duration::from_millis(300)) {
                Ok(raw) => self.click(raw),
                Err(RecvTimeoutError::Timeout) => self.look_ahead(),
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        self.seen.clear();
        self.uia = None;
        if com {
            unsafe { CoUninitialize() };
        }
        self.session
    }

    fn open_uia(&self) -> windows::core::Result<(IUIAutomation, IUIAutomationCondition)> {
        unsafe {
            let uia: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            uia.SetConnectionTimeout(ANSWER_MS)?;
            uia.SetTransactionTimeout(ANSWER_MS)?;
            let uia: IUIAutomation = windows::core::Interface::cast(&uia)?;
            let password = uia.CreatePropertyCondition(UIA_IsPasswordPropertyId, &windows::Win32::System::Variant::VARIANT::from(true))?;
            Ok((uia, password))
        }
    }

    fn save(&mut self) {
        self.session.millis = self.shared.clock.lock().unwrap_or_else(|p| p.into_inner()).now().as_millis() as u64;
        if let Err(e) = self.store.save(&self.session) {
            self.fail(e);
        }
    }

    fn fail(&self, e: anyhow::Error) {
        log::warn!("steps: a step was not saved: {e:#}");
        *self.shared.error.lock().unwrap_or_else(|p| p.into_inner()) = Some(format!("{e:#}"));
    }

    fn is_ignored(&self, app: &str) -> bool {
        self.ignored.iter().any(|i| *i == app.to_lowercase())
    }

    /// Between clicks: the password boxes of the window in front, so that they are known when a click closes it. A window that takes
    /// long to answer is asked less often.
    fn look_ahead(&mut self) {
        if PAUSED.load(Ordering::Relaxed) {
            return;
        }
        let front = rf_win::window::foreground();
        if front == 0 || self.seen.get(&front).is_some_and(|s| s.when.elapsed() < Duration::from_millis(1200).max(s.took * 12)) {
            return;
        }
        self.seen.retain(|h, _| unsafe { IsWindow(Some(hwnd(*h))) }.as_bool());
        if !self.is_ignored(&app_of(front)) {
            self.look(front);
        }
    }

    /// The password boxes of a window, now and as they were a moment ago. None: it could not be learnt.
    fn look(&mut self, root: isize) -> Option<Vec<Area>> {
        let started = Instant::now();
        let window = window_area(root);
        let before = self.seen.get(&root).filter(|s| Some(s.window) == window);
        let old = before.map(|s| (s.boxes.clone(), s.when.elapsed()));
        let mut boxes = classic_boxes(root);
        let mut known: Vec<IUIAutomationElement> = before.map(|s| s.known.clone()).unwrap_or_default();
        let found = self.uia.as_ref().and_then(|(uia, password)| unsafe {
            let all = uia.ElementFromHandle(hwnd(root)).ok()?.FindAll(TreeScope_Subtree, password);
            let all = match all {
                Ok(a) => a,
                // (nothing found is an empty answer: some providers give a null for it)
                Err(e) if e.code().is_ok() => return Some(Vec::new()),
                Err(_) => return None,
            };
            Some((0..all.Length().ok()?).filter_map(|i| all.GetElement(i).ok()).collect::<Vec<_>>())
        });
        let ok = found.is_some();
        for e in found.into_iter().flatten() {
            let same = |k: &IUIAutomationElement| self.uia.as_ref().is_some_and(|(u, _)| unsafe { u.CompareElements(k, &e) }.is_ok_and(|b| b.as_bool()));
            if !known.iter().any(same) {
                known.push(e);
            }
        }
        known.retain(|e| match unsafe { e.CurrentBoundingRectangle() } {
            Ok(r) => {
                if r.right > r.left && r.bottom > r.top {
                    boxes.push(area_of(r));
                }
                true
            }
            Err(_) => false,
        });
        if let (true, Some(window)) = (ok, window) {
            self.seen.insert(root, Seen { boxes: boxes.clone(), known, window, when: Instant::now(), took: started.elapsed() });
        }
        match old {
            Some((o, _)) if ok => {
                boxes.extend(o);
                Some(boxes)
            }
            // the window went with the click (a sign-in that closed): what was seen just before stands
            Some((o, age)) if age < Duration::from_secs(5) => {
                boxes.extend(o);
                Some(boxes)
            }
            _ => ok.then_some(boxes),
        }
    }

    /// What was clicked: the element at the point, or the nearest thing around it that does something (the letters on a button are an
    /// element of their own).
    fn element(&self, at: (i32, i32)) -> Element {
        let none = Element { role: Role::Other, name: String::new(), at: None };
        let Some((uia, _)) = &self.uia else { return none };
        unsafe {
            let Ok(first) = uia.ElementFromPoint(POINT { x: at.0, y: at.1 }) else { return none };
            let read = |e: &IUIAutomationElement| -> Option<Element> {
                let place = e.CurrentBoundingRectangle().ok().map(area_of).filter(|a| a.w > 0. && a.h > 0.);
                if e.CurrentIsPassword().is_ok_and(|b| b.as_bool()) {
                    return Some(Element { role: Role::Password, name: String::new(), at: place });
                }
                let role = role_of(e.CurrentControlType().ok()?);
                Some(Element { role: role.unwrap_or_default(), name: e.CurrentName().map(|n| n.to_string()).unwrap_or_default(), at: place })
            };
            let Some(own) = read(&first) else { return none };
            if own.role != Role::Other {
                return own;
            }
            if let Ok(walker) = uia.ControlViewWalker() {
                let mut e = first;
                for _ in 0..4 {
                    let Ok(up) = walker.GetParentElement(&e) else { break };
                    if let Some(mut x) = read(&up).filter(|x| x.role != Role::Other) {
                        if x.name.trim().is_empty() && x.role != Role::Password {
                            x.name = own.name;
                        }
                        return x;
                    }
                    e = up;
                }
            }
            // a pane or a page: its name is not what was clicked, and a frame around all of it says nothing
            let big = own.at.is_some_and(|a| a.w > 700. || a.h > 400.);
            if big { none } else { own }
        }
    }

    fn click(&mut self, raw: Raw) {
        let ms = {
            let c = self.shared.clock.lock().unwrap_or_else(|p| p.into_inner());
            c.now().saturating_sub(raw.when.elapsed()).as_millis() as u64
        };
        let mut click = Click { button: raw.button, at: raw.at, ms, ..Default::default() };
        let root = root_at(raw.at);
        let bar = BAR.load(Ordering::Relaxed);
        if bar != 0 && root == bar {
            return;
        }
        // the second half of a double click needs no picture and no words
        if self.session.steps.last().and_then(|s| s.click.as_ref()).is_some_and(|c| c.doubled_by(&click)) {
            self.session.click(click, None, None);
            return self.save();
        }
        click.app = app_of(root);
        if self.is_ignored(&click.app) {
            return;
        }
        let late = raw.when.elapsed() > LATE;
        let front = rf_win::window::foreground();
        let shot = if late { None } else { rf_win::snip::capture::capture_screen().inspect_err(|e| log::warn!("steps: {e}")).ok() };
        let element = self.element(raw.at);
        click.role = element.role;
        click.name = crate::steps::tidy(&element.name, 120);
        // (a menu has no caption of its own: the window it was opened from has)
        click.window = [root, front].into_iter().map(caption).map(|c| crate::steps::tidy(&c, 120)).find(|c| !c.is_empty()).unwrap_or_default();
        let picture = match shot {
            None if late => Err(NoPicture::Late),
            None => Err(NoPicture::Blocked),
            Some((shot, monitors, _)) => self.picture(raw.at, root, front, &element, &shot, &monitors),
        };
        let kept = picture.and_then(|(p, mark)| {
            self.store.add_picture(&self.session.id, &p).map(|f| Shot::marked(f, mark)).map_err(|e| {
                self.fail(e);
                NoPicture::Blocked
            })
        });
        let (shot, why) = match kept {
            Ok(s) => (Some(s), None),
            Err(w) => (None, Some(w)),
        };
        self.session.click(click, shot, why);
        self.save();
        self.shared.steps.store(self.session.steps.len(), Ordering::Relaxed);
    }

    fn picture(
        &mut self,
        at: (i32, i32),
        root: isize,
        front: isize,
        element: &Element,
        shot: &rf_win::snip::frame::Shot,
        monitors: &[rf_win::snip::geom::Monitor],
    ) -> Result<(Picture, Option<Area>), NoPicture> {
        let point = crate::doc::pt(at.0 as f32, at.1 as f32);
        let screen = monitors.iter().map(|m| from_rect(m.rect)).find(|r| r.contains(point)).ok_or(NoPicture::Blocked)?;
        let blocks = |h: isize| {
            let mut a = 0u32;
            unsafe { GetWindowDisplayAffinity(hwnd(h), &mut a) }.is_ok() && a != 0
        };
        if blocks(root) {
            return Err(NoPicture::Blocked);
        }
        let windows = rf_win::snip::capture::list_windows();
        let seen_at = |h: isize| windows.iter().find(|w| w.hwnd == h).map(|w| from_rect(w.rect));
        let same_app = front != 0 && front != root && pid_of(front) == pid_of(root);
        let desktop = matches!(class_of(root).as_str(), "Progman" | "WorkerW");
        let clicked = if desktop { None } else { seen_at(root).or_else(|| window_area(root)) };
        let part = framing::part(at, clicked, if same_app { seen_at(front) } else { None }, screen);

        // every window that can be seen in the picture is asked for its password boxes
        let mut covers = Vec::new();
        let mut shown: Vec<isize> = vec![root];
        shown.extend(windows.iter().filter(|w| w.hwnd != root && from_rect(w.rect).overlap(&part).is_some()).map(|w| w.hwnd));
        let root_place = windows.iter().position(|w| w.hwnd == root);
        let behind = |h: isize| {
            // wholly behind the clicked window: not in the picture
            let (Some(i), Some(r)) = (windows.iter().position(|w| w.hwnd == h), windows.iter().position(|w| w.hwnd == root)) else { return false };
            let (w, c) = (from_rect(windows[i].rect), from_rect(windows[r].rect));
            i > r && w.overlap(&part).is_none_or(|o| c.x <= o.x && c.y <= o.y && c.right() >= o.right() && c.bottom() >= o.bottom())
        };
        let mut list = Vec::new();
        for w in &windows {
            list.push(framing::Window { at: from_rect(w.rect), ignored: self.is_ignored(&app_of(w.hwnd)), solid: w.hwnd == root || w.hwnd == front });
        }
        covers.extend(framing::ignored_parts(&list, part));
        for h in shown {
            if h == BAR.load(Ordering::Relaxed) || h != root && behind(h) {
                continue;
            }
            match self.look(h) {
                Some(b) if windows.iter().position(|w| w.hwnd == h) > root_place => {
                    // (of a window further back only what the clicked one leaves to be seen)
                    let mut list: Vec<framing::Window> = clicked.iter().map(|c| framing::Window { at: *c, ignored: false, solid: true }).collect();
                    list.extend(b.into_iter().map(|at| framing::Window { at, ignored: true, solid: false }));
                    covers.extend(framing::ignored_parts(&list, part));
                }
                Some(b) => covers.extend(b),
                None if h == root || h == front => return Err(NoPicture::Unsure),
                // (another program that did not answer: all of it is covered rather than the picture lost)
                None => covers.extend(framing::ignored_parts(&[framing::Window { at: seen_at(h).unwrap_or(part), ignored: true, solid: false }], part)),
            }
        }
        if element.role == Role::Password {
            covers.extend(element.at);
        }
        let frame = shot.crop(Rect::new(part.x as i32, part.y as i32, part.right() as i32, part.bottom() as i32)).ok_or(NoPicture::Blocked)?;
        let mut rgba = frame.bgra;
        for p in rgba.chunks_exact_mut(4) {
            p.swap(0, 2);
        }
        let mut p = Picture::new(frame.width, frame.height, rgba).ok_or(NoPicture::Blocked)?;
        let own = |a: Area| Area::new(a.x - part.x, a.y - part.y, a.w, a.h);
        framing::cover(&mut p, &covers.into_iter().map(own).collect::<Vec<_>>());
        // (no element, or one as big as the picture: a small frame where the pointer was)
        let mark = element.at.filter(|a| a.w < part.w * 0.9 || a.h < part.h * 0.9).and_then(|a| a.overlap(&part)).unwrap_or(Area::new(point.x - 22., point.y - 22., 44., 44.));
        Ok((p, Some(own(mark))))
    }
}
