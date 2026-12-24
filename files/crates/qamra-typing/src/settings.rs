//! The user's choices, in a small file of their own beside the program's settings.

use std::path::Path;

use serde::{Deserialize, Serialize};

pub const DEFAULT_KEYS: &str = "ctrl-alt-space";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanguageKeys {
    /// The layout the text is turned into ([`crate::layout::Layout::id`]).
    pub layout: u32,
    pub keys: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Excluded {
    pub name: String,
    /// The program's file name, lower case ("photoshop.exe").
    pub exe: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Off until the user turns it on.
    pub enabled: bool,
    /// The program in front types in the fixed text's language afterwards.
    pub switch_keyboard: bool,
    /// A shortcut per language instead of one that goes both ways.
    pub per_language: bool,
    pub keys: String,
    /// The two layouts of the one shortcut; `None` picks them from the installed ones ([`Settings::pair`]).
    pub pair: Option<(u32, u32)>,
    pub languages: Vec<LanguageKeys>,
    pub excluded: Vec<Excluded>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { enabled: false, switch_keyboard: true, per_language: false, keys: DEFAULT_KEYS.into(), pair: None, languages: Vec::new(), excluded: Vec::new() }
    }
}

/// What a press of a shortcut asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Between the pair, whichever way the text needs.
    Swap,
    /// Into this layout.
    Into(u32),
}

impl Settings {
    /// The file's settings; a missing or unreadable file gives the defaults (which are off).
    pub fn load(path: &Path) -> Settings {
        std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    /// Written beside the file and moved over it: a crash leaves the old one.
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.new");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// The two layouts of the one shortcut among the installed `(id, language)`: the user's choice while both are still installed,
    /// else Arabic and the first other language, else the first two.
    pub fn pair(&self, installed: &[(u32, u16)]) -> Option<(u32, u32)> {
        let has = |id: u32| installed.iter().any(|(i, _)| *i == id);
        if let Some((a, b)) = self.pair.filter(|(a, b)| a != b && has(*a) && has(*b)) {
            return Some((a, b));
        }
        let arabic = |lang: u16| lang & 0x3FF == 0x01;
        let first = installed.iter().find(|(_, l)| arabic(*l)).or(installed.first())?;
        let second = installed.iter().find(|(id, l)| *id != first.0 && arabic(*l) != arabic(first.1)).or_else(|| installed.iter().find(|(id, _)| *id != first.0))?;
        Some((first.0, second.0))
    }

    /// The shortcuts to hold, in the order the page shows them.
    pub fn shortcuts(&self) -> Vec<(String, Action)> {
        if !self.enabled {
            Vec::new()
        } else if self.per_language {
            self.languages.iter().filter(|l| !l.keys.is_empty()).map(|l| (l.keys.clone(), Action::Into(l.layout))).collect()
        } else {
            vec![(self.keys.clone(), Action::Swap)]
        }
    }

    pub fn is_excluded(&self, exe: &str) -> bool {
        self.excluded.iter().any(|e| e.exe.eq_ignore_ascii_case(exe))
    }

    /// Adds a program by its file name; false when it is there already.
    pub fn exclude(&mut self, name: &str, exe: &str) -> bool {
        if exe.trim().is_empty() || self.is_excluded(exe) {
            return false;
        }
        self.excluded.push(Excluded { name: name.trim().to_string(), exe: exe.to_lowercase() });
        true
    }

    /// Suggested keys for a language that gets a shortcut of its own, by its language's first letters: Ctrl+Alt+A for Arabic,
    /// Ctrl+Alt+E for English. Never one that another language here has.
    pub fn suggest_keys(&self, iso: &str) -> String {
        let taken = |k: &str| self.languages.iter().any(|l| l.keys == k);
        iso.chars()
            .filter(char::is_ascii_alphabetic)
            .map(|c| c.to_ascii_lowercase())
            .chain('1'..='9')
            .map(|c| format!("ctrl-alt-{c}"))
            .find(|k| !taken(k))
            .unwrap_or_default()
    }

    /// The other language here that already has these keys.
    pub fn same_keys(&self, layout: u32) -> Option<u32> {
        let mine = &self.languages.iter().find(|l| l.layout == layout)?.keys;
        self.languages.iter().find(|l| l.layout != layout && l.keys == *mine && !mine.is_empty()).map(|l| l.layout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_off_until_the_user_turns_it_on() {
        let s = Settings::default();
        assert!(!s.enabled);
        assert!(s.shortcuts().is_empty(), "no shortcut is held");
        let on = Settings { enabled: true, ..s };
        assert_eq!(on.shortcuts(), [(DEFAULT_KEYS.to_string(), Action::Swap)]);
    }

    #[test]
    fn the_pair_follows_what_is_installed() {
        let s = Settings::default();
        assert_eq!(s.pair(&[(1, 0x0409), (2, 0x0C01), (3, 0x0407)]), Some((2, 1)), "Arabic (Egypt) and the first other language");
        assert_eq!(s.pair(&[(1, 0x0409), (3, 0x0407)]), Some((1, 3)));
        assert_eq!(s.pair(&[(1, 0x0409)]), None, "one keyboard language: nothing to fix with");
        assert_eq!(s.pair(&[]), None);
        let chosen = Settings { pair: Some((3, 1)), ..s };
        assert_eq!(chosen.pair(&[(1, 0x0409), (2, 0x0401), (3, 0x0407)]), Some((3, 1)));
        assert_eq!(chosen.pair(&[(1, 0x0409), (2, 0x0401)]), Some((2, 1)), "a layout that was removed");
    }

    #[test]
    fn a_program_is_excluded_by_its_file_name() {
        let mut s = Settings::default();
        assert!(s.exclude("Design", "Photoshop.exe"));
        assert!(!s.exclude("Again", "PHOTOSHOP.EXE"));
        assert!(!s.exclude("x", " "));
        assert!(s.is_excluded("photoshop.EXE"));
        assert!(!s.is_excluded("photo.exe"));
    }

    #[test]
    fn suggested_keys_do_not_repeat() {
        let mut s = Settings { enabled: true, per_language: true, ..Default::default() };
        for (id, iso) in [(1, "ara"), (2, "eng"), (3, "ara")] {
            let keys = s.suggest_keys(iso);
            s.languages.push(LanguageKeys { layout: id, keys });
        }
        assert_eq!(s.languages.iter().map(|l| l.keys.as_str()).collect::<Vec<_>>(), ["ctrl-alt-a", "ctrl-alt-e", "ctrl-alt-r"]);
        assert_eq!(s.same_keys(1), None);
        s.languages[2].keys = "ctrl-alt-a".into();
        assert_eq!(s.same_keys(1), Some(3));
        assert_eq!(s.shortcuts().len(), 3);
    }

    #[test]
    fn the_file_comes_back_and_a_damaged_one_is_the_defaults() {
        let dir = std::env::temp_dir().join(format!("qamra-typing-{}", std::process::id()));
        let file = dir.join("typing.json");
        let mut s = Settings { enabled: true, pair: Some((1, 2)), ..Default::default() };
        s.exclude("A", "a.exe");
        s.save(&file).unwrap();
        assert_eq!(Settings::load(&file), s);
        std::fs::write(&file, b"{ not json").unwrap();
        assert_eq!(Settings::load(&file), Settings::default());
        std::fs::write(&file, b"{\"enabled\":true}").unwrap();
        assert!(Settings::load(&file).switch_keyboard, "what the file does not name has its default");
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(Settings::load(&file), Settings::default());
    }
}
