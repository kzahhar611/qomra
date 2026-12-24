//! What is remembered between starts: when GitHub was last asked, what was put off, what was skipped.

use std::path::Path;

use serde::{Deserialize, Serialize};

const DAY: i64 = 24 * 3600 * 1000;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    /// When GitHub was last asked, also when it did not answer: a day passes before the next question nobody asked for.
    pub asked_ms: i64,
    /// When it last answered.
    pub answered_ms: i64,
    /// Never told about again.
    pub skipped: Option<String>,
    /// Not told about before this time.
    pub later_version: Option<String>,
    pub later_until_ms: i64,
}

impl Memory {
    pub fn load(file: &Path) -> Memory {
        std::fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn store(&self, file: &Path) -> std::io::Result<()> {
        if let Some(d) = file.parent() {
            std::fs::create_dir_all(d)?;
        }
        let new = file.with_extension("json.new");
        std::fs::write(&new, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(new, file)
    }

    /// Whether the daily question may be asked now. (A clock set back does not stop it for good.)
    pub fn due(&self, now: i64) -> bool {
        now >= self.asked_ms + DAY || now < self.asked_ms
    }

    /// Whether the notice may show itself for this version. Settings shows it either way.
    pub fn may_tell(&self, version: &str, now: i64) -> bool {
        let put_off = self.later_version.as_deref() == Some(version) && now < self.later_until_ms && self.later_until_ms - now <= DAY;
        self.skipped.as_deref() != Some(version) && !put_off
    }

    pub fn skip(&mut self, version: &str) {
        self.skipped = Some(version.to_string());
    }

    /// The next day tells again.
    pub fn later(&mut self, version: &str, now: i64) {
        self.later_version = Some(version.to_string());
        self.later_until_ms = now + DAY;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn once_a_day() {
        let mut m = Memory::default();
        let now = 1_000 * DAY;
        assert!(m.due(now));
        m.asked_ms = now;
        assert!(!m.due(now + 1) && !m.due(now + DAY - 1));
        assert!(m.due(now + DAY) && m.due(now - 5));
    }

    #[test]
    fn later_is_a_day_and_skip_is_for_good() {
        let mut m = Memory::default();
        let now = 1_000 * DAY;
        assert!(m.may_tell("1.2", now));
        m.later("1.2", now);
        assert!(!m.may_tell("1.2", now + DAY - 1) && m.may_tell("1.2", now + DAY));
        assert!(m.may_tell("1.3", now), "another version was not put off");
        m.skip("1.2");
        assert!(!m.may_tell("1.2", now + 400 * DAY) && m.may_tell("1.3", now + 400 * DAY));
    }

    #[test]
    fn it_comes_back_from_the_disk() {
        let d = std::env::temp_dir().join(format!("qamra-update-{}", std::process::id()));
        let f = d.join("qamra-update.json");
        let m = Memory { asked_ms: 5, skipped: Some("1.2".into()), ..Default::default() };
        m.store(&f).unwrap();
        assert_eq!(Memory::load(&f), m);
        std::fs::write(&f, "no").unwrap();
        assert_eq!(Memory::load(&f), Memory::default());
        std::fs::remove_dir_all(d).unwrap();
    }
}
