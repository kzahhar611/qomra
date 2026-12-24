//! The screenshot editor's document and the step recorder.
//!
//! | module | what |
//! |---|---|
//! | [`doc`] | a picture and the objects drawn on it, which stay objects: hit-testing, moving, resizing, crop, undo |
//! | [`render`] | the document to pixels. The preview and the saved picture come from the same code, and what is covered is destroyed in both |
//! | [`file`] | PNG, JPEG, PDF and the editable project |
//! | [`steps`] | a recording: its steps, their words, its folder, the review's changes |
//! | [`report`] | one guide as a web page, Word, PDF or Markdown |
//! | [`framing`] | which part of the screen a click's picture shows, and what in it is covered |
//! | `recorder` | Windows only: the mouse hook, the pictures and UI Automation |

pub mod doc;
pub mod file;
pub mod framing;
pub mod pdf;
#[cfg(windows)]
pub mod recorder;
#[cfg(not(windows))]
#[path = "recorder_none.rs"]
pub mod recorder;
pub mod render;
pub mod report;
pub mod steps;

/// Whether a text reads from the right: its first letter with a direction decides, as in every editor.
pub fn is_rtl(text: &str) -> bool {
    text.chars()
        .find_map(|c| match c as u32 {
            0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFC | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF => Some(!matches!(c, '٠'..='٩' | '۰'..='۹')),
            _ if c.is_alphabetic() => Some(false),
            _ => None,
        })
        .unwrap_or(false)
}

/// `text` for XML and HTML: the signs that mean something there are written as entities, and the control characters XML refuses go.
pub(crate) fn xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '\t' | '\n' | '\r' => out.push(c),
            c if (c as u32) < 0x20 || matches!(c as u32, 0xFFFE | 0xFFFF) => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_letter_with_a_direction_decides() {
        assert!(is_rtl("احفظ"));
        assert!(is_rtl("1. احفظ File"));
        assert!(!is_rtl("Save احفظ"));
        assert!(!is_rtl("123"));
        assert!(!is_rtl(""));
    }

    #[test]
    fn xml_has_no_live_signs_and_no_control_characters() {
        assert_eq!(xml("<a href='x'>&\u{1}\n"), "&lt;a href=&#39;x&#39;&gt;&amp;\n");
    }
}
