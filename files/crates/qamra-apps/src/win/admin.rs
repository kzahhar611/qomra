//! Does the steps of a [`Job`]: here when this process may, else in a copy of Qomra started through Windows' administrator prompt.

use std::time::Duration;

use super::{deny, firewall, look, net, reg};
use crate::guard::{self, Roots};
use crate::job::{self, Confirm, Job, Op};
use crate::model::Hive;
use crate::store::now_secs;
use crate::trial::{self, Answer, Hold, Level};

/// The first argument of the elevated copy; then the job file and its digest.
pub const ARG: &str = "--qamra-apps-admin";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Done,
    /// The user said no to Windows' question. Steps that needed no administrator may be done.
    Declined,
    /// Some steps did not take: this many.
    Left(usize),
}

pub fn system32() -> String {
    crate::winpath::join(&look::roots().windows, "System32")
}

fn service_ok(name: &str, roots: &Roots) -> bool {
    look::service(name).is_some_and(|s| guard::may_switch_service(&s.image, s.driver, roots))
}

fn change_service(name: &str, start: u32) -> windows::core::Result<()> {
    use windows::Win32::System::Services::*;
    use windows::core::{HSTRING, PCWSTR};
    struct Sc(SC_HANDLE);
    impl Drop for Sc {
        fn drop(&mut self) {
            let _ = unsafe { CloseServiceHandle(self.0) };
        }
    }
    unsafe {
        let m = Sc(OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT)?);
        let s = Sc(OpenServiceW(m.0, &HSTRING::from(name), SERVICE_CHANGE_CONFIG | SERVICE_STOP)?);
        let no = PCWSTR::null();
        ChangeServiceConfigW(s.0, ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE), SERVICE_START_TYPE(start), SERVICE_ERROR(SERVICE_NO_CHANGE), no, no, None, no, no, no, no)?;
        if start == 4 {
            // (not running: nothing to stop)
            let _ = ControlService(s.0, SERVICE_CONTROL_STOP, &mut SERVICE_STATUS::default());
        }
    }
    Ok(())
}

fn task(path: &str) -> windows::core::Result<windows::Win32::System::TaskScheduler::IRegisteredTask> {
    use windows::core::BSTR;
    let (dir, name) = path.rsplit_once('\\').ok_or_else(windows::core::Error::empty)?;
    unsafe { look::task_service()?.GetFolder(&BSTR::from(if dir.is_empty() { "\\" } else { dir }))?.GetTask(&BSTR::from(name)) }
}

/// One step, after asking the guard again.
fn step(op: &Op, roots: &Roots, elevated: bool) -> anyhow::Result<()> {
    job::check(op, roots, elevated).map_err(|e| anyhow::anyhow!(e))?;
    match op {
        Op::DeleteKey(k) => reg::delete(k)?,
        Op::RestoreKey { key, tree } => reg::restore(key, tree)?,
        Op::Startup { key, name, value } => reg::switch(key, name, value.as_deref())?,
        Op::Service { name, start } => {
            anyhow::ensure!(service_ok(name, roots), "not an app's service");
            change_service(name, *start)?;
        }
        Op::Task { path, enabled } => unsafe { task(path)?.SetEnabled((*enabled).into())? },
        Op::Deny { exe, on } => deny::set(exe, *on)?,
        Op::Block { id, exes, until } => firewall::block(id, exes, *until, &crate::winpath::join(&system32(), "netsh.exe"))?,
        Op::Unblock { id } => firewall::unblock(id)?,
    }
    Ok(())
}

/// Whether Windows now is as the step wants it. Things that are gone need no undoing.
pub fn is_done(op: &Op) -> bool {
    match op {
        Op::DeleteKey(k) => !reg::exists(k),
        Op::RestoreKey { key, .. } => reg::exists(key),
        Op::Startup { key, name, value } => reg::data(key, name) == *value,
        Op::Service { name, start } => look::service(name).is_none_or(|s| s.start == *start),
        Op::Task { path, enabled } => task(path).map_or(true, |t| unsafe { t.Enabled() }.is_ok_and(|e| e.as_bool() == *enabled)),
        Op::Deny { exe, on } => deny::denied(exe).map_or_else(|_| !*on && !std::path::Path::new(exe).exists(), |d| d == *on),
        Op::Block { id, exes, .. } => firewall::held().is_ok_and(|h| exes.iter().all(|e| h.iter().any(|(i, p)| i == id && crate::winpath::same(p, e)))),
        Op::Unblock { id } => firewall::held().is_ok_and(|h| !h.iter().any(|(i, _)| i == id)),
    }
}

/// Does every step. Those this process may not do go to one elevated copy, so Windows asks once at most.
pub fn run(ops: &[Op], dir: &std::path::Path) -> anyhow::Result<Outcome> {
    let roots = look::roots();
    let mut rest = Vec::new();
    for op in ops {
        job::check(op, &roots, false).map_err(|e| anyhow::anyhow!("{e}"))?;
    }
    for op in ops {
        if is_done(op) && !matches!(op, Op::Block { .. } | Op::Unblock { .. } | Op::RestoreKey { .. }) {
            continue;
        }
        if let Err(e) = step(op, &roots, false) {
            log::info!("apps: a step needs the administrator or failed: {e}");
            rest.push(op.clone());
        }
    }
    // (the user's own keys are never handed to the elevated copy, which may run as another user)
    let (send, stay): (Vec<Op>, Vec<Op>) = rest.into_iter().partition(|op| job::check(op, &roots, true).is_ok());
    if !send.is_empty() && elevate(&send, None, dir)? == Outcome::Declined {
        return Ok(Outcome::Declined);
    }
    let left = send.iter().chain(&stay).filter(|op| !is_done(op)).count();
    Ok(if left == 0 { Outcome::Done } else { Outcome::Left(left) })
}

/// Whether this process has the administrator's rights already: then Windows is not asked and there is no elevated copy.
fn is_admin() -> bool {
    use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut token = Default::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let (mut e, mut len) = (TOKEN_ELEVATION::default(), 0);
        let got = GetTokenInformation(token, TokenElevation, Some((&raw mut e).cast()), size_of::<TOKEN_ELEVATION>() as u32, &mut len);
        let _ = windows::Win32::Foundation::CloseHandle(token);
        got.is_ok() && e.TokenIsElevated != 0
    }
}

/// Whose rights a step back needs. `None`: with the administrator's rights it could be led to something else, so it is not done.
fn level(back: &Op, admin: bool) -> Option<Level> {
    Some(match back {
        Op::Startup { key, .. } if key.hive == Hive::User => Level::User,
        Op::Deny { exe, .. } => match deny::hold(exe) {
            Hold::Mine => Level::User,
            Hold::Closed => Level::System,
            Hold::Open => return None,
        },
        // (the user's own task needs no administrator)
        Op::Task { path, .. } if !admin && task(path).is_ok_and(|t| unsafe { t.Enabled().and_then(|e| t.SetEnabled(e)) }.is_ok()) => {
            Level::User
        }
        _ => Level::System,
    })
}

/// Whether these steps can be a trial: each one has a way back that Windows can take alone.
pub fn can_try(back: &[Op]) -> bool {
    let admin = is_admin();
    net::possible(back) && back.iter().all(|b| level(b, admin).is_some())
}

/// Does the steps for [`trial::CONFIRM_SECS`]: they are taken back unless [`answer`] says to keep them. `back` is the way back of
/// each step, in the same order. On an error or a "no" to Windows' question everything is as before.
pub fn try_out(id: &str, ops: &[Op], back: &[Op], dir: &std::path::Path) -> anyhow::Result<Outcome> {
    try_in(&look::roots(), id, ops, back, dir)
}

/// (`roots` apart, so the checks can work in Temp, which is closed to apps' limits)
pub(super) fn try_in(roots: &Roots, id: &str, ops: &[Op], back: &[Op], dir: &std::path::Path) -> anyhow::Result<Outcome> {
    anyhow::ensure!(job::valid_id(id) && trial::sound(ops, back), "the way back is not that of the steps");
    for op in ops.iter().chain(back) {
        job::check(op, roots, false).map_err(|e| anyhow::anyhow!(e))?;
    }
    let admin = is_admin();
    let (mut own, mut own_back, mut high, mut high_back) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (op, b) in ops.iter().zip(back) {
        let (o, k) = match level(b, admin).ok_or_else(|| anyhow::anyhow!("no safe way back"))? {
            Level::User => (&mut own, &mut own_back),
            Level::System => (&mut high, &mut high_back),
        };
        o.push(op.clone());
        k.push(b.clone());
    }
    let done = (|| -> anyhow::Result<Outcome> {
        net::set(id, Level::User, &own_back, now_secs() + trial::SETUP_SECS)?;
        for op in &own {
            let _ = step(op, roots, false);
        }
        if admin {
            net::set(id, Level::System, &high_back, now_secs() + trial::SETUP_SECS)?;
            for op in &high {
                let _ = step(op, roots, true);
            }
            net::set(id, Level::System, &high_back, now_secs() + trial::NET_SECS)?;
        } else if !high.is_empty() && elevate(&high, Some(Confirm { id: id.into(), back: high_back.clone() }), dir)? == Outcome::Declined {
            return Ok(Outcome::Declined);
        }
        net::set(id, Level::User, &own_back, now_secs() + trial::NET_SECS)?;
        let left = ops.iter().filter(|op| !is_done(op)).count();
        Ok(if left == 0 { Outcome::Done } else { Outcome::Left(left) })
    })();
    if !matches!(done, Ok(Outcome::Done | Outcome::Left(_))) {
        answer_in(roots, id, Answer::Undo, back, dir);
    }
    done
}

/// Ends a trial, without any question from Windows: this process does what it may, the elevated copy the rest. Says whether it
/// took: kept and nothing will take it back later, or undone.
pub fn answer(id: &str, a: Answer, back: &[Op], dir: &std::path::Path) -> bool {
    answer_in(&look::roots(), id, a, back, dir)
}

pub(super) fn answer_in(roots: &Roots, id: &str, a: Answer, back: &[Op], dir: &std::path::Path) -> bool {
    if !job::valid_id(id) {
        return false;
    }
    let file = dir.join(a.file(id));
    let _ = std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&file, b""));
    let nets = || {
        // (the administrator's goes here only when this process may; else the elevated copy takes it away)
        let user = net::drop_net(id, Level::User, back.len());
        net::drop_net(id, Level::System, back.len()) && user
    };
    let until = |secs: u64, f: &dyn Fn() -> bool| {
        let start = std::time::Instant::now();
        loop {
            if f() {
                return true;
            }
            if start.elapsed().as_secs() >= secs {
                return false;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    };
    let took = match a {
        Answer::Keep => until(10, &nets) && !back.iter().all(is_done),
        Answer::Undo => {
            let admin = is_admin();
            for b in back.iter().filter(|b| !is_done(b)) {
                let _ = step(b, roots, admin && !matches!(b, Op::Startup { .. }));
            }
            let all = until(20, &|| back.iter().all(is_done));
            // (not all undone: the nets stay, they are what is left)
            if all { until(5, &nets) } else { false };
            all
        }
    };
    let _ = std::fs::remove_file(&file);
    took
}

fn elevate(ops: &[Op], confirm: Option<Confirm>, dir: &std::path::Path) -> anyhow::Result<Outcome> {
    use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, WAIT_TIMEOUT};
    use windows::Win32::System::Threading::WaitForSingleObject;
    use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
    use windows::core::{HSTRING, PCWSTR, w};
    let trial = confirm.as_ref().map(|c| c.id.clone());
    let bytes = serde_json::to_vec(&Job { version: job::VERSION, ops: ops.to_vec(), confirm })?;
    std::fs::create_dir_all(dir)?;
    let path = dir.join(format!("job-{}.json", crate::store::new_id()));
    let shown = path.to_string_lossy().into_owned();
    anyhow::ensure!(!shown.contains('"'), "the data folder's name cannot be passed on");
    std::fs::write(&path, &bytes)?;
    let exe = HSTRING::from(std::env::current_exe()?.as_os_str());
    let args = HSTRING::from(format!("{ARG} \"{shown}\" {}", job::sha256(&bytes)));
    rf_win::shell::ensure_com();
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        ..Default::default()
    };
    let started = unsafe { ShellExecuteExW(&mut info) };
    let result = match started {
        Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => Ok(Outcome::Declined),
        Err(e) => Err(e.into()),
        Ok(()) if info.hProcess.is_invalid() => Err(anyhow::anyhow!("the administrator step did not start")),
        Ok(()) => {
            unsafe {
                let start = std::time::Instant::now();
                // (a trial's copy stays for the answer: it has done its steps once its net stands at the near moment)
                while start.elapsed().as_secs() < 300
                    && WaitForSingleObject(info.hProcess, 250) == WAIT_TIMEOUT
                    && !trial.as_ref().is_some_and(|id| net::stands_at_or_before(id, Level::System, now_secs() + trial::NET_SECS))
                {}
                let _ = CloseHandle(info.hProcess);
            }
            // (what it says of itself does not count: the caller looks at Windows)
            Ok(Outcome::Done)
        }
    };
    let _ = std::fs::remove_file(&path);
    result
}

/// The administrator's part of a trial: the net first, then the steps, then the wait. The folder of the job is only looked at, for
/// the name of an answer; nothing is read from it or written to it.
pub(super) fn hold_for_answer(ops: &[Op], c: &Confirm, roots: &Roots, dir: &std::path::Path) -> anyhow::Result<usize> {
    for b in &c.back {
        job::check(b, roots, true).map_err(|e| anyhow::anyhow!(e))?;
        // the net comes back to this path later with Windows' own rights: only where nobody else can put another file
        anyhow::ensure!(!matches!(b, Op::Deny { exe, .. } if deny::hold(exe) != Hold::Closed), "others may change this program's folder");
    }
    let undo = || c.back.iter().filter(|b| step(b, roots, true).is_err() && !is_done(b)).count();
    net::set(&c.id, Level::System, &c.back, now_secs() + trial::SETUP_SECS)?;
    let left = ops.iter().filter(|op| step(op, roots, true).is_err()).count();
    let mut answer = Answer::Undo;
    if net::set(&c.id, Level::System, &c.back, now_secs() + trial::NET_SECS).is_ok() {
        let start = std::time::Instant::now();
        let said = |a: Answer| dir.join(a.file(&c.id)).exists();
        answer = loop {
            match trial::decide(said(Answer::Keep), said(Answer::Undo), start.elapsed().as_secs() as i64) {
                Some(a) => break a,
                None => std::thread::sleep(Duration::from_millis(200)),
            }
        };
    }
    let left = if answer == Answer::Undo { undo() } else { left };
    // (what could not be undone here is left to the net)
    if answer == Answer::Keep || left == 0 {
        net::drop_net(&c.id, Level::System, c.back.len());
    }
    Ok(left)
}

/// The elevated copy: `args` are the job file and its digest. Everything is judged again here.
pub fn helper_main(args: &[String]) -> i32 {
    let run = || -> anyhow::Result<usize> {
        use std::io::Read;
        let [path, digest] = args else { anyhow::bail!("a job and its digest") };
        let mut bytes = Vec::new();
        std::fs::File::open(path)?.take(64 << 20).read_to_end(&mut bytes)?;
        let job = job::read(&bytes, digest).map_err(|e| anyhow::anyhow!(e))?;
        let roots = look::roots();
        // one step that is not allowed stops them all, before anything is done
        for op in &job.ops {
            job::check(op, &roots, true).map_err(|e| anyhow::anyhow!(e))?;
        }
        match &job.confirm {
            None => Ok(job.ops.iter().filter(|op| step(op, &roots, true).is_err()).count()),
            Some(c) => {
                let dir = std::path::Path::new(path).parent().ok_or_else(|| anyhow::anyhow!("no folder"))?;
                hold_for_answer(&job.ops, c, &roots, dir)
            }
        }
    };
    match run() {
        Ok(0) => 0,
        _ => 2,
    }
}
