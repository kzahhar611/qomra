//! The two calls to Qomra's server. Blocking: off the interface thread. No error is logged: it could name the request.

use std::io::Read as _;

use qamra_support::{Answer, Trouble, answer, request};

const API: &str = "https://qomraos.app/api/v1";

/// `QAMRA_FAKE_REQUESTS` in a test copy: every state of the page without a server. `sent`, `offline`, `limit` and `down` are what
/// Send ends in, and `slow` never ends. The numbers Q-1 to Q-5 have the five states, and there is no other number.
fn fake() -> Option<String> {
    std::env::var_os("RUSTYFILES_CONFIG_DIR")?;
    std::env::var("QAMRA_FAKE_REQUESTS").ok()
}

/// What an answer is made of: its status, `Retry-After` and body.
type Raw = (u16, Option<String>, Vec<u8>);

fn fake_send(how: &str) -> Result<Raw, Trouble> {
    std::thread::sleep(std::time::Duration::from_millis(if how == "slow" { 120_000 } else { 1200 }));
    match how {
        "sent" => Ok((201, None, br#"{"number":"Q-1042"}"#.to_vec())),
        "limit" => Ok((429, Some("1500".into()), Vec::new())),
        "down" => Ok((503, None, Vec::new())),
        _ => Err(Trouble::Offline),
    }
}

fn fake_status(number: &str) -> Raw {
    let (status, more) = match number {
        "Q-1" => ("received", r#""version":null"#),
        "Q-2" => ("reviewing", r#""version":null"#),
        "Q-3" => ("working", r#""version":null"#),
        "Q-4" => ("released", r#""version":"1.2.0""#),
        "Q-5" => ("declined", r#""reason":"Windows does not allow it.""#),
        _ => return (404, None, br#"{"error":{"code":"not_found","message":""}}"#.to_vec()),
    };
    (200, None, format!(r#"{{"number":"{number}","status":"{status}",{more}}}"#).into_bytes())
}

fn read(answer: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<Raw, Trouble> {
    let r = answer.map_err(|_| Trouble::Offline)?;
    let status = r.status().as_u16();
    let wait = r.headers().get("retry-after").and_then(|v| v.to_str().ok()).map(str::to_string);
    let mut body = Vec::new();
    r.into_body().into_reader().take(answer::MAX_BODY).read_to_end(&mut body).map_err(|_| Trouble::Offline)?;
    Ok((status, wait, body))
}

pub fn new_key() -> Result<String, Trouble> {
    qamra_assistant::gate::secret().ok().as_deref().and_then(request::uuid).ok_or(Trouble::Down)
}

/// Sends a request and gives its number.
pub fn send(body: String, key: &str) -> Result<String, Trouble> {
    let (status, wait, body) = match fake() {
        Some(how) => fake_send(&how)?,
        None => read(
            crate::addons::agent_for_requests()
                .post(format!("{API}/requests"))
                .header("User-Agent", "Qomra")
                .header("Accept", "application/json")
                .header("Content-Type", "application/json")
                .header("Idempotency-Key", key)
                .send(body),
        )?,
    };
    answer::sent(status, wait.as_deref(), &body)
}

/// Where the request `number` stands (`qamra_support::request::number` made it: a letter, a dash and digits). `None`: there is none.
pub fn status(number: &str) -> Result<Option<Answer>, Trouble> {
    let (status, wait, body) = match fake() {
        Some(_) => fake_status(number),
        None => read(crate::addons::agent_for_requests().get(format!("{API}/requests/{number}")).header("User-Agent", "Qomra").header("Accept", "application/json").call())?,
    };
    answer::status(number, status, wait.as_deref(), &body)
}
