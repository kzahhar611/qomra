//! Self-checks on a real Windows: `cargo test -p qamra-assistant -- --ignored`. They touch only a folder of their own in the temporary
//! folder, the programs they start themselves, and entries with names of their own. No AI client is looked for or started.
#![cfg(windows)]

use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use qamra_assistant::exec;
use qamra_assistant::gate::{Gate, KEY_ENV, PIPE_ENV};
use qamra_assistant::journal::{Journal, Outcome};
use qamra_assistant::ops::{Ops, Reader};
use qamra_assistant::paths::{Rules, WinPath};
use qamra_assistant::plan::{Plan, State, Status, Wish, resolve};
use qamra_assistant::provider::{self, Bridge, Homes, Launch, Provider};
use qamra_assistant::pty::Pane;
use qamra_assistant::screen::{Colours, Paint};
use qamra_assistant::tools::{Allow, Desk};
use qamra_assistant::win::{self, Job, Pc};
use qamra_assistant::{keys, mcp, typed};

/// A new folder, gone at the end.
struct Dir(PathBuf);
impl Dir {
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("qamra-check-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        // (its long name: the temporary folder may be given by a short one)
        Dir(PathBuf::from(std::fs::canonicalize(&d).unwrap().to_string_lossy().trim_start_matches(r"\\?\")))
    }
    fn file(&self, name: &str, text: &str) -> WinPath {
        let f = self.0.join(name);
        std::fs::write(&f, text).unwrap();
        wp(&f)
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn wp(p: &std::path::Path) -> WinPath {
    WinPath::parse(&p.to_string_lossy()).unwrap()
}
/// Rules that allow this folder. (The real ones refuse everything in AppData, where the temporary folder is.)
fn allow(d: &Dir) -> Rules {
    Rules { picked: vec![wp(&d.0)], ..Rules::default() }
}
fn fake() -> PathBuf {
    let me = std::env::current_exe().unwrap();
    me.ancestors().map(|d| d.join("examples").join("fake_client.exe")).find(|p| p.is_file()).expect("the stand-in client is not built")
}
fn start(how: &str, env: &[(&str, &str)]) -> Child {
    Command::new(fake()).arg(how).envs(env.iter().copied()).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap()
}

#[test]
#[ignore = "needs Windows"]
fn an_approved_plan_runs_and_comes_back() {
    let d = Dir::new("plan");
    let (a, b) = (d.file("a.txt", "one"), d.file("b.txt", "two"));
    std::fs::create_dir(d.0.join("sub")).unwrap();
    let (pc, rules) = (Pc::default(), allow(&d));
    let mut plan = Plan::default();
    for w in [Wish::Recycle { path: a.as_str().into() }, Wish::Move { path: b.as_str().into(), folder: d.0.join("sub").to_string_lossy().into_owned() }] {
        plan.add(resolve(&w, &rules, &pc).unwrap(), "").unwrap();
    }
    let yes = plan.approve(&plan.shown()).unwrap();
    let journal = Mutex::new(Journal::open(&d.0.join("log.jsonl")));
    let mut said = Vec::new();
    exec::run(&yes, &rules, &pc, &journal, &AtomicBool::new(false), &mut |_, s| said.push(s));
    assert_eq!(said.iter().filter(|s| matches!(s, Status::Done(_))).count(), 2, "{said:?}");
    assert!(!d.0.join("a.txt").exists() && !d.0.join("b.txt").exists() && d.0.join("sub").join("b.txt").exists());
    // from the log as it is on the disk, like after a restart
    let mut again = Journal::open(&d.0.join("log.jsonl"));
    let ids: Vec<u64> = again.entries().filter(|e| e.outcome == Outcome::Done).map(|e| e.id).collect();
    assert_eq!(ids.len(), 2);
    for id in ids {
        again.undo(id, &pc).unwrap();
    }
    assert_eq!(std::fs::read_to_string(d.0.join("a.txt")).unwrap(), "one");
    assert_eq!(std::fs::read_to_string(d.0.join("b.txt")).unwrap(), "two");
}

#[test]
#[ignore = "needs Windows"]
fn a_link_is_followed_before_it_is_judged() {
    let (d, out) = (Dir::new("link"), Dir::new("outside"));
    let target = out.file("x.txt", "x");
    let link = d.0.join("door");
    // (a junction needs no rights, a symbolic link does)
    let made = Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&out.0).output().unwrap();
    assert!(made.status.success());
    let r = resolve(&Wish::Recycle { path: link.join("x.txt").to_string_lossy().into_owned() }, &allow(&d), &Pc::default());
    assert!(r.is_err(), "{r:?}");
    assert!(target.to_path().exists());
    let _ = std::fs::remove_dir(&link);
}

#[test]
#[ignore = "needs Windows"]
fn the_real_rules_protect_the_system() {
    let d = Dir::new("rules");
    let windows = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
    let rules = win::rules(vec![wp(windows.parent().unwrap())], &d.0);
    assert!(!rules.system.is_empty() && !rules.home.is_empty() && !rules.secret.is_empty());
    for p in [windows.join("System32").join("notepad.exe"), PathBuf::from(std::env::var_os("APPDATA").unwrap()).join("x"), d.0.join("chat.json")] {
        assert!(rules.may_change(&wp(&p)).is_err(), "{}", p.display());
    }
    assert!(win::picked_folder(&windows, &d.0).is_err());
}

#[test]
#[ignore = "needs Windows"]
fn programs() {
    let pc = Pc::default();
    let mut c = start("sleep", &[]);
    let p = pc.process(c.id()).unwrap();
    assert!(p.name.to_lowercase().starts_with("fake_client") && p.started > 0 && !p.protected, "{p:?}");
    // the same number with another start time is another program
    let mut other = p.clone();
    other.started += 1;
    assert!(pc.end(&other).is_err());
    assert!(c.try_wait().unwrap().is_none());
    pc.end(&p).unwrap();
    c.wait().unwrap();
    assert!(pc.process(4).is_none_or(|s| s.protected));
    assert!(pc.process(std::process::id()).is_some_and(|me| me.protected), "Qomra does not end itself");
}

#[test]
#[ignore = "needs Windows"]
fn a_startup_switch_is_written_and_taken_back() {
    let (pc, id) = (Pc::default(), "run:QomraSelfCheckEntry");
    assert_eq!(pc.startup_value(id), None);
    let off = [3u8, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8];
    pc.set_startup_value(id, Some(&off)).unwrap();
    let read = pc.startup_value(id);
    pc.set_startup_value(id, None).unwrap();
    assert_eq!(read.as_deref(), Some(&off[..]));
    assert_eq!(pc.startup_value(id), None);
    // one for all users is not ours to change
    assert!(pc.set_startup_value("machine:x:y", Some(&off)).is_err());
}

#[test]
#[ignore = "needs Windows"]
fn readings() {
    let d = Dir::new("read");
    d.file("big.bin", &"x".repeat(5_000_000));
    std::fs::create_dir(d.0.join("in")).unwrap();
    d.file(r"in\copy1.txt", &"same".repeat(500_000));
    d.file(r"in\copy2.txt", &"same".repeat(500_000));
    let (pc, stop, dir) = (Pc::with_temp(&d.0), AtomicBool::new(false), wp(&d.0));
    assert_eq!(pc.list(&dir, &stop).unwrap().len(), 2);
    assert!(!pc.usage(&dir, &stop).unwrap().is_empty());
    assert_eq!(pc.largest(&dir, 1, &stop).unwrap()[0].name, "big.bin");
    let same = pc.duplicates(&dir, &stop).unwrap();
    assert!(same.len() == 1 && same[0].paths.len() == 2, "{same:?}");
    // small copies are not worth a line (the tool says so)
    d.file(r"in\small1.txt", "small");
    d.file(r"in\small2.txt", "small");
    assert_eq!(pc.duplicates(&dir, &stop).unwrap().len(), 1);
    // everything is younger than a day: in use
    assert!(pc.temp_items().is_empty());
    let b = pc.busy(&stop).unwrap();
    assert!((0.0..=100.0).contains(&b.cpu_percent) && b.memory_free <= b.memory_total && !b.programs.is_empty());
    assert!(!pc.disks().is_empty() && !pc.system().is_empty());
    pc.startup();
    stop.store(true, Ordering::Relaxed);
    assert!(pc.usage(&dir, &stop).is_err(), "stop stops");
}

fn desk() -> Desk {
    let pc = Arc::new(Pc::default());
    Desk { ops: pc.clone(), reader: pc, rules: Mutex::default(), allow: Mutex::new(Allow::default()), plan: Mutex::default(), stop: Arc::default(), notice: Box::new(|_| {}) }
}

#[test]
#[ignore = "needs Windows"]
fn only_a_program_of_the_job_reaches_the_tools() {
    let job = Arc::new(Job::new().unwrap());
    let desk = desk();
    let gate = Gate::open(job.clone(), move |l| mcp::answer(l, &desk)).unwrap();
    let env = [(PIPE_ENV, gate.name.as_str()), (KEY_ENV, gate.key.as_str())];
    let hello = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n";

    let mut ours = start("bridge", &env);
    job.adopt(&ours).unwrap();
    assert!(job.holds(ours.id()));
    ours.stdin.take().unwrap().write_all(hello).unwrap();
    let out = String::from_utf8(ours.wait_with_output().unwrap().stdout).unwrap();
    assert!(out.contains("propose_recycle"), "{out:?}");

    // the same program with the same secret, but not started by us
    let mut stranger = start("bridge", &env);
    let _ = stranger.stdin.take().unwrap().write_all(hello);
    assert!(stranger.wait_with_output().unwrap().stdout.is_empty());

    // one of ours without the secret
    let mut wrong = start("bridge", &[(PIPE_ENV, gate.name.as_str()), (KEY_ENV, "no")]);
    job.adopt(&wrong).unwrap();
    let _ = wrong.stdin.take().unwrap().write_all(hello);
    assert!(wrong.wait_with_output().unwrap().stdout.is_empty());
}

#[test]
#[ignore = "needs Windows"]
fn the_job_ends_what_is_in_it() {
    let job = Job::new().unwrap();
    let mut c = start("sleep", &[]);
    job.adopt(&c).unwrap();
    drop(job);
    let t = Instant::now();
    while c.try_wait().unwrap().is_none() {
        assert!(t.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
#[ignore = "needs Windows"]
fn a_key_is_kept_and_forgotten() {
    let p = Provider::Gemini;
    if keys::load(p).is_some() {
        // a real one: this PC is somebody's
        return;
    }
    keys::save(p, "self-check-not-a-key").unwrap();
    let read = keys::load(p);
    keys::forget(p).unwrap();
    assert_eq!(read.as_deref(), Some("self-check-not-a-key"));
    assert_eq!(keys::load(p), None);
}

// ------------------------------------------------------------------------------------------------ a client's own screen

fn shown(p: &Pane) -> String {
    let f = p.screen().frame();
    f.rows.iter().map(|r| r.pieces.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join("\n")
}
fn wait(p: &Pane, what: &str) -> String {
    let t = Instant::now();
    loop {
        let s = shown(p);
        if s.contains(what) {
            return s;
        }
        assert!(t.elapsed() < Duration::from_secs(20), "no {what:?} in\n{s}");
        std::thread::sleep(Duration::from_millis(30));
    }
}
fn alone(job: &Arc<Job>) -> Pane {
    let l = Launch { exe: fake(), args: vec!["screen".into()], env: Vec::new(), without: Vec::new(), dir: std::env::temp_dir() };
    Pane::start(&l, job.clone(), 80, 24, Colours::default(), || {}).unwrap()
}

#[test]
#[ignore = "needs Windows"]
fn a_client_draws_on_our_screen_and_hears_the_keys() {
    let p = alone(&Arc::new(Job::new().unwrap()));
    wait(&p, "ready");
    wait(&p, "sign in");
    {
        let s = p.screen();
        let f = s.frame();
        let (row, piece) = f.rows.iter().enumerate().find_map(|(i, r)| r.pieces.iter().find(|p| p.text.starts_with("STAND-IN")).map(|p| (i, p.clone()))).unwrap();
        assert_eq!(piece.look.text, Paint::Rgb(200, 100, 50));
        assert_eq!(s.link_at(row + 1, 2).as_deref(), Some("https://sign.example/start"));
        // (it writes in reading order and does not turn it: the letters are all there)
        assert!(f.rows[row + 1].pieces.iter().any(|p| p.cols == 5 && p.text.chars().count() == 5));
    }
    p.send("\u{639}".into());
    wait(&p, "got d8b9");
    p.send(b"\x1b[A".to_vec());
    wait(&p, "got 1b5b41");
    p.send(b"s".to_vec());
    wait(&p, "size 80x24");
    p.resize(100, 30);
    std::thread::sleep(Duration::from_millis(300));
    p.send(b"s".to_vec());
    wait(&p, "size 100x30");
    p.send(b"q".to_vec());
    let t = Instant::now();
    while !p.ended() {
        assert!(t.elapsed() < Duration::from_secs(10), "its end is seen");
        std::thread::sleep(Duration::from_millis(30));
    }
    // its last words stay
    assert!(shown(&p).contains("size 100x30"));
}

#[test]
#[ignore = "needs Windows"]
fn what_a_client_asks_of_its_terminal_gets_through() {
    let p = alone(&Arc::new(Job::new().unwrap()));
    wait(&p, "ready");
    p.send(b"o".to_vec());
    wait(&p, "other screen");
    std::thread::sleep(Duration::from_millis(300));
    let a = p.screen().asked();
    assert!(a.bracketed_paste && a.clicks && a.sgr_mouse && a.alt_screen, "{a:?}");
    p.send(typed::paste("a\nb", a));
    // (it may come in more than one piece)
    wait(&p, "got 1b5b3230307e");
    wait(&p, "610a621b5b3230317e");
    p.send(typed::mouse(typed::Mouse::Down(0), 2, 3, typed::Mods::default(), a).unwrap());
    wait(&p, "got 1b5b3c303b333b344d");
}

#[test]
#[ignore = "needs Windows"]
fn closing_the_screen_ends_what_the_client_started() {
    let job = Arc::new(Job::new().unwrap());
    let p = alone(&job);
    wait(&p, "ready");
    p.send(b"c".to_vec());
    let s = wait(&p, "started ");
    let pid: u32 = s.split("started ").nth(1).unwrap().split_whitespace().next().unwrap().parse().unwrap();
    assert!(job.holds(pid), "what the client starts is in its job");
    drop(p);
    let t = Instant::now();
    while job.holds(pid) {
        assert!(t.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The whole way of the account's Claude, with the stand-in in its place and the real command line: its only tools are ours, and what it
/// asks for waits for the user.
#[test]
#[ignore = "needs Windows"]
fn on_its_own_screen_a_client_changes_nothing_before_the_yes() {
    let d = Dir::new("screen");
    let file = d.file("a.txt", "one");
    let desk = Arc::new(Desk { rules: Mutex::new(allow(&d)), allow: Mutex::new(Allow { files: true, ..Allow::default() }), ..desk() });
    let job = Arc::new(Job::new().unwrap());
    let gate = Gate::open(job.clone(), {
        let desk = desk.clone();
        move |l| mcp::answer(l, &desk)
    })
    .unwrap();
    let homes = Homes::under(&d.0);
    std::fs::create_dir_all(&homes.work).unwrap();
    let bridge = Bridge { exe: fake(), pipe: gate.name.clone(), key: gate.key.clone() };
    let mut l = provider::claude_screen(&fake(), &homes, &bridge, "Say \"yes\" \\ to nothing.\nNew line.", true);
    l.env.push(("QAMRA_FAKE_FILE".into(), file.as_str().into()));
    let p = Pane::start(&l, job, 80, 24, Colours::default(), || {}).unwrap();
    // (the empty list of tools came through as an empty argument)
    wait(&p, "own tools: none");
    p.send(b"m".to_vec());
    wait(&p, "proposed, 15 tools");
    std::thread::sleep(Duration::from_millis(500));
    assert!(d.0.join("a.txt").exists(), "a proposal does nothing");
    let yes = {
        let mut plan = desk.plan.lock().unwrap();
        assert_eq!((plan.state, plan.steps.len(), plan.steps[0].status.clone()), (State::Waiting, 1, Status::Waiting));
        let shown = plan.shown();
        plan.approve(&shown).unwrap()
    };
    let pc = Pc::default();
    let journal = Mutex::new(Journal::open(&d.0.join("log.jsonl")));
    exec::run(&yes, &allow(&d), &pc, &journal, &AtomicBool::new(false), &mut |_, _| {});
    assert!(!d.0.join("a.txt").exists(), "after the yes it is done");
    let mut j = journal.lock().unwrap();
    let id = j.entries().next().unwrap().id;
    j.undo(id, &pc).unwrap();
    assert!(d.0.join("a.txt").exists(), "and it comes back");
}

#[test]
#[ignore = "needs Windows"]
fn readings_of_the_load() {
    let mut r = qamra_assistant::watch::Reader::default();
    std::thread::sleep(Duration::from_secs(2));
    let s = r.take().expect("this PC can be measured");
    assert!(s.memory > 0 && s.commit > 0 && s.disk.is_some(), "{s:?}");
    let p = qamra_assistant::watch::parts(0);
    assert!(p.memory > 1 << 30 && p.drive_free.is_some(), "{p:?}");
    println!("{s:?} {p:?}");
}

/// A real Edge, with a profile of its own that is deleted after.
#[test]
#[ignore = "needs Windows"]
fn an_open_browser_is_read_as_one_line() {
    let exe = PathBuf::from(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe");
    if !exe.is_file() {
        eprintln!("Edge is not on this PC: nothing to read");
        return;
    }
    let dir = std::env::temp_dir().join(format!("qamra-edge-{}", std::process::id()));
    let mut edge = Command::new(&exe).args(["--headless=new", "--no-first-run", "--remote-debugging-port=0", "about:blank"]).arg(format!("--user-data-dir={}", dir.display())).spawn().unwrap();
    let mut seen = None;
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(250));
        seen = win::browsers().into_iter().find(|b| b.name == "Microsoft Edge" && b.processes > 2);
        if seen.is_some() {
            break;
        }
    }
    let _ = edge.kill();
    let _ = edge.wait();
    let b = seen.expect("Edge was open and was not found");
    println!("{} | {}", b.title(), b.proof());
    assert!(b.memory > 20 << 20 && b.memory < 4 << 30, "{} bytes", b.memory);
    std::thread::sleep(std::time::Duration::from_secs(1));
    let _ = std::fs::remove_dir_all(dir);
}
