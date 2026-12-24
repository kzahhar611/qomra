//! Finding what can be cleaned. Nothing here changes the disk.
//!
//! The unit is one item directly in a place: a file, or a folder with everything in it. A folder goes whole or stays whole, so a
//! program never finds half of what it left. One recent file in it, one link, or one part that cannot be read keeps all of it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use crate::paths::is_link;

/// What a place holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Group {
    /// Programs' temporary files.
    AppTemp,
    /// Browsers' copies of pages and pictures.
    BrowserCache,
    /// What the graphics driver prepared for games and programs.
    GraphicsCache,
    /// Copies of programs' memory made when they crashed.
    CrashReports,
    /// Large files not used for a long time: only ever a suggestion.
    Large,
}

impl Group {
    /// The groups a scan of the known places gives, in the order they are shown.
    pub const CACHES: [Group; 4] = [Group::AppTemp, Group::BrowserCache, Group::GraphicsCache, Group::CrashReports];

    /// Ticked before the user looks: only what programs make again by themselves at once.
    pub fn ticked_at_first(self) -> bool {
        matches!(self, Group::AppTemp | Group::BrowserCache)
    }
}

/// How a place is cleaned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Take {
    /// Each item in it that nothing changed for this long.
    ItemsOlderThan(Duration),
    /// The folder itself, whole; its program makes a new one. Its age says nothing: a program that uses it holds it open.
    Whole,
}

/// A place to look in.
#[derive(Debug, Clone)]
pub struct Place {
    pub group: Group,
    /// For [`Take::Whole`] the folder that goes; for the other the folder whose items go.
    pub path: PathBuf,
    /// The folder no link may lie under on the way to an item.
    pub root: PathBuf,
    pub take: Take,
    /// The program it belongs to, when known.
    pub owner: Option<&'static str>,
}

/// One thing that can go to the Recycle Bin.
#[derive(Debug, Clone)]
pub struct Item {
    pub group: Group,
    pub path: PathBuf,
    pub root: PathBuf,
    pub take: Take,
    pub owner: Option<&'static str>,
    pub size: Measure,
}

/// What a file or a folder comes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Measure {
    pub files: u64,
    pub bytes: u64,
    /// The latest change of anything in it.
    pub newest: SystemTime,
}

/// What was looked at and left.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Left {
    /// Changed too recently.
    pub recent: u64,
    /// Holds a link, is one, or is marked as a system file.
    pub links: u64,
    /// Could not be read.
    pub unread: u64,
}

#[derive(Debug, Default)]
pub struct Scan {
    pub items: Vec<Item>,
    pub left: Left,
    pub cancelled: bool,
}

impl Scan {
    pub fn total(&self, group: Group) -> (u64, u64) {
        self.items.iter().filter(|i| i.group == group).fold((0, 0), |(f, b), i| (f + i.size.files, b + i.size.bytes))
    }
}

/// Counted while a scan runs.
#[derive(Debug, Default)]
pub struct Progress {
    pub files: AtomicU64,
    pub bytes: AtomicU64,
}

/// Why an item is not offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    Recent,
    Link,
    Unread,
    Cancelled,
}

/// The latest time a file says something happened to it. A copied file keeps its old change time but is new here, so the time it was
/// made counts too.
fn touched(m: &std::fs::Metadata) -> Option<SystemTime> {
    let changed = m.modified().ok()?;
    #[cfg(windows)]
    return Some(m.created().map_or(changed, |c| c.max(changed)));
    // (tests elsewhere set the change time and cannot set this one)
    #[cfg(not(windows))]
    Some(changed)
}

fn system_file(m: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        m.file_attributes() & 0x4 != 0
    }
    #[cfg(not(windows))]
    {
        let _ = m;
        false
    }
}

/// Reads `path` and everything in it, without following a link.
pub fn measure(path: &Path, cancel: &AtomicBool, progress: Option<&Progress>) -> Result<Measure, Skip> {
    let meta = std::fs::symlink_metadata(path).map_err(|_| Skip::Unread)?;
    let mut out = Measure { files: 0, bytes: 0, newest: SystemTime::UNIX_EPOCH };
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut take = |path: PathBuf, m: &std::fs::Metadata, dirs: &mut Vec<PathBuf>| -> Result<(), Skip> {
        if is_link(m) || system_file(m) {
            return Err(Skip::Link);
        }
        out.newest = out.newest.max(touched(m).ok_or(Skip::Unread)?);
        if m.is_dir() {
            dirs.push(path);
        } else if m.is_file() {
            out.files += 1;
            out.bytes = out.bytes.saturating_add(m.len());
            if let Some(p) = progress {
                p.files.fetch_add(1, Ordering::Relaxed);
                p.bytes.fetch_add(m.len(), Ordering::Relaxed);
            }
        } else {
            return Err(Skip::Link);
        }
        Ok(())
    };
    take(path.to_path_buf(), &meta, &mut dirs)?;
    while let Some(dir) = dirs.pop() {
        for e in std::fs::read_dir(&dir).map_err(|_| Skip::Unread)? {
            if cancel.load(Ordering::Relaxed) {
                return Err(Skip::Cancelled);
            }
            let path = e.map_err(|_| Skip::Unread)?.path();
            let m = std::fs::symlink_metadata(&path).map_err(|_| Skip::Unread)?;
            take(path, &m, &mut dirs)?;
        }
    }
    Ok(out)
}

/// Whether nothing changed for `age`. A time in the future (a clock that was set back) counts as recent.
pub fn old_enough(newest: SystemTime, now: SystemTime, age: Duration) -> bool {
    now.duration_since(newest).is_ok_and(|d| d >= age)
}

/// Looks in `places`. `keep` names items that have to stay although they are old (those waiting for the next restart).
pub fn scan(places: &[Place], keep: &dyn Fn(&Path) -> bool, now: SystemTime, cancel: &AtomicBool, progress: &Progress) -> Scan {
    let mut out = Scan::default();
    for place in places {
        let paths: Vec<PathBuf> = match place.take {
            Take::Whole => vec![place.path.clone()],
            Take::ItemsOlderThan(_) => match std::fs::read_dir(&place.path) {
                Ok(rd) => rd.flatten().map(|e| e.path()).collect(),
                Err(_) => continue,
            },
        };
        for path in paths {
            if cancel.load(Ordering::Relaxed) {
                out.cancelled = true;
                return out;
            }
            if keep(&path) {
                out.left.recent += 1;
                continue;
            }
            match measure(&path, cancel, Some(progress)) {
                Ok(size) => {
                    if let Take::ItemsOlderThan(age) = place.take
                        && !old_enough(size.newest, now, age)
                    {
                        out.left.recent += 1;
                        continue;
                    }
                    // (an empty cache folder is nothing to clean)
                    if place.take == Take::Whole && size.bytes == 0 {
                        continue;
                    }
                    out.items.push(Item { group: place.group, path, root: place.root.clone(), take: place.take, owner: place.owner, size });
                }
                Err(Skip::Cancelled) => {
                    out.cancelled = true;
                    return out;
                }
                Err(Skip::Unread) => out.left.unread += 1,
                Err(Skip::Link | Skip::Recent) => out.left.links += 1,
            }
        }
    }
    out.items.sort_by(|a, b| b.size.bytes.cmp(&a.size.bytes));
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const DAY: Duration = Duration::from_secs(86_400);

    /// A folder of its own for one test, gone with it.
    pub(crate) struct Tree(PathBuf);

    impl Tree {
        pub(crate) fn new(name: &str) -> Tree {
            let dir = std::env::temp_dir().join(format!("qamra-clean-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            // (the real path: the temporary folder may itself be reached through a link)
            Tree(std::fs::canonicalize(&dir).unwrap())
        }

        pub(crate) fn at(&self, rel: &str) -> PathBuf {
            rel.split('/').fold(self.0.clone(), |p, n| p.join(n))
        }

        pub(crate) fn file(&self, rel: &str, bytes: usize, days_old: u64) {
            let p = self.at(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, vec![b'x'; bytes]).unwrap();
            self.age(rel, days_old);
        }

        /// Sets the change time of an item and of the folders above it, inside the tree.
        pub(crate) fn age(&self, rel: &str, days_old: u64) {
            let when = SystemTime::now() - DAY * days_old as u32;
            let mut p = self.at(rel);
            while p != self.0 {
                #[cfg(unix)]
                std::fs::File::open(&p).unwrap().set_modified(when).unwrap();
                #[cfg(windows)]
                if p.is_file() {
                    std::fs::OpenOptions::new().write(true).open(&p).unwrap().set_modified(when).unwrap();
                }
                p.pop();
            }
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    pub(crate) fn place(t: &Tree, rel: &str, take: Take) -> Place {
        Place { group: Group::AppTemp, path: t.at(rel), root: t.at(rel), take, owner: None }
    }

    fn run(places: &[Place]) -> Scan {
        scan(places, &|_| false, SystemTime::now(), &AtomicBool::new(false), &Progress::default())
    }

    fn names(s: &Scan) -> Vec<String> {
        let mut n: Vec<String> = s.items.iter().map(|i| i.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
        n.sort();
        n
    }

    #[cfg(unix)]
    #[test]
    fn only_old_items_are_offered_and_a_folder_is_as_new_as_its_newest_file() {
        let t = Tree::new("old");
        t.file("temp/old.tmp", 10, 3);
        t.file("temp/new.tmp", 10, 0);
        t.file("temp/olddir/deep/a.bin", 100, 5);
        t.file("temp/olddir/b.bin", 50, 4);
        t.file("temp/mixed/a.bin", 100, 9);
        t.file("temp/mixed/deep/just-now.bin", 1, 0);
        t.age("temp/mixed/a.bin", 9);
        let s = run(&[place(&t, "temp", Take::ItemsOlderThan(DAY))]);
        assert_eq!(names(&s), ["old.tmp", "olddir"]);
        assert_eq!(s.left, Left { recent: 2, links: 0, unread: 0 });
        assert_eq!(s.items[0].size.bytes, 150, "the biggest first");
        assert_eq!(s.items[0].size.files, 2);
        assert_eq!(s.total(Group::AppTemp), (3, 160));
        assert_eq!(s.total(Group::BrowserCache), (0, 0));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_never_followed_and_keeps_the_folder_it_is_in() {
        let t = Tree::new("nofollow");
        t.file("precious/work.docx", 5000, 300);
        t.file("temp/holder/a.bin", 10, 9);
        std::os::unix::fs::symlink(t.at("precious"), t.at("temp/holder/way")).unwrap();
        std::os::unix::fs::symlink(t.at("precious"), t.at("temp/straight")).unwrap();
        std::os::unix::fs::symlink(t.at("precious/work.docx"), t.at("temp/file-link")).unwrap();
        let p = Progress::default();
        let far = SystemTime::now() + DAY * 30;
        let s = scan(&[place(&t, "temp", Take::ItemsOlderThan(DAY))], &|_| false, far, &AtomicBool::new(false), &p);
        assert!(s.items.is_empty(), "{:?}", s.items);
        assert_eq!(s.left.links, 3);
        assert!(p.bytes.load(Ordering::Relaxed) < 5000, "nothing behind a link was counted");
    }

    #[test]
    fn a_whole_folder_goes_whatever_its_age_unless_it_is_empty_or_missing() {
        let t = Tree::new("whole");
        t.file("p/Cache/data_0", 70, 0);
        std::fs::create_dir_all(t.at("p/GPUCache")).unwrap();
        let s = run(&[place(&t, "p/Cache", Take::Whole), place(&t, "p/GPUCache", Take::Whole), place(&t, "p/None", Take::Whole)]);
        assert_eq!(names(&s), ["Cache"]);
        assert_eq!(s.left.unread, 1);
    }

    #[test]
    fn items_named_to_stay_stay() {
        let t = Tree::new("keep");
        t.file("temp/setup.exe", 10, 0);
        t.file("temp/b.tmp", 10, 0);
        let far = SystemTime::now() + DAY * 30;
        let s = scan(&[place(&t, "temp", Take::ItemsOlderThan(DAY))], &|p| p.ends_with("setup.exe"), far, &AtomicBool::new(false), &Progress::default());
        assert_eq!(names(&s), ["b.tmp"]);
    }

    #[test]
    fn a_stopped_scan_says_so() {
        let t = Tree::new("stop");
        t.file("temp/a.tmp", 10, 9);
        let s = scan(&[place(&t, "temp", Take::Whole)], &|_| false, SystemTime::now(), &AtomicBool::new(true), &Progress::default());
        assert!(s.cancelled && s.items.is_empty());
    }

    #[test]
    fn a_time_in_the_future_is_recent() {
        let now = SystemTime::now();
        assert!(old_enough(now - DAY, now, DAY));
        assert!(!old_enough(now - DAY + Duration::from_secs(1), now, DAY));
        assert!(!old_enough(now + DAY, now, DAY));
    }

    #[test]
    fn only_what_comes_back_by_itself_is_ticked() {
        let on: Vec<Group> = Group::CACHES.into_iter().filter(|g| g.ticked_at_first()).collect();
        assert_eq!(on, [Group::AppTemp, Group::BrowserCache]);
        assert!(!Group::Large.ticked_at_first());
    }
}
