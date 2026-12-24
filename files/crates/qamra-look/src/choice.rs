//! What Qomra has put in place of the original look, and what was there before it: the way back.

use std::path::Path;

use serde::{Deserialize, Serialize};

/// The files window's settings a pack or a theme changes, as they were.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Before {
    /// The icon theme setting's name ("windows", "freedesktop", "legacy").
    pub icons: String,
    pub icon_pack: String,
    pub theme_folder: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choice {
    /// Set with the first change, gone with the way back. Applying one pack after another keeps the first: "the original" is what the
    /// user had, not our last pack.
    pub before: Option<Before>,
    /// The company theme made here: its folder's name. Kept when another look is chosen.
    pub company: Option<String>,
    pub company_name: Option<String>,
}

impl Choice {
    pub fn load(path: &Path) -> Choice {
        std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.new");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Called before a look is applied.
    pub fn remember(&mut self, now: Before) {
        self.before.get_or_insert(now);
    }

    /// The look to go back to.
    pub fn take_back(&mut self) -> Option<Before> {
        self.before.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(pack: &str) -> Before {
        Before { icons: "windows".into(), icon_pack: pack.into(), theme_folder: "qamra".into() }
    }

    #[test]
    fn the_original_is_what_was_there_before_the_first_change() {
        let mut c = Choice::default();
        assert_eq!(c.take_back(), None, "nothing was changed");
        c.remember(b(""));
        c.remember(b("Qomra Kids"));
        assert_eq!(c.take_back(), Some(b("")));
        assert_eq!(c.take_back(), None);
    }

    #[test]
    fn the_file_comes_back() {
        let dir = std::env::temp_dir().join(format!("qamra-look-choice-{}", std::process::id()));
        let file = dir.join("look.json");
        let mut c = Choice { company: Some("company-1".into()), ..Default::default() };
        c.remember(b("x"));
        c.save(&file).unwrap();
        assert_eq!(Choice::load(&file), c);
        std::fs::write(&file, "nonsense").unwrap();
        assert_eq!(Choice::load(&file), Choice::default());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
