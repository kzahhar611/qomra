//! The way from the client back to this program: a named pipe that only the client we started can use.
//!
//! WHY a pipe and a bridge process: an MCP client starts its server itself and speaks to it over stdin and stdout. The tools need this
//! program (the picked folders, the plan on the screen), so what the client starts is a few lines that carry its messages here.
//!
//! Three locks: the pipe lets in only this Windows user and no other computer; the caller must belong to the job of the client we
//! started; and its first line must be the secret made for this start.

use std::io::{self, BufRead, Write};

use crate::mcp::MAX_LINE;

pub const PIPE_ENV: &str = "QAMRA_MCP_PIPE";
pub const KEY_ENV: &str = "QAMRA_MCP_KEY";

/// 32 random bytes as text.
pub fn secret() -> io::Result<String> {
    let mut b = [0u8; 32];
    random(&mut b)?;
    Ok(b.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(windows)]
fn random(b: &mut [u8]) -> io::Result<()> {
    use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
    // SAFETY: writes into the slice only.
    unsafe { BCryptGenRandom(None, b, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.ok().map_err(io::Error::other)
}
#[cfg(not(windows))]
fn random(b: &mut [u8]) -> io::Result<()> {
    io::Read::read_exact(&mut std::fs::File::open("/dev/urandom")?, b)
}

/// The same time for a wrong first and a wrong last letter.
fn same_secret(a: &str, b: &str) -> bool {
    a.len() == b.len() && !a.is_empty() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// One line without its end. `None` at the end of the stream; an error when it is longer than any message of ours.
pub fn read_line(r: &mut impl BufRead, max: usize) -> io::Result<Option<String>> {
    let mut buf = Vec::new();
    let n = io::Read::take(&mut *r, max as u64 + 1).read_until(b'\n', &mut buf)?;
    if n == 0 {
        return Ok(None);
    }
    if buf.last() != Some(&b'\n') && n > max {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "line too long"));
    }
    while matches!(buf.last(), Some(b'\n' | b'\r')) {
        buf.pop();
    }
    String::from_utf8(buf).map(Some).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "not UTF-8"))
}

/// Speaks with one caller until it leaves. Every line gets one line back, an empty one when there is nothing to say: the bridge can
/// then read and write in turns, which one Windows pipe handle needs.
pub fn serve(r: &mut impl BufRead, w: &mut impl Write, key: &str, answer: &dyn Fn(&str) -> Option<String>) -> io::Result<()> {
    let first = read_line(r, 256)?.unwrap_or_default();
    if !same_secret(&first, key) {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "wrong secret"));
    }
    while let Some(line) = read_line(r, MAX_LINE)? {
        let mut back = answer(&line).unwrap_or_default();
        back.push('\n');
        w.write_all(back.as_bytes())?;
        w.flush()?;
    }
    Ok(())
}

#[cfg(windows)]
pub use pipe::{Gate, connect};

#[cfg(windows)]
mod pipe {
    use std::fs::File;
    use std::io::{self, BufReader};
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use rf_win::wide::wide;
    use windows::Win32::Foundation::{ERROR_PIPE_CONNECTED, GetLastError, HANDLE, HLOCAL, LocalFree};
    use windows::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
    use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
    use windows::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT};
    use windows::core::PCWSTR;

    use crate::win::Job;

    /// Callers in one start of a client. A client starts its server once, a few start it again; hundreds is somebody trying.
    const MAX_CALLERS: usize = 16;

    /// Open for as long as it lives.
    pub struct Gate {
        pub name: String,
        pub key: String,
        stop: Arc<AtomicBool>,
    }

    fn make(name: &str, first: bool) -> io::Result<File> {
        let sid = rf_win::dock::startuser::current_sid().ok_or_else(|| io::Error::other("no user"))?;
        let sddl = wide(format!("D:P(A;;GA;;;{sid})"));
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // SAFETY: `sd` is freed below; the pipe keeps its own copy of it; the handle becomes the File's.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(sddl.as_ptr()), SDDL_REVISION_1, &mut sd, None)?;
            let attrs = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0, bInheritHandle: false.into() };
            let w = wide(name);
            // (the first instance must be the first: a pipe of this name that somebody else already made is not ours)
            let open = if first { PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE } else { PIPE_ACCESS_DUPLEX };
            let h = CreateNamedPipeW(PCWSTR(w.as_ptr()), open, PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS, 4, 1 << 16, 1 << 16, 0, Some(&attrs));
            let err = io::Error::last_os_error();
            let _ = LocalFree(Some(HLOCAL(sd.0)));
            if h.is_invalid() { Err(err) } else { Ok(File::from_raw_handle(h.0)) }
        }
    }

    impl Gate {
        /// `job` holds the client that will be started; `answer` is asked for every message.
        pub fn open(job: Arc<Job>, answer: impl Fn(&str) -> Option<String> + Send + Sync + 'static) -> io::Result<Gate> {
            let key = super::secret()?;
            let name = format!(r"\\.\pipe\qamra-tools-{}", &super::secret()?[..32]);
            let stop = Arc::new(AtomicBool::new(false));
            let mut next = make(&name, true)?;
            let gate = Gate { name: name.clone(), key: key.clone(), stop: stop.clone() };
            let answer = Arc::new(answer);
            std::thread::Builder::new().name("qamra-tools".into()).spawn(move || {
                for _ in 0..MAX_CALLERS {
                    let h = HANDLE(next.as_raw_handle());
                    // SAFETY: the handle lives in `next`.
                    let connected = unsafe { ConnectNamedPipe(h, None).is_ok() || GetLastError() == ERROR_PIPE_CONNECTED };
                    if stop.load(Ordering::SeqCst) {
                        return;
                    }
                    let Ok(new) = make(&name, false) else { return };
                    let caller = std::mem::replace(&mut next, new);
                    if !connected {
                        continue;
                    }
                    let mut pid = 0u32;
                    // SAFETY: as above.
                    let known = unsafe { GetNamedPipeClientProcessId(HANDLE(caller.as_raw_handle()), &mut pid) }.is_ok();
                    if !known || !job.holds(pid) {
                        log::warn!("assistant: a program that is not the client asked for the tools and was turned away");
                        continue;
                    }
                    let (key, answer) = (key.clone(), answer.clone());
                    let _ = std::thread::Builder::new().name("qamra-tools-call".into()).spawn(move || {
                        let Ok(mut w) = caller.try_clone() else { return };
                        if let Err(e) = super::serve(&mut BufReader::new(caller), &mut w, &key, &*answer) {
                            log::info!("assistant tools: {}", e.kind());
                        }
                    });
                }
            })?;
            Ok(gate)
        }
    }

    impl Drop for Gate {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            // the thread waits for a caller: this is the last one
            let _ = connect(&self.name);
        }
    }

    pub fn connect(name: &str) -> io::Result<File> {
        if !name.starts_with(r"\\.\pipe\qamra-tools-") {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        std::fs::OpenOptions::new().read(true).write(true).open(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_secret_opens_it() {
        let run = |input: &str| {
            let mut out = Vec::new();
            let r = serve(&mut input.as_bytes(), &mut out, "k1", &|l| (l != "note").then(|| format!("<{l}>")));
            (r.is_ok(), String::from_utf8(out).unwrap())
        };
        assert_eq!(run("k1\nhello\nnote\nbye\n"), (true, "<hello>\n\n<bye>\n".into()));
        assert_eq!(run("k2\nhello\n"), (false, String::new()));
        assert_eq!(run("hello\n"), (false, String::new()));
        assert_eq!(run(""), (false, String::new()));
        assert!(!same_secret("", ""), "no secret is not a secret");
    }

    #[test]
    fn secrets_differ() {
        let (a, b) = (secret().unwrap(), secret().unwrap());
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
    }

    #[test]
    fn endless_lines_end() {
        let long = vec![b'x'; 300];
        assert!(read_line(&mut &long[..], 200).is_err());
        assert_eq!(read_line(&mut &b"abc"[..], 200).unwrap().as_deref(), Some("abc"));
    }
}
