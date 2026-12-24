//! Qomra's own pages and the language of their texts.
//!
//! The pages Qomra adds are opened as places (`Location::Qomra`), so they get tabs, Back and Forward and a saved session like the
//! others. Their texts are written where they are used, in Arabic and English ([`tr`]): every other language gets the English one.

pub mod setup;
pub mod text;

use std::sync::atomic::{AtomicBool, Ordering};

static ARABIC: AtomicBool = AtomicBool::new(false);

/// Set by the app with the interface's language.
pub fn set_arabic(on: bool) {
    ARABIC.store(on, Ordering::Relaxed);
}

pub fn arabic() -> bool {
    ARABIC.load(Ordering::Relaxed)
}

/// The Arabic text when the interface is in Arabic, or the English one.
pub fn tr(ar: &'static str, en: &'static str) -> &'static str {
    if arabic() { ar } else { en }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    /// The assistant (SC-80 to SC-83).
    Assistant,
    /// Installed apps: their files, removal and limits (SC-75 to SC-79).
    Apps,
    /// Space cleaning (SC-42).
    Cleaning,
    /// What holds a file, and freeing it (SC-50).
    Unlock,
    /// Pictures of the screen and their editor (SC-70, SC-71).
    Editor,
    /// The step recorder, its review and its report (SC-72 to SC-74).
    Steps,
    /// Text typed with the wrong keyboard language (SC-95).
    Typing,
    /// Icon packs and company themes (SC-91, SC-07).
    Look,
    /// An idea, a problem or a question for Qomra's makers (SC-97).
    Feedback,
    /// Buy me a coffee (SC-98).
    Support,
}

impl Page {
    pub const ALL: [Page; 10] = [Page::Assistant, Page::Apps, Page::Cleaning, Page::Unlock, Page::Editor, Page::Steps, Page::Typing, Page::Look, Page::Feedback, Page::Support];

    /// The name a saved session keeps. Never change one.
    pub fn id(self) -> &'static str {
        match self {
            Page::Assistant => "assistant",
            Page::Apps => "apps",
            Page::Cleaning => "cleaning",
            Page::Unlock => "unlock",
            Page::Editor => "editor",
            Page::Steps => "steps",
            Page::Typing => "typing",
            Page::Look => "look",
            Page::Feedback => "feedback",
            Page::Support => "support",
        }
    }

    pub fn from_id(id: &str) -> Option<Page> {
        Page::ALL.into_iter().find(|p| p.id() == id)
    }

    pub fn title(self) -> &'static str {
        match self {
            Page::Assistant => tr("المساعد", "Assistant"),
            Page::Apps => tr("البرامج", "Apps"),
            Page::Cleaning => tr("تنظيف المساحة", "Free up space"),
            Page::Unlock => tr("فك ملف مقفول", "Unlock a file"),
            Page::Editor => tr("محرر اللقطات", "Screenshot editor"),
            Page::Steps => tr("تسجيل الخطوات", "Step recorder"),
            Page::Typing => tr("تصحيح لغة الكتابة", "Typing language fix"),
            Page::Look => tr("الأيقونات والثيمات", "Icons and themes"),
            Page::Feedback => tr("ابعت فكرة أو مشكلة", "Send an idea or a problem"),
            Page::Support => tr("اعزمني على قهوة", "Buy me a coffee"),
        }
    }

    /// A page that belongs to "About Qomra" in Settings, not to the tools.
    pub fn of_about(self) -> bool {
        matches!(self, Page::Feedback | Page::Support)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_page_comes_back() {
        for p in Page::ALL {
            assert_eq!(Page::from_id(p.id()), Some(p));
        }
        assert_eq!(Page::from_id("gone"), None);
    }
}
