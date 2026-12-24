//! Where recordings live: a folder for each, on this device only, with `session.json` and the pictures as they were taken. The list is
//! written after every click, whole or not at all, so a crash loses nothing that was seen.

use std::collections::HashSet;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, ensure};

use super::{Session, Shot, State, VERSION};
use crate::doc::{Document, Picture};
use crate::file;

#[derive(Clone, Debug)]
pub struct Store {
    root: PathBuf,
}

/// Held while a recording is being made: the lock goes with the process, so a recording left `Recording` without one was cut off.
pub struct Live {
    _lock: File,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    pub id: String,
    pub title: String,
    pub first_step: String,
    pub started: u64,
    pub steps: usize,
    /// The program closed in the middle of it.
    pub recovered: bool,
    /// It is being recorded now.
    pub live: bool,
}

/// An id or a file name of ours: no way out of the folder.
fn safe(name: &str) -> bool {
    !name.is_empty() && name.len() < 80 && !name.starts_with('.') && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.')) && !name.contains("..")
}

impl Store {
    pub fn new(root: PathBuf) -> Store {
        Store { root }
    }

    pub fn dir(&self, id: &str) -> anyhow::Result<PathBuf> {
        ensure!(safe(id), "a wrong recording id");
        Ok(self.root.join(id))
    }

    pub fn create(&self, arabic: bool, now: u64) -> anyhow::Result<(Session, Live)> {
        std::fs::create_dir_all(&self.root)?;
        for n in 0..100 {
            let id = format!("r{now}-{n}");
            match std::fs::create_dir(self.root.join(&id)) {
                Ok(()) => {
                    let live = self.go_live(&id)?.context("the new recording is locked")?;
                    let s = Session::new(id, arabic, now);
                    self.save(&s)?;
                    return Ok((s, live));
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.into()),
            }
        }
        anyhow::bail!("no free name for a recording")
    }

    /// None: it is being recorded already.
    pub fn go_live(&self, id: &str) -> anyhow::Result<Option<Live>> {
        let lock = File::options().create(true).truncate(false).write(true).open(self.dir(id)?.join("lock"))?;
        match lock.try_lock() {
            Ok(()) => Ok(Some(Live { _lock: lock })),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(e)) => Err(e.into()),
        }
    }

    pub fn save(&self, s: &Session) -> anyhow::Result<()> {
        let dir = self.dir(&s.id)?;
        let tmp = dir.join("session.tmp");
        let mut f = File::create(&tmp)?;
        f.write_all(&serde_json::to_vec_pretty(s)?)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, dir.join("session.json"))?;
        Ok(())
    }

    pub fn load(&self, id: &str) -> anyhow::Result<Session> {
        let s: Session = serde_json::from_slice(&std::fs::read(self.dir(id)?.join("session.json"))?).context("the recording's list could not be read")?;
        ensure!(s.version <= VERSION, "this recording was made with a newer version");
        ensure!(s.id == id && s.steps.iter().filter_map(|s| s.shot.as_ref()).flat_map(Shot::files).all(|f| safe(f)), "a broken recording");
        Ok(s)
    }

    /// Every recording, newest first. One that cannot be read is left out here and stays on the disk.
    pub fn list(&self) -> Vec<Summary> {
        let Ok(entries) = std::fs::read_dir(&self.root) else { return Vec::new() };
        let mut out: Vec<Summary> = entries
            .flatten()
            .filter_map(|e| {
                let id = e.file_name().to_str()?.to_string();
                let s = self.load(&id).ok()?;
                let going = matches!(s.state, State::Recording | State::Paused);
                let live = going && matches!(self.go_live(&id), Ok(None));
                Some(Summary { id, title: s.title, first_step: s.steps.first().map(|s| s.title.clone()).unwrap_or_default(), started: s.started, steps: s.steps.len(), recovered: going && !live, live })
            })
            .collect();
        out.sort_by(|a, b| (b.started, &b.id).cmp(&(a.started, &a.id)));
        out
    }

    /// Deletes a recording with every raw picture of it. Refused while it is being recorded.
    pub fn delete(&self, id: &str) -> anyhow::Result<()> {
        let dir = self.dir(id)?;
        ensure!(dir.join("session.json").is_file(), "not a recording");
        let live = self.go_live(id)?;
        ensure!(live.is_some(), "it is being recorded");
        drop(live);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    pub fn add_picture(&self, id: &str, p: &Picture) -> anyhow::Result<String> {
        self.add_png(id, &file::png(p)?)
    }

    pub fn add_png(&self, id: &str, png: &[u8]) -> anyhow::Result<String> {
        let dir = self.dir(id)?;
        for n in 1..100_000 {
            let name = format!("p{n:04}.png");
            match File::options().write(true).create_new(true).open(dir.join(&name)) {
                Ok(mut f) => {
                    f.write_all(png)?;
                    return Ok(name);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.into()),
            }
        }
        anyhow::bail!("too many pictures")
    }

    fn picture(&self, dir: &Path, name: &str) -> anyhow::Result<Arc<Picture>> {
        ensure!(safe(name), "a wrong picture name");
        Ok(Arc::new(file::read_picture(&std::fs::read(dir.join(name)).with_context(|| format!("the picture {name}"))?)?))
    }

    /// A step's picture as a document to draw or to edit.
    pub fn document(&self, id: &str, shot: &Shot) -> anyhow::Result<Document> {
        let dir = self.dir(id)?;
        Ok(Document {
            base: self.picture(&dir, &shot.file)?,
            pictures: shot.inserted.iter().map(|n| self.picture(&dir, n)).collect::<anyhow::Result<_>>()?,
            objects: shot.objects.clone(),
            crop: shot.crop,
        })
    }

    /// An edited document back as a step's picture. `was`: the picture it was opened from, whose files are used again.
    pub fn keep(&self, id: &str, doc: &Document, was: Option<&Shot>) -> anyhow::Result<Shot> {
        let file = match was {
            Some(s) => s.file.clone(),
            None => self.add_picture(id, &doc.base)?,
        };
        let known = was.map(|s| s.inserted.clone()).unwrap_or_default();
        let inserted = doc.pictures.iter().enumerate().map(|(i, p)| known.get(i).cloned().map_or_else(|| self.add_picture(id, p), Ok)).collect::<anyhow::Result<_>>()?;
        Ok(Shot { file, objects: doc.objects.clone(), crop: doc.crop, inserted })
    }

    /// Deletes the pictures no step has any more (a deleted step's, a replaced one's). For when the review is over: until then Undo
    /// can ask for them.
    pub fn sweep(&self, s: &Session) -> anyhow::Result<usize> {
        let used: HashSet<&String> = s.steps.iter().filter_map(|s| s.shot.as_ref()).flat_map(Shot::files).collect();
        let mut gone = 0;
        for e in std::fs::read_dir(self.dir(&s.id)?)?.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('p') && name.ends_with(".png") && !used.contains(&name) && std::fs::remove_file(e.path()).is_ok() {
                gone += 1;
            }
        }
        Ok(gone)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Click, Review};
    use super::*;
    use crate::doc::{Area, COLORS, Cover, Editor, Shape};
    use crate::file::tests::Scratch;

    fn pic() -> Picture {
        Picture::new(40, 30, [250, 250, 250, 255].repeat(1200)).unwrap()
    }

    fn recorded(store: &Store) -> (Session, Live) {
        let (mut s, live) = store.create(true, 1000).unwrap();
        for i in 0..3 {
            let f = store.add_picture(&s.id, &pic()).unwrap();
            s.click(Click { name: format!("زرار {i}"), ms: i * 9000, ..Default::default() }, Some(Shot::marked(f, Some(Area::new(5., 5., 9., 9.)))), None);
            store.save(&s).unwrap();
        }
        (s, live)
    }

    #[test]
    fn a_recording_cut_off_is_found_with_all_its_steps() {
        let d = Scratch::new("store-crash");
        let store = Store::new(d.0.clone());
        let (s, live) = recorded(&store);
        let l = store.list();
        assert!(l[0].live && !l[0].recovered, "while it runs it is not a crash");
        assert!(store.delete(&s.id).is_err());
        drop(live);
        let l = store.list();
        assert!(l[0].recovered && l[0].steps == 3 && l[0].first_step == "اضغط «زرار 0»");
        assert_eq!(store.load(&s.id).unwrap(), s);
        // a half-written list beside it changes nothing
        std::fs::write(d.0.join(&s.id).join("session.tmp"), b"{").unwrap();
        assert_eq!(store.load(&s.id).unwrap(), s);
    }

    #[test]
    fn a_discarded_recording_leaves_nothing_and_its_neighbour_stays() {
        let d = Scratch::new("store-delete");
        let store = Store::new(d.0.clone());
        let (a, la) = recorded(&store);
        let (b, lb) = recorded(&store);
        assert_ne!(a.id, b.id);
        drop((la, lb));
        store.delete(&a.id).unwrap();
        assert!(!d.0.join(&a.id).exists());
        assert_eq!(store.list().len(), 1);
        for bad in ["..", "../x", "", "a/b", "a\\b", "C:"] {
            assert!(store.delete(bad).is_err(), "{bad}");
        }
        std::fs::create_dir(d.0.join("mine")).unwrap();
        assert!(store.delete("mine").is_err(), "a folder that is not a recording");
    }

    #[test]
    fn pictures_of_deleted_steps_go_when_the_review_is_over() {
        let d = Scratch::new("store-sweep");
        let store = Store::new(d.0.clone());
        let (s, _live) = recorded(&store);
        let mut r = Review::new(s);
        let id = r.session().steps[1].id;
        r.delete(&[id]);
        assert_eq!(store.sweep(r.session()).unwrap(), 1);
        assert_eq!(store.sweep(r.session()).unwrap(), 0);
        assert!(r.session().guide(&store, |_, _| {}).is_ok());
    }

    #[test]
    fn a_hidden_part_of_a_step_is_gone_from_the_guide() {
        let d = Scratch::new("store-hide");
        let store = Store::new(d.0.clone());
        let (s, _live) = recorded(&store);
        let mut r = Review::new(s);
        let step = r.session().steps[0].clone();
        let shot = step.shot.unwrap();
        let mut e = Editor::new(store.document(&r.session().id, &shot).unwrap());
        e.add_picture(pic());
        e.add(COLORS[0], 1., Shape::Hide { at: Area::new(20., 10., 10., 10.), cover: Cover::Solid, seed: 1 });
        let kept = store.keep(&r.session().id, e.doc(), Some(&shot)).unwrap();
        assert_eq!(kept.file, shot.file);
        assert_eq!(kept.inserted.len(), 1);
        assert_eq!(store.document(&r.session().id, &kept).unwrap(), *e.doc());
        r.set_shot(step.id, kept);
        let mut seen = Vec::new();
        let g = r.session().guide(&store, |i, n| seen.push((i, n))).unwrap();
        assert_eq!(seen, [(1, 3), (2, 3), (3, 3)]);
        let p = file::read_picture(&g.steps[0].picture.as_ref().unwrap().png).unwrap();
        let i = ((11 * p.w + 21) * 4) as usize;
        assert_ne!(p.rgba[i], 250);
    }

    #[test]
    fn a_lost_picture_fails_the_report_and_a_wrong_list_is_refused() {
        let d = Scratch::new("store-lost");
        let store = Store::new(d.0.clone());
        let (mut s, _live) = recorded(&store);
        std::fs::remove_file(d.0.join(&s.id).join("p0002.png")).unwrap();
        assert!(s.guide(&store, |_, _| {}).is_err());
        s.steps[0].shot.as_mut().unwrap().file = "../../secret.png".into();
        store.save(&s).unwrap();
        assert!(store.load(&s.id).is_err());
    }
}
