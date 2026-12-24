//! The real PC behind [`Ops`] and [`Reader`], the job a client lives in, and the checks of an installed client.

use std::collections::HashMap;
use std::io;
use std::os::windows::fs::MetadataExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

use rf_win::diskusage::{DiskTree, Metric, Progress};
use rf_win::startup::Source;
use rf_win::wide::{from_wide, wide};
use windows::Win32::Foundation::{CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, FILETIME, HANDLE};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
};
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX, PROCESS_MEMORY_COUNTERS_EX2};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_BINARY, RRF_RT_REG_BINARY, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::SystemInformation::{GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{GetProcessTimes, GetSystemTimes, IsProcessCritical, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, TerminateProcess};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_LocalAppData, FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Profile, FOLDERID_RoamingAppData, FOLDERID_Videos, KF_FLAG_DEFAULT,
    SHGetKnownFolderPath,
};
use windows::core::{BOOL, GUID, PCWSTR};

use crate::ops::{Busy, Copies, Disk, Item, Load, Ops, Proc, Reader, Seen, StartupItem};
use crate::paths::{Refusal, Rules, WinPath};
use crate::provider::{Provider, find, new_enough, signed_in_args, version_of};
use crate::say;

const DAY: Duration = Duration::from_secs(24 * 3600);
/// Copies smaller than this free nothing worth a step.
const MIN_COPY: u64 = 1 << 20;

fn message(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn stopped() -> String {
    say("وقفت.", "Stopped.")
}

fn known(id: &GUID) -> Option<PathBuf> {
    // SAFETY: the returned text is copied, then freed as documented.
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

/// The path without `\\?\`, as our rules read it.
fn plain(p: &Path) -> Result<WinPath, String> {
    let s = p.to_str().ok_or_else(|| Refusal::BadName.text())?;
    let s = s.strip_prefix(r"\\?\").unwrap_or(s);
    if s.starts_with(r"UNC\") {
        return Err(Refusal::NetworkOrDevice.text());
    }
    WinPath::parse(s).map_err(Refusal::text)
}
fn real_path(p: &Path) -> Result<WinPath, String> {
    match std::fs::canonicalize(p) {
        Ok(c) => plain(&c),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Err(crate::plan::gone()),
        Err(e) => Err(message(e)),
    }
}

/// The rules of this PC. A folder that cannot be found adds nothing; the fixed names in [`Rules`] hold in any case.
pub fn rules(picked: Vec<WinPath>, data: &Path) -> Rules {
    let both = |p: PathBuf| [plain(&p).ok(), real_path(&p).ok()].into_iter().flatten();
    let ids = |ids: &[&GUID]| ids.iter().filter_map(|i| known(i)).flat_map(both).collect::<Vec<_>>();
    let mut secret = ids(&[&FOLDERID_LocalAppData, &FOLDERID_RoamingAppData]);
    // AppData as a whole: programs keep their sign-ins, keys and settings there
    secret.extend(known(&FOLDERID_RoamingAppData).and_then(|p| p.parent().map(Path::to_path_buf)).into_iter().flat_map(both));
    secret.extend(both(data.to_path_buf()));
    let mut home = ids(&[&FOLDERID_Profile, &FOLDERID_Desktop, &FOLDERID_Documents, &FOLDERID_Downloads, &FOLDERID_Pictures, &FOLDERID_Music, &FOLDERID_Videos]);
    home.extend(["OneDrive", "OneDriveConsumer", "OneDriveCommercial"].iter().filter_map(std::env::var_os).map(PathBuf::from).flat_map(both));
    Rules { system: rf_win::duplicates::protected_roots().iter().map(PathBuf::from).flat_map(both).collect(), home, secret, picked }
}

/// A folder the user picked in Windows' own dialog, in its real place, or why it cannot be one.
pub fn picked_folder(p: &Path, data: &Path) -> Result<WinPath, String> {
    let real = real_path(p)?;
    rules(Vec::new(), data).may_pick(&real).map_err(Refusal::text)?;
    Ok(real)
}

// ------------------------------------------------------------------------------------------------ programs

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: it is ours and closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

struct Row {
    pid: u32,
    parent: u32,
    name: String,
}

fn rows() -> Vec<Row> {
    let mut out = Vec::new();
    // SAFETY: the snapshot is closed by the guard; `e` has its size set, as documented.
    unsafe {
        let Ok(h) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let h = Handle(h);
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(h.0, &mut e).is_ok();
        while more {
            out.push(Row { pid: e.th32ProcessID, parent: e.th32ParentProcessID, name: from_wide(&e.szExeFile) });
            more = Process32NextW(h.0, &mut e).is_ok();
        }
    }
    out
}

fn ticks(t: FILETIME) -> u64 {
    (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64
}
/// (started, processor time used)
fn times(h: &Handle) -> Option<(u64, u64)> {
    let (mut made, mut end, mut kernel, mut user) = Default::default();
    // SAFETY: four valid out-pointers.
    unsafe { GetProcessTimes(h.0, &mut made, &mut end, &mut kernel, &mut user) }.ok()?;
    Some((ticks(made), ticks(kernel) + ticks(user)))
}
fn open(pid: u32) -> Option<Handle> {
    // SAFETY: plain call; the guard closes it.
    unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok().map(Handle)
}
fn session(pid: u32) -> Option<u32> {
    let mut s = 0;
    // SAFETY: valid out-pointer.
    unsafe { ProcessIdToSessionId(pid, &mut s) }.ok().map(|()| s)
}

/// Windows' own programs, other users', and Qomra with whatever started it. What cannot be looked at is taken as Windows'.
fn protected(pid: u32, h: Option<&Handle>, all: &[Row]) -> bool {
    let me = std::process::id();
    if pid <= 4 || pid == me || session(pid) != session(me) || session(pid).is_none() {
        return true;
    }
    let mut up = me;
    for _ in 0..16 {
        match all.iter().find(|r| r.pid == up) {
            Some(r) if r.parent == pid => return true,
            Some(r) if r.parent != 0 => up = r.parent,
            _ => break,
        }
    }
    let Some(h) = h else { return true };
    let mut critical = BOOL(0);
    // SAFETY: valid out-pointer. Ending a critical process stops Windows.
    if unsafe { IsProcessCritical(h.0, &mut critical) }.is_err() || critical.as_bool() {
        return true;
    }
    static WINDOWS: OnceLock<Vec<String>> = OnceLock::new();
    let roots = WINDOWS.get_or_init(|| ["SystemRoot", "windir"].iter().filter_map(|v| std::env::var(v).ok()).map(|p| format!("{}\\", p.trim_end_matches('\\').to_lowercase())).collect());
    match rf_win::tasklist::process_exe_path(pid) {
        Some(p) => {
            let p = p.to_string_lossy().to_lowercase();
            roots.is_empty() || roots.iter().any(|r| p.starts_with(r.as_str()))
        }
        None => true,
    }
}

// ------------------------------------------------------------------------------------------------ registry

fn reg_text(root: HKEY, key: &str, name: &str) -> Option<String> {
    let (key, name) = (wide(key), wide(name));
    let mut buf = vec![0u16; 32 << 10];
    let mut len = (buf.len() * 2) as u32;
    // SAFETY: the buffer is `len` bytes long. (%VARIABLES% are filled in by Windows.)
    let r = unsafe { RegGetValueW(root, PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr()), RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut len)) };
    (r == ERROR_SUCCESS).then(|| from_wide(&buf))
}

/// The entry's own switch: which value of which key under HKCU. Only this user's entries have one we write.
fn switch(id: &str) -> Option<(String, &str)> {
    let (source, name) = match id.split_once(':')? {
        ("run", n) => (Source::RunUser, n),
        ("folder", n) => (Source::StartupFolderUser, n),
        _ => return None,
    };
    Some((source.user_approval_key()?, name))
}

// ------------------------------------------------------------------------------------------------ Ops

pub struct Pc {
    temp: Option<WinPath>,
}

impl Default for Pc {
    fn default() -> Self {
        // the user's temporary folder, and only when it is where Windows puts it: `TEMP` can be set to anything
        let temp = real_path(&std::env::temp_dir()).ok().filter(|t| known(&FOLDERID_LocalAppData).and_then(|l| real_path(&l).ok()).is_some_and(|l| t.inside(&l)));
        Pc { temp }
    }
}

impl Pc {
    /// Only for the self-check: another folder as the temporary one.
    pub fn with_temp(dir: &Path) -> Pc {
        Pc { temp: real_path(dir).ok() }
    }
}

fn is_link(m: &std::fs::Metadata) -> bool {
    m.file_attributes() & 0x400 != 0 // FILE_ATTRIBUTE_REPARSE_POINT
}

/// The size of everything in it, or `None` when something in it is younger than a day, is a link or cannot be read: it is in use.
fn idle_size(p: &Path, m: &std::fs::Metadata, before: SystemTime, left: &mut u32) -> Option<u64> {
    *left = left.checked_sub(1)?;
    if is_link(m) || m.modified().ok()? > before || m.created().ok()? > before {
        return None;
    }
    if !m.is_dir() {
        return Some(m.len());
    }
    let mut sum = 0;
    for e in std::fs::read_dir(p).ok()? {
        let e = e.ok()?;
        sum += idle_size(&e.path(), &e.metadata().ok()?, before, left)?;
    }
    Some(sum)
}

impl Ops for Pc {
    fn real(&self, p: &WinPath) -> Result<WinPath, String> {
        real_path(&p.to_path())
    }
    fn seen(&self, p: &WinPath) -> Option<Seen> {
        let m = std::fs::symlink_metadata(p.to_path()).ok()?;
        Some(Seen { dir: m.is_dir(), len: if m.is_dir() { 0 } else { m.len() }, modified: m.last_write_time(), created: m.creation_time() })
    }
    fn recycle(&self, p: &WinPath) -> Result<String, String> {
        let path = p.to_path();
        // where the bin is off, too small or missing, Windows would delete for good
        if rf_win::fastrecycle::bin_refuses_any(std::slice::from_ref(&path)) {
            return Err(say("سلة المهملات مش هتاخده، فسبناه مكانه.", "The Recycle Bin would not take it, so we left it."));
        }
        let t = Arc::new(rf_win::fileops::Tracker::new(Box::new(|_, _, _| {}), Arc::default()));
        let rest = rf_win::fastrecycle::recycle(std::slice::from_ref(&path), &t);
        let mut done = t.results.lock().map(|r| r.clone()).unwrap_or_default();
        if !rest.is_empty() {
            done = rf_win::fileops::shell_delete_quiet(&rest, true).map_err(message)?;
        }
        match done.into_iter().next() {
            Some((_, bin)) if rf_win::recycle::in_bin(&bin) => Ok(bin.to_string_lossy().into_owned()),
            _ if path.exists() => Err(say("مقدرناش ننقله. ممكن يكون مفتوح في برنامج.", "We could not move it. It may be open in a program.")),
            _ => Err(say("اتنقل، بس مش عارفين مكانه في سلة المهملات. رجّعه من هناك.", "It was moved, but we do not know where it is in the Recycle Bin. Bring it back from there.")),
        }
    }
    fn restore(&self, original: &WinPath, in_bin: &str) -> Result<(), String> {
        let bin = PathBuf::from(in_bin);
        // the log is a file somebody could edit: only things in the bin come back out of it
        if !rf_win::recycle::in_bin(&bin) || in_bin.contains("..") {
            return Err(Refusal::BadName.text());
        }
        let r = rf_win::recycle::restore_moved(&[(original.to_path(), bin)], &|| false);
        if !r.done.is_empty() {
            Ok(())
        } else if r.gone > 0 {
            Err(say("مش موجود في سلة المهملات. ممكن تكون اتفضت.", "It is no longer in the Recycle Bin. The bin may have been emptied."))
        } else {
            Err(say("فيه حاجة تانية في مكانه القديم.", "Something else is in its old place."))
        }
    }
    fn rename(&self, from: &WinPath, to: &WinPath) -> Result<(), String> {
        rf_win::fileops::rename_no_replace(&from.to_path(), &to.to_path()).map_err(message)
    }

    fn process(&self, pid: u32) -> Option<Proc> {
        let all = rows();
        let name = all.iter().find(|r| r.pid == pid)?.name.clone();
        let h = open(pid);
        let started = h.as_ref().and_then(times).map(|t| t.0);
        Some(Proc { pid, name, started: started.unwrap_or(0), protected: started.is_none() || protected(pid, h.as_ref(), &all) })
    }
    fn end(&self, p: &Proc) -> Result<(), String> {
        // SAFETY: plain calls on a handle the guard closes. The start time is read from the very handle that is ended, so a number
        // Windows gave to another program meanwhile is not hit.
        unsafe {
            let h = Handle(OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, false, p.pid).map_err(|e| e.message())?);
            if times(&h).map(|t| t.0) != Some(p.started) {
                return Err(crate::plan::gone());
            }
            TerminateProcess(h.0, 1).map_err(|e| e.message())
        }
    }

    fn startup(&self) -> Vec<StartupItem> {
        rf_win::startup::list()
            .into_iter()
            .filter(|e| e.source.approval_subkey().is_some() && !e.approval_unknown())
            .map(|e| {
                let (id, machine) = match e.source {
                    Source::RunUser => (format!("run:{}", e.name), false),
                    Source::StartupFolderUser => (format!("folder:{}", e.name), false),
                    s => (format!("machine:{}:{}", s.label(), e.name), true),
                };
                let name = e.name.strip_suffix(".lnk").unwrap_or(&e.name).to_string();
                StartupItem { id, name, enabled: e.enabled(), machine }
            })
            .collect()
    }
    fn startup_value(&self, id: &str) -> Option<Vec<u8>> {
        let (key, name) = switch(id)?;
        let (key, name) = (wide(key), wide(name));
        let mut buf = vec![0u8; 256];
        let mut len = buf.len() as u32;
        // SAFETY: the buffer is `len` bytes long.
        let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr()), RRF_RT_REG_BINARY, None, Some(buf.as_mut_ptr().cast()), Some(&mut len)) };
        (r == ERROR_SUCCESS).then(|| buf[..len as usize].to_vec())
    }
    fn set_startup_value(&self, id: &str, value: Option<&[u8]>) -> Result<(), String> {
        let (key, name) = switch(id).ok_or_else(|| say("ده محتاج مدير الجهاز.", "This needs an administrator."))?;
        let (key, name) = (wide(key), wide(name));
        // SAFETY: NUL-terminated names; the data pointer and length belong together.
        let r = unsafe {
            match value {
                Some(v) => RegSetKeyValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr()), REG_BINARY.0, Some(v.as_ptr().cast()), v.len() as u32),
                None => match RegDeleteKeyValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr())) {
                    ERROR_FILE_NOT_FOUND => ERROR_SUCCESS,
                    r => r,
                },
            }
        };
        if r == ERROR_SUCCESS { Ok(()) } else { Err(io::Error::from_raw_os_error(r.0 as i32).to_string()) }
    }

    fn temp_items(&self) -> Vec<(WinPath, Seen, u64)> {
        let Some(temp) = &self.temp else { return Vec::new() };
        let Some(before) = SystemTime::now().checked_sub(DAY) else { return Vec::new() };
        let Ok(dir) = std::fs::read_dir(temp.to_path()) else { return Vec::new() };
        // (a bound on the whole walk: a temporary folder of millions of files is not read to the end)
        let mut left = 300_000u32;
        dir.flatten()
            .filter_map(|e| {
                let p = plain(&e.path()).ok()?;
                let bytes = idle_size(&e.path(), &e.metadata().ok()?, before, &mut left)?;
                Some((p.clone(), self.seen(&p)?, bytes))
            })
            .take(5000)
            .collect()
    }
    fn in_temp(&self, p: &WinPath) -> bool {
        // directly in it
        self.temp.as_ref().is_some_and(|t| p.parent().is_some_and(|d| d.same(t)))
    }
}

// ------------------------------------------------------------------------------------------------ Reader

fn tree(dir: &WinPath, stop: &AtomicBool) -> Result<DiskTree, String> {
    let t = DiskTree::build(&dir.to_path(), stop, &Progress::default());
    if t.cancelled() || stop.load(Ordering::Relaxed) { Err(stopped()) } else { Ok(t) }
}
fn node(t: &DiskTree, i: u32) -> Item {
    Item { name: t.name(i).to_string(), path: t.path(i).to_string_lossy().into_owned(), folder: t.is_dir(i), bytes: t.weight(i, Metric::OnDisk) }
}

struct Sample {
    all: u64,
    idle: u64,
    /// pid -> (started, used)
    each: HashMap<u32, (u64, u64)>,
}
fn sample(rows: &[Row]) -> Option<Sample> {
    let (mut idle, mut kernel, mut user) = Default::default();
    // SAFETY: valid out-pointers. The kernel time has the idle time in it.
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    let each = rows.iter().filter(|r| r.pid != 0).filter_map(|r| Some((r.pid, times(&open(r.pid)?)?))).collect();
    Some(Sample { all: ticks(kernel) + ticks(user), idle: ticks(idle), each })
}

/// The programs that take a large part of the PC, by name, between two calls. (A browser is many processes with one name.)
#[derive(Default)]
pub(crate) struct Heavy {
    last: Option<Sample>,
}
/// Percent of the whole PC from which on a program is worth naming.
const LARGE: f32 = 25.;
impl Heavy {
    pub fn take(&mut self, memory: u64) -> (Option<(String, u8)>, Option<(String, u8)>) {
        let all = rows();
        let Some(now) = sample(&all) else { return (None, None) };
        let (mut cpu, mut ram): (HashMap<&str, f32>, HashMap<&str, f32>) = Default::default();
        for r in &all {
            if let (Some(old), Some(b)) = (&self.last, now.each.get(&r.pid))
                && let Some(a) = old.each.get(&r.pid).filter(|a| a.0 == b.0)
            {
                *cpu.entry(&r.name).or_default() += b.1.saturating_sub(a.1) as f32 * 100. / now.all.saturating_sub(old.all).max(1) as f32;
            }
            if let Some(h) = open(r.pid) {
                let mut c = PROCESS_MEMORY_COUNTERS::default();
                // SAFETY: the size given is the structure's.
                let _ = unsafe { K32GetProcessMemoryInfo(h.0, &mut c, size_of::<PROCESS_MEMORY_COUNTERS>() as u32) };
                *ram.entry(&r.name).or_default() += c.WorkingSetSize as f32 * 100. / memory.max(1) as f32;
            }
        }
        let most = |m: HashMap<&str, f32>| m.into_iter().max_by(|a, b| a.1.total_cmp(&b.1)).filter(|x| x.1 >= LARGE).map(|(n, v)| (n.to_string(), v.min(100.) as u8));
        let out = (most(cpu), most(ram));
        self.last = Some(now);
        out
    }
}

/// The memory only this process uses. Windows before 11 (and 10 before 22H2) does not tell the part that is in RAM: there it is the
/// private memory in all, which can be a little more.
fn private_memory(h: &Handle) -> u64 {
    let mut c = PROCESS_MEMORY_COUNTERS_EX2::default();
    // SAFETY: the size given is the structure's; the structure begins with the counters, as documented.
    if unsafe { K32GetProcessMemoryInfo(h.0, (&raw mut c).cast(), size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32) }.as_bool() && c.PrivateWorkingSetSize > 0 {
        return c.PrivateWorkingSetSize as u64;
    }
    let mut c = PROCESS_MEMORY_COUNTERS_EX::default();
    // SAFETY: as above.
    let _ = unsafe { K32GetProcessMemoryInfo(h.0, (&raw mut c).cast(), size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32) };
    c.PrivateUsage as u64
}

/// The open browsers and what they take of the memory now.
pub fn browsers() -> Vec<crate::browsers::Browser> {
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: the length is set, as documented.
    if unsafe { GlobalMemoryStatusEx(&mut m) }.is_err() {
        return Vec::new();
    }
    let all: Vec<_> = rows().into_iter().filter_map(|r| Some(crate::browsers::Proc { memory: private_memory(&open(r.pid)?), name: r.name })).collect();
    crate::browsers::read(&all, m.ullTotalPhys)
}

impl Reader for Pc {
    fn list(&self, dir: &WinPath, stop: &AtomicBool) -> Result<Vec<Item>, String> {
        let mut out = Vec::new();
        for e in std::fs::read_dir(dir.to_path()).map_err(message)?.flatten() {
            if stop.load(Ordering::Relaxed) {
                return Err(stopped());
            }
            let Ok(m) = e.metadata() else { continue };
            out.push(Item { name: e.file_name().to_string_lossy().into_owned(), path: e.path().to_string_lossy().into_owned(), folder: m.is_dir(), bytes: if m.is_dir() { 0 } else { m.len() } });
        }
        out.sort_by(|a, b| b.folder.cmp(&a.folder).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        Ok(out)
    }
    fn usage(&self, dir: &WinPath, stop: &AtomicBool) -> Result<Vec<Item>, String> {
        let t = tree(dir, stop)?;
        Ok(t.sorted_children(0, Metric::OnDisk).into_iter().map(|i| node(&t, i)).collect())
    }
    fn largest(&self, dir: &WinPath, count: usize, stop: &AtomicBool) -> Result<Vec<Item>, String> {
        let t = tree(dir, stop)?;
        let mut all: Vec<u32> = (0..t.len() as u32).filter(|i| !t.is_dir(*i)).collect();
        all.sort_by_key(|i| std::cmp::Reverse(t.weight(*i, Metric::OnDisk)));
        Ok(all.into_iter().take(count).map(|i| node(&t, i)).collect())
    }
    fn duplicates(&self, dir: &WinPath, stop: &AtomicBool) -> Result<Vec<Copies>, String> {
        let scan = rf_win::duplicates::DupScan::start(Arc::new(tree(dir, stop)?), 0, MIN_COPY);
        loop {
            if stop.load(Ordering::Relaxed) {
                scan.cancel();
                return Err(stopped());
            }
            if let Some(o) = scan.take() {
                let text = |p: &PathBuf| p.to_string_lossy().into_owned();
                return Ok(o
                    .groups
                    .iter()
                    .filter(|g| g.wasted() > 0)
                    .map(|g| Copies { bytes_each: g.size, paths: g.files.iter().filter(|f| !f.protected && f.links.is_empty()).map(|f| text(&f.path)).collect() })
                    .filter(|c| c.paths.len() > 1)
                    .collect());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    fn busy(&self, stop: &AtomicBool) -> Result<Busy, String> {
        let fail = || say("مقدرناش نقيس.", "We could not measure.");
        let all = rows();
        let from = std::time::Instant::now();
        let first = sample(&all).ok_or_else(fail)?;
        while from.elapsed() < Duration::from_secs(3) {
            if stop.load(Ordering::Relaxed) {
                return Err(stopped());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let last = sample(&all).ok_or_else(fail)?;
        let seconds = from.elapsed().as_secs_f32();
        let span = last.all.saturating_sub(first.all).max(1) as f32;
        let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        // SAFETY: the length is set, as documented.
        unsafe { GlobalMemoryStatusEx(&mut m) }.map_err(|e| e.message())?;
        let mut programs: Vec<Load> = all
            .iter()
            .filter_map(|r| {
                let (a, b) = (first.each.get(&r.pid)?, last.each.get(&r.pid)?);
                if a.0 != b.0 {
                    return None;
                }
                let h = open(r.pid)?;
                let mut c = PROCESS_MEMORY_COUNTERS::default();
                // SAFETY: the size given is the structure's.
                let _ = unsafe { K32GetProcessMemoryInfo(h.0, &mut c, size_of::<PROCESS_MEMORY_COUNTERS>() as u32) };
                Some(Load { name: r.name.clone(), pid: r.pid, cpu_percent: b.1.saturating_sub(a.1) as f32 * 100. / span, memory_bytes: c.WorkingSetSize as u64, can_end: false })
            })
            .collect();
        // the busiest, and the biggest in memory
        programs.sort_by(|a, b| b.cpu_percent.total_cmp(&a.cpu_percent));
        let mut big: Vec<Load> = programs.split_off(programs.len().min(10));
        big.sort_by_key(|p| std::cmp::Reverse(p.memory_bytes));
        programs.extend(big.into_iter().take(10));
        for p in &mut programs {
            p.can_end = !protected(p.pid, open(p.pid).as_ref(), &all);
        }
        Ok(Busy {
            seconds,
            cpu_percent: (100. - last.idle.saturating_sub(first.idle) as f32 * 100. / span).clamp(0., 100.),
            memory_total: m.ullTotalPhys,
            memory_free: m.ullAvailPhys,
            programs,
        })
    }
    fn disks(&self) -> Vec<Disk> {
        let system = std::env::var("SystemDrive").unwrap_or_default().to_uppercase();
        rf_win::drives::list_drives()
            .into_iter()
            .filter(|d| d.kind == rf_win::drives::DriveKind::Fixed && d.total > 0)
            .map(|d| Disk { drive: format!("{}:\\", d.letter), total: d.total, free: d.free, system: system == format!("{}:", d.letter.to_ascii_uppercase()) })
            .collect()
    }
    fn system(&self) -> Vec<(&'static str, String)> {
        let mut out = vec![("windows", format!("Windows {} (build {})", if rf_win::osver::is_win11() { "11" } else { "10" }, rf_win::osver::build()))];
        if let Some(cpu) = reg_text(HKEY_LOCAL_MACHINE, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString") {
            out.push(("processor", cpu.trim().to_string()));
        }
        if let Ok(n) = std::thread::available_parallelism() {
            out.push(("logical_processors", n.to_string()));
        }
        let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        // SAFETY: the length is set; the second call has no arguments.
        unsafe {
            if GlobalMemoryStatusEx(&mut m).is_ok() {
                out.push(("memory_bytes", m.ullTotalPhys.to_string()));
            }
            out.push(("hours_since_start", (GetTickCount64() / 3_600_000).to_string()));
        }
        out
    }
}

// ------------------------------------------------------------------------------------------------ the job

/// Everything a client starts belongs to it, and ends with it, also when Qomra itself ends without a word.
pub struct Job(OwnedHandle);

impl Job {
    pub fn new() -> io::Result<Job> {
        // SAFETY: the handle becomes the guard's; the information is the structure this class asks for.
        unsafe {
            let job = Job(OwnedHandle::from_raw_handle(CreateJobObjectW(None, PCWSTR::null())?.0));
            let mut i = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            i.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(job.handle(), JobObjectExtendedLimitInformation, (&raw const i).cast(), size_of_val(&i) as u32)?;
            Ok(job)
        }
    }
    pub(crate) fn handle(&self) -> HANDLE {
        HANDLE(self.0.as_raw_handle())
    }
    pub fn adopt(&self, child: &Child) -> io::Result<()> {
        // SAFETY: both handles are open.
        Ok(unsafe { AssignProcessToJobObject(self.handle(), HANDLE(child.as_raw_handle())) }?)
    }
    /// Ends everything in it. It can be used again.
    pub fn end(&self) {
        // SAFETY: an open job.
        if let Err(e) = unsafe { TerminateJobObject(self.handle(), 1) } {
            log::warn!("assistant: the client was not ended: {e}");
        }
    }
    /// Is this program the client or something it started?
    pub fn holds(&self, pid: u32) -> bool {
        let Some(h) = open(pid) else { return false };
        let mut is = BOOL(0);
        // SAFETY: valid out-pointer.
        unsafe { IsProcessInJob(h.0, Some(self.handle()), &mut is) }.is_ok() && is.as_bool()
    }
}

// ------------------------------------------------------------------------------------------------ the clients

#[derive(Clone, Debug, PartialEq)]
pub enum Standing {
    Missing,
    /// Windows does not confirm that the provider made this file: it is not run.
    NotTheirs(PathBuf),
    /// Older than what we need (its version).
    Old(PathBuf, String),
    /// Codex says over its own protocol whether it is signed in, so `signed_in` is `None` for it.
    There { exe: PathBuf, version: String, signed_in: Option<bool> },
}

/// Where the client is. The `PATH` is read from the registry too: right after an install, ours is still the old one.
pub fn client(p: Provider) -> Option<PathBuf> {
    let path = [
        std::env::var("PATH").ok(),
        reg_text(HKEY_CURRENT_USER, "Environment", "Path"),
        reg_text(HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment", "Path"),
    ];
    let path = path.into_iter().flatten().collect::<Vec<_>>().join(";");
    find(p, &known(&FOLDERID_Profile)?, &known(&FOLDERID_LocalAppData)?, &path, &|f| f.is_file())
}

/// Looks at the installed client. Runs it only for its version and its sign-in state, and only once its signature is right. Slow (it
/// reads the whole program): not for the interface thread.
pub fn standing(p: Provider) -> Standing {
    let Some(exe) = client(p) else { return Standing::Missing };
    // (a link from winget: the file behind it is what is signed)
    let file = std::fs::canonicalize(&exe).unwrap_or_else(|_| exe.clone());
    let theirs = rf_win::signature::read(&file).is_some_and(|s| s.verdict.is_ok() && s.list.first().is_some_and(|s| p.signer_ok(&s.signer)));
    if !theirs {
        return Standing::NotTheirs(exe);
    }
    let text = crate::driver::quick(&exe, &["--version"], Duration::from_secs(20)).map(|r| r.1).unwrap_or_default();
    let version = version_of(&text);
    let shown = version.map(|(a, b, c)| format!("{a}.{b}.{c}")).unwrap_or_default();
    if version.is_some_and(|v| !new_enough(p, v)) {
        return Standing::Old(exe, shown);
    }
    let signed_in = signed_in_args(p).and_then(|a| crate::driver::quick(&exe, a, Duration::from_secs(20))).map(|r| r.0);
    Standing::There { exe, version: shown, signed_in }
}

const CREATE_NEW_CONSOLE: u32 = 0x10;

/// Runs the provider's own installer in a window the user sees. Called only after his yes.
pub fn install(p: Provider) -> io::Result<Child> {
    let root = std::env::var_os("SystemRoot").map(PathBuf::from).ok_or(io::ErrorKind::NotFound)?;
    let shell = root.join("System32").join("WindowsPowerShell").join("v1.0").join("powershell.exe");
    Command::new(shell).args(["-NoProfile", "-ExecutionPolicy", "ByPass", "-Command", p.install_command()]).creation_flags(CREATE_NEW_CONSOLE).spawn()
}
