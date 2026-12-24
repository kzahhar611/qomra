//! What was done, on this PC only: one line of JSON per event, and the data that undoes it.
//!
//! A line is written before a step starts and another when it ends. A power cut in between leaves a step that says "we don't know how
//! it ended", which is the truth, rather than nothing at all.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::ops::{Ops, Seen};
use crate::paths::WinPath;
use crate::plan::Action;
use crate::say;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Undo {
    /// (where it was, where it is in the bin)
    Restore(Vec<(WinPath, String)>),
    MoveBack { from: WinPath, to: WinPath, seen: Seen },
    /// The value before, and the one we wrote: only ours is taken back.
    Startup { id: String, before: Option<Vec<u8>>, wrote: Vec<u8> },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Outcome {
    Started,
    Done,
    /// Some of it was done: (done, left).
    Partly(usize, usize),
    Failed(String),
    Undone,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: u64,
    pub at: u64,
    pub action: Action,
    pub outcome: Outcome,
    #[serde(default)]
    pub undo: Option<Undo>,
}

impl Entry {
    pub fn can_undo(&self) -> bool {
        self.undo.is_some() && matches!(self.outcome, Outcome::Done | Outcome::Partly(..) | Outcome::Failed(_))
    }
}

pub struct Journal {
    file: PathBuf,
    entries: Vec<Entry>,
}

impl Journal {
    /// Lines that cannot be read (a cut last line, a newer version's) are passed over, never a reason to lose the others.
    pub fn open(file: &Path) -> Journal {
        let mut entries: Vec<Entry> = Vec::new();
        for line in std::fs::read_to_string(file).unwrap_or_default().lines() {
            let Ok(e) = serde_json::from_str::<Entry>(line) else { continue };
            match entries.iter_mut().find(|o| o.id == e.id) {
                Some(old) => *old = e,
                None => entries.push(e),
            }
        }
        Journal { file: file.to_path_buf(), entries }
    }

    /// Newest first.
    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().rev()
    }
    pub fn get(&self, id: u64) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    fn write(&mut self, e: Entry) -> std::io::Result<()> {
        if let Some(dir) = self.file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&self.file)?;
        // (a line cut by a crash must not swallow this one)
        f.write_all(format!("\n{}\n", serde_json::to_string(&e).map_err(std::io::Error::other)?).as_bytes())?;
        f.sync_data()?;
        match self.entries.iter_mut().find(|o| o.id == e.id) {
            Some(old) => *old = e,
            None => self.entries.push(e),
        }
        Ok(())
    }

    /// Before the step. When this cannot be written the step does not run: nothing is done that leaves no trace.
    pub fn start(&mut self, action: &Action) -> std::io::Result<u64> {
        let id = self.entries.iter().map(|e| e.id).max().unwrap_or(0) + 1;
        self.write(Entry { id, at: crate::now_ms(), action: action.clone(), outcome: Outcome::Started, undo: None })?;
        Ok(id)
    }

    pub fn end(&mut self, id: u64, outcome: Outcome, undo: Option<Undo>) -> std::io::Result<()> {
        let Some(mut e) = self.get(id).cloned() else { return Ok(()) };
        e.outcome = outcome;
        e.undo = undo;
        self.write(e)
    }

    /// Takes a step back. What was changed since by someone else is left alone.
    pub fn undo(&mut self, id: u64, ops: &dyn Ops) -> Result<(), String> {
        let e = self.get(id).cloned().filter(Entry::can_undo).ok_or_else(|| say("الخطوة دي ملهاش تراجع.", "This step cannot be undone."))?;
        let mut left = None;
        match e.undo.clone() {
            Some(Undo::Restore(items)) => {
                let mut failed = Vec::new();
                let mut why = String::new();
                for (original, bin) in &items {
                    if let Err(err) = ops.restore(original, bin) {
                        why = err;
                        failed.push((original.clone(), bin.clone()));
                    }
                }
                if failed.len() == items.len() {
                    return Err(why);
                }
                if !failed.is_empty() {
                    left = Some((items.len() - failed.len(), failed, why));
                }
            }
            Some(Undo::MoveBack { from, to, seen }) => {
                if ops.seen(&to).is_none_or(|now| now.dir != seen.dir || now.created != seen.created) {
                    return Err(say("الملف اتنقل أو اتغير بعد الخطوة.", "The item was moved or replaced since."));
                }
                if !to.same(&from) && ops.seen(&from).is_some() {
                    return Err(say("فيه حاجة تانية في مكانه القديم.", "Something else is in its old place."));
                }
                ops.rename(&to, &from)?;
            }
            Some(Undo::Startup { id, before, wrote }) => {
                if ops.startup_value(&id).as_deref() != Some(wrote.as_slice()) {
                    return Err(say("الإعداد ده اتغير بعد الخطوة، فسبناه زي ما هو.", "This setting was changed since, so we left it as it is."));
                }
                ops.set_startup_value(&id, before.as_deref())?;
            }
            None => {}
        }
        let saved = match left {
            Some((done, failed, why)) => {
                let n = failed.len();
                self.end(id, Outcome::Partly(n, done), Some(Undo::Restore(failed))).map_err(|e| e.to_string())?;
                return Err(say(format!("رجّعنا {done}، وفاضل {n}: {why}"), format!("{done} came back, {n} did not: {why}")));
            }
            None => self.end(id, Outcome::Undone, None),
        };
        // (the change is taken back either way; only the log's line is missing)
        if let Err(e) = saved {
            log::warn!("assistant journal: {e}");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::fake::{Fake, temp_file};
    use crate::paths::wp;

    fn act() -> Action {
        Action::StartupOff { id: "run:Chat".into(), name: "Chat".into() }
    }

    #[test]
    fn it_comes_back_from_disk_with_the_last_word_on_each_step() {
        let f = temp_file("journal-back");
        let mut j = Journal::open(&f);
        let a = j.start(&act()).unwrap();
        j.end(a, Outcome::Done, Some(Undo::Startup { id: "run:Chat".into(), before: None, wrote: vec![3] })).unwrap();
        let b = j.start(&act()).unwrap();
        drop(j);
        let j = Journal::open(&f);
        assert_eq!(j.entries().map(|e| e.id).collect::<Vec<_>>(), vec![b, a]);
        assert_eq!(j.get(a).unwrap().outcome, Outcome::Done);
        assert_eq!(j.get(b).unwrap().outcome, Outcome::Started, "it never ended: said as it is");
        assert!(!j.get(b).unwrap().can_undo());
        let _ = std::fs::remove_file(f);
    }

    #[test]
    fn a_cut_line_loses_only_itself() {
        let f = temp_file("journal-cut");
        let mut j = Journal::open(&f);
        j.start(&act()).unwrap();
        std::fs::OpenOptions::new().append(true).open(&f).unwrap().write_all(b"{\"id\":2,\"at\":").unwrap();
        let mut j = Journal::open(&f);
        assert_eq!(j.entries().count(), 1);
        j.start(&act()).unwrap();
        assert_eq!(Journal::open(&f).entries().count(), 2);
        let _ = std::fs::remove_file(f);
    }

    #[test]
    fn undo_leaves_what_others_changed() {
        let f = temp_file("journal-others");
        let pc = Fake::new();
        pc.startup_item("Chat", true, false);
        let mut j = Journal::open(&f);
        let a = j.start(&act()).unwrap();
        j.end(a, Outcome::Done, Some(Undo::Startup { id: "run:Chat".into(), before: Some(vec![2]), wrote: vec![3] })).unwrap();
        pc.set_startup_value("run:Chat", Some(&[7])).unwrap();
        assert!(j.undo(a, &pc).is_err());
        assert_eq!(pc.startup_value("run:Chat"), Some(vec![7]));
        pc.set_startup_value("run:Chat", Some(&[3])).unwrap();
        j.undo(a, &pc).unwrap();
        assert_eq!(pc.startup_value("run:Chat"), Some(vec![2]));
        assert_eq!(j.get(a).unwrap().outcome, Outcome::Undone);
        assert!(j.undo(a, &pc).is_err(), "once");

        // a move is not taken back over a file that came meanwhile
        pc.file(r"D:\Work\New\a");
        let seen = pc.seen(&wp(r"D:\Work\New\a")).unwrap();
        pc.file(r"D:\Work\a");
        let b = j.start(&act()).unwrap();
        j.end(b, Outcome::Done, Some(Undo::MoveBack { from: wp(r"D:\Work\a"), to: wp(r"D:\Work\New\a"), seen })).unwrap();
        assert!(j.undo(b, &pc).is_err());
        let _ = std::fs::remove_file(f);
    }

    #[test]
    fn a_half_restored_group_keeps_the_rest_for_later() {
        let f = temp_file("journal-half");
        let pc = Fake::new();
        pc.file(r"D:\Work\a");
        pc.file(r"D:\Work\b");
        let (a, b) = (wp(r"D:\Work\a"), wp(r"D:\Work\b"));
        let items = vec![(a.clone(), pc.recycle(&a).unwrap()), (b.clone(), pc.recycle(&b).unwrap())];
        pc.file(r"D:\Work\b");
        let mut j = Journal::open(&f);
        let id = j.start(&act()).unwrap();
        j.end(id, Outcome::Done, Some(Undo::Restore(items))).unwrap();
        assert!(j.undo(id, &pc).is_err());
        assert!(pc.seen(&a).is_some());
        assert!(matches!(&j.get(id).unwrap().undo, Some(Undo::Restore(left)) if left.len() == 1));
        let _ = std::fs::remove_file(f);
    }
}
