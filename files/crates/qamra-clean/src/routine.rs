//! When the routine look is due and what it says. The look itself runs in the app.

use std::path::Path;

use rf_core::format::size;
use rf_core::qamra::tr;
use serde::{Deserialize, Serialize};

const DAY: u64 = 24 * 60 * 60 * 1000;
const EVERY: u64 = 90 * DAY;
/// What is worth a notification.
const MANY_COPIES: u64 = 1 << 30;
const LOW_FREE: u64 = 10;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Found {
    /// Milliseconds since 1970.
    pub at: u64,
    /// What the user's folder takes.
    pub home: u64,
    pub groups: u64,
    pub wasted: u64,
    pub free: u64,
    pub total: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub on: bool,
    pub last: Option<Found>,
}
impl Default for State {
    fn default() -> Self {
        Self { on: true, last: None }
    }
}

/// What is kept. A file that cannot be read counts as one that looked just now, so that a damaged file never means a look at every start.
pub fn read_from(f: &Path) -> State {
    match std::fs::read(f) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => State::default(),
        Err(_) => State { on: false, last: None },
        Ok(b) => serde_json::from_slice(&b).unwrap_or(State { on: false, last: None }),
    }
}

/// (A clock that went back does not make it due: it waits until the clock is past the last look again, plus the three months.)
pub fn due(s: &State, now: u64) -> bool {
    s.on && s.last.as_ref().is_none_or(|l| now >= l.at.saturating_add(EVERY))
}

/// What the notification says, when there is a reason for one.
pub fn worth_saying(f: &Found) -> Option<String> {
    let copies = (f.wasted >= MANY_COPIES).then(|| tr("الملفات المكررة واخدة {X}.", "Duplicate files take {X}.").replace("{X}", &size(f.wasted)));
    let full = (f.total > 0 && f.free < f.total / 100 * LOW_FREE).then(|| tr("فاضل {X} بس على القرص.", "Only {X} is left on the drive.").replace("{X}", &size(f.free)));
    let all: Vec<String> = [full, copies].into_iter().flatten().collect();
    (!all.is_empty()).then(|| format!("{} {}", all.join(" "), tr("افتح «أدوات قمرة» وراجعها.", "Open Qomra tools to review it.")))
}

#[cfg(test)]
mod tests {
    use super::*;
    const GB: u64 = 1 << 30;
    fn at(t: u64) -> State {
        State { on: true, last: Some(Found { at: t, ..Default::default() }) }
    }

    #[test]
    fn due_at_first_and_every_three_months() {
        assert!(due(&State::default(), 5));
        assert!(!due(&at(100), 100 + EVERY - 1));
        assert!(due(&at(100), 100 + EVERY));
        assert!(!due(&at(100 * DAY), DAY), "the clock went back");
        assert!(!due(&State { on: false, last: None }, 5));
    }
    #[test]
    fn it_speaks_only_with_a_reason() {
        let fine = Found { at: 1, home: 90 * GB, groups: 3, wasted: GB / 2, free: 50 * GB, total: 100 * GB };
        assert_eq!(worth_saying(&fine), None);
        assert!(worth_saying(&Found { wasted: 2 * GB, ..fine.clone() }).is_some());
        assert!(worth_saying(&Found { free: 5 * GB, ..fine.clone() }).is_some());
        assert_eq!(worth_saying(&Found { free: 0, total: 0, ..fine }), None, "a drive that was not read is not a full one");
    }
    #[test]
    fn a_damaged_file_does_not_start_a_look() {
        let f = std::env::temp_dir().join(format!("qamra-routine-{}.json", std::process::id()));
        assert_eq!(read_from(&f), State::default());
        std::fs::write(&f, "{ not json").unwrap();
        assert!(!due(&read_from(&f), u64::MAX));
        std::fs::write(&f, serde_json::to_vec(&at(7)).unwrap()).unwrap();
        assert_eq!(read_from(&f), at(7));
        std::fs::remove_file(&f).unwrap();
    }
}
