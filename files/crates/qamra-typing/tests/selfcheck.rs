//! A check on a real Windows: opens a small window of its own with a text box, types sentences in it with the wrong layout, runs the
//! fix on it exactly as the shortcut does, and looks at the text, at the clipboard afterwards, and at a password box. It uses only
//! its own window; the clipboard ends with the text this check put there.
//!
//!     cargo test -p qamra-typing --test selfcheck -- --ignored --nocapture     (hands off the keyboard for a few seconds)

#[cfg(windows)]
#[test]
#[ignore = "opens a window and uses the clipboard"]
fn fixes_text_in_a_real_window() {
    assert!(check::run(), "see the lines marked FAIL above");
}

#[cfg(windows)]
mod check {
    use std::time::Duration;

    use qamra_typing::flow::{Clipboard, Outcome};
    use qamra_typing::layout::{ID_ARABIC_101, Layout};
    use qamra_typing::settings::{Action, Settings};
    use qamra_typing::windows_press_once as press_once;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{HSTRING, w};

    const TAKE_FOCUS: u32 = WM_APP + 1;

    unsafe extern "system" fn proc_(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        unsafe {
            match msg {
                TAKE_FOCUS => {
                    // (Windows refuses the front to a program that was not in it: joined to the one that is, it is allowed)
                    let front = GetForegroundWindow();
                    let (me, other) = (GetCurrentThreadId(), GetWindowThreadProcessId(front, None));
                    let joined = other != 0 && other != me && AttachThreadInput(me, other, true).as_bool();
                    let _ = ShowWindow(h, SW_MINIMIZE);
                    let _ = ShowWindow(h, SW_RESTORE);
                    let _ = SetForegroundWindow(h);
                    if joined {
                        let _ = AttachThreadInput(me, other, false);
                    }
                    let _ = SetFocus(Some(HWND(wp.0 as *mut _)));
                    LRESULT(0)
                }
                WM_DESTROY => {
                    PostQuitMessage(0);
                    LRESULT(0)
                }
                _ => DefWindowProcW(h, msg, wp, lp),
            }
        }
    }

    fn send(h: isize, msg: u32, wp: usize, lp: isize) -> isize {
        unsafe { SendMessageW(HWND(h as *mut _), msg, Some(WPARAM(wp)), Some(LPARAM(lp))) }.0
    }

    fn text_of(h: isize) -> String {
        let mut buf = vec![0u16; send(h, WM_GETTEXTLENGTH, 0, 0) as usize + 1];
        let n = send(h, WM_GETTEXT, buf.len(), buf.as_mut_ptr() as isize) as usize;
        String::from_utf16_lossy(&buf[..n])
    }

    fn set(h: isize, s: &str) {
        let s = HSTRING::from(s);
        send(h, WM_SETTEXT, 0, s.as_ptr() as isize);
        send(h, 0x00B1 /* EM_SETSEL */, 0, -1);
    }

    pub fn run() -> bool {
        unsafe {
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), lpszClassName: w!("QomraTypingCheck"), ..Default::default() });
            let top = CreateWindowExW(WINDOW_EX_STYLE(0), w!("QomraTypingCheck"), w!("Qomra typing check"), WS_OVERLAPPEDWINDOW | WS_VISIBLE, 200, 200, 640, 300, None, None, None, None).expect("a window");
            let edit = |y: i32, style: u32| {
                CreateWindowExW(WINDOW_EX_STYLE(0), w!("EDIT"), w!(""), WS_CHILD | WS_VISIBLE | WS_BORDER | WINDOW_STYLE(style), 10, y, 600, 90, Some(top), None, None, None).expect("a box").0 as isize
            };
            let (plain, secret) = (edit(10, 0x0004 /* ES_MULTILINE */), edit(120, 0x0020 /* ES_PASSWORD */));
            let top_id = top.0 as isize;
            let worker = std::thread::spawn(move || {
                let good = steps(top_id, plain, secret);
                let _ = PostMessageW(Some(HWND(top_id as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
                good
            });
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            worker.join().unwrap_or(false)
        }
    }

    fn steps(top: isize, plain: isize, secret: isize) -> bool {
        const MINE: &str = "clipboard before the check";
        let layouts = [Layout::us(), Layout::arabic_101()];
        // (the keyboard language is left alone: this is a check, not a fix)
        let settings = Settings { enabled: true, switch_keyboard: false, ..Default::default() };
        let mut good = true;
        let mut say = |name: &str, ok: bool| {
            println!("{} {name}", if ok { "ok  " } else { "error: FAIL" });
            good &= ok;
        };
        let focus = |h: isize| {
            for _ in 0..10 {
                send(top, TAKE_FOCUS, h as usize, 0);
                std::thread::sleep(Duration::from_millis(300));
                if unsafe { GetForegroundWindow() }.0 as isize == top {
                    return;
                }
            }
            panic!("the check's own window did not come to the front: nothing was tested");
        };
        // (the box itself copies and pastes: Windows' own way)
        let on_clipboard = || {
            set(plain, "");
            send(plain, WM_PASTE, 0, 0);
            text_of(plain)
        };
        set(plain, MINE);
        send(plain, WM_COPY, 0, 0);
        say("the clipboard takes a text", on_clipboard() == MINE);
        for (typed, meant) in [("hgsghl ugd;l", "السلام عليكم"), ("اثممخ صخقمي", "hello world"), ("hgs'v hgH,g\r\nhgehkd", "السطر الأول\r\nالثاني")] {
            set(plain, typed);
            focus(plain);
            let o = press_once(&settings, &layouts, Action::Swap);
            say(&format!("fixed ({o:?})"), matches!(o, Outcome::Fixed { clipboard: Clipboard::Same, .. }));
            say("the text is the right one", text_of(plain) == meant);
            say("the clipboard is back", on_clipboard() == MINE);
        }
        set(plain, "123 456");
        focus(plain);
        say("a text without letters stays", press_once(&settings, &layouts, Action::Into(ID_ARABIC_101)) == Outcome::NothingToFix && text_of(plain) == "123 456");
        set(secret, "hgsghl");
        focus(secret);
        say("a password box is refused", press_once(&settings, &layouts, Action::Swap) == Outcome::Password && text_of(secret) == "hgsghl");
        say("the clipboard is still back", on_clipboard() == MINE);
        println!("{}", if good { "All good." } else { "Something failed." });
        good
    }
}
