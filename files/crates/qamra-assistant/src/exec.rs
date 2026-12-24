//! Carries out the steps of an approval, one after the other.
//!
//! This is the only place that changes anything. It trusts neither the plan nor the time that passed: every step is checked again right
//! before it is done, by the same rules as when it was proposed.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::journal::{Journal, Outcome, Undo};
use crate::ops::{Ops, Seen};
use crate::paths::{Refusal, Rules, WinPath};
use crate::plan::{self, Action, Approval, Status};
use crate::say;

fn same_item(p: &WinPath, was: &Seen, ops: &dyn Ops) -> Result<(), String> {
    let real = ops.real(p)?;
    if real.as_str() != p.as_str() {
        return Err(Refusal::Elsewhere.text());
    }
    match ops.seen(p) {
        None => Err(plan::gone()),
        Some(now) if now == *was => Ok(()),
        Some(_) => Err(say("اتغير بعد ما وافقت، فسبناه.", "It changed after you approved, so we left it.")),
    }
}

/// The second look, right before the step.
pub fn check(a: &Action, rules: &Rules, ops: &dyn Ops) -> Result<(), String> {
    match a {
        Action::Recycle { path, seen } => {
            rules.may_change(path).map_err(Refusal::text)?;
            same_item(path, seen, ops)
        }
        Action::Move { from, to, seen } | Action::Rename { from, to, seen } => {
            rules.may_change(from).map_err(Refusal::text)?;
            same_item(from, seen, ops)?;
            let dir = to.parent().ok_or_else(|| Refusal::Drive.text())?;
            rules.may_change(to).map_err(Refusal::text)?;
            rules.may_fill(&dir).map_err(Refusal::text)?;
            if ops.real(&dir)?.as_str() != dir.as_str() {
                return Err(Refusal::Elsewhere.text());
            }
            if !to.same(from) && ops.seen(to).is_some() {
                return Err(say("فيه ملف بنفس الاسم هناك.", "There is already an item with that name."));
            }
            Ok(())
        }
        Action::End { process } => match ops.process(process.pid) {
            Some(now) if now.protected => Err(plan::protected()),
            Some(now) if now == *process => Ok(()),
            _ => Err(say("البرنامج قفل من نفسه.", "The program has already closed.")),
        },
        Action::StartupOff { id, .. } => match ops.startup().iter().find(|s| s.id == *id) {
            Some(s) if s.machine => Err(say("محتاج مدير الجهاز.", "It needs an administrator.")),
            Some(s) if s.enabled => Ok(()),
            Some(_) => Err(say("ده مقفول فعلًا.", "It is already off.")),
            None => Err(plan::gone()),
        },
        // (each file is looked at when its turn comes)
        Action::CleanTemp { .. } => Ok(()),
    }
}

/// The value that switches a startup entry off, in the form Task Manager writes (see `rf_startup::approved`).
fn off_value() -> Vec<u8> {
    let filetime = crate::now_ms().saturating_mul(10_000).saturating_add(116_444_736_000_000_000);
    3u32.to_le_bytes().into_iter().chain(filetime.to_le_bytes()).collect()
}

fn act(a: &Action, ops: &dyn Ops, stop: &AtomicBool) -> Result<(Outcome, Option<Undo>), String> {
    let done = |u| Ok((Outcome::Done, u));
    match a {
        Action::Recycle { path, .. } => done(Some(Undo::Restore(vec![(path.clone(), ops.recycle(path)?)]))),
        Action::Move { from, to, seen } | Action::Rename { from, to, seen } => {
            ops.rename(from, to)?;
            done(Some(Undo::MoveBack { from: from.clone(), to: to.clone(), seen: *seen }))
        }
        Action::End { process } => {
            ops.end(process)?;
            done(None)
        }
        Action::StartupOff { id, .. } => {
            let before = ops.startup_value(id);
            let wrote = off_value();
            ops.set_startup_value(id, Some(&wrote))?;
            done(Some(Undo::Startup { id: id.clone(), before, wrote }))
        }
        Action::CleanTemp { items, .. } => {
            let mut gone = Vec::new();
            for (p, seen) in items {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                // a file in use, one that changed, one that became a link: left where it is
                if ops.in_temp(p)
                    && same_item(p, seen, ops).is_ok()
                    && let Ok(bin) = ops.recycle(p)
                {
                    gone.push((p.clone(), bin));
                }
            }
            if gone.is_empty() {
                return Err(say("الملفات دي مستخدمة دلوقتي.", "These files are in use right now."));
            }
            let (n, left) = (gone.len(), items.len() - gone.len());
            Ok((if left == 0 { Outcome::Done } else { Outcome::Partly(n, left) }, Some(Undo::Restore(gone))))
        }
    }
}

/// Runs the approved steps. `tell` hears each step's status. `stop` ends the run after the step (or the file) in hand; what is done stays
/// done and can be undone from the log. A failed step does not stop the others: each was approved by itself.
pub fn run(yes: &Approval, rules: &Rules, ops: &dyn Ops, journal: &std::sync::Mutex<Journal>, stop: &AtomicBool, tell: &mut dyn FnMut(u32, Status)) {
    let log = || journal.lock().unwrap_or_else(|e| e.into_inner());
    for (id, action) in yes.steps() {
        if stop.load(Ordering::Relaxed) {
            tell(*id, Status::Skipped);
            continue;
        }
        tell(*id, Status::Running);
        if let Err(why) = check(action, rules, ops) {
            tell(*id, Status::Failed(None, why));
            continue;
        }
        let entry = match log().start(action) {
            Ok(n) => n,
            Err(e) => {
                log::warn!("assistant journal: {e}");
                tell(*id, Status::Failed(None, say("مقدرناش نسجل الخطوة، فمنفذناهاش.", "We could not log the step, so we did not run it.")));
                continue;
            }
        };
        let (outcome, undo, status) = match act(action, ops, stop) {
            Ok((o, u)) => (o, u, Status::Done(entry)),
            Err(why) => (Outcome::Failed(why.clone()), None, Status::Failed(Some(entry), why)),
        };
        if let Err(e) = log().end(entry, outcome, undo) {
            log::warn!("assistant journal: {e}");
        }
        tell(*id, status);
    }
}

/// A PC made of maps, for the tests of this crate.
#[cfg(test)]
pub(crate) mod fake {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use super::*;
    use crate::ops::{Proc, StartupItem};
    use crate::paths::wp;

    #[derive(Default)]
    pub struct State {
        pub files: BTreeMap<String, Seen>,
        links: BTreeMap<String, String>,
        bin: BTreeMap<String, Seen>,
        procs: Vec<Proc>,
        startup: Vec<StartupItem>,
        values: BTreeMap<String, Vec<u8>>,
        pub clock: u64,
    }
    pub struct Fake(pub Mutex<State>);

    pub fn temp_file(name: &str) -> std::path::PathBuf {
        let f = std::env::temp_dir().join(format!("qamra-assistant-{name}-{}", std::process::id()));
        let _ = std::fs::remove_file(&f);
        f
    }

    impl Fake {
        pub fn new() -> Fake {
            Fake(Mutex::new(State::default()))
        }
        fn put(&self, p: &str, dir: bool) {
            let mut s = self.0.lock().unwrap();
            s.clock += 1;
            let t = s.clock;
            s.files.insert(wp(p).as_str().to_string(), Seen { dir, len: 10, modified: t, created: t });
        }
        pub fn file(&self, p: &str) {
            self.put(p, false)
        }
        pub fn dir(&self, p: &str) {
            self.put(p, true)
        }
        pub fn link(&self, from: &str, to: &str) {
            self.0.lock().unwrap().links.insert(from.into(), to.into());
        }
        pub fn runs(&self, pid: u32, name: &str, protected: bool) {
            self.0.lock().unwrap().procs.push(Proc { pid, name: name.into(), started: pid as u64, protected });
        }
        pub fn startup_item(&self, name: &str, enabled: bool, machine: bool) {
            self.0.lock().unwrap().startup.push(StartupItem { id: format!("run:{name}"), name: name.into(), enabled, machine });
        }
        fn key(s: &State, p: &WinPath) -> Option<String> {
            s.files.keys().find(|k| wp(k).same(p)).cloned()
        }
    }

    impl Ops for Fake {
        fn real(&self, p: &WinPath) -> Result<WinPath, String> {
            let s = self.0.lock().unwrap();
            if let Some((_, to)) = s.links.iter().find(|(k, _)| wp(k).same(p)) {
                return Ok(wp(to));
            }
            // (folders the test did not make are taken as there)
            Ok(Self::key(&s, p).map(|k| wp(&k)).unwrap_or_else(|| p.clone()))
        }
        fn seen(&self, p: &WinPath) -> Option<Seen> {
            let s = self.0.lock().unwrap();
            Self::key(&s, p).map(|k| s.files[&k])
        }
        fn recycle(&self, p: &WinPath) -> Result<String, String> {
            let mut s = self.0.lock().unwrap();
            let k = Self::key(&s, p).ok_or("gone")?;
            let seen = s.files.remove(&k).unwrap();
            s.clock += 1;
            let bin = format!("$R{}", s.clock);
            s.bin.insert(bin.clone(), seen);
            Ok(bin)
        }
        fn restore(&self, original: &WinPath, in_bin: &str) -> Result<(), String> {
            let mut s = self.0.lock().unwrap();
            if Self::key(&s, original).is_some() {
                return Err("taken".into());
            }
            let seen = s.bin.remove(in_bin).ok_or("not in the bin")?;
            s.files.insert(original.as_str().into(), seen);
            Ok(())
        }
        fn rename(&self, from: &WinPath, to: &WinPath) -> Result<(), String> {
            let mut s = self.0.lock().unwrap();
            let k = Self::key(&s, from).ok_or("gone")?;
            let seen = s.files.remove(&k).unwrap();
            s.files.insert(to.as_str().into(), seen);
            Ok(())
        }
        fn process(&self, pid: u32) -> Option<Proc> {
            self.0.lock().unwrap().procs.iter().find(|p| p.pid == pid).cloned()
        }
        fn end(&self, p: &Proc) -> Result<(), String> {
            self.0.lock().unwrap().procs.retain(|q| q.pid != p.pid);
            Ok(())
        }
        fn startup(&self) -> Vec<StartupItem> {
            self.0.lock().unwrap().startup.clone()
        }
        fn startup_value(&self, id: &str) -> Option<Vec<u8>> {
            self.0.lock().unwrap().values.get(id).cloned()
        }
        fn set_startup_value(&self, id: &str, value: Option<&[u8]>) -> Result<(), String> {
            let mut s = self.0.lock().unwrap();
            match value {
                Some(v) => s.values.insert(id.into(), v.to_vec()),
                None => s.values.remove(id),
            };
            Ok(())
        }
        fn temp_items(&self) -> Vec<(WinPath, Seen, u64)> {
            self.0.lock().unwrap().files.iter().filter(|(k, _)| k.starts_with(r"T:\Temp\")).map(|(k, s)| (wp(k), *s, s.len)).collect()
        }
        fn in_temp(&self, p: &WinPath) -> bool {
            p.inside(&wp(r"T:\Temp"))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::fake::{Fake, temp_file};
    use super::*;
    use crate::paths::{test_rules, wp};
    use crate::plan::{Plan, Wish, resolve};

    fn plan_of(wishes: &[Wish], pc: &Fake) -> Plan {
        let mut p = Plan::default();
        for w in wishes {
            let id = p.add(resolve(w, &test_rules(), pc).unwrap(), "").unwrap();
            p.tick(id, true);
        }
        p
    }

    fn go(p: &mut Plan, pc: &Fake, j: &Mutex<Journal>, stop: &AtomicBool) {
        let shown = p.shown();
        let yes = p.approve(&shown).unwrap();
        run(&yes, &test_rules(), pc, j, stop, &mut |id, s| p.set(id, s));
        p.finish_if_done();
    }

    #[test]
    fn steps_run_are_logged_and_come_back() {
        let f = temp_file("exec-run");
        let pc = Fake::new();
        pc.file(r"D:\Work\a");
        pc.file(r"D:\Work\b");
        pc.dir(r"D:\Work\Old");
        pc.startup_item("Chat", true, false);
        let mut p = plan_of(
            &[Wish::Recycle { path: r"D:\Work\a".into() }, Wish::Move { path: r"D:\Work\b".into(), folder: r"D:\Work\Old".into() }, Wish::StartupOff { name: "Chat".into() }],
            &pc,
        );
        let j = Mutex::new(Journal::open(&f));
        go(&mut p, &pc, &j, &AtomicBool::new(false));
        assert_eq!(p.state, plan::State::Finished);
        assert!(p.steps.iter().all(|s| matches!(s.status, Status::Done(_))), "{:?}", p.steps);
        assert!(pc.seen(&wp(r"D:\Work\a")).is_none());
        assert!(pc.seen(&wp(r"D:\Work\Old\b")).is_some());
        assert_eq!(pc.startup_value("run:Chat").unwrap()[..4], [3, 0, 0, 0]);
        let ids: Vec<u64> = j.lock().unwrap().entries().map(|e| e.id).collect();
        for id in ids {
            j.lock().unwrap().undo(id, &pc).unwrap();
        }
        assert!(pc.seen(&wp(r"D:\Work\a")).is_some());
        assert!(pc.seen(&wp(r"D:\Work\b")).is_some());
        assert_eq!(pc.startup_value("run:Chat"), None);
        let _ = std::fs::remove_file(f);
    }

    #[test]
    fn what_changed_after_the_yes_is_left_alone() {
        let f = temp_file("exec-changed");
        let pc = Fake::new();
        for n in ["a", "b", "c"] {
            pc.file(&format!(r"D:\Work\{n}"));
        }
        pc.runs(70, "app.exe", false);
        let mut p = plan_of(
            &[Wish::Recycle { path: r"D:\Work\a".into() }, Wish::Recycle { path: r"D:\Work\b".into() }, Wish::Recycle { path: r"D:\Work\c".into() }, Wish::End { pid: 70 }],
            &pc,
        );
        // a was written again, b became a link into Windows, the process id now belongs to another program; c is as it was
        pc.file(r"D:\Work\a");
        pc.link(r"D:\Work\b", r"C:\Windows\explorer.exe");
        pc.end(&pc.process(70).unwrap()).unwrap();
        pc.0.lock().unwrap().clock = 0;
        pc.runs(70, "other.exe", false);
        let j = Mutex::new(Journal::open(&f));
        go(&mut p, &pc, &j, &AtomicBool::new(false));
        let failed: Vec<bool> = p.steps.iter().map(|s| matches!(s.status, Status::Failed(None, _))).collect();
        assert_eq!(failed, [true, true, false, true]);
        assert!(pc.seen(&wp(r"D:\Work\a")).is_some() && pc.seen(&wp(r"D:\Work\b")).is_some() && pc.process(70).is_some());
        assert_eq!(j.lock().unwrap().entries().count(), 1, "only what was started is in the log");
        let _ = std::fs::remove_file(f);
    }

    #[test]
    fn stop_leaves_the_rest() {
        let f = temp_file("exec-stop");
        let pc = Fake::new();
        pc.file(r"D:\Work\a");
        pc.file(r"D:\Work\b");
        let mut p = plan_of(&[Wish::Recycle { path: r"D:\Work\a".into() }, Wish::Recycle { path: r"D:\Work\b".into() }], &pc);
        let shown = p.shown();
        let yes = p.approve(&shown).unwrap();
        let stop = AtomicBool::new(false);
        let j = Mutex::new(Journal::open(&f));
        run(&yes, &test_rules(), &pc, &j, &stop, &mut |id, s| {
            if matches!(s, Status::Done(_)) {
                stop.store(true, Ordering::Relaxed);
            }
            p.set(id, s);
        });
        assert!(matches!(p.steps[0].status, Status::Done(_)));
        assert_eq!(p.steps[1].status, Status::Skipped);
        assert!(pc.seen(&wp(r"D:\Work\b")).is_some());
        let _ = std::fs::remove_file(f);
    }

    #[test]
    fn nothing_runs_that_cannot_be_logged() {
        let pc = Fake::new();
        pc.file(r"D:\Work\a");
        let mut p = plan_of(&[Wish::Recycle { path: r"D:\Work\a".into() }], &pc);
        // (a file stands where the log's folder should be)
        let blocker = temp_file("exec-nolog");
        std::fs::write(&blocker, b"x").unwrap();
        let j = Mutex::new(Journal::open(&blocker.join("log")));
        go(&mut p, &pc, &j, &AtomicBool::new(false));
        assert!(matches!(p.steps[0].status, Status::Failed(None, _)));
        assert!(pc.seen(&wp(r"D:\Work\a")).is_some());
        let _ = std::fs::remove_file(blocker);
    }

    #[test]
    fn cleaning_takes_only_the_files_that_were_shown() {
        let f = temp_file("exec-temp");
        let pc = Fake::new();
        pc.file(r"T:\Temp\a");
        pc.file(r"T:\Temp\b");
        let mut p = plan_of(&[Wish::CleanTemp], &pc);
        pc.file(r"T:\Temp\b");
        pc.file(r"T:\Temp\later");
        let j = Mutex::new(Journal::open(&f));
        go(&mut p, &pc, &j, &AtomicBool::new(false));
        assert!(pc.seen(&wp(r"T:\Temp\a")).is_none());
        assert!(pc.seen(&wp(r"T:\Temp\b")).is_some() && pc.seen(&wp(r"T:\Temp\later")).is_some());
        assert_eq!(j.lock().unwrap().entries().next().unwrap().outcome, Outcome::Partly(1, 1));
        let _ = std::fs::remove_file(f);
    }

    #[test]
    fn a_step_kept_in_a_file_cannot_smuggle_a_path() {
        // the journal and the plan are read back through the same rules
        assert!(serde_json::from_str::<WinPath>(r#""D:\\Work\\..\\Windows""#).is_err());
    }
}
