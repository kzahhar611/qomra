//! What the client starts as its MCP server: carries lines between the client and Qomra, and nothing else. It has no tool of its own, so
//! started by hand, or without the secret, it can do nothing.

use std::io::{self, BufRead, Write};

use crate::gate::read_line;
use crate::mcp::MAX_LINE;

/// `qamra.exe --qamra-tools`
pub const ARG: &str = "--qamra-tools";

pub fn carry(from_client: &mut impl BufRead, to_client: &mut impl Write, from_qamra: &mut impl BufRead, to_qamra: &mut impl Write, key: &str) -> io::Result<()> {
    to_qamra.write_all(format!("{key}\n").as_bytes())?;
    while let Some(line) = read_line(from_client, MAX_LINE)? {
        if line.trim().is_empty() {
            continue;
        }
        to_qamra.write_all(format!("{line}\n").as_bytes())?;
        to_qamra.flush()?;
        match read_line(from_qamra, usize::MAX >> 1)? {
            Some(back) if back.is_empty() => {}
            Some(back) => {
                to_client.write_all(format!("{back}\n").as_bytes())?;
                to_client.flush()?;
            }
            None => break,
        }
    }
    Ok(())
}

/// The process's whole life. Returns its exit code.
#[cfg(windows)]
pub fn main() -> i32 {
    let (Ok(name), Ok(key)) = (std::env::var(crate::gate::PIPE_ENV), std::env::var(crate::gate::KEY_ENV)) else { return 2 };
    let Ok(pipe) = crate::gate::connect(&name) else { return 3 };
    let Ok(mut to) = pipe.try_clone() else { return 3 };
    match carry(&mut io::stdin().lock(), &mut io::stdout().lock(), &mut io::BufReader::new(pipe), &mut to, &key) {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::io::BufReader;
    use std::os::unix::net::UnixStream;

    use super::*;

    #[test]
    fn messages_go_there_and_back() {
        let (a, b) = UnixStream::pair().unwrap();
        let server = std::thread::spawn(move || {
            let mut w = b.try_clone().unwrap();
            crate::gate::serve(&mut BufReader::new(b), &mut w, "key", &|l| (!l.contains("note")).then(|| l.to_uppercase()))
        });
        let mut out = Vec::new();
        let mut to = a.try_clone().unwrap();
        carry(&mut &b"one\n\nnote\ntwo\n"[..], &mut out, &mut BufReader::new(a), &mut to, "key").unwrap();
        drop(to);
        assert_eq!(String::from_utf8(out).unwrap(), "ONE\nTWO\n");
        server.join().unwrap().unwrap();
    }
}
