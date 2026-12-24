//! Searching in what the files say (SC-20): first what Windows' own index knows, then every other file is read here, so that folders
//! Windows does not index are searched too, and Arabic spellings count as they do in names. Runs on a thread of its own.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use qamra_search::{Event, Hit, Needle, Unread, read, scan};
use rf_core::qamra_query::Query;
use rf_win::search::SearchHit;

/// The most files that are read in one search.
const MOST_FILES: usize = 200_000;
/// The most files that could not be read that are kept to be shown. All of them are counted.
const MOST_UNREAD: usize = 5_000;
/// How long Windows' search may say nothing before it is left.
const SILENCE: Duration = Duration::from_secs(8);

pub struct Ask {
    /// Empty: every drive.
    pub root: PathBuf,
    pub query: Query,
    pub hidden: bool,
    pub max: usize,
    /// Ask Windows' index too (Settings).
    pub windows: bool,
    pub now: i64,
    pub midnight: i64,
}

pub enum Found {
    Hits(Vec<(SearchHit, Option<Hit>)>),
    /// How many files are going to be read.
    Total(usize),
    Read(usize),
    Unread(PathBuf, Unread),
}

/// What the tab keeps of a search in the files.
#[derive(Default)]
pub struct State {
    pub total: Option<usize>,
    pub done: usize,
    pub lines: HashMap<PathBuf, Hit>,
    pub unread: Vec<(PathBuf, Unread)>,
    pub unread_count: HashMap<Unread, usize>,
    pub show_unread: bool,
}

impl State {
    /// What is not a result itself.
    pub fn take(&mut self, f: Found) {
        match f {
            Found::Total(n) => self.total = Some(n),
            Found::Read(n) => self.done = n,
            Found::Unread(p, why) => {
                *self.unread_count.entry(why).or_default() += 1;
                if self.unread.len() < MOST_UNREAD {
                    self.unread.push((p, why));
                }
            }
            Found::Hits(_) => {}
        }
    }
}

fn low(p: &Path) -> String {
    p.to_string_lossy().to_lowercase()
}

/// Windows' own folders and the programs': nobody's words, and hundreds of thousands of files. Searched when asked for by name.
fn left_out(name: &str) -> bool {
    const NAMES: [&str; 9] =
        ["windows", "program files", "program files (x86)", "programdata", "$recycle.bin", "system volume information", "recovery", "$winreagent", "perflogs"];
    NAMES.contains(&name.to_lowercase().as_str())
}

/// The folders to walk, and the drives they are on.
fn roots(ask: &Ask) -> (Vec<PathBuf>, Vec<PathBuf>) {
    if !ask.root.as_os_str().is_empty() {
        return (vec![ask.root.clone()], vec![ask.root.clone()]);
    }
    let drives: Vec<PathBuf> = rf_win::drives::list_drives()
        .into_iter()
        .filter(|d| matches!(d.kind, rf_win::DriveKind::Fixed | rf_win::DriveKind::Removable) && !d.no_media)
        .map(|d| d.root)
        .collect();
    let mut folders = Vec::new();
    for d in &drives {
        let Ok(list) = std::fs::read_dir(d) else { continue };
        for e in list.flatten() {
            // (`file_type` does not follow a link)
            if e.file_type().is_ok_and(|t| t.is_dir()) && !left_out(&e.file_name().to_string_lossy()) {
                folders.push(e.path());
            }
        }
    }
    (folders, drives)
}

/// What Windows' index knows under `root`, or `false` when it did not answer.
fn windows(root: &Path, words: &str, max: usize, stop: &dyn Fn() -> bool, each: &mut dyn FnMut(Vec<SearchHit>)) -> bool {
    enum Said {
        Hits(Vec<SearchHit>),
        End(bool),
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let left = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (root, left2) = (root.to_path_buf(), left.clone());
    // the words only, as they stand: what the search language means something by is no part of them
    let query = format!("System.Search.Contents:\"{}\"", words.replace(['"', '\'', '*', '?'], " "));
    let _ = std::thread::Builder::new().name("qamra-wsearch".into()).spawn(move || {
        let tx2 = tx.clone();
        let stop = || left2.load(std::sync::atomic::Ordering::Relaxed);
        let r = rf_win::wsearch::search(&root, &query, max, &stop, &mut |h| {
            let _ = tx2.send(Said::Hits(h));
        });
        if let Err(e) = &r {
            log::info!("search in files: Windows' index could not be asked: {e:#}");
        }
        let _ = tx.send(Said::End(r.is_ok()));
    });
    let mut heard = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Said::Hits(h)) => {
                heard = Instant::now();
                each(h);
            }
            Ok(Said::End(ok)) => return ok,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return false,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        }
        if stop() || heard.elapsed() > SILENCE {
            left.store(true, std::sync::atomic::Ordering::Relaxed);
            return false;
        }
    }
}

/// The search. Returns how many files hold the words; ends early when `stop` says so.
pub fn run(ask: &Ask, stop: &(dyn Fn() -> bool + Sync), on: &mut dyn FnMut(Found)) -> usize {
    let Some(needle) = Needle::new(&ask.query.words, ask.query.exact) else { return 0 };
    let kind = Query { kind: ask.query.kind, ..Default::default() }.text();
    let kind = if kind.is_empty() { "*".to_string() } else { crate::search_kinds::expand(&kind) };
    let of_kind = rf_win::search::name_matcher(&kind);
    let wanted = |h: &SearchHit| {
        let e = &h.entry;
        !e.is_dir() && (ask.hidden || !e.is_hidden()) && of_kind(&e.name) && ask.query.accepts(false, e.size, e.modified_ms, ask.now, ask.midnight)
    };
    let (folders, drives) = roots(ask);
    let everywhere = ask.root.as_os_str().is_empty();
    let mut seen: HashSet<String> = HashSet::new();
    let mut count = 0usize;
    let mut answered = false;

    // 1. Windows' index. It knows nothing of exact letters.
    if ask.windows && !ask.query.exact {
        for drive in &drives {
            let mut batch: Vec<SearchHit> = Vec::new();
            answered |= windows(drive, &ask.query.words, ask.max, stop, &mut |hits| batch.extend(hits));
            batch.retain(|h| wanted(h) && !(everywhere && in_left_out(&h.path)) && seen.insert(low(&h.path)));
            batch.truncate(ask.max.saturating_sub(count));
            // where in the file: read here, but not what a read would download
            let (here, away): (Vec<_>, Vec<_>) = batch.into_iter().partition(|h| !h.entry.is_cloud_placeholder());
            let paths: Vec<PathBuf> = here.iter().map(|h| h.path.clone()).collect();
            let mut lines: HashMap<usize, Hit> = HashMap::new();
            scan(&paths, &needle, usize::MAX, stop, &mut |e| {
                if let Event::Found(i, hit) = e {
                    lines.insert(i, hit);
                }
            });
            let all: Vec<_> = here.into_iter().enumerate().map(|(i, h)| (h, lines.remove(&i))).chain(away.into_iter().map(|h| (h, None))).collect();
            count += all.len();
            if !all.is_empty() {
                on(Found::Hits(all));
            }
            if stop() || count >= ask.max {
                return count;
            }
        }
    }

    // 2. The files that are there.
    let full = Cell::new(false);
    let mut files: Vec<SearchHit> = Vec::new();
    // whether Windows' index already looked in a folder's PDF files
    let mut covered: HashMap<PathBuf, bool> = HashMap::new();
    for folder in &folders {
        let q = rf_win::search::SearchQuery { root: folder.clone(), pattern: kind.clone(), include_hidden: ask.hidden, max_results: usize::MAX };
        let r = rf_win::search::search(&q, &|| stop() || full.get(), &mut |hits| {
            for h in hits {
                if files.len() >= MOST_FILES {
                    full.set(true);
                    return;
                }
                if !wanted(&h) || !read::worth_reading(&h.entry.name) || seen.contains(&low(&h.path)) {
                    continue;
                }
                if h.entry.is_cloud_placeholder() {
                    on(Found::Unread(h.path, Unread::Online));
                    continue;
                }
                files.push(h);
            }
        });
        if let Err(e) = r
            && !stop()
        {
            log::info!("search in files: a folder could not be walked: {e:#}");
        }
        if stop() {
            return count;
        }
    }
    on(Found::Total(files.len()));
    let paths: Vec<PathBuf> = files.iter().map(|h| h.path.clone()).collect();
    scan(&paths, &needle, ask.max - count, stop, &mut |e| match e {
        Event::Found(i, hit) => {
            count += 1;
            let h = &files[i];
            on(Found::Hits(vec![(SearchHit { path: h.path.clone(), entry: h.entry.clone() }, Some(hit))]));
        }
        Event::Unread(i, why) => {
            if why == Unread::Format && answered {
                let dir = paths[i].parent().unwrap_or(&paths[i]);
                let known = *covered.entry(dir.to_path_buf()).or_insert_with(|| rf_win::wsearch::is_indexed(dir));
                if known {
                    return;
                }
            }
            on(Found::Unread(paths[i].clone(), why));
        }
        Event::Progress(n) => on(Found::Read(n)),
    });
    count
}

/// Whether the first folder of the path is one of those a search of every drive leaves out.
fn in_left_out(p: &Path) -> bool {
    p.components().find_map(|c| if let std::path::Component::Normal(n) = c { Some(left_out(&n.to_string_lossy())) } else { None }).unwrap_or(false)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// Reads a folder of its own under the temporary folder, which Windows does not index.
    #[test]
    #[ignore]
    fn a_folder_that_is_not_indexed_is_read() {
        let d = std::env::temp_dir().join(format!("qamra-inside-{}", std::process::id()));
        std::fs::create_dir_all(d.join("sub")).unwrap();
        std::fs::write(d.join("a.txt"), "سطر\nعقد أحمد الجديد").unwrap();
        std::fs::write(d.join("sub/b.txt"), "no such thing").unwrap();
        std::fs::write(d.join("sub/c.pdf"), "%PDF-1.4").unwrap();
        let held = d.join("held.txt");
        std::fs::write(&held, "احمد").unwrap();
        use std::os::windows::fs::OpenOptionsExt as _;
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(&held).unwrap();
        let ask = Ask { root: d.clone(), query: Query::parse("inside: احمد"), hidden: false, max: 100, windows: true, now: 0, midnight: 0 };
        let (mut hits, mut state) = (Vec::new(), State::default());
        let n = run(&ask, &|| false, &mut |f| match f {
            Found::Hits(h) => hits.extend(h),
            f => state.take(f),
        });
        drop(lock);
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!((n, hits.len()), (1, 1));
        assert_eq!(hits[0].1.as_ref().unwrap().line, "عقد أحمد الجديد");
        assert_eq!(state.unread_count.get(&Unread::InUse), Some(&1));
        assert_eq!(state.done, state.total.unwrap());
    }
}
