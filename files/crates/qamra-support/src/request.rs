//! What was written, and what of it is sent.

/// The longest text the server takes.
pub const MAX_TEXT: usize = 4000;
const MAX_EMAIL: usize = 254;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Idea,
    Problem,
    Question,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Idea, Kind::Problem, Kind::Question];

    fn word(self) -> &'static str {
        match self {
            Kind::Idea => "idea",
            Kind::Problem => "problem",
            Kind::Question => "question",
        }
    }
}

/// Why nothing was sent: what is written cannot be a request yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Empty,
    TooLong,
    Email,
}

/// A request ready to be sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    kind: Kind,
    text: String,
    email: Option<String>,
    /// The line about the PC with the program's version, both only when the user left them in.
    pc: Option<(String, String)>,
    arabic: bool,
}

/// Lines end with "\n", and no other control character stays.
fn clean(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    text.chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect::<String>().trim().to_string()
}

fn is_email(e: &str) -> bool {
    let Some((name, host)) = e.split_once('@') else { return false };
    e.len() <= MAX_EMAIL
        && !e.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | ',' | ';' | '"'))
        && !name.is_empty()
        && !host.contains('@')
        && host.contains('.')
        && host.split('.').all(|part| !part.is_empty())
}

impl Draft {
    /// `pc`: the line about the PC and the program's version. Only a problem carries them.
    pub fn new(kind: Kind, text: &str, email: &str, pc: Option<(String, String)>, arabic: bool) -> Result<Draft, Refusal> {
        let (text, email) = (clean(text), email.trim());
        if text.is_empty() {
            return Err(Refusal::Empty);
        }
        // (counted as the server's language counts them, where an emoji is two)
        if text.encode_utf16().count() > MAX_TEXT {
            return Err(Refusal::TooLong);
        }
        if !email.is_empty() && !is_email(email) {
            return Err(Refusal::Email);
        }
        Ok(Draft { kind, text, email: (!email.is_empty()).then(|| email.to_string()), pc: pc.filter(|_| kind == Kind::Problem), arabic })
    }

    /// The body of `POST /requests`. What the user left out is not in it at all.
    pub fn json(&self) -> String {
        let mut v = serde_json::json!({
            "kind": self.kind.word(),
            "text": self.text,
            "lang": if self.arabic { "ar" } else { "en" },
            "from": "app",
        });
        if let Some(e) = &self.email {
            v["email"] = e.as_str().into();
        }
        if let Some((line, version)) = &self.pc {
            v["pc"] = line.as_str().into();
            v["app"] = version.as_str().into();
        }
        v.to_string()
    }
}

/// Which key a request goes with: the same one however often the same request is tried, so that the server makes one of it.
#[derive(Default)]
pub struct Outbox(Option<(Draft, String)>);

impl Outbox {
    /// The key of `draft`; `new` makes one when this is not the request that was tried last.
    pub fn key<E>(&mut self, draft: &Draft, new: impl FnOnce() -> Result<String, E>) -> Result<String, E> {
        if let Some((last, key)) = &self.0
            && last == draft
        {
            return Ok(key.clone());
        }
        let key = new()?;
        self.0 = Some((draft.clone(), key.clone()));
        Ok(key)
    }

    /// The request arrived: the same words written again are a request of their own.
    pub fn arrived(&mut self) {
        self.0 = None;
    }
}

/// A version 4 UUID out of random bytes written as hexadecimal digits. `None` when there are too few.
pub fn uuid(random_hex: &str) -> Option<String> {
    let mut d: Vec<char> = random_hex.chars().take(32).filter(char::is_ascii_hexdigit).map(|c| c.to_ascii_lowercase()).collect();
    if d.len() < 32 {
        return None;
    }
    d[12] = '4';
    d[16] = char::from_digit(8 | (d[16].to_digit(16)? & 3), 16)?;
    let s: String = d.into_iter().collect();
    Some(format!("{}-{}-{}-{}-{}", &s[..8], &s[8..12], &s[12..16], &s[16..20], &s[20..]))
}

/// "Q-1042" out of what was typed: with or without the letter, in either kind of digits. `None` when it is no request's number.
pub fn number(typed: &str) -> Option<String> {
    let plain: String = typed
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '\u{200E}' | '\u{200F}'))
        .map(|c| match c {
            '٠'..='٩' => char::from(b'0' + (c as u32 - '٠' as u32) as u8),
            '۰'..='۹' => char::from(b'0' + (c as u32 - '۰' as u32) as u8),
            c => c,
        })
        .collect();
    let digits = plain.strip_prefix(['Q', 'q']).unwrap_or(&plain);
    let digits = digits.strip_prefix('-').unwrap_or(digits);
    ((1..=10).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit())).then(|| format!("Q-{digits}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pc() -> Option<(String, String)> {
        Some(("Qomra 1.0.0 · Windows 11".into(), "1.0.0".into()))
    }

    fn body(d: &Draft) -> serde_json::Value {
        serde_json::from_str(&d.json()).unwrap()
    }

    #[test]
    fn nothing_written_is_refused() {
        assert_eq!(Draft::new(Kind::Idea, " \r\n\t ", "", None, true), Err(Refusal::Empty));
        assert_eq!(Draft::new(Kind::Idea, "\u{0}\u{7}", "", None, true), Err(Refusal::Empty));
    }

    #[test]
    fn a_text_ends_at_four_thousand() {
        assert!(Draft::new(Kind::Idea, &"ف".repeat(MAX_TEXT), "", None, true).is_ok());
        assert_eq!(Draft::new(Kind::Idea, &"ف".repeat(MAX_TEXT + 1), "", None, true), Err(Refusal::TooLong));
        assert_eq!(Draft::new(Kind::Idea, &"😀".repeat(MAX_TEXT / 2 + 1), "", None, true), Err(Refusal::TooLong));
    }

    #[test]
    fn an_email_is_optional_but_must_be_one() {
        for ok in ["", "  ", "a@b.co", " name.last+x@mail.example.com "] {
            assert!(Draft::new(Kind::Idea, "x", ok, None, true).is_ok(), "{ok}");
        }
        for bad in ["a", "a@b", "@b.co", "a@.co", "a@b.", "a@b@c.co", "a b@c.co", "a@b.co\nBcc: x@y.z", "<a@b.co>"] {
            assert_eq!(Draft::new(Kind::Idea, "x", bad, None, true), Err(Refusal::Email), "{bad}");
        }
    }

    #[test]
    fn only_what_the_user_saw_is_in_the_body() {
        let d = Draft::new(Kind::Idea, " one\r\ntwo\u{0} ", "", pc(), true).unwrap();
        assert_eq!(body(&d), serde_json::json!({ "kind": "idea", "text": "one\ntwo", "lang": "ar", "from": "app" }), "an idea has nothing of the PC");
        let d = Draft::new(Kind::Problem, "x", "a@b.co", pc(), false).unwrap();
        assert_eq!(
            body(&d),
            serde_json::json!({ "kind": "problem", "text": "x", "email": "a@b.co", "pc": "Qomra 1.0.0 · Windows 11", "app": "1.0.0", "lang": "en", "from": "app" })
        );
        let d = Draft::new(Kind::Problem, "x", "", None, false).unwrap();
        assert!(body(&d).get("pc").is_none() && body(&d).get("app").is_none());
    }

    #[test]
    fn a_retry_keeps_its_key_and_another_request_gets_another() {
        let mut n = 0;
        let mut made = || {
            n += 1;
            Ok::<_, ()>(format!("k{n}"))
        };
        let (a, b) = (Draft::new(Kind::Idea, "a", "", None, true).unwrap(), Draft::new(Kind::Idea, "b", "", None, true).unwrap());
        let mut out = Outbox::default();
        assert_eq!(out.key(&a, &mut made).unwrap(), "k1");
        assert_eq!(out.key(&a, &mut made).unwrap(), "k1");
        assert_eq!(out.key(&b, &mut made).unwrap(), "k2", "the text changed");
        out.arrived();
        assert_eq!(out.key(&b, &mut made).unwrap(), "k3", "sent before, written again");
    }

    #[test]
    fn a_key_is_a_uuid() {
        assert_eq!(uuid(&"f".repeat(64)).unwrap(), "ffffffff-ffff-4fff-bfff-ffffffffffff");
        assert_eq!(uuid(&"0".repeat(32)).unwrap(), "00000000-0000-4000-8000-000000000000");
        assert_eq!(uuid("abc"), None);
    }

    #[test]
    fn a_number_is_read_however_it_is_typed() {
        for t in ["Q-1042", " q-1042 ", "Q1042", "1042", "١٠٤٢", "Q-۱۰۴۲", "\u{200F}Q - 1042"] {
            assert_eq!(number(t).as_deref(), Some("Q-1042"), "{t}");
        }
        for t in ["", "Q-", "Q-10a", "../1", "1/2", "Q--1", "12345678901", "-"] {
            assert_eq!(number(t), None, "{t}");
        }
    }
}
