//! Moving what the user chose to the Recycle Bin, item by item, and saying what became of each.
//!
//! Between the scan and this moment things may have changed, so every item is looked at again right before it goes: still there, still
//! allowed, still not behind a link, still the size and age that was reviewed, held by nobody. What fails one of these stays.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::SystemTime;

use crate::paths::{Refusal, through_link};
use crate::scan::{Item, Skip, Take, measure, old_enough};

/// Items handed to the bin at a time: between two groups a stop is noticed and the progress moves.
const GROUP: usize = 64;

/// What became of an item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// In the Recycle Bin, at that path when known (undo needs it).
    Moved(Option<PathBuf>),
    /// A program has it, or something in it, open.
    InUse,
    /// It is not what was reviewed any more.
    Changed,
    /// It was gone already.
    Gone,
    Refused(Refusal),
    /// The drive's Recycle Bin is off, too small or too full: moving it would delete it, or push older things out, for good.
    NoRoomInBin,
    /// Windows did not move it.
    Failed,
    /// The user stopped before its turn.
    Stopped,
}

#[derive(Debug, Clone)]
pub struct Done {
    pub path: PathBuf,
    pub bytes: u64,
    pub outcome: Outcome,
}

#[derive(Debug, Clone, Default)]
pub struct Report {
    pub items: Vec<Done>,
}

impl Report {
    pub fn moved_bytes(&self) -> u64 {
        self.items.iter().filter(|d| matches!(d.outcome, Outcome::Moved(_))).map(|d| d.bytes).sum()
    }

    pub fn asked_bytes(&self) -> u64 {
        self.items.iter().map(|d| d.bytes).sum()
    }

    pub fn count(&self, f: impl Fn(&Outcome) -> bool) -> usize {
        self.items.iter().filter(|d| f(&d.outcome)).count()
    }

    /// What stayed where it was.
    pub fn stayed(&self) -> impl Iterator<Item = &Done> {
        self.items.iter().filter(|d| !matches!(d.outcome, Outcome::Moved(_) | Outcome::Gone))
    }

    /// (where it was, where it is in the bin) of everything that can be put back.
    pub fn undo(&self) -> Vec<(PathBuf, PathBuf)> {
        self.items.iter().filter_map(|d| if let Outcome::Moved(Some(b)) = &d.outcome { Some((d.path.clone(), b.clone())) } else { None }).collect()
    }
}

/// The Recycle Bin, and what Windows knows about files.
pub trait Bin {
    /// Whether a program holds the file, or a file in the folder, open.
    fn busy(&self, path: &Path) -> bool;
    /// Whether the bin of that drive takes `bytes` more, after `before` bytes of this same run, without deleting anything for good.
    fn takes(&self, path: &Path, bytes: u64, before: u64) -> bool;
    /// Moves what it can; (where it was, where it is now) for each it moved.
    fn recycle(&self, paths: &[PathBuf]) -> Vec<(PathBuf, PathBuf)>;
}

#[derive(Debug, Default)]
pub struct Progress {
    pub items: AtomicU64,
    pub bytes: AtomicU64,
}

/// The drive a path is on, to keep a separate account of each bin.
fn drive(path: &Path) -> String {
    path.components().next().map(|c| c.as_os_str().to_string_lossy().to_uppercase()).unwrap_or_default()
}

/// Looks at an item again: `Ok(bytes)` when it may go now.
fn still(item: &Item, allowed: &dyn Fn(&Path) -> Result<(), Refusal>, bin: &dyn Bin, now: SystemTime, cancel: &AtomicBool) -> Result<u64, Outcome> {
    match std::fs::symlink_metadata(&item.path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(Outcome::Gone),
        Err(_) => return Err(Outcome::Failed),
        Ok(_) => {}
    }
    allowed(&item.path).map_err(Outcome::Refused)?;
    if through_link(&item.root, &item.path) {
        return Err(Outcome::Refused(Refusal::Link));
    }
    let size = measure(&item.path, cancel, None).map_err(|s| match s {
        Skip::Cancelled => Outcome::Stopped,
        Skip::Link => Outcome::Refused(Refusal::Link),
        Skip::Unread => Outcome::Failed,
        Skip::Recent => Outcome::Changed,
    })?;
    let same = match (item.group, item.take) {
        (_, Take::ItemsOlderThan(age)) => size == item.size && old_enough(size.newest, now, age),
        // (a file the user picked by name and size: its `newest` was its last use, which looking at it may move)
        (crate::scan::Group::Large, _) => size.bytes == item.size.bytes && size.files == item.size.files,
        // a cache changes all the time and is all copies: what matters is that nobody has it open
        (_, Take::Whole) => true,
    };
    if !same {
        return Err(Outcome::Changed);
    }
    if bin.busy(&item.path) {
        return Err(Outcome::InUse);
    }
    Ok(size.bytes)
}

/// Moves `items` to the Recycle Bin. Blocking: off the interface's thread.
pub fn clean(items: &[Item], allowed: &dyn Fn(&Path) -> Result<(), Refusal>, bin: &dyn Bin, now: SystemTime, cancel: &AtomicBool, progress: &Progress) -> Report {
    let mut out = Report::default();
    let mut before: std::collections::HashMap<String, u64> = Default::default();
    for group in items.chunks(GROUP) {
        let mut going: Vec<(PathBuf, u64)> = Vec::new();
        for item in group {
            let looked = if cancel.load(Ordering::Relaxed) { Err(Outcome::Stopped) } else { still(item, allowed, bin, now, cancel) };
            let looked = looked.and_then(|bytes| {
                let sum = before.entry(drive(&item.path)).or_default();
                if !bin.takes(&item.path, bytes, *sum) {
                    return Err(Outcome::NoRoomInBin);
                }
                *sum += bytes;
                Ok(bytes)
            });
            match looked {
                Ok(bytes) => going.push((item.path.clone(), bytes)),
                Err(outcome) => out.items.push(Done { path: item.path.clone(), bytes: item.size.bytes, outcome }),
            }
        }
        if !going.is_empty() {
            let paths: Vec<PathBuf> = going.iter().map(|(p, _)| p.clone()).collect();
            let mut moved: std::collections::HashMap<PathBuf, PathBuf> = bin.recycle(&paths).into_iter().collect();
            for (path, bytes) in going {
                let there = std::fs::symlink_metadata(&path).is_ok();
                // (what the disk says counts, not what was reported)
                let outcome = match moved.remove(&path) {
                    to if !there => Outcome::Moved(to),
                    _ if bin.busy(&path) => Outcome::InUse,
                    _ => Outcome::Failed,
                };
                if matches!(outcome, Outcome::Moved(_)) {
                    progress.bytes.fetch_add(bytes, Ordering::Relaxed);
                }
                out.items.push(Done { path, bytes, outcome });
            }
        }
        progress.items.fetch_add(group.len() as u64, Ordering::Relaxed);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::tests::{DAY, Tree, place};
    use crate::scan::{self, Group};
    use std::cell::RefCell;

    /// A bin that is a folder beside the tree.
    struct Fake {
        bin: PathBuf,
        busy: Vec<&'static str>,
        room: u64,
        refuse: Vec<&'static str>,
        calls: RefCell<usize>,
        stop_after: Option<(usize, AtomicBool)>,
    }

    impl Fake {
        fn new(t: &Tree) -> Fake {
            let bin = t.at("bin");
            std::fs::create_dir_all(&bin).unwrap();
            Fake { bin, busy: vec![], room: u64::MAX, refuse: vec![], calls: RefCell::new(0), stop_after: None }
        }
    }

    impl Bin for Fake {
        fn busy(&self, path: &Path) -> bool {
            self.busy.iter().any(|b| path.ends_with(b))
        }
        fn takes(&self, _: &Path, bytes: u64, before: u64) -> bool {
            before + bytes <= self.room
        }
        fn recycle(&self, paths: &[PathBuf]) -> Vec<(PathBuf, PathBuf)> {
            *self.calls.borrow_mut() += 1;
            if let Some((n, stop)) = &self.stop_after
                && *self.calls.borrow() >= *n
            {
                stop.store(true, Ordering::Relaxed);
            }
            let mut out = Vec::new();
            for p in paths {
                if self.refuse.iter().any(|b| p.ends_with(b)) {
                    continue;
                }
                let to = self.bin.join(p.file_name().unwrap());
                std::fs::rename(p, &to).unwrap();
                out.push((p.clone(), to));
            }
            out
        }
    }

    fn scanned(t: &Tree) -> Vec<Item> {
        // (a month ahead, so that files made just now are old on every system)
        let far = SystemTime::now() + DAY * 30;
        scan::scan(&[place(t, "temp", Take::ItemsOlderThan(DAY))], &|_| false, far, &AtomicBool::new(false), &scan::Progress::default()).items
    }

    fn go(items: &[Item], bin: &Fake) -> Report {
        let far = SystemTime::now() + DAY * 30;
        clean(items, &|_| Ok(()), bin, far, &AtomicBool::new(false), &Progress::default())
    }

    fn outcome<'a>(r: &'a Report, name: &str) -> &'a Outcome {
        &r.items.iter().find(|d| d.path.ends_with(name)).unwrap_or_else(|| panic!("{name}")).outcome
    }

    #[test]
    fn each_item_has_its_own_result() {
        let t = Tree::new("results");
        for f in ["a.tmp", "held.tmp", "grown.tmp", "gone.tmp", "stubborn.tmp"] {
            t.file(&format!("temp/{f}"), 100, 0);
        }
        t.file("temp/dir/x", 50, 0);
        let items = scanned(&t);
        assert_eq!(items.len(), 6);
        std::fs::write(t.at("temp/grown.tmp"), vec![0; 101]).unwrap();
        std::fs::remove_file(t.at("temp/gone.tmp")).unwrap();
        let mut bin = Fake::new(&t);
        bin.busy = vec!["held.tmp"];
        bin.refuse = vec!["stubborn.tmp"];
        let r = go(&items, &bin);
        assert!(matches!(outcome(&r, "a.tmp"), Outcome::Moved(Some(_))));
        assert!(matches!(outcome(&r, "dir"), Outcome::Moved(Some(_))));
        assert_eq!(*outcome(&r, "held.tmp"), Outcome::InUse);
        assert_eq!(*outcome(&r, "grown.tmp"), Outcome::Changed);
        assert_eq!(*outcome(&r, "gone.tmp"), Outcome::Gone);
        assert_eq!(*outcome(&r, "stubborn.tmp"), Outcome::Failed);
        assert_eq!(r.moved_bytes(), 150);
        assert_eq!(r.stayed().count(), 3);
        assert_eq!(r.undo().len(), 2);
        for f in ["held.tmp", "grown.tmp", "stubborn.tmp"] {
            assert!(t.at(&format!("temp/{f}")).exists(), "{f} stays");
        }
        assert!(!t.at("temp/a.tmp").exists() && !t.at("temp/dir").exists());
    }

    #[test]
    fn a_new_file_in_a_reviewed_folder_keeps_it() {
        let t = Tree::new("grew");
        t.file("temp/dir/a", 50, 0);
        let items = scanned(&t);
        t.file("temp/dir/user.docx", 9, 0);
        let r = go(&items, &Fake::new(&t));
        assert_eq!(*outcome(&r, "dir"), Outcome::Changed);
        assert!(t.at("temp/dir/user.docx").exists());
    }

    #[test]
    fn what_the_rules_refuse_is_not_even_opened() {
        let t = Tree::new("refused");
        t.file("temp/a.tmp", 5, 0);
        let items = scanned(&t);
        let bin = Fake::new(&t);
        let r = clean(&items, &|_| Err(Refusal::System), &bin, SystemTime::now() + DAY * 30, &AtomicBool::new(false), &Progress::default());
        assert_eq!(r.items[0].outcome, Outcome::Refused(Refusal::System));
        assert_eq!(*bin.calls.borrow(), 0);
        assert!(t.at("temp/a.tmp").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_swapped_for_a_link_after_the_scan_is_refused() {
        let t = Tree::new("swap");
        t.file("temp/dir/a.tmp", 5, 0);
        t.file("precious/a.tmp", 5, 0);
        let mut items = scanned(&t);
        // the item swapped itself
        std::fs::remove_dir_all(t.at("temp/dir")).unwrap();
        std::os::unix::fs::symlink(t.at("precious"), t.at("temp/dir")).unwrap();
        let bin = Fake::new(&t);
        assert_eq!(go(&items, &bin).items[0].outcome, Outcome::Refused(Refusal::Link));
        // a folder on the way to it swapped
        items[0].path = t.at("temp/dir/a.tmp");
        assert_eq!(go(&items, &bin).items[0].outcome, Outcome::Refused(Refusal::Link));
        assert!(t.at("precious/a.tmp").exists());
        assert_eq!(*bin.calls.borrow(), 0);
    }

    #[test]
    fn the_bin_is_never_filled_past_its_size() {
        let t = Tree::new("room");
        for f in ["a.tmp", "b.tmp", "c.tmp"] {
            t.file(&format!("temp/{f}"), 100, 0);
        }
        let items = scanned(&t);
        let mut bin = Fake::new(&t);
        bin.room = 250;
        let r = go(&items, &bin);
        assert_eq!(r.count(|o| matches!(o, Outcome::Moved(_))), 2);
        assert_eq!(r.count(|o| *o == Outcome::NoRoomInBin), 1);
        assert_eq!(std::fs::read_dir(t.at("temp")).unwrap().count(), 1);
    }

    #[test]
    fn a_stop_leaves_the_rest_and_says_so() {
        let t = Tree::new("halt");
        for i in 0..GROUP + 10 {
            t.file(&format!("temp/{i}.tmp"), 1, 0);
        }
        let items = scanned(&t);
        let cancel = AtomicBool::new(true);
        let r = clean(&items, &|_| Ok(()), &Fake::new(&t), SystemTime::now() + DAY * 30, &cancel, &Progress::default());
        assert_eq!(r.count(|o| *o == Outcome::Stopped), GROUP + 10);
        assert_eq!(std::fs::read_dir(t.at("temp")).unwrap().count(), GROUP + 10);
    }

    #[test]
    fn a_stop_halfway_keeps_what_was_done() {
        let t = Tree::new("half");
        for i in 0..GROUP + 10 {
            t.file(&format!("temp/{i}.tmp"), 1, 0);
        }
        let items = scanned(&t);
        // (the fake stops the run through the same flag the page would set)
        let mut bin = Fake::new(&t);
        bin.stop_after = Some((1, AtomicBool::new(false)));
        let r = clean(&items, &|_| Ok(()), &bin, SystemTime::now() + DAY * 30, &bin.stop_after.as_ref().unwrap().1, &Progress::default());
        assert_eq!(r.count(|o| matches!(o, Outcome::Moved(_))), GROUP);
        assert_eq!(r.count(|o| *o == Outcome::Stopped), 10);
        assert_eq!(r.items.len(), items.len(), "every item has a result");
    }

    #[test]
    fn a_large_file_the_user_picked_goes_by_its_size() {
        let t = Tree::new("big");
        t.file("v/film.mp4", 500, 0);
        let size = crate::scan::Measure { files: 1, bytes: 500, newest: SystemTime::UNIX_EPOCH };
        let item = Item { group: Group::Large, path: t.at("v/film.mp4"), root: t.at("v"), take: Take::Whole, owner: None, size };
        let r = go(std::slice::from_ref(&item), &Fake::new(&t));
        assert!(matches!(r.items[0].outcome, Outcome::Moved(_)));
        t.file("v/film.mp4", 501, 0);
        assert_eq!(go(&[item], &Fake::new(&t)).items[0].outcome, Outcome::Changed);
    }
}
