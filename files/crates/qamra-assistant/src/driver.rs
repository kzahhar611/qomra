//! Runs a client: starts it, reads its lines, writes ours, ends it. What the lines mean is [`crate::talk`]'s matter.

use std::io::{BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use crate::provider::Launch;
use crate::talk::{Event, Out, Talk, Trouble, trouble_of};

/// Longest line a client may say: an answer with a big tool result in it.
const MAX_LINE: usize = 32 << 20;
/// How long an asked-for stop may take before the client is ended.
const STOP_WITHIN: Duration = Duration::from_secs(4);

fn lock<T: ?Sized>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Something that takes in the new process, so that all it starts ends with it (a Windows job).
pub type Adopt = Arc<dyn Fn(&Child) -> std::io::Result<()> + Send + Sync>;

struct Shared {
    talk: Mutex<Box<dyn Talk>>,
    stdin: Mutex<Option<ChildStdin>>,
    child: Mutex<Child>,
    /// A question waits for its answer.
    busy: AtomicBool,
    /// We ended it: its end is no trouble.
    ended: AtomicBool,
    asked_to_stop: AtomicBool,
    errors: Mutex<String>,
    on: Box<dyn Fn(Event) + Send + Sync>,
}

/// A running client. Dropping it ends the client.
pub struct Session {
    shared: Arc<Shared>,
}

impl Shared {
    fn write(&self, lines: &[String]) {
        let mut stdin = lock(&self.stdin);
        if let Some(w) = stdin.as_mut() {
            for l in lines {
                if w.write_all(l.as_bytes()).and_then(|()| w.write_all(b"\n")).is_err() {
                    // it is gone: the reader sees the end and tells
                    *stdin = None;
                    return;
                }
            }
            let _ = w.flush();
        }
    }
    fn end(&self) {
        self.ended.store(true, Ordering::SeqCst);
        *lock(&self.stdin) = None;
        let _ = lock(&self.child).kill();
    }
    fn act(&self, out: Out) {
        if out.kill {
            // first of all: nothing it still says or does matters now
            self.end();
        }
        self.write(&out.write);
        for e in out.events {
            if matches!(e, Event::Done | Event::Stopped | Event::Trouble(_)) {
                self.busy.store(false, Ordering::SeqCst);
            }
            (self.on)(e);
        }
    }
    fn closed(&self) {
        let ok = lock(&self.child).wait().is_ok_and(|s| s.success());
        let was_busy = self.busy.swap(false, Ordering::SeqCst);
        let ours = self.ended.swap(true, Ordering::SeqCst);
        if self.asked_to_stop.load(Ordering::SeqCst) && was_busy {
            (self.on)(Event::Stopped);
        } else if !ours && (was_busy || !ok) {
            // (a moment for the last of its error text)
            std::thread::sleep(Duration::from_millis(50));
            (self.on)(Event::Trouble(trouble_of(&lock(&self.errors))));
        }
    }
}

impl Session {
    pub fn start(launch: &Launch, talk: Box<dyn Talk>, adopt: Option<Adopt>, on: impl Fn(Event) + Send + Sync + 'static) -> Result<Session, Trouble> {
        let mut cmd = Command::new(&launch.exe);
        cmd.args(&launch.args).current_dir(&launch.dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        for k in &launch.without {
            cmd.env_remove(k);
        }
        cmd.envs(launch.env.iter().map(|(k, v)| (k, v)));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = cmd.spawn().map_err(|e| Trouble::Other(e.to_string()))?;
        if let Some(adopt) = adopt
            && let Err(e) = adopt(&child)
        {
            // outside the job it could leave children behind, and the tools would not know it: better not at all
            let _ = child.kill();
            let _ = child.wait();
            return Err(Trouble::Other(e.to_string()));
        }
        let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let shared = Arc::new(Shared {
            talk: Mutex::new(talk),
            stdin: Mutex::new(stdin),
            child: Mutex::new(child),
            busy: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            asked_to_stop: AtomicBool::new(false),
            errors: Mutex::new(String::new()),
            on: Box::new(on),
        });
        if let Some(mut err) = stderr {
            // read to the end, or a full pipe would hold the client. Its last words only tell what went wrong; they are not logged,
            // as they may repeat the user's text.
            let s = shared.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                while let Ok(n) = err.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    let mut all = lock(&s.errors);
                    all.push_str(&String::from_utf8_lossy(&buf[..n]));
                    if all.len() > 8192 {
                        let cut = (all.len() - 4096..all.len()).find(|i| all.is_char_boundary(*i)).unwrap_or(0);
                        all.drain(..cut);
                    }
                }
            });
        }
        let hello = lock(&shared.talk).hello();
        if let Some(out) = stdout {
            let s = shared.clone();
            std::thread::spawn(move || {
                let mut r = BufReader::new(out);
                while let Ok(Some(line)) = crate::gate::read_line(&mut r, MAX_LINE) {
                    if s.ended.load(Ordering::SeqCst) {
                        break;
                    }
                    let out = lock(&s.talk).line(&line);
                    s.act(out);
                }
                // (it closed its output, or said something no line is that long: it is over either way)
                let _ = lock(&s.child).kill();
                s.closed();
            });
        }
        shared.write(&hello);
        Ok(Session { shared })
    }

    pub fn alive(&self) -> bool {
        !self.shared.ended.load(Ordering::SeqCst)
    }

    /// Asks a question. The answer comes as events.
    pub fn ask(&self, text: &str) {
        self.shared.asked_to_stop.store(false, Ordering::SeqCst);
        self.shared.busy.store(true, Ordering::SeqCst);
        let (lines, once) = {
            let mut t = lock(&self.shared.talk);
            (t.ask(text), t.once())
        };
        self.shared.write(&lines);
        if once {
            *lock(&self.shared.stdin) = None;
        }
    }

    pub fn sign_in(&self, key: Option<&str>) {
        let lines = lock(&self.shared.talk).sign_in(key);
        self.shared.write(&lines);
    }
    pub fn sign_out(&self) {
        let lines = lock(&self.shared.talk).sign_out();
        self.shared.write(&lines);
    }

    /// Stops the answer: politely where the client has a way, and for good when it does not listen.
    pub fn stop(&self) {
        let s = &self.shared;
        if !s.busy.load(Ordering::SeqCst) {
            return;
        }
        s.asked_to_stop.store(true, Ordering::SeqCst);
        let lines = lock(&s.talk).interrupt();
        if lines.is_empty() {
            s.end();
            return;
        }
        s.write(&lines);
        let s = s.clone();
        std::thread::spawn(move || {
            std::thread::sleep(STOP_WITHIN);
            if s.busy.load(Ordering::SeqCst) && s.asked_to_stop.load(Ordering::SeqCst) {
                s.end();
            }
        });
    }

    pub fn conversation(&self) -> Option<String> {
        lock(&self.shared.talk).conversation()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.shared.end();
    }
}

/// Runs a client for one short answer (its version, its sign-in state). `None` when it does not end in time.
pub fn quick(exe: &std::path::Path, args: &[&str], within: Duration) -> Option<(bool, String)> {
    let mut cmd = Command::new(exe);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().ok()?;
    let out = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = out.take(64 << 10).read_to_end(&mut text);
        let _ = tx.send(String::from_utf8_lossy(&text).into_owned());
    });
    let until = std::time::Instant::now() + within;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some((status.success(), rx.recv_timeout(Duration::from_secs(1)).unwrap_or_default())),
            Ok(None) if std::time::Instant::now() < until => std::thread::sleep(Duration::from_millis(30)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}
