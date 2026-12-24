//! What the page calls. Every function here may take long and belongs on a worker. On anything but Windows each says so.

use std::sync::atomic::AtomicBool;

use crate::guard::{Protected, Roots};
use crate::model::{App, Link};
use crate::store::{Limit, Now, Store};
use crate::trial::{Answer, Trial};

/// How the app's own uninstaller ended, by what Windows lists afterwards and not by what the uninstaller says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Uninstalled {
    Removed,
    /// It ended, and the app is still listed.
    StillThere,
    /// The user stopped waiting; its window stays open.
    StoppedWaiting,
    /// No to Windows' question.
    Declined,
    /// There is none, or its file is gone.
    Missing,
}

/// Why something was not done. The page writes it out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    Protected(Protected),
    /// The app's folder is not known for certain, or holds other apps too: a limit might hit them.
    FolderNotCertain,
    /// No program found in its folder, or too many.
    NoPrograms,
    /// Windows Firewall is off, or this PC's rules do not count (a company's policy).
    FirewallOff,
    /// It still runs after it was asked to close.
    StillOpen,
    Declined,
    /// Some steps did not take.
    Partly(usize),
    /// The Recycle Bin of that drive takes no items, so they would be deleted for good.
    NoBin,
    /// A registry key could not be copied, so nothing was removed.
    NoBackup,
    /// It could not be promised that the app comes back by itself when nobody confirms: others may change its folder, or a name in it
    /// cannot be written in a task.
    NoWayBack,
    Failed,
    NotWindows,
}

pub type Res<T> = Result<T, Refused>;

#[derive(Clone, Debug)]
pub struct Row {
    pub app: App,
    pub protected: Option<Protected>,
}

#[derive(Clone, Debug, Default)]
pub struct List {
    pub rows: Vec<Row>,
    pub roots: Roots,
}

impl List {
    pub fn apps(&self) -> Vec<App> {
        self.rows.iter().map(|r| r.app.clone()).collect()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Details {
    pub links: Vec<Link>,
    /// The app's own program, when it is clear which one that is.
    pub main: Option<String>,
    /// Whether limits can be put on it, and if not, why.
    pub limits: Option<Refused>,
}

/// What a removal of leftovers did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Removed {
    /// The removal's id in the notes; `None`: nothing was changed.
    pub id: Option<String>,
    /// Names of what was not removed.
    pub left: Vec<String>,
    pub bytes: u64,
    pub declined: bool,
}

/// What turning apps off did: each app's result, and the question that is now open about those that were.
#[derive(Clone, Debug, Default)]
pub struct TurnedOff {
    pub apps: Vec<(String, Res<()>)>,
    pub trial: Option<Trial>,
}

/// How a digital signature stands. `None` from [`signed`]: no program of the app was found to look at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signed {
    Valid,
    /// Signed, but Windows does not accept it.
    Broken,
    No,
}

#[cfg(windows)]
pub use real::*;
#[cfg(not(windows))]
pub use none::*;

#[cfg(windows)]
mod real {
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::job::Op;
    use crate::link::{Claim, folder_of, limited_programs, links};
    use crate::model::{Act, Item, Kind};
    use crate::store::{LimitKind, Removal, Switched, new_id, now_filetime, now_secs};
    use crate::win::admin::{self, Outcome};
    use crate::win::{deny, firewall, look, reg, run};

    pub use crate::win::admin::{ARG, helper_main};

    fn failed(e: impl std::fmt::Display) -> Refused {
        log::warn!("apps: {e}");
        Refused::Failed
    }

    pub fn list(store: &Store) -> Res<List> {
        let roots = look::roots();
        let mut apps = look::apps();
        for d in store.read().map(|n| n.folders).unwrap_or_default() {
            apps.extend(look::portable(&d));
        }
        Ok(List { rows: apps.into_iter().map(|app| Row { protected: crate::guard::protected(&app, &roots), app }).collect(), roots })
    }

    /// Whether the folder the user picked can be listed as a program that runs without installing.
    pub fn add_folder(dir: &str, store: &Store) -> Res<()> {
        if look::roots().forbidden(dir) || look::portable(dir).is_none() {
            return Err(Refused::FolderNotCertain);
        }
        if look::programs(dir).is_none_or(|p| p.is_empty()) {
            return Err(Refused::NoPrograms);
        }
        let dir = dir.trim_end_matches('\\').to_string();
        store.change(|n| if !n.folders.iter().any(|f| crate::winpath::same(f, &dir)) { n.folders.push(dir) }).map_err(failed)
    }

    pub fn signed(app: &App) -> Option<Signed> {
        // (a Store package cannot be installed without a signature Windows accepts)
        if app.kind == Kind::Store {
            return Some(Signed::Valid);
        }
        let programs = match &app.location {
            Some(l) if app.icon_file().is_none() => look::programs(l).unwrap_or_default(),
            _ => Vec::new(),
        };
        let p = look::main_program(app, &programs)?;
        Some(match rf_win::signature::read(Path::new(&p)) {
            None => Signed::No,
            Some(s) if s.verdict.is_ok() => Signed::Valid,
            Some(_) => Signed::Broken,
        })
    }

    /// The app's folder and the programs a limit would cover.
    fn covered(app: &App, all: &[App], roots: &Roots, keep_uninstaller: bool) -> Res<(Claim, Vec<String>)> {
        if let Some(p) = crate::guard::protected(app, roots) {
            return Err(Refused::Protected(p));
        }
        let claim = folder_of(app, all, roots).filter(|c| c.sure == crate::model::Sure::Certain).ok_or(Refused::FolderNotCertain)?;
        // the folder itself must be a plain one, not a way into another
        let real = Path::new(&claim.path).canonicalize().map(|p| look::plain(&p)).unwrap_or_default();
        if !look::real_dir(Path::new(&claim.path)) || !crate::winpath::same(&real, &look::long(&claim.path)) {
            return Err(Refused::FolderNotCertain);
        }
        let programs = limited_programs(app, Some(&claim), &look::programs(&claim.path).ok_or(Refused::NoPrograms)?, roots, keep_uninstaller);
        if programs.is_empty() { Err(Refused::NoPrograms) } else { Ok((claim, programs)) }
    }

    pub fn details(app: &App, all: &[App], stop: &AtomicBool) -> Res<Details> {
        let roots = look::roots();
        let mut found = links(app, all, &roots, &look::facts(), &look::Disk);
        for l in &mut found {
            if let Item::Folder(p) = &l.item {
                let start = std::time::Instant::now();
                let enough = || stop.load(std::sync::atomic::Ordering::Relaxed) || start.elapsed().as_secs() > 60;
                l.size = rf_win::foldersize::folder_size(Path::new(p), &enough, &mut |_| {}).ok().map(|s| s.bytes);
            }
        }
        let programs = app.location.clone().or_else(|| folder_of(app, all, &roots).map(|c| c.path)).filter(|l| !roots.forbidden(l)).and_then(|l| look::programs(&l)).unwrap_or_default();
        Ok(Details { links: found, main: look::main_program(app, &programs), limits: covered(app, all, &roots, true).err() })
    }

    pub fn installed(app: &App) -> bool {
        run::installed(app)
    }

    pub fn uninstall(app: &App, stop: &AtomicBool) -> Res<Uninstalled> {
        if let Some(p) = crate::guard::protected(app, &look::roots()) {
            return Err(Refused::Protected(p));
        }
        run::uninstall(app, stop).map_err(failed)
    }

    /// Removes the picked leftovers: folders and shortcuts to the Recycle Bin, registry keys after a copy, and what starts by itself
    /// is switched off. The way back is written before anything changes.
    pub fn remove(app: &App, picked: &[Link], store: &Store) -> Res<Removed> {
        let roots = look::roots();
        if let Some(p) = crate::guard::protected(app, &roots) {
            return Err(Refused::Protected(p));
        }
        let mut out = Removed::default();
        let mut paths: Vec<(PathBuf, u64)> = Vec::new();
        let mut keys = Vec::new();
        for l in picked {
            match (l.act(), &l.item) {
                (Act::Recycle, _) => match run::may_go(l, &roots) {
                    Some(p) => paths.push((p, l.size.unwrap_or(0))),
                    None => out.left.push(l.name()),
                },
                (Act::BackupAndDelete, Item::Key(k)) => {
                    if !crate::guard::may_change_key(k) {
                        out.left.push(l.name());
                    } else if reg::exists(k) {
                        keys.push((k.clone(), reg::tree(k).ok_or(Refused::NoBackup)?));
                    }
                }
                (Act::SwitchOff, _) => {}
                _ => out.left.push(l.name()),
            }
        }
        let files: Vec<PathBuf> = paths.iter().map(|p| p.0.clone()).collect();
        if !files.is_empty() && rf_win::fastrecycle::bin_refuses_any(&files) {
            return Err(Refused::NoBin);
        }
        let id = new_id();
        let mut note = Removal { id: id.clone(), app_name: app.name.clone(), when: now_secs(), files: Vec::new(), keys, switched: Switched::of(picked, &|k, n| reg::data(k, n)) };
        if !note.keys.is_empty() {
            store.back_up(&id, &app.name, &note.keys).map_err(|e| { failed(e); Refused::NoBackup })?;
        }
        if files.is_empty() && note.is_empty() {
            return Ok(out);
        }
        store.change(|n| n.removals.push(note.clone())).map_err(failed)?;
        // switches first: a service that still runs holds its files
        let mut ops: Vec<Op> = note.switched.off(now_filetime());
        ops.extend(note.keys.iter().map(|(k, _)| Op::DeleteKey(k.clone())));
        let steps = if ops.is_empty() { Ok(Outcome::Done) } else { admin::run(&ops, &store.dir) };
        match steps {
            Ok(Outcome::Done) => {}
            Ok(o) => {
                out.declined = o == Outcome::Declined;
                out.left.extend(ops.iter().filter(|op| !admin::is_done(op)).map(shown));
            }
            Err(e) => {
                failed(e);
                out.left.extend(ops.iter().filter(|op| !admin::is_done(op)).map(shown));
            }
        }
        match run::recycle(&files) {
            Ok(done) => note.files = done,
            Err(e) => {
                failed(e);
            }
        }
        for (p, size) in &paths {
            if p.exists() { out.left.push(crate::winpath::name(&p.to_string_lossy()).to_string()) } else { out.bytes += size }
        }
        store.change(|n| if let Some(r) = n.removals.iter_mut().find(|r| r.id == id) { r.files = note.files.clone() }).map_err(failed)?;
        out.id = Some(id);
        Ok(out)
    }

    fn shown(op: &Op) -> String {
        match op {
            Op::DeleteKey(k) | Op::RestoreKey { key: k, .. } => k.shown(),
            Op::Startup { name, .. } | Op::Service { name, .. } => name.clone(),
            Op::Task { path, .. } => path.clone(),
            Op::Deny { exe, .. } => exe.clone(),
            Op::Block { id, .. } | Op::Unblock { id } => id.clone(),
        }
    }

    /// Puts a removal back: files from the bin, keys and switches. Returns what could not be put back.
    pub fn restore(id: &str, store: &Store) -> Res<usize> {
        let note = store.read().map_err(failed)?.removals.into_iter().find(|r| r.id == id).ok_or(Refused::Failed)?;
        let pairs: Vec<(PathBuf, PathBuf)> = note.files.iter().map(|(a, b)| (a.into(), b.into())).collect();
        let files = rf_win::recycle::restore_moved(&pairs, &|| false);
        let ops = note.restore();
        let left = match if ops.is_empty() { Outcome::Done } else { admin::run(&ops, &store.dir).map_err(failed)? } {
            Outcome::Done => 0,
            Outcome::Declined => return Err(Refused::Declined),
            Outcome::Left(n) => n,
        } + files.gone + files.taken.len();
        if left == 0 {
            store.change(|n| n.removals.retain(|r| r.id != id)).map_err(failed)?;
        }
        Ok(left)
    }

    fn apply(limit: Limit, store: &Store) -> Res<()> {
        // written first: if anything stops here, the limit is in the list and can be undone
        store.change(|n| n.limits.push(limit.clone())).map_err(failed)?;
        let ops = limit.apply(now_filetime());
        let forget = || if admin::is_done(&ops[0]) { Ok(()) } else { store.change(|n| n.limits.retain(|l| l.id != limit.id)).map_err(failed) };
        match admin::run(&ops, &store.dir).map_err(failed)? {
            Outcome::Done => Ok(()),
            Outcome::Declined => {
                forget()?;
                Err(Refused::Declined)
            }
            Outcome::Left(_) => {
                forget()?;
                Err(Refused::Failed)
            }
        }
    }

    /// `covered`: the programs the limit is meant for; the folder's others are written down as left out.
    fn new_limit(app: &App, folder: String, covered: &[String], kind: LimitKind) -> Limit {
        let left_out = look::programs(&folder).unwrap_or_default().into_iter().filter(|p| !covered.contains(p)).collect();
        Limit { id: new_id(), app_id: app.id.clone(), app_name: app.name.clone(), folder, since: now_secs(), kind, left_out, trial: None }
    }

    /// The limit that turns `app` off, after closing it. `None`: it is off already.
    fn off_limit(app: &App, all: &[App], store: &Store) -> Res<Option<Limit>> {
        let roots = look::roots();
        let (claim, programs) = covered(app, all, &roots, true)?;
        if store.read().map_err(failed)?.limits.iter().any(|l| l.is_off() && l.app_id == app.id) {
            return Ok(None);
        }
        let certain: Vec<Link> = links(app, all, &roots, &look::facts(), &look::Disk).into_iter().filter(|l| l.sure == crate::model::Sure::Certain).collect();
        // (one that somebody else closed before is left out, so turning on again does not open it)
        let denied: Vec<String> = programs.iter().filter(|p| !deny::denied(p).unwrap_or(false)).cloned().collect();
        let switched = Switched::of(&certain, &|k, n| reg::data(k, n));
        if denied.is_empty() && switched.is_empty() {
            return Err(Refused::NoPrograms);
        }
        let limit = new_limit(app, claim.path.clone(), &denied.clone(), LimitKind::Off { denied, switched });
        // (asked before the app is closed)
        if !admin::can_try(&limit.undo()) {
            return Err(Refused::NoWayBack);
        }
        if !run::close(&programs, &claim.path) {
            return Err(Refused::StillOpen);
        }
        Ok(Some(limit))
    }

    /// Closes the apps and keeps them from starting: Windows refuses to run their programs, and their start-up entries, services and
    /// tasks are switched off. Their files stay. All of them are one trial (SEC-13), so Windows asks once and so does Qomra: without
    /// [`answer`] they come back by themselves.
    pub fn turn_off(apps: &[App], all: &[App], store: &Store) -> TurnedOff {
        let mut out = TurnedOff::default();
        let mut limits: Vec<Limit> = Vec::new();
        for a in apps {
            let r = off_limit(a, all, store).map(|l| limits.extend(l));
            out.apps.push((a.name.clone(), r));
        }
        if limits.is_empty() {
            return out;
        }
        let id = new_id();
        for l in &mut limits {
            l.trial = Some(Trial { id: id.clone(), by: now_secs() + crate::trial::SETUP_SECS });
        }
        let ids: Vec<String> = limits.iter().map(|l| l.id.clone()).collect();
        let ops: Vec<Op> = limits.iter().flat_map(|l| l.apply(now_filetime())).collect();
        let back: Vec<Op> = limits.iter().flat_map(Limit::undo).collect();
        let result = match store.change(|n| n.limits.extend(limits.clone())) {
            Err(e) => Err(failed(e)),
            Ok(()) => match admin::try_out(&id, &ops, &back, &store.dir) {
                Ok(Outcome::Done) => Ok(()),
                Ok(Outcome::Left(n)) => Err(Refused::Partly(n)),
                Ok(Outcome::Declined) => Err(Refused::Declined),
                Err(e) => Err(failed(e)),
            },
        };
        if matches!(result, Ok(()) | Err(Refused::Partly(_))) {
            let trial = Trial { id, by: now_secs() + crate::trial::CONFIRM_SECS };
            let noted = store.change(|n| n.limits.iter_mut().filter(|l| ids.contains(&l.id)).for_each(|l| l.trial = Some(trial.clone())));
            if let Err(e) = noted {
                failed(e);
            }
            out.trial = Some(trial);
        } else if back.iter().all(admin::is_done) {
            let _ = store.change(|n| n.limits.retain(|l| !ids.contains(&l.id)));
        }
        if let Err(e) = result {
            for (name, r) in &mut out.apps {
                if r.is_ok() && limits.iter().any(|l| l.app_name == *name) {
                    *r = Err(e);
                }
            }
        }
        out
    }

    /// The user's answer to "is everything still working?", or no answer in time (undo). Windows asks nothing.
    pub fn answer(trial: &str, a: Answer, store: &Store) -> Res<()> {
        let mine: Vec<Limit> = store.read().map_err(failed)?.limits.into_iter().filter(|l| l.trial.as_ref().is_some_and(|t| t.id == trial)).collect();
        if mine.is_empty() {
            return Ok(());
        }
        let back: Vec<Op> = mine.iter().flat_map(Limit::undo).collect();
        if !admin::answer(trial, a, &back, &store.dir) {
            return Err(Refused::Failed);
        }
        let of = |l: &Limit| l.trial.as_ref().is_some_and(|t| t.id == trial);
        store.change(|n| match a {
            Answer::Keep => n.limits.iter_mut().filter(|l| of(l)).for_each(|l| l.trial = None),
            Answer::Undo => n.limits.retain(|l| !of(l)),
        }).map_err(failed)
    }

    pub fn block(app: &App, all: &[App], until: Option<i64>, store: &Store) -> Res<()> {
        let (claim, programs) = covered(app, all, &look::roots(), false)?;
        if !firewall::works().map_err(failed)? {
            return Err(Refused::FirewallOff);
        }
        // (a second block on the same app replaces the first: undo that one after the new one holds)
        let old: Vec<String> = store.read().map_err(failed)?.limits.iter().filter(|l| !l.is_off() && l.app_id == app.id).map(|l| l.id.clone()).collect();
        if !old.is_empty() {
            undo(&old, store)?;
        }
        apply(new_limit(app, claim.path, &programs.clone(), LimitKind::Offline { programs, until }), store)
    }

    pub fn undo(ids: &[String], store: &Store) -> Res<()> {
        // (one that still waits for its answer goes back without a question from Windows)
        let open: Vec<String> = store.read().map_err(failed)?.limits.iter().filter(|l| ids.contains(&l.id)).filter_map(|l| l.on_trial(now_secs()).map(|t| t.id.clone())).collect();
        for t in open {
            let _ = answer(&t, Answer::Undo, store);
        }
        let picked: Vec<Limit> = store.read().map_err(failed)?.limits.into_iter().filter(|l| ids.contains(&l.id)).collect();
        let mut ops: Vec<Op> = picked.iter().flat_map(Limit::undo).collect();
        // rules of ours that our notes lost
        ops.extend(ids.iter().filter(|i| !picked.iter().any(|l| l.id == **i)).map(|i| Op::Unblock { id: i.clone() }));
        // (a program that was removed or updated since has nothing to undo)
        ops.retain(|op| !matches!(op, Op::Deny { exe, on: false } if !Path::new(exe).exists()));
        let r = if ops.is_empty() { Outcome::Done } else { admin::run(&ops, &store.dir).map_err(failed)? };
        // each limit whose steps all took leaves the list, also when another one failed
        let done: Vec<String> = picked.iter().filter(|l| l.undo().iter().all(admin::is_done)).map(|l| l.id.clone()).collect();
        store.change(|n| n.limits.retain(|l| !done.contains(&l.id))).map_err(failed)?;
        match r {
            Outcome::Done => Ok(()),
            Outcome::Declined => Err(Refused::Declined),
            Outcome::Left(n) => Err(Refused::Partly(n)),
        }
    }

    /// Every limit with how it stands in Windows now. Blocks whose time is over leave the notes here.
    pub fn limits(store: &Store) -> Res<Vec<(Limit, Now)>> {
        let notes = store.read().map_err(failed)?.limits;
        let held = firewall::held().map_err(failed)?;
        let time = now_secs();
        let mut out = Vec::new();
        let mut back = Vec::new();
        for l in notes {
            // nobody confirmed it, and it was taken back while Qomra was closed
            if l.trial.is_some() && l.on_trial(time).is_none() && l.undo().iter().all(admin::is_done) {
                back.push(l.id);
                continue;
            }
            let mine: Vec<String> = if l.is_off() {
                l.programs().iter().filter(|p| deny::denied(p).unwrap_or(false)).cloned().collect()
            } else {
                held.iter().filter(|(i, _)| *i == l.id).map(|(_, p)| p.clone()).collect()
            };
            let there = look::programs(&l.folder).unwrap_or_default();
            let mut now = l.now(&mine, &there, time);
            // (switches only: nothing to hold on the files)
            if l.programs().is_empty() && now == Now::Ended {
                now = Now::Active;
            }
            out.push((l, now));
        }
        if !back.is_empty() {
            store.change(|n| n.limits.retain(|l| !back.contains(&l.id))).map_err(failed)?;
        }
        for (id, program) in held {
            match out.iter_mut().find(|(l, _)| l.id == id) {
                Some(_) => {}
                None => out.push((
                    Limit { id, app_id: String::new(), app_name: crate::winpath::name(&program).to_string(), folder: crate::winpath::parent(&program).unwrap_or_default().to_string(), since: 0, kind: LimitKind::Offline { programs: vec![program], until: None }, left_out: Vec::new(), trial: None },
                    Now::Active,
                )),
            }
        }
        let over: Vec<String> = out.iter().filter(|(l, n)| *n == Now::Ended && !l.is_off()).map(|(l, _)| l.id.clone()).collect();
        if !over.is_empty() && store.change(|n| n.limits.retain(|l| !over.contains(&l.id))).is_ok() {
            out.retain(|(l, _)| !over.contains(&l.id));
        }
        Ok(out)
    }

    pub fn undo_all(store: &Store) -> Res<()> {
        let ids: Vec<String> = limits(store)?.into_iter().map(|(l, _)| l.id).collect();
        if ids.is_empty() { Ok(()) } else { undo(&ids, store) }
    }

    /// Opens a browser through a proxy. It must not be running: a running one takes the window over and keeps its own settings.
    pub fn open_through(exe: &str, p: &crate::proxy::Proxy) -> Res<()> {
        let dir = crate::winpath::parent(exe).unwrap_or_default();
        if !crate::proxy::takes_proxy(exe) {
            return Err(Refused::Failed);
        }
        if rf_win::folder_procs::running_in(Path::new(dir)).iter().any(|(_, x)| crate::winpath::same(&look::plain(x), exe)) {
            return Err(Refused::StillOpen);
        }
        rf_win::shell::run_program(Path::new(exe), &p.argument(), Some(Path::new(dir))).map_err(failed)
    }

    /// Hours, minutes and seconds on this PC's clock.
    pub fn clock_now() -> (u32, u32, u32) {
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        (t.wHour.into(), t.wMinute.into(), t.wSecond.into())
    }
}

#[cfg(not(windows))]
mod none {
    use super::*;

    const NO: Refused = Refused::NotWindows;

    pub fn list(_: &Store) -> Res<List> {
        Err(NO)
    }
    pub fn add_folder(_: &str, _: &Store) -> Res<()> {
        Err(NO)
    }
    pub fn signed(_: &App) -> Option<Signed> {
        None
    }
    pub fn details(_: &App, _: &[App], _: &AtomicBool) -> Res<Details> {
        Err(NO)
    }
    pub fn installed(_: &App) -> bool {
        true
    }
    pub fn uninstall(_: &App, _: &AtomicBool) -> Res<Uninstalled> {
        Err(NO)
    }
    pub fn remove(_: &App, _: &[Link], _: &Store) -> Res<Removed> {
        Err(NO)
    }
    pub fn restore(_: &str, _: &Store) -> Res<usize> {
        Err(NO)
    }
    pub fn turn_off(apps: &[App], _: &[App], _: &Store) -> TurnedOff {
        TurnedOff { apps: apps.iter().map(|a| (a.name.clone(), Err(NO))).collect(), trial: None }
    }
    pub fn answer(_: &str, _: Answer, _: &Store) -> Res<()> {
        Err(NO)
    }
    pub fn block(_: &App, _: &[App], _: Option<i64>, _: &Store) -> Res<()> {
        Err(NO)
    }
    pub fn undo(_: &[String], _: &Store) -> Res<()> {
        Err(NO)
    }
    pub fn undo_all(_: &Store) -> Res<()> {
        Err(NO)
    }
    pub fn limits(_: &Store) -> Res<Vec<(Limit, Now)>> {
        Err(NO)
    }
    pub fn open_through(_: &str, _: &crate::proxy::Proxy) -> Res<()> {
        Err(NO)
    }
    pub fn clock_now() -> (u32, u32, u32) {
        (0, 0, 0)
    }
}
