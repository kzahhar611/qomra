//! The recorder against a real window, for an unattended Windows machine with a desktop: `cargo test -p qamra-capture -- --ignored`.
//! It opens one window of its own, moves the mouse to it and clicks, and writes only into a temp folder.
#![cfg(windows)]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use qamra_capture::recorder::{Options, Recorder};
use qamra_capture::steps::{Role, State, Store};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::UpdateWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT, SendInput};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

const SECRET: PCWSTR = w!("tellnobody");

struct Shown {
    top: isize,
    save: isize,
    password: isize,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Shown {
    /// A window with a button and a password box, with a message loop of its own.
    fn open() -> Shown {
        let (tx, rx) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || unsafe {
            // (a dialog-class window needs no class of ours, and has the default procedure)
            let top = CreateWindowExW(WS_EX_TOPMOST, w!("#32770"), w!("Qomra check"), WS_OVERLAPPEDWINDOW | WS_VISIBLE, 200, 150, 480, 320, None, None, None, None).unwrap();
            let child = WS_CHILD | WS_VISIBLE;
            let save = CreateWindowExW(WINDOW_EX_STYLE(0), w!("BUTTON"), w!("Save order"), child, 40, 40, 160, 40, Some(top), None, None, None).unwrap();
            let password = CreateWindowExW(WS_EX_CLIENTEDGE, w!("EDIT"), SECRET, child | WINDOW_STYLE(ES_PASSWORD as u32), 40, 120, 260, 34, Some(top), None, None, None).unwrap();
            let _ = SetForegroundWindow(top);
            let _ = UpdateWindow(top);
            tx.send((top.0 as isize, save.0 as isize, password.0 as isize)).unwrap();
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
                if !IsWindow(Some(top)).as_bool() {
                    break;
                }
            }
        });
        let (top, save, password) = rx.recv().unwrap();
        std::thread::sleep(Duration::from_millis(800));
        Shown { top, save, password, thread: Some(thread) }
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        unsafe {
            // (a dialog-class window does not destroy itself on WM_CLOSE from another thread's DestroyWindow: its own thread is told)
            let id = GetWindowThreadProcessId(HWND(self.top as *mut _), None);
            let _ = PostThreadMessageW(id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        let _ = self.thread.take().map(|t| t.join());
    }
}

fn middle(h: isize) -> (i32, i32) {
    let mut r = RECT::default();
    unsafe { GetWindowRect(HWND(h as *mut _), &mut r) }.unwrap();
    ((r.left + r.right) / 2, (r.top + r.bottom) / 2)
}

fn click(h: isize) {
    let (x, y) = middle(h);
    let mouse = |flags| INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: flags, ..Default::default() } } };
    unsafe {
        SetCursorPos(x, y).unwrap();
        assert_eq!(WindowFromPoint(POINT { x, y }).0 as isize, h, "something else covers the check's window");
        std::thread::sleep(Duration::from_millis(80));
        assert_eq!(SendInput(&[mouse(MOUSEEVENTF_LEFTDOWN)], size_of::<INPUT>() as i32), 1);
        std::thread::sleep(Duration::from_millis(120));
        assert_eq!(SendInput(&[mouse(MOUSEEVENTF_LEFTUP)], size_of::<INPUT>() as i32), 1);
    }
    // (further apart than a double click)
    std::thread::sleep(Duration::from_millis(900));
}

fn until(what: &str, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(20), "waited too long: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("qamra-capture-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// One test, in order: there is one mouse.
#[test]
#[ignore = "moves the mouse: for an unattended Windows machine"]
fn a_click_becomes_a_step_and_a_password_never_does() {
    let dir = scratch("steps");
    let store = Store::new(dir.clone());
    let shown = Shown::open();
    let options = |ignored: Vec<String>| Options { ignored, arabic: false, now: 1000 };

    let rec = Recorder::start(store.clone(), options(vec![]), None).unwrap();
    assert!(Recorder::start(store.clone(), options(vec![]), None).is_err(), "one at a time");
    click(shown.save);
    until("the first step", || rec.steps() == 1);
    click(shown.password);
    until("the second step", || rec.steps() == 2);
    rec.pause(true);
    let stood = rec.elapsed();
    click(shown.save);
    assert_eq!((rec.steps(), rec.elapsed()), (2, stood), "nothing while paused");
    rec.pause(false);
    assert_eq!(rec.take_error(), None);
    let s = rec.finish().unwrap();

    assert_eq!((s.steps.len(), s.state), (2, State::Review));
    for step in &s.steps {
        println!("{} | {} | {:?}", step.title, step.detail, step.no_picture);
    }
    let first = &s.steps[0];
    assert!(first.title.contains("Save order") && first.detail.contains("Qomra check"), "{first:?}");
    assert_eq!(first.click.as_ref().unwrap().role, Role::Button);
    assert!(first.shot.is_some(), "{:?}", first.no_picture);
    let second = &s.steps[1];
    assert_eq!(second.click.as_ref().unwrap().role, Role::Password);
    assert_eq!(second.click.as_ref().unwrap().name, "");

    // the password box is one flat colour in both pictures, as they lie on the disk
    let (px, py) = middle(shown.password);
    for (step, h) in [(first, shown.save), (second, shown.password)] {
        let shot = step.shot.as_ref().unwrap();
        let doc = store.document(&s.id, shot).unwrap();
        // (the frame drawn around the clicked thing tells where the picture is on the screen)
        let (c, (x, y)) = (shot.objects[0].bounds().center(), middle(h));
        let at = |dx: i32, dy: i32| {
            let (x, y) = (c.x as i32 + px - x + dx, c.y as i32 + py - y + dy);
            let i = ((y as u32 * doc.base.w + x as u32) * 4) as usize;
            doc.base.rgba[i..i + 4].to_vec()
        };
        let one = at(0, 0);
        for dy in -12..=12 {
            for dx in -120..=120 {
                assert_eq!(at(dx, dy), one, "{}: something shows at {dx},{dy}", step.title);
            }
        }
    }
    let text = std::fs::read_to_string(dir.join(&s.id).join("session.json")).unwrap();
    assert!(!text.contains("tellnobody"));

    // this program left out: nothing of it is recorded
    let me = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().to_uppercase();
    let rec = Recorder::start(store.clone(), options(vec![me]), None).unwrap();
    click(shown.save);
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(rec.steps(), 0);
    // dropped without an end, as when the program dies: it is found again, and goes on
    drop(rec);
    let cut = store.list().into_iter().find(|l| l.recovered).expect("the recording that was cut off");
    let rec = Recorder::start(store.clone(), options(vec![]), Some(store.load(&cut.id).unwrap())).unwrap();
    click(shown.save);
    until("the step after it went on", || rec.steps() == 1);
    let s = rec.finish().unwrap();
    assert_eq!(s.id, cut.id);

    store.delete(&s.id).unwrap();
    assert!(!dir.join(&s.id).exists(), "a discarded recording leaves no picture");
    drop(shown);
    let _ = std::fs::remove_dir_all(dir);
}
