//! Opening one app through a proxy, for the apps that can be told to.
//!
//! Windows has no per-app proxy. Sending any app's traffic through one needs a network driver (OD-16), and changing it inside the
//! app needs our code in it; neither is done here. Browsers built on Chromium take the proxy as an argument when they start, so
//! those, and only those, can be opened with one. It holds for that start of the browser, not for good.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Socks5,
    Http,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proxy {
    pub kind: Kind,
    pub host: String,
    pub port: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bad {
    Host,
    Port,
}

/// Reads what was typed. The host goes onto a command line, so only the letters of a name or an address pass.
pub fn parse(kind: Kind, host: &str, port: &str) -> Result<Proxy, Bad> {
    let host = host.trim().trim_matches(['[', ']']);
    let name = !host.is_empty() && host.len() <= 253 && !host.starts_with(['-', '.']) && host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'));
    if !name && host.parse::<std::net::Ipv6Addr>().is_err() {
        return Err(Bad::Host);
    }
    let port = port.trim();
    if !port.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Bad::Port);
    }
    match port.parse::<u16>() {
        Ok(p) if p > 0 => Ok(Proxy { kind, host: host.to_string(), port: p }),
        _ => Err(Bad::Port),
    }
}

impl Proxy {
    fn address(&self) -> String {
        if self.host.contains(':') { format!("[{}]:{}", self.host, self.port) } else { format!("{}:{}", self.host, self.port) }
    }

    /// The browser's argument. Addresses of this PC and the local network go through it too (`<-loopback>` takes the exception away).
    pub fn argument(&self) -> String {
        format!("--proxy-server={}://{}", if self.kind == Kind::Socks5 { "socks5" } else { "http" }, self.address())
    }
}

/// Whether the program is a browser known to take the argument. By name, from the browsers' own documents; no guessing from files.
pub fn takes_proxy(exe: &str) -> bool {
    const BROWSERS: &[&str] = &["chrome.exe", "chromium.exe", "brave.exe", "vivaldi.exe", "opera.exe", "thorium.exe"];
    BROWSERS.contains(&crate::winpath::name(exe).to_lowercase().as_str())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failed {
    /// No such name.
    Name,
    /// Nothing answers at that address and port.
    NoAnswer,
    /// Something answers, but not as this kind of proxy.
    OtherKind,
    /// It asks for a user name and password, which the browser's argument cannot carry.
    WantsPassword,
}

/// Asks the proxy, and nobody else, whether it is one.
pub fn test(p: &Proxy, limit: Duration) -> Result<(), Failed> {
    let addrs: Vec<_> = (p.host.as_str(), p.port).to_socket_addrs().map_err(|_| Failed::Name)?.collect();
    let mut s = addrs.iter().find_map(|a| TcpStream::connect_timeout(a, limit).ok()).ok_or(Failed::NoAnswer)?;
    let _ = s.set_read_timeout(Some(limit));
    let _ = s.set_write_timeout(Some(limit));
    match p.kind {
        Kind::Socks5 => {
            // version 5, one way to sign in: none
            s.write_all(&[5, 1, 0]).map_err(|_| Failed::NoAnswer)?;
            let mut a = [0u8; 2];
            s.read_exact(&mut a).map_err(|_| Failed::OtherKind)?;
            match a {
                [5, 0] => Ok(()),
                [5, _] => Err(Failed::WantsPassword),
                _ => Err(Failed::OtherKind),
            }
        }
        Kind::Http => {
            s.write_all(format!("OPTIONS * HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n", p.address()).as_bytes()).map_err(|_| Failed::NoAnswer)?;
            let mut a = [0u8; 12];
            s.read_exact(&mut a).map_err(|_| Failed::OtherKind)?;
            match &a {
                b if !b.starts_with(b"HTTP/1.") => Err(Failed::OtherKind),
                b if b.ends_with(b"407") => Err(Failed::WantsPassword),
                _ => Ok(()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_addresses_pass() {
        assert_eq!(parse(Kind::Socks5, " 127.0.0.1 ", "1080").unwrap().argument(), "--proxy-server=socks5://127.0.0.1:1080");
        assert_eq!(parse(Kind::Http, "[::1]", "8080").unwrap().argument(), "--proxy-server=http://[::1]:8080");
        for h in ["", "a b", "x\" --no-sandbox", "http://x", "user@host", "-x", "a;b", "x/y"] {
            assert_eq!(parse(Kind::Http, h, "80"), Err(Bad::Host), "{h}");
        }
        for p in ["", "0", "65536", "+80", "80a"] {
            assert_eq!(parse(Kind::Http, "x", p), Err(Bad::Port), "{p}");
        }
    }

    #[test]
    fn only_browsers_that_take_it() {
        assert!(takes_proxy(r"C:\Program Files\Google\Chrome\Application\Chrome.exe"));
        assert!(!takes_proxy(r"C:\Program Files\Mozilla Firefox\firefox.exe"));
        assert!(!takes_proxy(r"C:\x\notchrome.exe"));
    }

    fn answers(reply: &'static [u8]) -> Proxy {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((mut s, _)) = l.accept() {
                let mut b = [0u8; 512];
                let _ = s.read(&mut b);
                let _ = s.write_all(reply);
            }
        });
        Proxy { kind: Kind::Socks5, host: "127.0.0.1".into(), port }
    }

    #[test]
    fn the_test_asks_the_proxy_itself() {
        let t = Duration::from_secs(5);
        let http = |r| Proxy { kind: Kind::Http, ..answers(r) };
        assert_eq!(test(&answers(&[5, 0]), t), Ok(()));
        assert_eq!(test(&answers(&[5, 0xff]), t), Err(Failed::WantsPassword));
        assert_eq!(test(&answers(b"HTTP/1.1 400"), t), Err(Failed::OtherKind));
        assert_eq!(test(&http(b"HTTP/1.1 200 OK\r\n\r\n"), t), Ok(()));
        assert_eq!(test(&http(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n"), t), Err(Failed::WantsPassword));
        assert_eq!(test(&http(&[5, 0xff]), t), Err(Failed::OtherKind));
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        drop(l);
        assert_eq!(test(&Proxy { kind: Kind::Http, host: "127.0.0.1".into(), port }, t), Err(Failed::NoAnswer));
    }
}
