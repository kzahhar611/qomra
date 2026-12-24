//! Large files not used for a long time. Suggestions only: when Windows last saw a file used is not always known, and nobody but the
//! user knows what a file is worth.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use crate::paths::is_link;
use crate::scan::{Group, Item, Left, Measure, Progress, Take, old_enough};

/// More than 500 MB (SRS, section 5).
pub const MIN_BYTES: u64 = 500 * 1024 * 1024;
/// Not used for 180 days (SRS, section 5).
pub const MIN_AGE: Duration = Duration::from_secs(180 * 86_400);
/// At most this many are shown, the largest.
pub const MAX: usize = 500;

/// The latest of the times a file carries: last opened (when Windows keeps it), last changed, made here.
pub fn last_used(m: &std::fs::Metadata) -> Option<SystemTime> {
    let changed = m.modified().ok()?;
    Some([m.accessed().ok(), m.created().ok()].into_iter().flatten().fold(changed, SystemTime::max))
}

/// A file whose content is only in the cloud takes no room here, and reading it would bring it down.
fn only_in_cloud(m: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const OFFLINE: u32 = 0x1000;
        const RECALL_ON_OPEN: u32 = 0x4_0000;
        const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
        m.file_attributes() & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0
    }
    #[cfg(not(windows))]
    {
        let _ = m;
        false
    }
}

fn hidden_or_system(m: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        m.file_attributes() & 0x6 != 0
    }
    #[cfg(not(windows))]
    {
        let _ = m;
        false
    }
}

#[derive(Debug, Default)]
pub struct Found {
    /// Largest first. `size.newest` is when each was last used.
    pub items: Vec<Item>,
    pub left: Left,
    pub cancelled: bool,
}

/// Looks for files of at least `min_bytes` in `roots` that nothing used for `min_age`. `used` says when a file was last used.
pub fn find(
    roots: &[PathBuf],
    skip: &dyn Fn(&Path) -> bool,
    min_bytes: u64,
    min_age: Duration,
    now: SystemTime,
    used: &dyn Fn(&std::fs::Metadata) -> Option<SystemTime>,
    cancel: &AtomicBool,
    progress: &Progress,
) -> Found {
    let mut out = Found::default();
    let mut seen = std::collections::HashSet::new();
    for root in roots {
        let mut dirs = vec![root.clone()];
        while let Some(dir) = dirs.pop() {
            // (a root may lie inside another one)
            if !seen.insert(dir.clone()) {
                continue;
            }
            let Ok(rd) = std::fs::read_dir(&dir) else {
                out.left.unread += 1;
                continue;
            };
            for e in rd.flatten() {
                if cancel.load(Ordering::Relaxed) {
                    out.cancelled = true;
                    return out;
                }
                let path = e.path();
                let Ok(m) = std::fs::symlink_metadata(&path) else {
                    out.left.unread += 1;
                    continue;
                };
                if is_link(&m) {
                    out.left.links += 1;
                    continue;
                }
                if hidden_or_system(&m) || skip(&path) {
                    continue;
                }
                if m.is_dir() {
                    dirs.push(path);
                    continue;
                }
                progress.files.fetch_add(1, Ordering::Relaxed);
                progress.bytes.fetch_add(m.len(), Ordering::Relaxed);
                if !m.is_file() || m.len() < min_bytes || only_in_cloud(&m) {
                    continue;
                }
                let Some(newest) = used(&m) else { continue };
                if !old_enough(newest, now, min_age) {
                    out.left.recent += 1;
                    continue;
                }
                let size = Measure { files: 1, bytes: m.len(), newest };
                out.items.push(Item { group: Group::Large, path, root: root.clone(), take: Take::Whole, owner: None, size });
            }
        }
    }
    out.items.sort_by(|a, b| b.size.bytes.cmp(&a.size.bytes));
    out.items.truncate(MAX);
    out
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::scan::tests::{DAY, Tree};

    #[cfg(unix)]
    #[test]
    fn large_and_unused_only_and_never_through_a_link() {
        let t = Tree::new("large");
        t.file("videos/old big.mp4", 900, 400);
        t.file("videos/new big.mp4", 900, 3);
        t.file("videos/old small.mp4", 20, 400);
        t.file("videos/sub/older.zip", 1500, 700);
        t.file("elsewhere/huge.bin", 9000, 700);
        t.file("videos/skipped/huge.bin", 9000, 700);
        std::os::unix::fs::symlink(t.at("elsewhere"), t.at("videos/way")).unwrap();
        // (the change time alone: these files were all made and opened just now)
        let used = |m: &std::fs::Metadata| m.modified().ok();
        // the second root lies in the first: nothing is told twice
        let f = find(
            &[t.at("videos"), t.at("videos/sub")], &|p| p.ends_with("skipped"), 500, DAY * 180, SystemTime::now(), &used, &AtomicBool::new(false), &Progress::default(),
        );
        let names: Vec<_> = f.items.iter().map(|i| i.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["older.zip", "old big.mp4"]);
        assert_eq!((f.left.recent, f.left.links), (1, 1));
        assert!(f.items.iter().all(|i| i.group == Group::Large));
    }

    #[cfg(unix)]
    #[test]
    fn a_file_brought_here_today_is_not_unused_although_it_was_changed_long_ago() {
        let t = Tree::new("copied");
        t.file("a.bin", 900, 900);
        let m = std::fs::metadata(t.at("a.bin")).unwrap();
        assert!(!old_enough(last_used(&m).unwrap(), SystemTime::now(), MIN_AGE));
    }
}
