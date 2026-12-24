//! The searches the user saved: where, and the whole search text with its filters.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Saved {
    /// Empty: every drive.
    pub root: PathBuf,
    pub query: String,
}

const MOST: usize = 200;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Searches {
    #[serde(default)]
    pub list: Vec<Saved>,
}

impl Searches {
    /// A file that is missing or can't be read gives an empty list.
    pub fn load(file: &Path) -> Searches {
        std::fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    /// Written beside the file first, so that a full disk never leaves half a list.
    pub fn store(&self, file: &Path) -> std::io::Result<()> {
        if let Some(d) = file.parent() {
            std::fs::create_dir_all(d)?;
        }
        let new = file.with_extension("json.new");
        std::fs::write(&new, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(new, file)
    }

    pub fn has(&self, s: &Saved) -> bool {
        self.list.contains(s)
    }

    /// The newest stands first; a search saved again moves there.
    pub fn add(&mut self, s: Saved) {
        self.list.retain(|x| *x != s);
        self.list.insert(0, s);
        self.list.truncate(MOST);
    }

    pub fn remove(&mut self, s: &Saved) {
        self.list.retain(|x| x != s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_kept_and_removed() {
        let d = std::env::temp_dir().join(format!("qamra-saved-{}", std::process::id()));
        let f = d.join("x/qamra-searches.json");
        assert_eq!(Searches::load(&f), Searches::default());
        let one = |q: &str| Saved { root: "C:\\Work".into(), query: q.into() };
        let mut s = Searches::default();
        s.add(one("inside: المبيعات"));
        s.add(one("report"));
        s.add(one("inside: المبيعات"));
        assert_eq!(s.list, [one("inside: المبيعات"), one("report")]);
        s.store(&f).unwrap();
        s.store(&f).unwrap();
        let mut back = Searches::load(&f);
        assert_eq!(back, s);
        back.remove(&one("report"));
        assert!(!back.has(&one("report")) && back.has(&one("inside: المبيعات")));
        std::fs::write(&f, b"{ broken").unwrap();
        assert_eq!(Searches::load(&f), Searches::default());
        std::fs::remove_dir_all(d).unwrap();
    }
}
