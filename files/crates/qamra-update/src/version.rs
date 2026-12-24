//! Version numbers as the releases write them: `v1.2.0`, `1.2`, `1.2.0-beta.3`.

use std::cmp::Ordering;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    core: [u64; 4],
    /// The parts after the dash; empty for a finished version.
    pre: Vec<Part>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Number(u64),
    Word(String),
}

impl Version {
    pub fn parse(s: &str) -> Option<Version> {
        let s = s.trim();
        let s = s.strip_prefix(['v', 'V']).unwrap_or(s);
        let s = s.split('+').next()?;
        let (nums, pre) = s.split_once('-').map_or((s, ""), |(a, b)| (a, b));
        let mut core = [0u64; 4];
        for (i, n) in nums.split('.').enumerate() {
            if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            *core.get_mut(i)? = n.parse().ok()?;
        }
        if !pre.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-')) {
            return None;
        }
        let pre = pre.split(['.', '-']).filter(|p| !p.is_empty()).map(|p| p.parse().map_or_else(|_| Part::Word(p.to_lowercase()), Part::Number)).collect();
        Some(Version { core, pre })
    }

    pub fn is_trial(&self) -> bool {
        !self.pre.is_empty()
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

impl Ord for Version {
    fn cmp(&self, o: &Self) -> Ordering {
        self.core.cmp(&o.core).then_with(|| match (self.pre.is_empty(), o.pre.is_empty()) {
            (true, true) => Ordering::Equal,
            // a finished version is newer than its trials
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => self.pre.cmp(&o.pre),
        })
    }
}

/// Whether `a` is a newer version than `b`. False when one of them is no version.
pub fn newer(a: &str, b: &str) -> bool {
    matches!((Version::parse(a), Version::parse(b)), (Some(a), Some(b)) if a > b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order() {
        let list = ["0.9", "1.0.0-alpha", "1.0.0-beta.2", "1.0.0-beta.11", "1.0.0-rc.1", "1.0", "1.0.1", "v1.2", "1.10.0", "2.0.0-beta.1"];
        for w in list.windows(2) {
            assert!(newer(w[1], w[0]), "{} > {}", w[1], w[0]);
            assert!(!newer(w[0], w[1]));
        }
        assert!(!newer("1.0", "v1.0.0") && !newer("1.0.0+5", "1.0.0"));
    }

    #[test]
    fn what_is_no_version() {
        for s in ["", "v", "latest", "1..2", "1.2.3.4.5", "1.2/..", "1.2-a b", "99999999999999999999999"] {
            assert!(Version::parse(s).is_none(), "{s}");
        }
        assert!(!newer("latest", "1.0") && !newer("2.0", "x"));
    }
}
