//! The driver against the stand-in client (`examples/fake_client.rs`): real processes and pipes, no real AI client.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use qamra_assistant::driver::{Session, quick};
use qamra_assistant::provider::Launch;
use qamra_assistant::talk::{Claude, Codex, Event, Talk, Trouble};

fn fake() -> PathBuf {
    // (cargo builds a package's examples before it runs the package's tests)
    // (how deep the tests lie below the target folder depends on cargo's version)
    let name = format!("fake_client{}", std::env::consts::EXE_SUFFIX);
    let me = std::env::current_exe().unwrap();
    me.ancestors().map(|d| d.join("examples").join(&name)).find(|p| p.is_file()).expect("the stand-in client is not built")
}

fn start(how: &str, talk: Box<dyn Talk>) -> (Session, Receiver<Event>) {
    let l = Launch { exe: fake(), args: vec![how.into()], env: vec![], without: vec!["ANTHROPIC_API_KEY"], dir: std::env::temp_dir() };
    let (tx, rx) = channel();
    let tx = std::sync::Mutex::new(tx);
    (Session::start(&l, talk, None, move |e| drop(tx.lock().unwrap().send(e))).unwrap(), rx)
}

fn until_end(rx: &Receiver<Event>) -> Vec<Event> {
    let mut all = Vec::new();
    while let Ok(e) = rx.recv_timeout(Duration::from_secs(10)) {
        let last = matches!(e, Event::Done | Event::Stopped | Event::Trouble(_));
        all.push(e);
        if last {
            break;
        }
    }
    all
}
fn text(all: &[Event]) -> String {
    all.iter().filter_map(|e| if let Event::Text(t) = e { Some(t.as_str()) } else { None }).collect()
}

#[test]
fn a_question_comes_back_as_an_answer() {
    let (s, rx) = start("claude", Box::new(Claude::default()));
    s.ask("الجهاز بطيء ليه");
    let all = until_end(&rx);
    assert_eq!(text(&all), "الجهاز بطيء ليه ");
    assert_eq!(all.last(), Some(&Event::Done));
    assert_eq!(s.conversation().as_deref(), Some("s-1"));
    assert_eq!(rx.recv_timeout(Duration::from_millis(400)).ok(), None, "its normal end is no trouble");
}

#[test]
fn stop_ends_a_client_that_has_no_way_to_be_asked() {
    let (s, rx) = start("claude-slow", Box::new(Claude::default()));
    s.ask("x");
    assert_eq!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), Event::Ready);
    let t = Instant::now();
    s.stop();
    assert_eq!(until_end(&rx), vec![Event::Stopped]);
    assert!(t.elapsed() < Duration::from_secs(3));
    assert!(!s.alive());
}

#[test]
fn a_client_with_its_own_tools_is_ended_at_once() {
    let (s, rx) = start("claude-own-tool", Box::new(Claude::default()));
    let t = Instant::now();
    s.ask("x");
    assert_eq!(until_end(&rx), vec![Event::Trouble(Trouble::Forbidden("Bash".into()))]);
    assert!(!s.alive() && t.elapsed() < Duration::from_secs(5));
    assert_eq!(rx.recv_timeout(Duration::from_millis(400)).ok(), None, "told once");
}

#[test]
fn an_old_client_says_so() {
    let (s, rx) = start("old", Box::new(Claude::default()));
    s.ask("x");
    assert_eq!(until_end(&rx), vec![Event::Trouble(Trouble::OldClient)]);
}

#[test]
fn codex_is_told_no_and_can_be_stopped() {
    let (s, rx) = start("codex", Box::new(Codex::new("w")));
    s.ask("run something");
    let all = until_end(&rx);
    assert_eq!(text(&all), "told: decline");
    s.ask("wait");
    std::thread::sleep(Duration::from_millis(200));
    s.stop();
    assert_eq!(until_end(&rx), vec![Event::Stopped]);
    assert!(s.alive(), "the chat goes on");
    s.ask("again");
    assert_eq!(text(&until_end(&rx)), "told: decline");
}

#[test]
fn a_program_that_is_not_there_is_an_error() {
    let l = Launch { exe: "/no/such/client".into(), args: vec![], env: vec![], without: vec![], dir: std::env::temp_dir() };
    assert!(Session::start(&l, Box::new(Claude::default()), None, |_| {}).is_err());
}

#[test]
fn quick_questions() {
    let (ok, text) = quick(&fake(), &["version"], Duration::from_secs(10)).unwrap();
    assert!(ok && text.starts_with("2.1.89"));
    let t = Instant::now();
    // (it waits on a stdin that is closed, then sleeps: cut off)
    assert_eq!(quick(&fake(), &["claude-slow"], Duration::from_millis(300)), None);
    assert!(t.elapsed() < Duration::from_secs(5));
}
