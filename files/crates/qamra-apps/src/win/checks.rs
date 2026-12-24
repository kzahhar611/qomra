//! Checks on a real Windows, unattended: `cargo test -p qamra-apps -- --ignored`. They touch only a folder of their
//! own in Temp, a key of their own under HKCU and a program they start themselves. None of them needs the administrator.

use std::path::PathBuf;

use super::{deny, look, net, reg, run};
use crate::job::Op;
use crate::model::*;
use crate::trial::{Answer, Level};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let d = std::env::temp_dir().join(format!("qamra-apps-check-{}", crate::store::new_id()));
        std::fs::create_dir_all(&d).unwrap();
        Self(d.canonicalize().map(|p| PathBuf::from(look::plain(&p))).unwrap())
    }
    fn file(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
#[ignore = "real Windows"]
fn windows_places_are_known_and_closed() {
    let r = look::roots();
    assert!(crate::winpath::norm(&r.windows).is_some() && !r.program_files.is_empty() && !r.local.is_empty(), "{r:?}");
    for p in [&r.windows, &r.program_files[0], &r.local, &r.roaming, &r.profile, &r.program_data] {
        assert!(r.forbidden(p), "{p}");
    }
}

#[test]
#[ignore = "real Windows"]
fn apps_and_what_belongs_to_them_are_read() {
    let apps = look::apps();
    println!("{} apps, {} from the Store", apps.len(), apps.iter().filter(|a| a.kind == Kind::Store).count());
    assert!(!apps.is_empty());
    let f = look::facts();
    println!("services {}, tasks {}, start-up {}, shortcuts {}, app paths {}, rules {}", f.services.len(), f.tasks.len(), f.startup.len(), f.shortcuts.len(), f.app_paths.len(), f.rules.len());
    assert!(!f.services.is_empty() && !f.rules.is_empty());
    let r = look::roots();
    // nothing on the list may be a place that holds other things
    for a in &apps {
        for l in crate::link::links(a, &apps, &r, &f, &look::Disk) {
            match (&l.item, l.act()) {
                (Item::Folder(p), Act::Recycle) => assert!(r.may_recycle_folder(p), "{}: {p}", a.name),
                (Item::Key(k), Act::BackupAndDelete) => assert!(crate::guard::may_change_key(k), "{}: {}", a.name, k.shown()),
                _ => {}
            }
        }
    }
}

#[test]
#[ignore = "real Windows"]
fn a_key_goes_and_comes_back_whole() {
    let k = KeyRef::new(Hive::User, View::Native, format!(r"Software\QomraAppsCheck{}\App", crate::store::new_id()));
    let t = crate::job::Tree { values: vec![(String::new(), 1, vec![65, 0, 0, 0]), ("n".into(), 4, vec![1, 0, 0, 0])], keys: vec![("Sub".into(), crate::job::Tree { values: vec![("b".into(), 3, vec![1, 2])], keys: vec![] })] };
    reg::restore(&k, &t).unwrap();
    assert_eq!(reg::tree(&k).as_ref(), Some(&t));
    reg::delete(&k).unwrap();
    assert!(!reg::exists(&k));
    reg::restore(&k, &t).unwrap();
    assert_eq!(reg::tree(&k), Some(t));
    reg::delete(&KeyRef::new(k.hive, k.view, k.path.rsplit_once('\\').unwrap().0)).unwrap();
}

#[test]
#[ignore = "real Windows"]
fn a_program_that_is_turned_off_does_not_start_and_then_does() {
    let t = Temp::new();
    let exe = t.file("check.exe");
    std::fs::copy(std::path::Path::new(&look::roots().windows).join(r"System32\where.exe"), &exe).unwrap();
    let starts = || std::process::Command::new(&exe).arg("cmd").output().is_ok();
    assert!(starts());
    deny::set(&exe, true).unwrap();
    deny::set(&exe, true).unwrap();
    assert!(deny::denied(&exe).unwrap());
    assert!(!starts(), "Windows must refuse it");
    deny::set(&exe, false).unwrap();
    assert!(!deny::denied(&exe).unwrap());
    assert!(starts());
}

#[test]
#[ignore = "real Windows"]
fn the_way_through_a_junction_is_refused() {
    let t = Temp::new();
    std::fs::create_dir(t.0.join("real")).unwrap();
    std::fs::write(t.0.join(r"real\a.exe"), b"x").unwrap();
    let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J", &t.file("way"), &t.file("real")]).output().unwrap();
    assert!(made.status.success());
    assert!(deny::set(&t.file(r"way\a.exe"), true).is_err());
    assert!(!look::real_dir(&t.0.join("way")));
    std::fs::remove_dir(t.0.join("way")).unwrap();
}

#[test]
#[ignore = "real Windows"]
fn a_folder_goes_to_the_bin_and_comes_back() {
    let t = Temp::new();
    let d = t.0.join("leftover");
    std::fs::create_dir(&d).unwrap();
    std::fs::write(d.join("a.txt"), b"x").unwrap();
    let done = run::recycle(std::slice::from_ref(&d)).unwrap();
    assert!(!d.exists());
    assert_eq!(done.len(), 1, "without its place in the bin it could not be put back");
    let pairs: Vec<(PathBuf, PathBuf)> = done.iter().map(|(a, b)| (a.into(), b.into())).collect();
    let r = rf_win::recycle::restore_moved(&pairs, &|| false);
    assert_eq!(r.done.len(), 1);
    assert!(d.join("a.txt").exists());
}

#[test]
#[ignore = "real Windows"]
fn an_uninstaller_that_leaves_a_child_is_waited_for() {
    // (an "app" of our own: its uninstaller starts a second program and ends at once, as many do; the second one removes the entry)
    let t = Temp::new();
    let cmd = t.file("uninstall.exe");
    std::fs::copy(std::path::Path::new(&look::roots().windows).join(r"System32\cmd.exe"), &cmd).unwrap();
    let k = KeyRef::new(Hive::User, View::Native, format!(r"Software\QomraAppsCheck{}\App", crate::store::new_id()));
    reg::restore(&k, &Default::default()).unwrap();
    std::fs::write(t.file("one.cmd"), "@start \"\" /b \"%ComSpec%\" /c \"%~dp0two.cmd\"\r\n").unwrap();
    std::fs::write(t.file("two.cmd"), format!("@ping -n 5 127.0.0.1 >nul\r\n@reg delete \"HKCU\\{}\" /f\r\n", k.path)).unwrap();
    let mut a = App::named("Qomra check", "");
    a.key = Some(k.clone());
    a.uninstall = Some(format!(r#""{cmd}" /c "{}""#, t.file("one.cmd")));
    let start = std::time::Instant::now();
    let r = run::uninstall(&a, &std::sync::atomic::AtomicBool::new(false)).unwrap();
    println!("{r:?} after {:?}", start.elapsed());
    let _ = reg::delete(&KeyRef::new(k.hive, k.view, k.path.rsplit_once('\\').unwrap().0));
    assert_eq!(r, crate::pc::Uninstalled::Removed);
    assert!(start.elapsed().as_secs() >= 2, "the second process was not waited for");
}

#[test]
#[ignore = "real Windows"]
fn the_firewall_is_read_and_a_refused_step_changes_nothing() {
    println!("a block would hold: {:?}", super::firewall::works());
    let held = super::firewall::held().unwrap();
    let bad = Op::Block { id: crate::store::new_id(), exes: vec![r"C:\Windows\System32\svchost.exe".into()], until: None };
    assert!(super::admin::run(&[bad], &std::env::temp_dir()).is_err());
    assert_eq!(super::firewall::held().unwrap(), held);
}

/// A program of our own in Temp, switched off by `Op::Deny`, with a second step whose way back fails (nothing to delete): the rest
/// must come back all the same.
struct Tried {
    t: Temp,
    exe: String,
    id: String,
    ops: Vec<Op>,
    back: Vec<Op>,
}

impl Tried {
    fn new() -> Self {
        let t = Temp::new();
        let exe = t.file("a & b.exe");
        std::fs::copy(std::path::Path::new(&look::roots().windows).join(r"System32\where.exe"), &exe).unwrap();
        let ops = vec![Op::Deny { exe: exe.clone(), on: true }];
        let back = vec![Op::Deny { exe: exe.clone(), on: false }];
        Self { t, exe, id: crate::store::new_id(), ops, back }
    }
    fn starts(&self) -> bool {
        std::process::Command::new(&self.exe).arg("cmd").output().is_ok()
    }
    fn comes_back(&self, secs: u64) -> bool {
        let start = std::time::Instant::now();
        while start.elapsed().as_secs() < secs {
            if self.starts() {
                println!("back after {:?}", start.elapsed());
                return true;
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        false
    }
}

impl Drop for Tried {
    fn drop(&mut self) {
        for l in [Level::User, Level::System] {
            net::drop_net(&self.id, l, 40);
        }
        let _ = deny::set(&self.exe, false);
    }
}

#[test]
#[ignore = "real Windows"]
fn without_an_answer_it_comes_back_and_with_one_it_stays() {
    use super::admin::{Outcome, answer_in, try_in};
    let roots = crate::guard::Roots { windows: look::roots().windows, ..Default::default() };
    // Temp is the user's own, so this trial's net has the user's rights. Nobody answers: as if Qomra was closed.
    let (a, b, c) = (Tried::new(), Tried::new(), Tried::new());
    assert_eq!(deny::hold(&a.exe), crate::trial::Hold::Mine);
    for x in [&a, &b, &c] {
        assert_eq!(try_in(&roots, &x.id, &x.ops, &x.back, &x.t.0).unwrap(), Outcome::Done);
        assert!(!x.starts());
        assert!(!net::gone(&x.id, Level::User, 1));
    }
    assert!(answer_in(&roots, &b.id, Answer::Keep, &b.back, &b.t.0));
    assert!(net::gone(&b.id, Level::User, 1));
    assert!(answer_in(&roots, &c.id, Answer::Undo, &c.back, &c.t.0));
    assert!(c.starts() && net::gone(&c.id, Level::User, 1));
    assert!(a.comes_back(crate::trial::NET_SECS as u64 + 90), "nobody confirmed, and it stayed off");
    assert!(!b.starts(), "it was confirmed, and it came back");
    std::thread::sleep(std::time::Duration::from_secs(5));
    assert!(net::gone(&a.id, Level::User, 1), "the task must delete itself");
}

#[test]
#[ignore = "real Windows, as administrator"]
fn the_administrators_net_takes_every_step_back() {
    let x = Tried::new();
    // 40 steps are two tasks; the first step fails, because the switch it deletes was never there
    let key = KeyRef::new(Hive::User, View::Native, format!(r"Software\QomraAppsCheck{}", x.id));
    let mut back = vec![Op::Startup { key, name: "none".into(), value: None }];
    back.extend((0..38).map(|_| x.back[0].clone()));
    let last = x.t.file("last.exe");
    std::fs::copy(&x.exe, &last).unwrap();
    back.push(Op::Deny { exe: last.clone(), on: false });
    let now = crate::store::now_secs();
    if let Err(e) = net::set(&x.id, Level::System, &back, now + 600) {
        panic!("this check needs the administrator: {e}");
    }
    assert!(!net::stands_at_or_before(&x.id, Level::System, now + 100));
    deny::set(&x.exe, true).unwrap();
    deny::set(&last, true).unwrap();
    net::set(&x.id, Level::System, &back, now + 5).unwrap();
    assert!(net::stands_at_or_before(&x.id, Level::System, now + 100));
    assert!(x.comes_back(90));
    std::thread::sleep(std::time::Duration::from_secs(8));
    assert!(!deny::denied(&last).unwrap(), "the second task did not run");
    assert!(net::gone(&x.id, Level::System, back.len()));
}

#[test]
#[ignore = "real Windows, as administrator"]
fn the_elevated_copy_refuses_a_program_others_can_swap() {
    let x = Tried::new();
    let job = crate::job::Job { version: crate::job::VERSION, ops: x.ops.clone(), confirm: Some(crate::job::Confirm { id: x.id.clone(), back: x.back.clone() }) };
    let bytes = serde_json::to_vec(&job).unwrap();
    let file = x.t.file("job.json");
    std::fs::write(&file, &bytes).unwrap();
    let start = std::time::Instant::now();
    assert_ne!(super::admin::helper_main(&[file, crate::job::sha256(&bytes)]), 0);
    assert!(start.elapsed().as_secs() < 30 && x.starts() && net::gone(&x.id, Level::System, 1));
}

#[test]
#[ignore = "real Windows"]
fn apps_in_program_files_are_closed_to_others() {
    // (reads only; which apps are there differs from PC to PC)
    let mut seen = Vec::new();
    for dir in look::roots().program_files {
        for app in std::fs::read_dir(&dir).into_iter().flatten().flatten().filter(|e| look::real_dir(&e.path())) {
            if let Some(p) = look::programs(&app.path().to_string_lossy()).and_then(|p| p.into_iter().next()) {
                seen.push((deny::judge(&p).map_err(|e| e.to_string()), p));
            }
        }
    }
    for s in &seen {
        println!("{s:?}");
    }
    let closed = seen.iter().filter(|s| s.0 == Ok(crate::trial::Hold::Closed)).count();
    println!("{closed} of {}", seen.len());
    assert!(closed * 2 > seen.len(), "most apps are installed for administrators to change only");
}

#[test]
#[ignore = "real Windows, as administrator"]
fn the_elevated_copy_does_what_the_answer_says() {
    use super::admin::hold_for_answer;
    // (a step with a way back that touches nothing real: the check is about the wait, the answer and the net)
    let roots = look::roots();
    for (say, stays) in [(Some(Answer::Keep), true), (Some(Answer::Undo), false), (None, false)] {
        let t = Temp::new();
        let id = crate::store::new_id();
        let path = format!(r"\Qomra check {id}");
        make_task(&path);
        let (ops, back) = (vec![Op::Task { path: path.clone(), enabled: false }], vec![Op::Task { path: path.clone(), enabled: true }]);
        let c = crate::job::Confirm { id: id.clone(), back: back.clone() };
        let r = std::thread::scope(|s| {
            let h = s.spawn(|| hold_for_answer(&ops, &c, &roots, &t.0).unwrap());
            std::thread::sleep(std::time::Duration::from_secs(4));
            assert!(super::admin::is_done(&ops[0]) && !net::gone(&id, Level::System, 1));
            if let Some(a) = say {
                std::fs::write(t.0.join(a.file(&id)), b"").unwrap();
            }
            h.join().unwrap()
        });
        let now_off = super::admin::is_done(&ops[0]);
        let _ = look::task_service().and_then(|s| unsafe { s.GetFolder(&"\\".into())?.DeleteTask(&path[1..].into(), 0) });
        assert_eq!((r, now_off, net::gone(&id, Level::System, 1)), (0, stays, true), "{say:?}");
    }
}

/// A task that would do nothing and never runs.
fn make_task(path: &str) {
    use windows::Win32::System::TaskScheduler::{TASK_CREATE_OR_UPDATE, TASK_LOGON_INTERACTIVE_TOKEN};
    use windows::Win32::System::Variant::VARIANT;
    let xml = r#"<?xml version="1.0" encoding="UTF-16"?><Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task"><Triggers/><Actions><Exec><Command>where.exe</Command></Exec></Actions></Task>"#;
    let e = VARIANT::default();
    unsafe { look::task_service().unwrap().GetFolder(&"\\".into()).unwrap().RegisterTask(&path[1..].into(), &xml.into(), TASK_CREATE_OR_UPDATE.0, &e, &e, TASK_LOGON_INTERACTIVE_TOKEN, &e).unwrap() };
}
