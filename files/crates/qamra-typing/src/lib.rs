//! Turning text typed with the wrong keyboard layout into the right one (M17).
//!
//! * [`layout`]: which key gives which characters, and the same keys in another layout. Pure.
//! * [`settings`]: the user's choices and their file. Off until the user turns it on.
//! * [`flow`]: one press of the shortcut, step by step, against a small trait. Pure, so that "the clipboard is put back" and the
//!   refusals are tested without a screen.
//! * [`engine`]: the shortcuts and the real steps on Windows.
//!
//! The text the user selected is never written to a file, never logged and never leaves the PC. The last one is kept in memory for
//! a short while, for Undo.

pub mod engine;
pub mod flow;
#[cfg_attr(not(windows), allow(dead_code))]
mod keep;
pub mod layout;
pub mod settings;
#[cfg(windows)]
mod win;

/// One press on the window in front, for `tests/selfcheck.rs`.
#[cfg(windows)]
pub use win::press_once as windows_press_once;

#[cfg(test)]
mod scans {
    /// The rule above, held by a test: no log call of this crate formats anything but plain facts.
    #[test]
    fn no_log_call_names_the_text() {
        for (name, src) in [
            ("engine.rs", include_str!("engine.rs")),
            ("flow.rs", include_str!("flow.rs")),
            ("keep.rs", include_str!("keep.rs")),
            ("layout.rs", include_str!("layout.rs")),
            ("settings.rs", include_str!("settings.rs")),
            ("win.rs", include_str!("win.rs")),
            ("win/clip.rs", include_str!("win/clip.rs")),
        ] {
            for line in src.lines().filter(|l| l.contains("log::") && !l.trim_start().starts_with("//") && !l.contains("contains(")) {
                for banned in ["text", "original", "converted", "selection", "offer"] {
                    assert!(!line.contains(banned), "{name}: a log call names `{banned}`: {line}");
                }
            }
        }
    }
}
