//! Starting an app's own uninstaller and waiting for it, closing an app, and moving leftovers to the Recycle Bin.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
use windows::Win32::System::Threading::{GetProcessId, WaitForSingleObject};
use windows::Win32::UI::Shell::{SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR};

use crate::guard::Roots;
use crate::model::{App, Item, Link};
use crate::pc::Uninstalled;
use crate::record;

struct Process(HANDLE);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Whether Windows still lists the app.
pub fn installed(app: &App) -> bool {
    match (&app.key, &app.package, &app.location) {
        (Some(k), ..) => super::reg::exists(k),
        (_, Some(p), _) => {
            rf_win::shell::ensure_com();
            let find = || -> windows::core::Result<bool> { Ok(windows::Management::Deployment::PackageManager::new()?.FindPackagesByUserSecurityIdPackageFamilyName(&HSTRING::new(), &HSTRING::from(&p.family))?.into_iter().next().is_some()) };
            find().unwrap_or(true)
        }
        (_, _, Some(l)) => Path::new(l).exists(),
        _ => false,
    }
}

/// The app's own uninstaller, from start to end. Its windows are its own; Windows' prompt comes from Windows when it needs one.
pub fn uninstall(app: &App, stop: &AtomicBool) -> anyhow::Result<Uninstalled> {
    if let Some(p) = &app.package {
        return remove_package(&p.full_name, app);
    }
    let system = crate::winpath::join(&super::look::roots().windows, "System32");
    let Some(start) = record::uninstaller(app, &system) else { return Ok(Uninstalled::Missing) };
    if !Path::new(&start.program).is_file() {
        return Ok(Uninstalled::Missing);
    }
    rf_win::shell::ensure_com();
    let (file, args) = (HSTRING::from(&start.program), HSTRING::from(&start.arguments));
    let dir = HSTRING::from(crate::winpath::parent(&start.program).unwrap_or_default());
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        lpDirectory: PCWSTR(dir.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    if let Err(e) = unsafe { ShellExecuteExW(&mut info) } {
        return if e.code() == ERROR_CANCELLED.to_hresult() { Ok(Uninstalled::Declined) } else { Err(e.into()) };
    }
    if info.hProcess.is_invalid() {
        return Ok(if installed(app) { Uninstalled::StillThere } else { Uninstalled::Removed });
    }
    let first = Process(info.hProcess);
    // Many uninstallers start a copy of themselves from the Temp folder and end at once: the whole family is waited for.
    let own = unsafe { GetProcessId(first.0) };
    let mut family = vec![own];
    let (mut quiet, mut gone_since) = (0, None::<Instant>);
    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(Uninstalled::StoppedWaiting);
        }
        let first_ended = unsafe { WaitForSingleObject(first.0, 500) } == WAIT_OBJECT_0;
        let now = processes();
        for (pid, parent) in &now {
            if family.contains(parent) && !family.contains(pid) {
                family.push(*pid);
            }
        }
        let alive = !first_ended || family.iter().any(|f| *f != own && now.iter().any(|(p, _)| p == f));
        quiet = if alive { 0 } else { quiet + 1 };
        if quiet >= 3 {
            break;
        }
        // (some open a web page at the end, which would never be closed: the entry is gone and the uninstaller itself has ended)
        if first_ended && !installed(app) {
            if gone_since.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(10) {
                break;
            }
        } else {
            gone_since = None;
        }
        if first_ended {
            std::thread::sleep(Duration::from_millis(500));
        }
    }
    Ok(if installed(app) { Uninstalled::StillThere } else { Uninstalled::Removed })
}

/// (process, its parent) of everything running.
fn processes() -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    unsafe {
        let Ok(s) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let s = Process(s);
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(s.0, &mut e).is_ok();
        while more {
            out.push((e.th32ProcessID, e.th32ParentProcessID));
            more = Process32NextW(s.0, &mut e).is_ok();
        }
    }
    out
}

fn remove_package(full: &str, app: &App) -> anyhow::Result<Uninstalled> {
    rf_win::shell::ensure_com();
    let r = windows::Management::Deployment::PackageManager::new()?.RemovePackageAsync(&HSTRING::from(full))?.join()?;
    if !installed(app) {
        return Ok(Uninstalled::Removed);
    }
    let why = r.ErrorText().map(|t| t.to_string()).unwrap_or_default();
    log::warn!("apps: a Store package was not removed: {why}");
    Ok(Uninstalled::StillThere)
}

/// Asks the app's programs to close, as their own X button would, and waits a little. True: none of them runs any more.
pub fn close(programs: &[String], dir: &str) -> bool {
    let running = || rf_win::folder_procs::running_in(Path::new(dir)).into_iter().filter(|(_, p)| programs.iter().any(|x| crate::winpath::same(x, &super::look::plain(p)))).collect::<Vec<_>>();
    for (pid, _) in running() {
        rf_win::lockers::ask_to_close(pid);
    }
    for _ in 0..16 {
        if running().is_empty() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    false
}

/// The path of a leftover, if it may go to the bin now: still there, a real folder or shortcut, and not reached through a junction
/// (SEC-04: asked again right before moving).
pub fn may_go(l: &Link, roots: &Roots) -> Option<PathBuf> {
    use std::os::windows::fs::MetadataExt;
    let (text, folder) = match &l.item {
        Item::Folder(p) => (p, true),
        Item::Shortcut(s) => (&s.path, false),
        _ => return None,
    };
    let p = PathBuf::from(text);
    let m = std::fs::symlink_metadata(&p).ok()?;
    let real = super::look::plain(&p.canonicalize().ok()?);
    let allowed = if folder { roots.may_recycle_folder(&real) } else { roots.may_recycle_shortcut(&real) };
    (m.is_dir() == folder && m.file_attributes() & 0x400 == 0 && crate::winpath::same(&real, &super::look::long(text)) && allowed).then_some(p)
}

/// Moves items to the Recycle Bin and says where each is now. Never deletes: a drive without a bin is refused first.
pub fn recycle(paths: &[PathBuf]) -> anyhow::Result<Vec<(String, String)>> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let t = Arc::new(rf_win::fileops::Tracker::new(Box::new(|_, _, _| {}), Arc::new(AtomicBool::new(false))));
    let r = rf_win::fileops::delete_tracked(paths, false, t.clone());
    let done: Vec<(String, String)> = t.results.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|(a, b)| (super::look::plain(a), super::look::plain(b))).collect();
    if done.is_empty() {
        r?;
    }
    Ok(done)
}
