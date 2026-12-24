//! The assistant: official AI clients, tools, plans, approval and undo.
//!
//! How a request travels, and where each safety rule lives:
//!
//! 1. The user picks a provider. Qomra starts that provider's own, unmodified client ([`provider`], [`driver`]); it never sees the
//!    account's password or tokens. The client's own file and shell tools are switched off on its command line, and a client that uses
//!    one all the same is ended ([`talk`]).
//! 2. The client starts our small MCP bridge ([`bridge`]), which reaches this program through a named pipe made for this one start
//!    ([`gate`]): one connection, a one-time secret, and only from a process the client itself started.
//! 3. The model asks for tools ([`mcp`], [`tools`]). Reading tools answer within what the user ticked. Changing tools change nothing:
//!    each one becomes a step of a plan ([`plan`]).
//! 4. The user sees the real targets and approves. The approval holds the steps themselves, so a plan that changed is not approved.
//! 5. [`exec`] checks every step again right before doing it ([`paths`]), writes it to the [`journal`], and can undo it.
//!
//! A client that has a screen of its own (Claude Code with an account) is shown as it is, in a pseudoconsole ([`pty`], [`screen`],
//! [`typed`]); steps 2 to 5 are the same for it.
//!
//! [`health`] checks the PC from local rules and needs none of the above; [`upgrade`] says which part would help it most, from the
//! readings that `watch` takes.

pub mod browsers;
pub mod bridge;
pub mod driver;
pub mod exec;
pub mod gate;
pub mod health;
pub mod journal;
pub mod keys;
#[cfg(windows)]
pub mod link;
pub mod mcp;
pub mod ops;
pub mod paths;
pub mod plan;
pub mod provider;
pub mod pty;
pub mod screen;
pub mod store;
pub mod talk;
pub mod tools;
pub mod typed;
pub mod upgrade;
#[cfg(windows)]
pub mod watch;
#[cfg(windows)]
pub mod win;

use rf_core::qamra::arabic;

/// The Arabic or the English of a text that was put together (`rf_core::qamra::tr` takes fixed texts only).
pub fn say(ar: impl Into<String>, en: impl Into<String>) -> String {
    if arabic() { ar.into() } else { en.into() }
}

/// A name from the disk or from the model as it may be shown: control characters and the marks that turn text around are written out,
/// so that `gpj.exe` cannot be drawn as a picture's name and a name cannot start a line of its own.
pub fn visible(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let hidden = c.is_control() || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}' | '\u{2028}' | '\u{2029}');
        if hidden { out.push_str(&format!("<{:04X}>", c as u32)) } else { out.push(c) }
    }
    out
}

/// `text` cut to `max` characters.
pub fn short(text: &str, max: usize) -> String {
    if text.chars().count() <= max { text.to_string() } else { text.chars().take(max.saturating_sub(1)).chain(std::iter::once('…')).collect() }
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    #[test]
    fn marks_that_turn_text_around_are_written_out() {
        assert_eq!(super::visible("photo\u{202E}gpj.exe"), "photo<202E>gpj.exe");
        assert_eq!(super::visible("a\nApproved"), "a<000A>Approved");
        assert_eq!(super::visible("ملف.txt"), "ملف.txt");
    }
    #[test]
    fn long_texts_are_cut() {
        assert_eq!(super::short("abcdef", 4), "abc…");
        assert_eq!(super::short("سلام", 4), "سلام");
    }
}
