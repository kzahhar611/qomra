//! The server's answers. Whatever they hold is checked before it is shown, and an answer that is not one of ours means "not sent".

use serde_json::Value;

/// More than any answer has.
pub const MAX_BODY: u64 = 16 << 10;
const MAX_REASON: usize = 600;

/// Why it did not work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// No answer at all.
    Offline,
    /// Too many from here; how many minutes to wait, when the server says.
    Wait(Option<u32>),
    /// The server does not take this text.
    Refused,
    /// The server is not there, or answers something else.
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Received,
    Reviewing,
    Working,
    Released,
    Declined,
}

/// Where a request stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub number: String,
    pub status: Status,
    /// The version it came out in.
    pub version: Option<String>,
    /// Why it will not be done.
    pub reason: Option<String>,
}

fn trouble(status: u16, retry_after: Option<&str>) -> Trouble {
    match status {
        429 => Trouble::Wait(retry_after.and_then(|s| s.trim().parse::<u32>().ok()).map(|s| s.div_ceil(60).clamp(1, 24 * 60))),
        400 | 413 | 422 => Trouble::Refused,
        _ => Trouble::Down,
    }
}

/// A number as the server writes it.
fn numbered(v: &Value) -> Option<String> {
    let n = v.get("number")?.as_str()?;
    let digits = n.strip_prefix("Q-")?;
    ((1..=10).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit())).then(|| n.to_string())
}

/// The answer to `POST /requests`: the request's number.
pub fn sent(status: u16, retry_after: Option<&str>, body: &[u8]) -> Result<String, Trouble> {
    if !matches!(status, 200 | 201) {
        return Err(trouble(status, retry_after));
    }
    serde_json::from_slice(body).ok().as_ref().and_then(numbered).ok_or(Trouble::Down)
}

/// One line without what could change how the text around it is read.
fn line(text: &str, max: usize) -> Option<String> {
    let out: String = text
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control() && !matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}'))
        .take(max)
        .collect();
    let out = out.trim();
    (!out.is_empty()).then(|| out.to_string())
}

/// The answer to `GET /requests/{number}`. `Ok(None)`: there is no such request.
pub fn status(asked: &str, status: u16, retry_after: Option<&str>, body: &[u8]) -> Result<Option<Answer>, Trouble> {
    let v: Option<Value> = serde_json::from_slice(body).ok();
    if status == 404 {
        // (a page that is not there answers 404 too: only our own "not found" is about the number)
        let ours = v.as_ref().and_then(|v| v.pointer("/error/code")).and_then(Value::as_str) == Some("not_found");
        return if ours { Ok(None) } else { Err(Trouble::Down) };
    }
    if status != 200 {
        return Err(trouble(status, retry_after));
    }
    let v = v.ok_or(Trouble::Down)?;
    let number = numbered(&v).filter(|n| n == asked).ok_or(Trouble::Down)?;
    let status = match v.get("status").and_then(Value::as_str) {
        Some("received") => Status::Received,
        Some("reviewing") => Status::Reviewing,
        Some("working") => Status::Working,
        Some("released") => Status::Released,
        Some("declined") => Status::Declined,
        _ => return Err(Trouble::Down),
    };
    let text = |key: &str| v.get(key).and_then(Value::as_str);
    let version = text("version").filter(|t| (1..=32).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+')));
    Ok(Some(Answer {
        number,
        status,
        version: version.filter(|_| status == Status::Released).map(str::to_string),
        reason: text("reason").filter(|_| status == Status::Declined).and_then(|t| line(t, MAX_REASON)),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sent_request_has_a_number() {
        for code in [200, 201] {
            assert_eq!(sent(code, None, br#"{"number":"Q-1042"}"#), Ok("Q-1042".into()));
        }
        for body in [&b""[..], b"<html>", b"{}", br#"{"number":1042}"#, br#"{"number":"Q-"}"#, br#"{"number":"Q-1<b>"}"#, br#"{"number":"Q-12345678901"}"#] {
            assert_eq!(sent(201, None, body), Err(Trouble::Down));
        }
    }

    #[test]
    fn every_error_is_a_trouble_of_ours() {
        assert_eq!(sent(429, Some("61"), b""), Err(Trouble::Wait(Some(2))));
        assert_eq!(sent(429, Some("4294967295"), b""), Err(Trouble::Wait(Some(1440))));
        assert_eq!(sent(429, Some("Wed, 21 Oct 2026"), b""), Err(Trouble::Wait(None)));
        assert_eq!(sent(400, None, b""), Err(Trouble::Refused));
        assert_eq!(sent(413, None, b""), Err(Trouble::Refused));
        // the server that is not there yet, a redirect, and a failure
        for code in [301, 404, 500, 503] {
            assert_eq!(sent(code, None, br#"{"number":"Q-1"}"#), Err(Trouble::Down));
        }
    }

    fn at(body: &str) -> Result<Option<Answer>, Trouble> {
        status("Q-7", 200, None, body.as_bytes())
    }

    #[test]
    fn every_status_is_read() {
        for (word, s) in [("received", Status::Received), ("reviewing", Status::Reviewing), ("working", Status::Working)] {
            let a = at(&format!(r#"{{"number":"Q-7","status":"{word}","version":"1.2.0","reason":"no","updated":"x"}}"#)).unwrap().unwrap();
            assert_eq!(a, Answer { number: "Q-7".into(), status: s, version: None, reason: None }, "a version and a reason belong to other states");
        }
        let a = at(r#"{"number":"Q-7","status":"released","version":"1.2.0","reason":null}"#).unwrap().unwrap();
        assert_eq!((a.status, a.version.as_deref()), (Status::Released, Some("1.2.0")));
        let a = at(r#"{"number":"Q-7","status":"declined","version":null,"reason":" It is\nWindows' own \u202E"}"#).unwrap().unwrap();
        assert_eq!((a.status, a.reason.as_deref()), (Status::Declined, Some("It is Windows' own")));
    }

    #[test]
    fn a_strange_status_is_not_shown() {
        assert_eq!(at(r#"{"number":"Q-8","status":"working"}"#), Err(Trouble::Down), "another request's");
        assert_eq!(at(r#"{"number":"Q-7","status":"<b>"}"#), Err(Trouble::Down));
        assert_eq!(at("[]"), Err(Trouble::Down));
        let a = at(r#"{"number":"Q-7","status":"released","version":"1.0 <script>"}"#).unwrap().unwrap();
        assert_eq!(a.version, None);
        let long = format!(r#"{{"number":"Q-7","status":"declined","reason":"{}"}}"#, "س".repeat(5000));
        assert_eq!(at(&long).unwrap().unwrap().reason.unwrap().chars().count(), MAX_REASON);
    }

    #[test]
    fn no_such_number_is_the_servers_word_only() {
        assert_eq!(status("Q-7", 404, None, br#"{"error":{"code":"not_found","message":"x"}}"#), Ok(None));
        assert_eq!(status("Q-7", 404, None, b"<html>404</html>"), Err(Trouble::Down));
        assert_eq!(status("Q-7", 429, Some("30"), b""), Err(Trouble::Wait(Some(1))));
    }
}
