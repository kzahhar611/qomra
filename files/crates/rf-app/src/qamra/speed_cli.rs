//! `rustyfiles.exe --speed-test <results.json>`: the speed test of Settings from a script, with every comparison three times, and the
//! task manager against Windows' own. The figures on the site come from this, so anyone can run the same thing on their PC.
//! Opens and closes windows for some minutes. Its test files are under [`crate::bench::bench_dir`] and are removed at the end, also
//! when it fails or is stopped: a file named `<results.json>.stop` stops it. The results name programs, never folders or people.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rf_win::bench::{App, AppKind, OpenResult};

pub const ARG: &str = "--speed-test";

#[derive(serde::Serialize)]
struct Side {
    exe: String,
    runs: Vec<OpenResult>,
    error: Option<String>,
}

#[derive(serde::Serialize)]
struct Report {
    results: crate::bench::Results,
    task_manager: Side,
    windows_task_manager: Side,
}

/// Each start is a cold one: the process of the run before is ended first. (Sigma's rules fit a task manager: the window is found by
/// its process, not by a folder's name.) One uncounted start each, then five in turns.
fn task_managers(ours: PathBuf, cancel: &AtomicBool) -> (Side, Side) {
    let system = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    let mut sides = [ours, system.join(r"System32\Taskmgr.exe")].map(|exe| (App { kind: AppKind::Sigma, exe, env: Vec::new() }, Side { exe: String::new(), runs: Vec::new(), error: None }));
    // (for an administrator Windows starts its Task Manager with full rights, and a program without them can neither time nor close it)
    if !rf_elevate::win::is_elevated() {
        sides[1].1.error = Some("not measured: Windows' Task Manager runs with administrator rights and this test does not".into());
    }
    for round in 0..=5 {
        for (app, side) in &mut sides {
            side.exe = app.exe.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if side.error.is_some() || cancel.load(Ordering::Relaxed) {
                continue;
            }
            match rf_win::bench::measure_launch(app, std::ffi::OsStr::new(""), "", Duration::from_millis(500), Duration::from_secs(30), cancel) {
                Ok(r) => {
                    std::thread::sleep(Duration::from_millis(700));
                    rf_win::bench::end_process(r.pid, &app.exe);
                    if round > 0 {
                        side.runs.push(r);
                    }
                }
                Err(e) => side.error = Some(no_folders(&format!("{e:#}"))),
            }
            std::thread::sleep(Duration::from_millis(1000));
        }
    }
    let [a, b] = sides;
    (a.1, b.1)
}

/// A text without the folders in it: `C:\Users\Mona\x\app.exe` is `app.exe`.
fn no_folders(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.char_indices().map(|(i, _)| i).find(|&i| rest[i..].len() > 2 && rest.as_bytes()[i].is_ascii_alphabetic() && rest[i + 1..].starts_with(":\\")) {
        out.push_str(&rest[..at]);
        let end = rest[at + 2..].find([':', '"', '\n', '\'']).map_or(rest.len(), |e| at + 2 + e);
        out.push_str(rest[at..end].rsplit('\\').next().unwrap_or_default());
        rest = &rest[end..];
    }
    out + rest
}

/// Watches for the stop file while the test runs.
fn stop_file(out: &Path) -> Arc<AtomicBool> {
    let mut name = out.as_os_str().to_owned();
    name.push(".stop");
    let (file, stop) = (PathBuf::from(name), Arc::new(AtomicBool::new(false)));
    let told = stop.clone();
    std::thread::spawn(move || {
        while !told.load(Ordering::Relaxed) {
            if file.exists() {
                told.store(true, Ordering::Relaxed);
            }
            std::thread::sleep(Duration::from_millis(300));
        }
    });
    stop
}

fn write(out: &Path) -> anyhow::Result<()> {
    let cancel = stop_file(out);

    use crate::bench::{OpenTest, Plan, rustyfiles_app, rustyfiles_warm_app};
    let mut apps = vec![rustyfiles_app(), rustyfiles_warm_app()];
    apps.extend(rf_win::bench::detect().into_iter().filter(|a| a.kind == AppKind::Explorer));
    let plan = Plan { apps, open: vec![OpenTest::Files1k, OpenTest::Files10k, OpenTest::Files100k], copy: true, engines: true, thorough: true };
    let mut results = crate::bench::run(&plan, &|p| log::info!("speed test: {p:?}"), &cancel)?;
    anyhow::ensure!(!cancel.load(Ordering::Relaxed), "stopped");
    let (mut task_manager, mut windows_task_manager) = task_managers(std::env::current_exe()?.with_file_name("argus.exe"), &cancel);
    anyhow::ensure!(!cancel.load(Ordering::Relaxed), "stopped");
    for app in results.open.iter_mut().flat_map(|o| &mut o.apps) {
        app.error = app.error.as_deref().map(no_folders);
        app.runs.iter_mut().for_each(|r| r.process = no_folders(&r.process));
    }
    for r in task_manager.runs.iter_mut().chain(&mut windows_task_manager.runs) {
        r.process = no_folders(&r.process);
    }
    std::fs::write(out, serde_json::to_vec_pretty(&Report { results, task_manager, windows_task_manager })?)?;
    Ok(())
}

pub fn run(args: &[std::ffi::OsString]) -> i32 {
    let Some(out) = args.first().map(PathBuf::from) else { return 2 };
    match write(&out) {
        Ok(()) => 0,
        Err(e) => {
            // (a run that ended early left its test files, over a gigabyte, and maybe a window of a test folder)
            rf_win::bench::close_test_windows();
            std::thread::sleep(Duration::from_millis(500));
            let _ = crate::bench::delete_test_files();
            let _ = std::fs::write(&out, serde_json::json!({ "error": no_folders(&format!("{e:#}")) }).to_string());
            1
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_results_name_no_folder() {
        assert_eq!(super::no_folders(r"C:\Users\Mona Ali\AppData\Local\Programs\Qomra\rustyfiles.exe"), "rustyfiles.exe");
        assert_eq!(super::no_folders(r"C:\Users\منى\x\argus.exe: no window within 30s"), "argus.exe: no window within 30s");
        assert_eq!(super::no_folders("stopped: 3 of 5"), "stopped: 3 of 5");
    }
}
