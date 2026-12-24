//! A client's own screen inside Qomra: a Windows pseudoconsole (ConPTY) with the client in it, and the [`Screen`](crate::screen) it
//! draws on. The client is not changed and what it shows is not read for anything but drawing it.

use std::ffi::{OsStr, OsString};

/// One command line from separate arguments, by the rules the C library and .NET take it apart with. No shell sees it.
pub fn command_line<'a>(exe: &'a OsStr, args: impl IntoIterator<Item = &'a OsStr>) -> OsString {
    let mut out = OsString::from("\"");
    // (the program's own name has no escapes, and a path cannot hold a quote)
    out.push(exe);
    out.push("\"");
    for a in args {
        out.push(" ");
        out.push(quoted(&a.to_string_lossy()));
    }
    out
}

fn quoted(a: &str) -> String {
    if !a.is_empty() && !a.contains([' ', '\t', '\n', '\u{b}', '"']) {
        return a.into();
    }
    let mut o = String::from("\"");
    let mut slashes = 0;
    for c in a.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                // the slashes before a quote count double, and the quote gets its own
                o.extend(std::iter::repeat_n('\\', slashes + 1));
                slashes = 0;
            }
            _ => slashes = 0,
        }
        o.push(c);
    }
    o.extend(std::iter::repeat_n('\\', slashes));
    o.push('"');
    o
}

/// The variables of the new program: ours without `without`, and `with` over them, sorted the way Windows wants. (Names are the same in
/// any case.)
pub fn environment(ours: impl IntoIterator<Item = (OsString, OsString)>, without: &[&str], with: &[(String, OsString)]) -> Vec<(OsString, OsString)> {
    let mut out: std::collections::BTreeMap<String, (OsString, OsString)> = std::collections::BTreeMap::new();
    let key = |k: &OsStr| k.to_string_lossy().to_uppercase();
    for (k, v) in ours {
        if !without.iter().any(|w| key(OsStr::new(w)) == key(&k)) {
            out.insert(key(&k), (k, v));
        }
    }
    for (k, v) in with {
        out.insert(key(OsStr::new(k)), (k.into(), v.clone()));
    }
    out.into_values().collect()
}

/// What tells a program about the terminal it runs in. Those of a terminal that Qomra itself was started from would be wrong.
#[cfg(windows)]
#[cfg(windows)]
const TERMINAL_STRAY: [&str; 8] = ["WT_SESSION", "WT_PROFILE_ID", "TERM_PROGRAM", "TERM_PROGRAM_VERSION", "TERMINAL_EMULATOR", "ConEmuANSI", "VSCODE_INJECTION", "NO_COLOR"];

#[cfg(windows)]
pub use here::Pane;

#[cfg(windows)]
mod here {
    use std::fs::File;
    use std::io::{self, Read, Write};
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{Sender, channel};
    use std::sync::{Arc, Mutex, MutexGuard};

    use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
    use windows::Win32::System::Console::{COORD, ClosePseudoConsole, CreatePseudoConsole, HPCON, ResizePseudoConsole};
    use windows::Win32::System::Pipes::CreatePipe;
    use windows::Win32::System::Threading::{
        CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, INFINITE, InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
        PROC_THREAD_ATTRIBUTE_JOB_LIST, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOEXW, UpdateProcThreadAttribute, WaitForSingleObject,
    };
    use windows::core::{PCWSTR, PWSTR};

    use super::{TERMINAL_STRAY, command_line, environment};
    use crate::provider::Launch;
    use crate::screen::{Colours, Screen};
    use crate::win::Job;

    /// The pseudoconsole. Closing it waits until its last output is read, so it is never closed on the thread that reads or draws.
    struct Console(HPCON);
    // SAFETY: a handle that any thread may use; it is closed once, by its owner.
    unsafe impl Send for Console {}
    // SAFETY: as above; resizing is allowed from any thread.
    unsafe impl Sync for Console {}
    impl Drop for Console {
        fn drop(&mut self) {
            // SAFETY: created by us, closed once.
            unsafe { ClosePseudoConsole(self.0) }
        }
    }

    fn coord(cols: usize, rows: usize) -> COORD {
        COORD { X: cols.clamp(2, 1000) as i16, Y: rows.clamp(1, 500) as i16 }
    }

    /// The client's screen while it runs, and its last words when it has ended.
    pub struct Pane {
        screen: Arc<Mutex<Screen>>,
        keys: Sender<Vec<u8>>,
        console: Arc<Mutex<Option<Console>>>,
        ended: Arc<AtomicBool>,
        copied: Arc<Mutex<Option<String>>>,
        job: Arc<Job>,
    }

    impl Pane {
        /// Starts the client on a screen of its own. `job` holds it from its first instruction. `on` is called (on another thread) when
        /// there is something new to draw, and when the client has ended.
        pub fn start(l: &Launch, job: Arc<Job>, cols: usize, rows: usize, colours: Colours, on: impl Fn() + Send + Sync + 'static) -> io::Result<Pane> {
            let pipe = || -> io::Result<(File, File)> {
                let (mut r, mut w) = (HANDLE::default(), HANDLE::default());
                // SAFETY: valid out-pointers; the two handles become the files'.
                unsafe {
                    CreatePipe(&mut r, &mut w, None, 0)?;
                    Ok((File::from(OwnedHandle::from_raw_handle(r.0)), File::from(OwnedHandle::from_raw_handle(w.0))))
                }
            };
            let (its_in, mut our_in) = pipe()?;
            let (mut our_out, its_out) = pipe()?;
            // SAFETY: both handles are open; the console makes its own copies.
            let console = Console(unsafe { CreatePseudoConsole(coord(cols, rows), HANDLE(its_in.as_raw_handle()), HANDLE(its_out.as_raw_handle()), 0) }?);
            let process = spawn(l, &console, &job)?;
            // (ours of its ends: while they are open, the end of the client is not seen)
            drop((its_in, its_out));

            let mut first = Screen::new(cols, rows);
            first.colours = colours;
            let screen = Arc::new(Mutex::new(first));
            let (keys, typed) = channel::<Vec<u8>>();
            let console = Arc::new(Mutex::new(Some(console)));
            let (ended, copied, on) = (Arc::new(AtomicBool::new(false)), Arc::<Mutex<Option<String>>>::default(), Arc::new(on));

            // writing waits when the client does not read
            std::thread::spawn(move || {
                while let Ok(b) = typed.recv() {
                    if our_in.write_all(&b).is_err() {
                        break;
                    }
                }
            });
            {
                let (screen, keys, copied, ended, on) = (screen.clone(), keys.clone(), copied.clone(), ended.clone(), on.clone());
                std::thread::spawn(move || {
                    let mut buf = vec![0u8; 64 * 1024];
                    while let Ok(n @ 1..) = our_out.read(&mut buf) {
                        let a = lock(&screen).feed(&buf[..n]);
                        if !a.reply.is_empty() {
                            let _ = keys.send(a.reply);
                        }
                        if a.copy.is_some() {
                            *lock(&copied) = a.copy;
                        }
                        on();
                    }
                    let _ = lock(&screen).show_held();
                    ended.store(true, Ordering::Release);
                    on();
                });
            }
            {
                // the output ends only when the console closes, and the console does not close by itself when its client has ended
                let (console, job) = (console.clone(), job.clone());
                std::thread::spawn(move || {
                    // SAFETY: an open process handle.
                    let r = unsafe { WaitForSingleObject(HANDLE(process.as_raw_handle()), INFINITE) };
                    debug_assert_eq!(r, WAIT_OBJECT_0);
                    // what it started and left ends with it
                    job.end();
                    let c = lock(&console).take();
                    drop(c);
                });
            }
            Ok(Pane { screen, keys, console, ended, copied, job })
        }

        pub fn screen(&self) -> MutexGuard<'_, Screen> {
            lock(&self.screen)
        }
        pub fn send(&self, bytes: Vec<u8>) {
            let _ = self.keys.send(bytes);
        }
        pub fn resize(&self, cols: usize, rows: usize) {
            let mut s = lock(&self.screen);
            if s.size() == (cols, rows) {
                return;
            }
            s.resize(cols, rows);
            // (the reading thread needs it while the console takes the new size)
            drop(s);
            if let Ok(c) = self.console.try_lock()
                && let Some(c) = &*c
            {
                // SAFETY: the console is open while the lock is held.
                if let Err(e) = unsafe { ResizePseudoConsole(c.0, coord(cols, rows)) } {
                    log::warn!("assistant: the client's screen kept its size: {e}");
                }
            }
        }
        pub fn ended(&self) -> bool {
            self.ended.load(Ordering::Acquire)
        }
        /// What the client asked to put on the clipboard.
        pub fn copied(&self) -> Option<String> {
            lock(&self.copied).take()
        }
        /// Ends the client with everything it started. Its screen stays to be read.
        pub fn end(&self) {
            // (an old pane must not end the client of a new one in the same job)
            if !self.ended() {
                self.job.end();
            }
        }
    }
    impl Drop for Pane {
        fn drop(&mut self) {
            // the waiting thread then closes the console, and the reading one ends with it
            self.end();
        }
    }

    fn lock<T: ?Sized>(m: &Mutex<T>) -> MutexGuard<'_, T> {
        m.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The list of what a new process gets, freed in the end.
    struct Attributes(Vec<usize>);
    impl Attributes {
        fn new(count: u32) -> io::Result<Attributes> {
            let mut size = 0;
            // SAFETY: the first call only tells the size, and fails as documented; the second gets that much room.
            unsafe {
                let _ = InitializeProcThreadAttributeList(None, count, None, &mut size);
                let mut a = Attributes(vec![0; size.div_ceil(size_of::<usize>())]);
                InitializeProcThreadAttributeList(Some(a.list()), count, None, &mut size)?;
                Ok(a)
            }
        }
        fn list(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
            LPPROC_THREAD_ATTRIBUTE_LIST(self.0.as_mut_ptr().cast())
        }
    }
    impl Drop for Attributes {
        fn drop(&mut self) {
            // SAFETY: initialized above.
            unsafe { DeleteProcThreadAttributeList(self.list()) }
        }
    }

    fn spawn(l: &Launch, console: &Console, job: &Job) -> io::Result<OwnedHandle> {
        let end = |s: &std::ffi::OsStr| s.encode_wide().chain([0]).collect::<Vec<u16>>();
        let mut line = end(&command_line(l.exe.as_os_str(), l.args.iter().map(|a| a.as_os_str())));
        let (exe, dir) = (end(l.exe.as_os_str()), end(l.dir.as_os_str()));
        let mut with = vec![("TERM".to_string(), "xterm-256color".into()), ("COLORTERM".to_string(), "truecolor".into())];
        with.extend(l.env.iter().cloned());
        let without: Vec<&str> = l.without.iter().copied().chain(TERMINAL_STRAY).collect();
        let mut block: Vec<u16> = Vec::new();
        for (k, v) in environment(std::env::vars_os(), &without, &with) {
            block.extend(k.encode_wide().chain([u16::from(b'=')]).chain(v.encode_wide()).chain([0]));
        }
        block.push(0);

        let jobs = [job.handle()];
        let mut list = Attributes::new(2)?;
        let mut info = STARTUPINFOEXW::default();
        info.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        // without this, a Qomra whose own output is redirected would hand that on, and the client would write there
        info.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        let mut p = PROCESS_INFORMATION::default();
        // SAFETY: every pointer leads to a value that lives until after `CreateProcessW`; for the console the value is its handle itself,
        // as documented; the two returned handles become guards.
        unsafe {
            let a = list.list();
            UpdateProcThreadAttribute(a, 0, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize, Some(console.0.0 as *const _), size_of::<HPCON>(), None, None)?;
            UpdateProcThreadAttribute(a, 0, PROC_THREAD_ATTRIBUTE_JOB_LIST as usize, Some(jobs.as_ptr().cast()), size_of_val(&jobs), None, None)?;
            info.lpAttributeList = a;
            CreateProcessW(
                PCWSTR(exe.as_ptr()),
                Some(PWSTR(line.as_mut_ptr())),
                None,
                None,
                false,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
                Some(block.as_ptr().cast()),
                PCWSTR(dir.as_ptr()),
                &info.StartupInfo,
                &mut p,
            )?;
            drop(OwnedHandle::from_raw_handle(p.hThread.0));
            Ok(OwnedHandle::from_raw_handle(p.hProcess.0))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(args: &[&str]) -> String {
        command_line(OsStr::new(r"C:\a b\claude.exe"), args.iter().map(OsStr::new)).into_string().unwrap()
    }

    #[test]
    fn arguments_keep_their_borders() {
        assert_eq!(line(&["--tools", "", "a b"]), r#""C:\a b\claude.exe" --tools "" "a b""#);
        assert_eq!(line(&[r#"{"a":"C:\\x y\\"}"#]), r#""C:\a b\claude.exe" "{\"a\":\"C:\\x y\\\\\"}""#);
        assert_eq!(line(&[r"C:\x y\"]), r#""C:\a b\claude.exe" "C:\x y\\""#);
        assert_eq!(line(&["قل مرحبا"]), "\"C:\\a b\\claude.exe\" \"قل مرحبا\"");
    }
    #[test]
    fn variables_are_replaced_whatever_their_case() {
        let ours = [("Path", "p"), ("Anthropic_Api_Key", "stray"), ("term", "dumb"), ("Z", "z")].map(|(k, v)| (OsString::from(k), OsString::from(v)));
        let e = environment(ours, &["ANTHROPIC_API_KEY"], &[("TERM".into(), "xterm".into())]);
        assert_eq!(e, [("Path", "p"), ("TERM", "xterm"), ("Z", "z")].map(|(k, v)| (OsString::from(k), OsString::from(v))));
    }
}
