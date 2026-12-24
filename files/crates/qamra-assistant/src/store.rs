//! What the assistant remembers: its choices and the chats, on this PC only.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::paths::WinPath;
use crate::provider::{Provider, Way};
use crate::tools::Allow;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// `None`: no assistant, which is how Qomra comes.
    pub linked: Option<(Provider, Way)>,
    /// Show what will be sent before every question, not only before the first.
    pub always_preview: bool,
    pub allow: Allow,
    pub picked: Vec<WinPath>,
    /// "I am 18 or older", which Google asks for.
    pub adult: bool,
    /// Keep readings of the PC's load on this PC (one a minute, for a week), for the advice about its parts.
    pub watch: bool,
    /// Claude Code's Arabic comes in reading order (see [`crate::screen::Arabic`]).
    pub arabic_as_read: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Settings { linked: None, always_preview: true, allow: Allow::default(), picked: Vec::new(), adult: false, watch: true, arabic_as_read: false }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Who {
    User,
    Assistant,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Said {
    pub who: Who,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Chat {
    pub provider: Option<Provider>,
    /// The client's own number for it.
    pub conversation: Option<String>,
    pub said: Vec<Said>,
}

/// `<Qomra's data>/assistant`
pub struct Store {
    pub dir: PathBuf,
}

/// Written beside and then put in place: a power cut leaves the old file, not half a new one.
fn write(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    let new = file.with_extension("new");
    std::fs::write(&new, bytes)?;
    std::fs::rename(&new, file)
}

impl Store {
    pub fn under(data: &Path) -> Store {
        Store { dir: data.join("assistant") }
    }
    pub fn settings(&self) -> Settings {
        std::fs::read(self.dir.join("settings.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    pub fn save_settings(&self, s: &Settings) -> std::io::Result<()> {
        write(&self.dir.join("settings.json"), &serde_json::to_vec_pretty(s).map_err(std::io::Error::other)?)
    }
    pub fn chat(&self) -> Chat {
        std::fs::read(self.dir.join("chats").join("last.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    pub fn save_chat(&self, c: &Chat) -> std::io::Result<()> {
        write(&self.dir.join("chats").join("last.json"), &serde_json::to_vec(c).map_err(std::io::Error::other)?)
    }
    pub fn journal_file(&self) -> PathBuf {
        self.dir.join("log.jsonl")
    }
    pub fn samples(&self) -> crate::upgrade::Samples {
        crate::upgrade::Samples { file: self.dir.join("readings.jsonl") }
    }
    pub fn homes(&self) -> crate::provider::Homes {
        crate::provider::Homes::under(&self.dir)
    }

    /// The chats here and what the clients kept of them in the folders Qomra gave them. The log of what was done stays: it is what undo
    /// needs. What the provider keeps on its own servers is not ours to delete.
    pub fn delete_chats(&self) -> std::io::Result<()> {
        let h = self.homes();
        for d in [self.dir.join("chats"), h.codex.join("sessions"), h.codex.join("archived_sessions"), h.claude, h.work] {
            match std::fs::remove_dir_all(&d) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::wp;

    fn store(name: &str) -> Store {
        let d = std::env::temp_dir().join(format!("qamra-store-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        Store::under(&d)
    }

    #[test]
    fn it_comes_with_no_assistant_and_nothing_picked() {
        let s = store("new").settings();
        assert_eq!(s.linked, None);
        assert!(s.picked.is_empty() && !s.allow.files && s.always_preview);
    }

    #[test]
    fn settings_come_back_and_a_bad_path_in_the_file_opens_nothing() {
        let st = store("back");
        let s = Settings { linked: Some((Provider::Claude, Way::Key)), picked: vec![wp(r"D:\Work")], ..Settings::default() };
        st.save_settings(&s).unwrap();
        assert_eq!(st.settings(), s);
        let text = std::fs::read_to_string(st.dir.join("settings.json")).unwrap();
        std::fs::write(st.dir.join("settings.json"), text.replace(r"D:\\Work", r"D:\\Work\\..\\..")).unwrap();
        assert_eq!(st.settings(), Settings::default());
        let _ = std::fs::remove_dir_all(st.dir.parent().unwrap());
    }

    #[test]
    fn deleting_chats_keeps_the_log_and_the_settings() {
        let st = store("delete");
        st.save_settings(&Settings::default()).unwrap();
        st.save_chat(&Chat { provider: None, conversation: None, said: vec![Said { who: Who::User, text: "x".into() }] }).unwrap();
        std::fs::write(st.journal_file(), "x").unwrap();
        std::fs::create_dir_all(st.homes().codex.join("sessions")).unwrap();
        st.delete_chats().unwrap();
        assert_eq!(st.chat(), Chat::default());
        assert!(!st.homes().codex.join("sessions").exists());
        assert!(st.journal_file().exists() && st.dir.join("settings.json").exists());
        st.delete_chats().unwrap();
        let _ = std::fs::remove_dir_all(st.dir.parent().unwrap());
    }
}
