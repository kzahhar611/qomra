//! Installing and updating.
//!
//! Qomra has one way to update: [`check`] asks GitHub for the newest release of [`REPO`] and only tells about it; [`download`]
//! fetches it when the user says so and compares it with the fingerprint published beside it; [`install`] starts it, again only
//! when the user says so. What is decided about versions, notes and files is in the `qamra-update` crate, with its tests.
//!
//! Velopack stays for the hooks its installer calls. Its own search for updates, its downloads and its update at the next start are
//! not used.

use crate::settings::SettingsExt as _;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use qamra_update::{Memory, Release};
use velopack::VelopackApp;

// (Qomra's own releases only: an update from the upstream project would replace Qomra)
pub const REPO: &str = "https://github.com/kzahhar611/qomra";
/// The same as "owner/name".
const REPO_NAME: &str = "kzahhar611/qomra";

/// Qomra's own version. The crates keep the version of the project they come from. A release build says its version in
/// `QAMRA_VERSION`, the same as its tag.
pub const VERSION: &str = match option_env!("QAMRA_VERSION") {
    Some(v) => v,
    None => "0.1.0",
};
/// AppUserModelID of the installed app (Velopack names shortcuts "velopack.<pack id>").
pub const APP_ID: &str = "velopack.qamra";

/// The id this copy's windows have on the taskbar: the portable copy's own, so that its windows neither group under the installed
/// copy's pinned button nor start the installed copy from it (discussion 1208). Notifications keep [`APP_ID`], which is the one
/// a shortcut is registered for.
pub fn window_app_id() -> &'static str {
    if rf_win::portable::data_dir().is_some() { "velopack.qamra.portable" } else { APP_ID }
}

/// First thing in `main`: Velopack's install / update / uninstall hooks run here and exit.
pub fn startup() {
    VelopackApp::build()
        // (nothing is installed by itself)
        .set_auto_apply_on_startup(false)
        // (an install registers nothing new by itself: what a new install may take over is asked in its first window, `ask_first_start`)
        .on_after_install_fast_callback(|_| after_install_or_update())
        .on_after_update_fast_callback(|_| {
            after_install_or_update();
            remember_dialogs_turned_off();
        })
        .on_before_update_fast_callback(|_| stop_all_of_us())
        .on_before_uninstall_fast_callback(|_| before_uninstall())
        .run();
}

/// Registrations that are on follow this install: the app for archives, DirectLook's start
/// with Windows, and the Open/Save dialog DLL (a per-build copy).
fn after_install_or_update() {
    let Ok(me) = std::env::current_exe().map(|e| rf_win::package::launch_path(&e)) else { return };
    // (an older version registered itself to open folders: taken back, and they open here the new way)
    if rf_win::default_fm::retire(&me.display().to_string(), rf_win::default_fm::CLASSES) {
        let mut s = crate::settings::Settings::load_raw();
        s.catch_explorer_windows = true;
        s.save();
    }
    // the start at sign-in written by an older version opened a window: it starts in the background now
    if rf_win::dialogs::starts_with_windows() {
        let _ = rf_win::dialogs::set_start_with_windows(&me, true);
    }
    if rf_win::dialogs::starts_with_windows_as("DirectLook") {
        let _ = rf_win::dialogs::set_start_with_windows_as("DirectLook", &me.with_file_name("directlook.exe"), &["--background"], true);
    }
    let _ = crate::dialog_registration(crate::DialogReg::Follow);
    // the icon the user chose for rustyfiles' shortcuts (the update wrote them with the default)
    if let Some(icon) = crate::settings::Settings::load().app_icon {
        rf_win::shell::ensure_com();
        rf_win::app_icon::apply(Some(&icon));
    }
}

/// Whether the first start's question has rustyfiles' Open/Save dialogs ticked: when they are off and it was not the user who
/// turned them off (the mark of `crate::set_file_dialogs`, issue 3007). Until 1.3.0 an install turned them on by itself in these
/// cases; see [`ask_first_start`] for why it asks now.
fn ticks_dialogs(already_on: bool, turned_off_by_hand: bool) -> bool {
    !already_on && !turned_off_by_hand
}

/// An update of an installed copy that finds the dialogs off: the user turned them off (or did not take them at the first start's
/// question), perhaps in a version that left no mark of that yet. The mark is written now (issue 3007).
fn remember_dialogs_turned_off() {
    if !rf_win::dialog_reg::is_enabled(rf_win::dialog_reg::CLASSES) {
        crate::mark_file_dialogs_off(true);
    }
}

/// Everything rustyfiles changed in Windows goes back (settings in %APPDATA% stay).
fn before_uninstall() {
    // (each part by itself: something else may have undone only some of them)
    if rf_win::default_fm::clean_up(rf_win::default_fm::CLASSES) {
        log::info!("uninstall: folders open in Windows' File Explorer again");
    }
    let _ = rf_win::dialog_reg::disable(rf_win::dialog_reg::CLASSES);
    // "rustyfiles as the Windows shell": the next sign-in starts Explorer again, and so does this session when we were its shell
    // (issue 1086: the value stayed and named a file the uninstall had deleted)
    if rf_win::shell_switch::undo_for_uninstall() {
        log::info!("uninstall: the Windows shell was given back to Explorer");
    }
    let none = Path::new("");
    let _ = rf_win::dialogs::set_start_with_windows_as("DirectLook", none, &[], false);
    let _ = rf_win::dialogs::set_start_with_windows(none, false);
    stop_all_of_us();
    // The settings may stay for a later install, which must not hide Windows' taskbar again before it was asked to: the Dock is off
    let mut kept = crate::settings::Settings::load_raw();
    if kept.dock_enabled {
        kept.dock_enabled = false;
        kept.save();
    }
    // The add-ons live beside rustyfiles' folder, so the uninstall would leave them (see `addons::root`): HyperDownload's browser
    // and "Open with" entries go first, while its program is there, then the folder (what a running add-on holds stays).
    if crate::addons::program(crate::hyperdownload::ID).is_some() {
        crate::hyperdownload::unregister_host();
    }
    if let Some(root) = crate::addons::root().filter(|r| !r.starts_with(crate::settings::local_data_dir().unwrap_or_default())) {
        let _ = std::fs::remove_dir_all(root);
    }
    // Last, because Windows may ask for the administrator: apps that Qomra turned off or took offline work again
    crate::qamra::undo_limits_for_uninstall();
}

/// Ends every program that runs from this folder, so that its files can be replaced or removed, and leaves Windows' taskbar as it was
/// before the dock. Called by Qomra's setup before an update and before the uninstall.
fn stop_all_of_us() {
    // DirectLook holds its exe open
    rf_win::single_instance::send_to(&crate::look::ipc::app_name(), &crate::look::ipc::Msg::Quit.encode());
    std::thread::sleep(Duration::from_millis(500));
    // and so does a running dock (a process of its own that outlives rustyfiles' window)
    crate::dock::control::stop_for_update();
    let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) else { return };
    // the guard last: it is what brings the taskbar back when a dock is ended the hard way
    let running = |guards: bool| {
        let mut all = rf_win::folder_procs::running_in(&dir);
        all.retain(|(pid, exe)| {
            // (nor the uninstaller that waits for this, when it runs from here and not from its copy in the temporary folder)
            *pid != std::process::id() && !exe.file_name().is_some_and(|n| n.eq_ignore_ascii_case("uninstall.exe")) && (guards || !exe.file_name().is_some_and(|n| n.eq_ignore_ascii_case(rf_win::shell_switch::GUARD_FILE)))
        });
        all
    };
    let taskkill = |pid: u32, hard: bool| {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let root = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
        let mut c = std::process::Command::new(root.join(r"System32\taskkill.exe"));
        c.args(["/PID", &pid.to_string()]).args(hard.then_some("/F")).creation_flags(CREATE_NO_WINDOW);
        let _ = c.status();
    };
    // asked first, as a click on the window's X does, so that open tabs and settings are saved
    for (pid, _) in running(false) {
        taskkill(pid, false);
    }
    for _ in 0..30 {
        if running(false).is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    for (pid, _) in running(false) {
        taskkill(pid, true);
    }
    // Only now, with no dock left to hide it again: Windows' taskbar, its auto-hide and the work areas go back, whatever the dock
    // managed itself (Qomra, OI-14: the original left the owner's taskbar hidden after its uninstall).
    restore_taskbar();
    for (pid, _) in running(true) {
        taskkill(pid, true);
    }
}

/// Windows' taskbar, when a Dock that is off now left it hidden: the note about Explorer's auto-hide is removed whenever it is put back.
pub fn taskbar_left_hidden() {
    if crate::settings::path().and_then(|p| p.parent().map(|d| d.join(rf_win::taskbar_autohide::NOTE_FILE))).is_some_and(|n| n.exists()) {
        log::warn!("the taskbar was left hidden by a Dock that is off: put back");
        std::thread::spawn(restore_taskbar);
    }
}

/// Runs the guard's own restore and waits for it, a minute and a half at most (it tries for a minute itself).
fn restore_taskbar() {
    let Some(dir) = crate::settings::path().and_then(|p| p.parent().map(Path::to_path_buf)) else { return };
    let guard = rf_win::taskbar_hide::guard_next_to_exe();
    let Ok(mut child) = std::process::Command::new(&guard).arg("--restore-taskbar").arg("--state-dir").arg(&dir).spawn() else {
        log::warn!("the taskbar's guard could not be started");
        rf_win::taskbar_autohide::release(&dir);
        return;
    };
    for _ in 0..900 {
        match child.try_wait() {
            Ok(Some(s)) => return log::info!("Windows' taskbar was put back ({s})"),
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(_) => return,
        }
    }
    log::warn!("the taskbar's guard did not end in time");
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Idle,
    Checking,
    /// GitHub has no release that can be installed: before the first one.
    NoRelease,
    UpToDate,
    /// Told about; nothing is downloaded.
    Available(Arc<Release>),
    /// The bytes that have arrived.
    Downloading(Arc<Release>, u64),
    /// Downloaded, and its fingerprint is the published one.
    Ready(Arc<Release>),
    /// The file was not the published one. It is deleted.
    Mismatch(Arc<Release>),
    /// The question to GitHub failed.
    Failed(String),
    /// The download or the start of the setup failed: it can be tried again.
    NotDone(Arc<Release>, String),
}

static STATE: Mutex<State> = Mutex::new(State::Idle);
static CANCEL: AtomicBool = AtomicBool::new(false);
static READY_SINCE: Mutex<Option<std::time::Instant>> = Mutex::new(None);
/// One check or download at a time.
static WORK: Mutex<()> = Mutex::new(());

pub fn state() -> State {
    STATE.lock().unwrap_or_else(|p| p.into_inner()).clone()
}

fn set(s: State) {
    if matches!(s, State::Ready(_)) {
        *READY_SINCE.lock().unwrap_or_else(|p| p.into_inner()) = Some(std::time::Instant::now());
    }
    *STATE.lock().unwrap_or_else(|p| p.into_inner()) = s;
}

/// When the downloaded update became ready (the Status Center button pulses for a few seconds).
pub fn ready_since() -> Option<std::time::Instant> {
    *READY_SINCE.lock().unwrap_or_else(|p| p.into_inner())
}

/// A check or download is running (the windows redraw while this is true).
pub fn busy() -> bool {
    matches!(state(), State::Checking | State::Downloading(..))
}

pub fn version() -> String {
    VERSION.to_string()
}

/// "0.1.0 · b241ace · 2026.11.08 02:40": the version, the commit and when it was built. The year stands first so the day and the
/// month cannot be swapped when the stamp is read (issue 1943).
pub fn version_full() -> String {
    let built = env!("RUSTYFILES_BUILT").parse::<i64>().ok().and_then(|s| chrono::DateTime::from_timestamp(s, 0));
    let when = built.map(|t| build_stamp(&t.with_timezone(&chrono::Local))).unwrap_or_default();
    format!("{} · {} · {when}", version(), env!("RUSTYFILES_COMMIT"))
}

fn build_stamp<Tz: chrono::TimeZone>(when: &chrono::DateTime<Tz>) -> String
where
    Tz::Offset: std::fmt::Display,
{
    when.format("%Y.%m.%d %H:%M").to_string()
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn memory_file() -> Option<PathBuf> {
    crate::settings::app_dir().map(|d| d.join("qamra-update.json"))
}

pub fn memory() -> Memory {
    memory_file().map(|f| Memory::load(&f)).unwrap_or_default()
}

fn remember(f: impl FnOnce(&mut Memory)) {
    let Some(file) = memory_file() else { return };
    let mut m = Memory::load(&file);
    f(&mut m);
    if let Err(e) = m.store(&file) {
        log::warn!("update: could not write what to remember: {e}");
    }
    *TOLD.lock().unwrap_or_else(|p| p.into_inner()) = None;
}

/// What the notice last read from the memory: it is drawn with every frame, the file is read only after a change.
static TOLD: Mutex<Option<(String, bool)>> = Mutex::new(None);

/// Whether the notice may show itself for this version: not when it was skipped, nor within a day of "remind me later".
pub fn may_tell(version: &str) -> bool {
    let mut told = TOLD.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((v, yes)) = told.as_ref()
        && v == version
    {
        return *yes;
    }
    let yes = memory().may_tell(version, now_ms());
    *told = Some((version.to_string(), yes));
    yes
}

pub fn later(version: &str) {
    remember(|m| m.later(version, now_ms()));
}

pub fn skip(version: &str) {
    remember(|m| m.skip(version));
}

/// `RUSTYFILES_FAKE_UPDATE` in a test copy: every state of the notice without a network. `1` finds a release, `none` finds no
/// release, `mismatch` downloads a file that is not the published one.
fn fake() -> Option<String> {
    std::env::var_os("RUSTYFILES_CONFIG_DIR")?;
    std::env::var("RUSTYFILES_FAKE_UPDATE").ok()
}

fn fake_release() -> Release {
    Release {
        version: "9.9".into(),
        notes: qamra_update::release::notes("## العربية\n- تجربة لشكل الإشعار\n- مفيش تحديث حقيقي هنا\n## English\n- A try of how the notice looks\n- There is no real update here"),
        name: "test.exe".into(),
        url: String::new(),
        sha_url: String::new(),
        size: 24 << 20,
    }
}

fn agent() -> ureq::Agent {
    crate::addons::agent_for_updates()
}

/// Asks GitHub which release is the newest, and tells about it. Nothing is downloaded. Blocking: call off the UI thread.
pub fn check() {
    let _one = WORK.lock().unwrap_or_else(|p| p.into_inner());
    let before = state();
    set(State::Checking);
    remember(|m| m.asked_ms = now_ms());
    let answer = match fake() {
        Some(how) => {
            std::thread::sleep(Duration::from_millis(1200));
            Ok(if how == "none" { serde_json::json!([]) } else { serde_json::json!([null]) })
        }
        None => ask(),
    };
    set(match answer {
        Ok(list) => {
            remember(|m| m.answered_ms = now_ms());
            let found = if fake().is_some() {
                list.as_array().is_some_and(|l| !l.is_empty()).then(fake_release)
            } else {
                qamra_update::newest(&list, REPO_NAME, VERSION)
            };
            match (found, before) {
                // what is downloaded already stays ready, unless something newer came out
                (Some(r), State::Ready(have)) if !qamra_update::version::newer(&r.version, &have.version) => State::Ready(have),
                (Some(r), _) => State::Available(Arc::new(r)),
                (None, _) if list.as_array().is_none_or(|l| l.is_empty()) => State::NoRelease,
                (None, _) => State::UpToDate,
            }
        }
        Err(e) => {
            log::info!("update: GitHub was not asked: {e}");
            match before {
                keep @ (State::Ready(_) | State::Available(_)) => keep,
                _ => State::Failed(e),
            }
        }
    });
}

/// GitHub's list of releases. A repository that is not there yet has none.
fn ask() -> Result<serde_json::Value, String> {
    let r = agent()
        .get(format!("https://api.github.com/repos/{REPO_NAME}/releases?per_page=30"))
        .header("User-Agent", "Qomra")
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| e.to_string())?;
    match r.status().as_u16() {
        200 => {}
        404 => return Ok(serde_json::json!([])),
        403 | 429 => return Err(rf_core::qamra::tr("GitHub مش بيرد على طلبات كتير دلوقتي. جرّب بعد ساعة.", "GitHub is not answering more requests for now. Try again in an hour.").into()),
        n => return Err(format!("HTTP {n}")),
    }
    let mut text = Vec::new();
    r.into_body().into_reader().take(8 << 20).read_to_end(&mut text).map_err(|e| e.to_string())?;
    serde_json::from_slice(&text).map_err(|e| e.to_string())
}

fn folder() -> Option<PathBuf> {
    crate::settings::local_data_dir().map(|d| d.join("updates"))
}

/// The file of a checked download.
fn file_of(r: &Release) -> Option<PathBuf> {
    folder().map(|d| d.join(&r.name))
}

/// What an earlier download left: a finished update, or one that was broken off.
fn clear_downloads() {
    if let Some(d) = folder()
        && let Ok(list) = std::fs::read_dir(d)
    {
        for e in list.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_file())) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Ends a running download; what has arrived is deleted.
pub fn cancel_download() {
    CANCEL.store(true, Ordering::Relaxed);
}

/// Downloads the release the notice shows. The user asked for it. Blocking: call off the UI thread.
pub fn download() {
    let _one = WORK.lock().unwrap_or_else(|p| p.into_inner());
    let r = match state() {
        State::Available(r) | State::Mismatch(r) | State::NotDone(r, _) => r,
        _ => return,
    };
    CANCEL.store(false, Ordering::Relaxed);
    set(State::Downloading(r.clone(), 0));
    set(match fetch(&r) {
        Ok(Some(true)) => State::Ready(r),
        Ok(Some(false)) => {
            log::warn!("update: the downloaded file is not the published one; deleted");
            State::Mismatch(r)
        }
        // (cancelled)
        Ok(None) => State::Available(r),
        Err(e) => {
            log::warn!("update: not downloaded: {e}");
            State::NotDone(r, e)
        }
    });
}

/// `Some(true)`: the file is there and is the published one. `Some(false)`: it is another one, and was deleted. `None`: cancelled.
fn fetch(r: &Arc<Release>) -> Result<Option<bool>, String> {
    if let Some(how) = fake() {
        for i in 0..=60 {
            if CANCEL.load(Ordering::Relaxed) {
                return Ok(None);
            }
            set(State::Downloading(r.clone(), r.size * i / 60));
            std::thread::sleep(Duration::from_millis(100));
        }
        return Ok(Some(how != "mismatch"));
    }
    let dir = folder().ok_or("no folder")?;
    let to = file_of(r).ok_or("no folder")?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    clear_downloads();
    let get = |url: &str| -> Result<_, String> {
        let a = agent().get(url).header("User-Agent", "Qomra").call().map_err(|e| e.to_string())?;
        match a.status().as_u16() {
            200 => Ok(a.into_body().into_reader()),
            n => Err(format!("HTTP {n}")),
        }
    };
    // the fingerprint first: without it there is nothing to download for
    let mut text = String::new();
    get(&r.sha_url)?.take(64 << 10).read_to_string(&mut text).map_err(|e| e.to_string())?;
    let want = qamra_update::file::published(&text, &r.name).ok_or("no fingerprint is published for this file")?;

    let part = dir.join(format!("{}.part", r.name));
    let write = || -> Result<bool, String> {
        let mut out = std::fs::File::create(&part).map_err(|e| e.to_string())?;
        // (one byte more than there should be is seen, and refused)
        let mut from = get(&r.url)?.take(r.size + 1);
        let mut buf = vec![0u8; 128 << 10];
        let mut done = 0u64;
        loop {
            if CANCEL.load(Ordering::Relaxed) {
                return Ok(false);
            }
            let n = from.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            done += n as u64;
            set(State::Downloading(r.clone(), done.min(r.size)));
        }
        out.sync_all().map_err(|e| e.to_string())?;
        Ok(true)
    };
    let written = write();
    if !matches!(written, Ok(true)) {
        let _ = std::fs::remove_file(&part);
        return written.map(|_| None);
    }
    let have = std::fs::File::open(&part).and_then(qamra_update::file::of).map_err(|e| e.to_string())?;
    if have != want {
        let _ = std::fs::remove_file(&part);
        return Ok(Some(false));
    }
    std::fs::rename(&part, &to).map_err(|e| e.to_string())?;
    *WANT.lock().unwrap_or_else(|p| p.into_inner()) = Some(want);
    Ok(Some(true))
}

/// The published fingerprint of the update that is ready.
static WANT: Mutex<Option<qamra_update::file::Fingerprint>> = Mutex::new(None);

/// Whether operations run that must end first (copies, moves).
pub fn operations_run(cx: &gpui_kit::App) -> bool {
    cx.try_global::<crate::status_center::OpsGlobal>().is_some_and(|g| g.0.read(cx).running() > 0)
}

/// "Install and reopen": every window's open tabs are written first, because the restart closes no window (issue 3684). Deferred, so
/// that the window whose button was pressed is not asked for its session while it handles the click.
pub fn install(cx: &mut gpui_kit::App) {
    if operations_run(cx) {
        return;
    }
    cx.defer(|cx| {
        crate::workspace::save_all_sessions(cx);
        cx.spawn(async move |cx| {
            cx.background_executor().spawn(async { start_setup() }).await;
            cx.update(|cx| cx.refresh_windows());
        })
        .detach();
    });
}

/// Checks the file once more and starts it; this process ends. Returns only when it could not be started.
fn start_setup() {
    let State::Ready(r) = state() else { return };
    if fake().is_some() {
        log::info!("update: a test copy installs nothing");
        return;
    }
    let want = *WANT.lock().unwrap_or_else(|p| p.into_inner());
    let (Some(file), Some(want)) = (file_of(&r), want) else { return };
    // held open so that nobody writes to it between the check and its start
    #[cfg(windows)]
    let held = {
        use std::os::windows::fs::OpenOptionsExt as _;
        const FILE_SHARE_READ: u32 = 1;
        std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(&file)
    };
    #[cfg(not(windows))]
    let held = std::fs::File::open(&file);
    let same = held.as_ref().is_ok_and(|f| qamra_update::file::of(f).is_ok_and(|h| h == want));
    if !same {
        drop(held);
        let _ = std::fs::remove_file(&file);
        set(State::Mismatch(r));
        return;
    }
    // DirectLook and the dock hold the program's files open
    rf_win::single_instance::send_to(&crate::look::ipc::app_name(), &crate::look::ipc::Msg::Quit.encode());
    crate::dock::control::stop_for_update();
    rf_win::shell::ensure_com();
    match rf_win::shell::open(&file) {
        Ok(()) => {
            // a launch in the next moments must not be forwarded to a process that ends now (see rf_win::handover)
            rf_win::handover::GATE.leave_now();
            std::process::exit(0)
        }
        Err(e) => set(State::NotDone(r, e.to_string())),
    }
}

/// The question once a day, while the user has it on. Calls `changed` on the UI thread after each.
pub fn spawn_checks(cx: &mut gpui_kit::App, changed: impl Fn(&mut gpui_kit::App) + 'static) {
    let faked = fake().is_some();
    // test copies don't look for updates, unless they fake one
    if std::env::var_os("RUSTYFILES_CONFIG_DIR").is_some() && !faked {
        return;
    }
    cx.spawn(async move |cx| {
        let mut wait = Duration::from_secs(if faked { 2 } else { 30 });
        cx.background_executor().spawn(async { clear_downloads() }).await;
        loop {
            cx.background_executor().timer(wait).await;
            wait = Duration::from_secs(3600);
            let on = cx.update(|cx| cx.global::<crate::settings::Settings>().auto_update);
            if !on || matches!(state(), State::Ready(_) | State::Downloading(..)) {
                continue;
            }
            let due = cx.background_executor().spawn(async { memory().due(now_ms()) }).await;
            if faked || due {
                let run = cx.background_executor().spawn(async { check() });
                redraw_while_busy(cx).await;
                run.await;
            }
            // (a day passed since "remind me later": asked again)
            *TOLD.lock().unwrap_or_else(|p| p.into_inner()) = None;
            cx.update(|cx| changed(cx));
            if faked {
                return;
            }
        }
    })
    .detach();
}

/// Redraws the windows a few times a second while a check or download runs.
pub async fn redraw_while_busy(cx: &mut gpui_kit::AsyncApp) {
    cx.background_executor().timer(Duration::from_millis(50)).await;
    while busy() {
        cx.update(|cx| cx.refresh_windows());
        cx.background_executor().timer(Duration::from_millis(150)).await;
    }
    cx.update(|cx| cx.refresh_windows());
}

/// Runs `work` off the UI thread and redraws while it goes on.
pub fn run_and_redraw(cx: &mut gpui_kit::App, work: fn()) {
    cx.spawn(async move |cx| {
        let run = cx.background_executor().spawn(async move { work() });
        redraw_while_busy(cx).await;
        run.await;
        cx.update(|cx| cx.refresh_windows());
    })
    .detach();
}

/// The one-time "star it on GitHub" strip: after a week and 30 starts, until answered.
pub fn star_due(s: &crate::settings::Settings) -> bool {
    // (Qomra asks for no stars and no money)
    if !cfg!(test) {
        return false;
    }
    let now = chrono::Utc::now().timestamp_millis();
    !s.star_asked && s.first_start_ms > 0 && s.starts >= 30 && now - s.first_start_ms >= 7 * 24 * 3600 * 1000
}

/// Where a coffee is bought (the README's button).
pub const DONATE: &str = "https://www.buymeacoffee.com/ozerguzel";

const DAY_MS: i64 = 24 * 3600 * 1000;

/// The "buy me a coffee" strip: after two weeks and 40 starts, then again some weeks after each
/// answer, until turned off. Never on the same day as the star strip.
pub fn donate_due(s: &crate::settings::Settings) -> bool {
    cfg!(test) && donate_due_at(s, chrono::Utc::now().timestamp_millis())
}

fn donate_due_at(s: &crate::settings::Settings, now: i64) -> bool {
    if s.donate_never || star_due(s) || s.first_start_ms == 0 {
        return false;
    }
    if s.starts < 40 {
        return stuck_count_due(s, now);
    }
    let first = s.first_start_ms + 14 * DAY_MS;
    now >= first.max(s.donate_next_ms)
}

/// An install from before this had a count of starts that stood still while it ran in the background (`count_window_from_none`
/// has the reason): 2026-12-20, about when that was fixed.
const COUNT_FIXED_MS: i64 = 1_797_724_800_000;

/// The coffee strip for an install whose count stood still: it runs in the background, is two weeks old, was never shown the strip
/// and could not reach the 40 starts. It gets the strip once without them (the user, 2026-12-19); after its answer the usual rule
/// holds, with a count that moves again. An install made after the fix is not one of these.
fn stuck_count_due(s: &crate::settings::Settings, now: i64) -> bool {
    s.donate_seen == 0 && s.run_in_background && s.first_start_ms < COUNT_FIXED_MS && now >= s.first_start_ms + 14 * DAY_MS
}

/// How long the strip stays away after an answer: longer after a coffee than after "later".
pub fn donate_answered(s: &mut crate::settings::Settings, donated: bool) {
    let now = chrono::Utc::now().timestamp_millis();
    s.donate_next_ms = now + if donated { 120 } else { 30 } * DAY_MS;
    s.donate_seen = s.donate_seen.saturating_add(1);
}

/// Counted at each start of the app that opens a window (not for test copies or a dialog-only start). The very first start of a
/// new install also asks whether folders open in rustyfiles (`ask_first_start`).
pub fn count_start(cx: &mut gpui_kit::App) {
    if std::env::var_os("RUSTYFILES_CONFIG_DIR").is_some() {
        return;
    }
    START_COUNTED.store(true, std::sync::atomic::Ordering::Relaxed);
    let now = chrono::Utc::now().timestamp_millis();
    crate::settings::update(cx, |s| {
        if s.first_start_ms == 0 {
            s.first_start_ms = now;
        }
        s.starts = s.starts.saturating_add(1);
    });
    // (the original asks here whether folders open in it. Qomra's first start changes nothing by itself: its setup window, `qamra::setup`,
    // offers what there is to choose, BRL-28)
}

/// The window of a start that [`count_start`] counted is about to open: its opening is not counted a second time.
static START_COUNTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether a main window that opens while none is open is one more start. Pure.
fn window_counts_as_a_start(test_copy: bool, start_just_counted: bool) -> bool {
    !test_copy && !start_just_counted
}

/// A main window opens while none was open: one more start, for a copy that waits in the notification area or started at sign-in
/// with no window. There a window opens with no new process, so `starts` stood still, and the star and coffee strips, which wait
/// for 30 and 40 starts ([`star_due`], [`donate_due`]), never came. That is nearly everyone since running in the background became
/// the default (1.2.2): the strips were seen by far fewer people from then on. A window opening beside an open one is not a start,
/// as a second tab never was.
pub fn count_window_from_none(cx: &mut gpui_kit::App) {
    let test_copy = std::env::var_os("RUSTYFILES_CONFIG_DIR").is_some();
    if !window_counts_as_a_start(test_copy, START_COUNTED.swap(false, std::sync::atomic::Ordering::Relaxed)) {
        return;
    }
    crate::settings::update(cx, |s| s.starts = s.starts.saturating_add(1));
}

/// Whether the first start asks to take over folders: not for a portable copy (it leaves the registry alone), not when another
/// file manager already opens folders for this user (taking that over would be a surprise; Quick setup offers it instead), and not
/// for the Microsoft Store edition (there the user turns it on in Settings or Quick setup).
fn asks_at_first_start(portable: bool, other_handler: bool, packaged: bool) -> bool {
    !portable && !other_handler && !packaged
}

/// Set by the first start of a new install ([`count_start`]) and taken when its first window is up ([`ask_first_start`]).
static FIRST_START_ASK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A new install asks once, in its first window, whether folders open in rustyfiles: the default file manager (Win+E, folders on
/// the desktop, the Recycle Bin, other programs' "Show in folder"), the catch of the Explorer windows other programs open, and, as
/// a tick in the question, rustyfiles in other programs' Open / Save dialogs. "Not now" leaves all of it to Quick setup on Home
/// and to Settings. Existing installs are not asked and keep what they have.
///
/// Up to 1.3.0 both were done with no question: the default file manager at the first start (the user, 2026-12-07: "otherwise why
/// would they download it") and the dialogs in the install hook (0.3.2). They are writes to the shell's and COM's classes in the
/// user's registry, and an unsigned installer making them with nobody clicking anything is what a trojan does: the sandboxes on
/// VirusTotal matched the 1.3.0 Setup with "Registry Persistence Mechanisms in Recycle Bin" and "Bypass UAC Using DelegateExecute",
/// and Microsoft Defender's cloud named it Trojan:Win32/Malgent and removed it from people's downloads (issues 3698, 3746, 2422).
/// The same registrations after a Yes in a window are the user's choice, and an automated run never gets there.
pub fn ask_first_start(cx: &mut gpui_kit::App) {
    if !FIRST_START_ASK.swap(false, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let portable = rf_win::portable::data_dir().is_some();
    let asks = cx.background_executor().spawn(async move {
        // let the window settle first, as the question about an interrupted copy does
        std::thread::sleep(Duration::from_millis(700));
        let classes = rf_win::default_fm::CLASSES;
        let other = rf_win::default_fm::other_folder_handler(classes).is_some_and(|o| o.program_exists);
        if !asks_at_first_start(portable, other, rf_win::package::is_packaged()) || crate::settings::Settings::load_raw().catch_explorer_windows {
            return None;
        }
        Some(ticks_dialogs(rf_win::dialog_reg::is_enabled(rf_win::dialog_reg::CLASSES), crate::file_dialogs_turned_off_by_hand()))
    });
    cx.spawn(async move |cx| {
        let Some(dialogs) = asks.await else { return };
        let _ = cx.update(|cx| {
            let Some(w) = cx.active_window().or_else(|| cx.windows().first().copied()) else { return };
            let _ = w.update(cx, |_, window, cx| first_start_question(dialogs, window, cx));
        });
    })
    .detach();
}


/// The first question's text. While Smart App Control is on it ends with a line about the Open / Save dialogs: it blocks their
/// unsigned DLL inside browsers (issue 4165). The tick is left as it is; the user decides.
fn first_start_message() -> String {
    let base = crate::t!("Evet derseniz rustyfiles varsayılan dosya yöneticiniz olur: masaüstündeki klasörler, Win+E, Geri Dönüşüm Kutusu ve başka programların \"Klasörde göster\" komutu rustyfiles'ta açılır. İstediğiniz zaman Ayarlar'dan ya da Ana Sayfa'daki Hızlı kurulum'dan değiştirebilirsiniz.").to_string();
    if rf_win::smart_app_control::is_on() {
        format!("{base}\n\n{}", crate::t!("Akıllı Uygulama Denetimi açık: \"Aç / Kaydet pencerelerinde rustyfiles\" işaretliyken tarayıcılarda indirmeler engellenebilir (rustyfiles imzalanana kadar)."))
    } else {
        base
    }
}
fn first_start_question(dialogs: bool, window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    use crate::prompt::{Button, Check, Kind};
    let tick = std::rc::Rc::new(std::cell::Cell::new(dialogs));
    let picked = tick.clone();
    let yes = Button::new(crate::t!("Evet"), Kind::Primary, move |_, _, cx| {
        log::warn!("first start: the user chose rustyfiles as the file manager (Open / Save dialogs: {})", picked.get());
        crate::suggest::open_folders_in_rustyfiles(picked.get(), cx);
        Ok(())
    });
    let later = Button::new(crate::t!("Şimdi değil"), Kind::Normal, |_, _, _| Ok(()));
    let check = Check { label: crate::t!("Aç / Kaydet pencerelerinde rustyfiles").into(), note: "".into(), on: tick };
    crate::prompt::show_with_checks(
        crate::t!("Klasörler rustyfiles'ta açılsın mı?"),
        Some(first_start_message()),
        Vec::new(),
        vec![check],
        vec![yes, later],
        None,
        window,
        cx,
    );
}

#[cfg(test)]
mod tests {

    use super::{DAY_MS, asks_at_first_start, build_stamp, donate_answered, donate_due, star_due, ticks_dialogs, window_counts_as_a_start};

    #[test]
    fn the_first_question_ticks_the_open_save_dialogs_unless_the_user_turned_them_off() {
        assert!(ticks_dialogs(false, false), "a first install");
        assert!(!ticks_dialogs(false, true), "someone who turned them off (issue 3007)");
        assert!(!ticks_dialogs(true, false));
        assert!(!ticks_dialogs(true, true));
    }

    /// Nothing registers rustyfiles in the shell's or COM's classes without a click: not the install hook and not the first start
    /// (issue 3698: done silently by an unsigned installer, that is what antivirus programs call a trojan).
    #[test]
    fn an_install_and_a_first_start_register_nothing_by_themselves() {
        let src = include_str!("installer.rs");
        let part = |from: &str, to: &str| {
            let a = src.find(from).unwrap_or_else(|| panic!("{from}"));
            &src[a..a + src[a..].find(to).unwrap_or_else(|| panic!("{to}"))]
        };
        let hooks = part("pub fn startup()", "fn after_install_or_update()");
        assert!(!hooks.contains("DialogReg::Enable") && !hooks.contains("default_fm::enable"), "the install hook");
        let first = part("pub fn count_start(", "fn first_start_question(");
        assert!(!first.contains("default_fm::enable") && !first.contains("set_file_dialogs") && !first.contains("DialogReg::Enable"), "the first start");
    }

    #[test]
    fn the_build_stamp_reads_year_first() {
        let when = chrono::DateTime::from_timestamp(1_793_000_000, 0).unwrap();
        assert_eq!(build_stamp(&when), "2026.10.26 07:33");
    }

    /// An install whose count of starts stood still in the background gets the coffee strip once without the 40 starts.
    #[test]
    fn an_install_with_a_stuck_count_gets_the_coffee_strip_once() {
        let fixed = super::COUNT_FIXED_MS;
        let mut s = crate::settings::Settings::default();
        s.star_asked = true;
        s.run_in_background = true;
        s.starts = 3;
        s.first_start_ms = fixed - 20 * DAY_MS;
        assert!(super::donate_due_at(&s, fixed), "two weeks old, in the background, never shown");
        assert!(!super::donate_due_at(&s, s.first_start_ms + 13 * DAY_MS), "not two weeks yet");
        // answered: the usual rule from here (40 starts, and the wait after the answer)
        s.donate_seen = 1;
        assert!(!super::donate_due_at(&s, fixed));
        s.donate_seen = 0;
        s.run_in_background = false;
        assert!(!super::donate_due_at(&s, fixed), "its count always moved");
        s.run_in_background = true;
        s.first_start_ms = fixed + DAY_MS;
        assert!(!super::donate_due_at(&s, fixed + 30 * DAY_MS), "installed after the fix: counts as everyone");
        s.first_start_ms = fixed - 20 * DAY_MS;
        s.donate_never = true;
        assert!(!super::donate_due_at(&s, fixed));
    }

    /// A window that comes up from nothing is a start for the strips' count, except the window of a start already counted and
    /// anything in a test copy.
    #[test]
    fn a_window_from_nothing_is_one_more_start() {
        assert!(window_counts_as_a_start(false, false), "the tray copy shows its window again");
        assert!(!window_counts_as_a_start(false, true), "the window of the start count_start counted");
        assert!(!window_counts_as_a_start(true, false), "a test copy counts nothing");
    }

    /// A new install asks to take over folders, unless it is a portable copy or another file manager opens them already.
    #[test]
    fn the_first_start_asks_about_folders_only_when_nothing_else_opens_them() {
        assert!(asks_at_first_start(false, false, false));
        assert!(!asks_at_first_start(true, false, false), "a portable copy leaves the registry alone");
        assert!(!asks_at_first_start(false, true, false), "another file manager is kept");
        assert!(!asks_at_first_start(false, false, true), "the Store edition: Settings or Quick setup");
    }

    #[test]
    fn coffee_strip_now_and_then() {
        let now = chrono::Utc::now().timestamp_millis();
        let mut s = crate::settings::Settings::default();
        // (a copy that does not run in the background: its count of starts always moved)
        s.run_in_background = false;
        s.star_asked = true;
        s.first_start_ms = now - 15 * DAY_MS;
        s.starts = 39;
        assert!(!donate_due(&s)); // too few starts
        s.starts = 40;
        assert!(donate_due(&s));
        s.first_start_ms = now - 13 * DAY_MS;
        assert!(!donate_due(&s)); // not two weeks yet
        s.first_start_ms = now - 15 * DAY_MS;
        donate_answered(&mut s, false);
        assert!(!donate_due(&s) && s.donate_seen == 1); // "later": a month away
        s.donate_next_ms = now - 1;
        assert!(donate_due(&s));
        donate_answered(&mut s, true);
        assert!(s.donate_next_ms - now >= 119 * DAY_MS); // after a coffee: four months
        s.donate_next_ms = 0;
        s.donate_never = true;
        assert!(!donate_due(&s));
        // never together with the star strip
        let mut t = crate::settings::Settings::default();
        t.first_start_ms = now - 15 * DAY_MS;
        t.starts = 50;
        assert!(star_due(&t) && !donate_due(&t));
    }

    #[test]
    fn star_strip_waits_a_week_and_30_starts() {
        let now = chrono::Utc::now().timestamp_millis();
        let week = 7 * 24 * 3600 * 1000;
        let mut s = crate::settings::Settings::default();
        assert!(!star_due(&s)); // never started
        s.first_start_ms = now - week - 1;
        s.starts = 29;
        assert!(!star_due(&s));
        s.starts = 30;
        assert!(star_due(&s));
        s.first_start_ms = now - week + 60_000;
        assert!(!star_due(&s)); // not a week yet
        s.first_start_ms = now - week - 1;
        s.star_asked = true;
        assert!(!star_due(&s));
    }
}
