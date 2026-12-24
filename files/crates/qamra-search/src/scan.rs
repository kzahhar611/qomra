//! Many files, read on a few threads.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::read::{self, Hit, Unread};
use crate::Needle;

pub enum Event {
    /// The words are in the file with this number.
    Found(usize, Hit),
    Unread(usize, Unread),
    /// How many files are done with.
    Progress(usize),
}

/// Reads `files` and tells `on` what it finds, on the calling thread. Ends when `stop` says so. `max` hits end it too.
///
/// Few threads on purpose: the disk is what is waited for, and the user is working meanwhile.
pub fn scan(files: &[PathBuf], needle: &Needle, max: usize, stop: &(dyn Fn() -> bool + Sync), on: &mut dyn FnMut(Event)) {
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let enough = AtomicBool::new(max == 0);
    let halt = || enough.load(Ordering::Relaxed) || stop();
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(1, 4);
    let (tx, rx) = mpsc::channel::<Event>();
    std::thread::scope(|s| {
        for _ in 0..threads {
            let (tx, next, done, halt) = (tx.clone(), &next, &done, &halt);
            s.spawn(move || {
                while !halt() {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(path) = files.get(i) else { break };
                    // a file made to break its reader must not end the search
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read::look_in(path, needle, &halt))).unwrap_or(Err(Unread::Damaged));
                    let sent = match r {
                        Ok(Some(hit)) => tx.send(Event::Found(i, hit)).is_ok(),
                        Ok(None) => true,
                        Err(why) => tx.send(Event::Unread(i, why)).is_ok(),
                    };
                    done.fetch_add(1, Ordering::Relaxed);
                    if !sent {
                        break;
                    }
                }
            });
        }
        drop(tx);
        let (mut hits, mut told, mut last) = (0, usize::MAX, Instant::now());
        loop {
            let e = rx.recv_timeout(Duration::from_millis(100));
            match e {
                Ok(Event::Found(i, hit)) if hits < max => {
                    hits += 1;
                    on(Event::Found(i, hit));
                    if hits == max {
                        enough.store(true, Ordering::Relaxed);
                    }
                }
                Ok(Event::Found(..)) => {}
                Ok(e) => on(e),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            let now = done.load(Ordering::Relaxed);
            if now != told && last.elapsed() >= Duration::from_millis(100) {
                (told, last) = (now, Instant::now());
                on(Event::Progress(now));
            }
        }
        on(Event::Progress(done.load(Ordering::Relaxed)));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(tag: &str, n: usize) -> (PathBuf, Vec<PathBuf>) {
        let d = std::env::temp_dir().join(format!("qamra-scan-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let list = (0..n)
            .map(|i| {
                let p = d.join(if i % 10 == 3 { format!("{i}.pdf") } else { format!("{i}.txt") });
                std::fs::write(&p, if i % 2 == 0 { "sales" } else { "other" }).unwrap();
                p
            })
            .collect();
        (d, list)
    }

    #[test]
    fn everything_is_told_once() {
        let (d, list) = files("all", 100);
        let (mut found, mut unread, mut last) = (Vec::new(), Vec::new(), 0);
        scan(&list, &Needle::new("sales", false).unwrap(), 1000, &|| false, &mut |e| match e {
            Event::Found(i, h) => {
                assert_eq!(h.line, "sales");
                found.push(i);
            }
            Event::Unread(i, why) => unread.push((i, why)),
            Event::Progress(n) => last = n,
        });
        found.sort();
        assert_eq!(found, (0..100).step_by(2).collect::<Vec<_>>());
        assert_eq!(unread.len(), 10);
        assert!(unread.iter().all(|(_, w)| *w == Unread::Format));
        assert_eq!(last, 100);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn it_ends_at_the_most_and_when_stopped() {
        let (d, list) = files("max", 60);
        let n = Needle::new("sales", false).unwrap();
        let count = |max, stop: &(dyn Fn() -> bool + Sync)| {
            let mut c = 0;
            scan(&list, &n, max, stop, &mut |e| c += matches!(e, Event::Found(..)) as usize);
            c
        };
        assert_eq!(count(5, &|| false), 5);
        assert_eq!(count(0, &|| false), 0);
        assert_eq!(count(100, &|| true), 0);
        // a file that went away since the list was made
        std::fs::remove_dir_all(d).unwrap();
        assert_eq!(count(100, &|| false), 0);
    }
}
