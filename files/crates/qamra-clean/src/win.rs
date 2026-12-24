//! The part that talks to Windows. Everything here blocks: off the interface's thread.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, SystemTime};

use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, FILETIME, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, MOVEFILE_DELAY_UNTIL_REBOOT, MoveFileExW};
use windows::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_SET_VALUE, KEY_WOW64_64KEY, REG_MULTI_SZ, REG_SAM_FLAGS, REG_VALUE_TYPE, RegCloseKey, RegDeleteValueW, RegOpenKeyExW,
    RegQueryValueExW, RegSetValueExW,
};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::{
    GetExitCodeProcess, GetProcessTimes, IsProcessCritical, OpenProcess, PROCESS_ACCESS_RIGHTS, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_LocalAppData, FOLDERID_LocalAppDataLow, FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Profile,
    FOLDERID_ProgramData, FOLDERID_ProgramFilesX64, FOLDERID_ProgramFilesX86, FOLDERID_Public, FOLDERID_RoamingAppData, FOLDERID_Videos, FOLDERID_Windows, KF_FLAG_DEFAULT,
    SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, SHGetKnownFolderPath, SHQUERYRBINFO, SHQueryRecycleBinW, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows::core::{BOOL, GUID, PCWSTR, PWSTR, w};

use crate::clean::{Bin, Report};
use crate::lock::{Facts, Standing, may_delete, same_process, standing};
use crate::paths::{Refusal, Rules, WinPath, is_link, temp_allowed};
use crate::restart::{self, Pair, Request};
use crate::scan::{Group, Item, Scan, Skip, Take};
use crate::{clean, large, places, scan};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The path as it really is on the disk: links followed, short names (`MOHAME~1`) written out. `None` when it is not on a drive letter.
pub fn real(path: &Path) -> Option<PathBuf> {
    let full = std::fs::canonicalize(path).ok()?;
    WinPath::of(&full).ok().map(|p| PathBuf::from(p.as_str()))
}

fn folder(id: &GUID) -> Option<PathBuf> {
    // SAFETY: the text Windows gives is copied and given back.
    let p = unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _));
        s?
    };
    real(Path::new(&p))
}

/// The user's own folders, where large files are looked for.
fn user_folders() -> Vec<PathBuf> {
    [&FOLDERID_Downloads, &FOLDERID_Videos, &FOLDERID_Documents, &FOLDERID_Desktop, &FOLDERID_Pictures, &FOLDERID_Music].into_iter().filter_map(folder).collect()
}

/// What is never touched on this PC, with no place allowed yet.
pub fn rules() -> Rules {
    let paths = |ids: &[&GUID]| -> Vec<WinPath> { ids.iter().filter_map(|id| folder(id)).filter_map(|p| WinPath::of(&p).ok()).collect() };
    let mut kept = paths(&[&FOLDERID_Profile, &FOLDERID_LocalAppData, &FOLDERID_LocalAppDataLow, &FOLDERID_RoamingAppData, &FOLDERID_Public]);
    kept.extend(user_folders().iter().filter_map(|p| WinPath::of(p).ok()));
    Rules {
        roots: Vec::new(),
        system: paths(&[&FOLDERID_Windows, &FOLDERID_ProgramFilesX64, &FOLDERID_ProgramFilesX86, &FOLDERID_ProgramData]),
        kept,
    }
}

/// A scan with the rules its items were found under: the clean checks each item against the same ones.
#[derive(Debug, Default)]
pub struct Looked {
    pub scan: Scan,
    pub rules: Rules,
}

/// Looks through the known places for temporary files and caches.
pub fn scan_caches(cancel: &AtomicBool, progress: &scan::Progress) -> Looked {
    let mut rules = rules();
    let Some(local) = folder(&FOLDERID_LocalAppData) else { return Looked::default() };
    let temps: Vec<PathBuf> = [Some(local.join("Temp")), Some(std::env::temp_dir())]
        .into_iter()
        .flatten()
        .filter_map(|t| real(&t))
        .filter(|t| WinPath::of(t).is_ok_and(|t| temp_allowed(&t, &rules)))
        .collect();
    let places = places::known(&local, &temps);
    rules.roots = places.iter().filter_map(places::allowed_in).filter_map(|p| WinPath::of(p).ok()).collect();
    // What an installer left for the next restart stays. When the list cannot be read nothing is known about it: the age is the guard.
    let pending = pending().unwrap_or_default();
    let keep = |p: &Path| {
        // (programs with fewest rights, such as a browser's pages, keep their temporary files in Low and do not make it again)
        p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Low")) || WinPath::of(p).is_ok_and(|p| restart::wanted(&pending, &p))
    };
    let scan = scan::scan(&places, &keep, SystemTime::now(), cancel, progress);
    Looked { scan, rules }
}

/// Looks for large unused files in the user's folders, or in `only` when the user picked a folder.
pub fn scan_large(only: Option<&Path>, cancel: &AtomicBool, progress: &scan::Progress) -> Result<Looked, Refusal> {
    let mut rules = rules();
    let roots = match only {
        Some(p) => {
            let p = real(p).ok_or(Refusal::NotPlain)?;
            rules.root_allowed(&WinPath::of(&p)?)?;
            vec![p]
        }
        None => user_folders(),
    };
    rules.roots = roots.iter().filter_map(|p| WinPath::of(p).ok()).collect();
    let skip = |p: &Path| match WinPath::of(p) {
        Ok(w) => rules.is_system(&w) || w.name() == "appdata",
        Err(_) => true,
    };
    let f = large::find(&roots, &skip, large::MIN_BYTES, large::MIN_AGE, SystemTime::now(), &large::last_used, cancel, progress);
    Ok(Looked { scan: Scan { items: f.items, left: f.left, cancelled: f.cancelled }, rules })
}

/// Moves `items` to the Recycle Bin.
pub fn run(items: &[Item], rules: &Rules, cancel: &AtomicBool, progress: &clean::Progress) -> Report {
    clean::clean(items, &|p| rules.check(p).map(|_| ()), &RecycleBin::default(), SystemTime::now(), cancel, progress)
}

/// Moves one file or folder the user chose to the Recycle Bin.
pub fn trash(path: &Path) -> clean::Outcome {
    let cancel = AtomicBool::new(false);
    let mut rules = rules();
    let Some(path) = real(path) else { return clean::Outcome::Refused(Refusal::NotPlain) };
    let (Ok(p), Some(parent)) = (WinPath::of(&path), path.parent()) else { return clean::Outcome::Refused(Refusal::NotPlain) };
    if !may_delete(&p, &rules) {
        return clean::Outcome::Refused(Refusal::System);
    }
    rules.roots = WinPath::of(parent).into_iter().collect();
    let size = match scan::measure(&path, &cancel, None) {
        Ok(s) => s,
        Err(Skip::Link) => return clean::Outcome::Refused(Refusal::Link),
        Err(_) => return clean::Outcome::Failed,
    };
    let item = Item { group: Group::Large, path: path.clone(), root: parent.to_path_buf(), take: Take::Whole, owner: None, size };
    // (a folder with links in it was refused above; `check` refuses a folder that holds a root, so the parent alone is the root)
    run(&[item], &rules, &cancel, &clean::Progress::default()).items.pop().map_or(clean::Outcome::Failed, |d| d.outcome)
}

// ---- the Recycle Bin

#[derive(Default)]
struct RecycleBin {
    /// Per drive: its bin's settings and what it held at the start; `None` for a drive whose bin is not to be used.
    drives: RefCell<HashMap<String, Option<(rf_win::organize::BinSettings, u64)>>>,
}

fn drive_root(path: &Path) -> Option<String> {
    WinPath::of(path).ok().map(|p| p.as_str()[..3].to_string())
}

fn fixed_drive(root: &str) -> bool {
    const DRIVE_FIXED: u32 = 3;
    let r = wide(root);
    // SAFETY: a zero-ended text that outlives the call.
    unsafe { GetDriveTypeW(PCWSTR(r.as_ptr())) == DRIVE_FIXED }
}

fn bin_bytes(root: Option<&str>) -> Option<(u64, u64)> {
    let r = root.map(wide);
    let mut i = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    // SAFETY: as above, and the size of the answer is set.
    unsafe { SHQueryRecycleBinW(r.as_ref().map_or(PCWSTR::null(), |r| PCWSTR(r.as_ptr())), &mut i).ok()? };
    Some((i.i64NumItems.max(0) as u64, i.i64Size.max(0) as u64))
}

/// Whether another handle on the file stops it being opened alone. A cloud file is not brought down for the question.
fn held(file: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    const OPEN_NO_RECALL: u32 = 0x0010_0000;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const SHARING: i32 = 32;
    const LOCK: i32 = 33;
    match std::fs::OpenOptions::new().read(true).share_mode(0).custom_flags(OPEN_NO_RECALL | OPEN_REPARSE_POINT).open(file) {
        Ok(_) => false,
        Err(e) => matches!(e.raw_os_error(), Some(SHARING | LOCK)),
    }
}

/// Whether a program holds the file, or any file in the folder, open.
pub fn busy(path: &Path) -> bool {
    let Ok(m) = std::fs::symlink_metadata(path) else { return false };
    if is_link(&m) || !m.is_dir() {
        return held(path);
    }
    let mut dirs = vec![path.to_path_buf()];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            match e.metadata() {
                Ok(m) if is_link(&m) => {}
                Ok(m) if m.is_dir() => dirs.push(e.path()),
                _ if held(&e.path()) => return true,
                _ => {}
            }
        }
    }
    false
}

impl Bin for RecycleBin {
    fn busy(&self, path: &Path) -> bool {
        busy(path)
    }

    fn takes(&self, path: &Path, bytes: u64, before: u64) -> bool {
        let Some(root) = drive_root(path) else { return false };
        let mut drives = self.drives.borrow_mut();
        let known = drives.entry(root.clone()).or_insert_with(|| {
            if !fixed_drive(&root) {
                return None;
            }
            let s = rf_win::organize::bin_settings(Path::new(&root));
            if s.disabled { None } else { bin_bytes(Some(&root)).map(|(_, held)| (s, held)) }
        });
        // (a bin past its size pushes the oldest things out for good, and an item larger than it is deleted at once)
        known.as_ref().is_some_and(|(s, held)| rf_win::organize::bin_accepts(*s, held.saturating_add(before).saturating_add(bytes)))
    }

    fn recycle(&self, paths: &[PathBuf]) -> Vec<(PathBuf, PathBuf)> {
        use rf_win::fileops::Tracker;
        let tracker = || Tracker::new(Box::new(|_, _, _| {}), Arc::new(AtomicBool::new(false)));
        let mut out = Vec::new();
        let mut by_drive: HashMap<String, Vec<PathBuf>> = HashMap::new();
        for p in paths {
            by_drive.entry(drive_root(p).unwrap_or_default()).or_default().push(p.clone());
        }
        for group in by_drive.into_values() {
            let t = Arc::new(tracker());
            let rest: Vec<PathBuf> = rf_win::fastrecycle::recycle(&group, &t).into_iter().filter(|p| std::fs::symlink_metadata(p).is_ok() && !busy(p)).collect();
            out.append(&mut t.results.lock().unwrap());
            if rest.is_empty() {
                continue;
            }
            // Windows' own engine for the others (the drive's first use of its bin, a drive that is not NTFS). It asks before it
            // would delete anything for good, and what a program holds is left without a question.
            let mut t = tracker();
            t.in_use = Some(Box::new(|_, _| false));
            let t = Arc::new(t);
            if let Err(e) = rf_win::fileops::delete_tracked(&rest, false, t.clone()) {
                log::info!("clean: Windows left some of {} item(s): {e:#}", rest.len());
            }
            out.append(&mut t.results.lock().unwrap());
        }
        out
    }
}

/// (items, bytes) in the Recycle Bin of every drive.
pub fn bin_holds() -> Option<(u64, u64)> {
    bin_bytes(None)
}

/// Empties the Recycle Bin for good, after the page asked. Gives the bytes that left it.
pub fn empty_bin() -> anyhow::Result<u64> {
    let before = bin_holds().map_or(0, |b| b.1);
    rf_win::recycle::empty(false)?;
    Ok(before.saturating_sub(bin_holds().map_or(0, |b| b.1)))
}

/// Free bytes on the drive Windows is on.
pub fn free_on_system_drive() -> Option<u64> {
    let root = wide(&drive_root(&folder(&FOLDERID_Windows)?)?);
    let mut free = 0u64;
    // SAFETY: a zero-ended text and a number that outlive the call.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(root.as_ptr()), None, None, Some(&mut free)).ok()? };
    Some(free)
}

/// Puts back what [`run`] moved. (put back, left in the bin)
pub fn undo(pairs: &[(PathBuf, PathBuf)]) -> (usize, usize) {
    let r = rf_win::recycle::restore_moved(pairs, &|| false);
    (r.done.len(), pairs.len() - r.done.len())
}

// ---- programs that hold a file

struct Process(HANDLE);

impl Process {
    fn open(pid: u32, rights: PROCESS_ACCESS_RIGHTS) -> Option<Process> {
        // SAFETY: the handle is closed when this is dropped.
        unsafe { OpenProcess(rights, false, pid).ok().map(Process) }
    }

    fn started(&self) -> Option<u64> {
        let mut t = [FILETIME::default(); 4];
        let [made, ended, kernel, user] = &mut t;
        // SAFETY: four places for the answer.
        unsafe { GetProcessTimes(self.0, made, ended, kernel, user).ok()? };
        Some((made.dwHighDateTime as u64) << 32 | made.dwLowDateTime as u64)
    }

    fn exe(&self) -> Option<String> {
        let mut buf = vec![0u16; 32_768];
        let mut len = buf.len() as u32;
        // SAFETY: the length of the buffer is given.
        unsafe { QueryFullProcessImageNameW(self.0, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).ok()? };
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }

    fn critical(&self) -> Option<bool> {
        let mut c = BOOL(0);
        // SAFETY: one place for the answer.
        unsafe { IsProcessCritical(self.0, &mut c).ok()? };
        Some(c.as_bool())
    }

    fn facts(&self, pid: u32, name: &str) -> Facts {
        Facts { exe: self.exe(), critical: self.critical(), started: self.started(), ..unknown(pid, name) }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: opened by `open`, closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn unknown(pid: u32, name: &str) -> Facts {
    let mut session = 0u32;
    // SAFETY: one place for the answer.
    let session = unsafe { ProcessIdToSessionId(pid, &mut session).is_ok().then_some(session) };
    Facts { pid, name: name.to_string(), session, own: pid == std::process::id(), ..Facts::default() }
}

/// What Windows says about the process now.
pub fn facts(pid: u32, name: &str) -> Facts {
    Process::open(pid, PROCESS_QUERY_LIMITED_INFORMATION).map_or_else(|| unknown(pid, name), |p| p.facts(pid, name))
}

/// A program that holds the file, or files in the folder.
#[derive(Debug, Clone)]
pub struct Holder {
    pub facts: Facts,
    pub standing: Standing,
    /// The files it holds, when the question was about a folder.
    pub files: Vec<PathBuf>,
}

#[derive(Debug, Clone, Default)]
pub struct Holders {
    pub list: Vec<Holder>,
    /// Not everything in the folder could be asked about.
    pub partial: bool,
    /// The file is held although no program is named.
    pub held_by_unknown: bool,
}

/// Who holds `path`. Waits a few seconds at most.
pub fn holders(path: &Path) -> Holders {
    let h = rf_win::lockers::holdings_within(&[path.to_path_buf()], Duration::from_secs(8));
    let mut list: Vec<Holder> = Vec::new();
    let mut add = |l: &rf_win::lockers::Locker, file: Option<&PathBuf>| {
        let i = list.iter().position(|x| x.facts.pid == l.pid).unwrap_or_else(|| {
            let facts = facts(l.pid, &l.name);
            list.push(Holder { standing: standing(&facts), facts, files: Vec::new() });
            list.len() - 1
        });
        list[i].files.extend(file.cloned());
    };
    let is_dir = path.is_dir();
    for f in &h.files {
        for l in &f.lockers {
            add(l, is_dir.then_some(&f.path));
        }
    }
    for l in &h.folder_lockers {
        add(l, None);
    }
    let held_by_unknown = list.is_empty() && busy(path);
    Holders { list, partial: h.partial, held_by_unknown }
}

/// Asks the program to close as its own close button does. `None` when it is not that program any more, or may not be closed; 0 when it
/// has no window to ask.
pub fn ask_to_close(f: &Facts) -> Option<usize> {
    let now = facts(f.pid, &f.name);
    (same_process(f, &now) && standing(&now) == Standing::Closable).then(|| rf_win::lockers::ask_to_close(f.pid))
}

/// Whether that very process still runs.
pub fn running(f: &Facts) -> bool {
    rf_win::lockers::running(f.pid) && facts(f.pid, &f.name).started == f.started
}

/// Ends the program: what was not saved in it is lost, which the page said before. Looked at once more through the same handle that ends
/// it, so that another program with the same number is never the one.
pub fn end(f: &Facts) -> anyhow::Result<()> {
    let p = Process::open(f.pid, PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE).ok_or_else(|| anyhow::anyhow!("Windows did not allow it"))?;
    let now = p.facts(f.pid, &f.name);
    anyhow::ensure!(same_process(f, &now), "the program is not the same any more");
    anyhow::ensure!(standing(&now) == Standing::Closable, "this program is not closed");
    // SAFETY: the handle is ours and open.
    unsafe {
        TerminateProcess(p.0, 1)?;
        anyhow::ensure!(WaitForSingleObject(p.0, 5000) == WAIT_OBJECT_0, "the program is still there");
    }
    Ok(())
}

// ---- the next restart

const SESSION_MANAGER: PCWSTR = w!(r"SYSTEM\CurrentControlSet\Control\Session Manager");
const PENDING: PCWSTR = w!("PendingFileRenameOperations");

struct Key(HKEY);

impl Key {
    fn open(rights: REG_SAM_FLAGS) -> anyhow::Result<Key> {
        let mut k = HKEY::default();
        // SAFETY: the key is closed when this is dropped.
        unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, SESSION_MANAGER, None, rights | KEY_WOW64_64KEY, &mut k).ok()? };
        Ok(Key(k))
    }

    fn read(&self) -> anyhow::Result<Vec<u16>> {
        // (it may grow between the question about its size and the reading)
        for _ in 0..8 {
            let (mut kind, mut len) = (REG_VALUE_TYPE(0), 0u32);
            // SAFETY: with no buffer only the size is told.
            let r = unsafe { RegQueryValueExW(self.0, PENDING, None, Some(&mut kind), None, Some(&mut len)) };
            if r == ERROR_FILE_NOT_FOUND {
                return Ok(Vec::new());
            }
            r.ok()?;
            anyhow::ensure!(kind == REG_MULTI_SZ && len % 2 == 0, "the list is not of its kind");
            let mut buf = vec![0u16; len as usize / 2 + 64];
            let mut got = (buf.len() * 2) as u32;
            // SAFETY: the size of the buffer is given in bytes.
            let r = unsafe { RegQueryValueExW(self.0, PENDING, None, Some(&mut kind), Some(buf.as_mut_ptr() as *mut u8), Some(&mut got)) };
            if r == ERROR_SUCCESS {
                anyhow::ensure!(kind == REG_MULTI_SZ && got % 2 == 0, "the list is not of its kind");
                buf.truncate(got as usize / 2);
                return Ok(buf);
            }
            anyhow::ensure!(r == windows::Win32::Foundation::ERROR_MORE_DATA, "the list could not be read: {}", r.0);
        }
        anyhow::bail!("the list kept growing")
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: opened by `open`, closed once.
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

/// What waits for the next restart, Windows' own work included.
pub fn pending() -> anyhow::Result<Vec<Pair>> {
    restart::parse(&Key::open(KEY_QUERY_VALUE)?.read()?).map_err(|_| anyhow::anyhow!("the list for the next restart is not readable"))
}

/// How a request to the elevated copy ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Elevated {
    Done,
    /// The user said no to Windows' question.
    Declined,
    Failed,
}

/// Asks a copy of this program with administrator rights to do `r`, after Windows' own question. Waits for it.
pub fn elevated(r: &Request) -> Elevated {
    let (Some(line), Ok(exe)) = (restart::command_line(r), std::env::current_exe()) else { return Elevated::Failed };
    let (file, args) = (wide(&exe.to_string_lossy()), wide(&line));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    // SAFETY: the texts outlive the call; the process handle is closed here.
    unsafe {
        if let Err(e) = ShellExecuteExW(&mut info) {
            log::info!("restart: the elevated copy did not start: {e}");
            return if e.code() == ERROR_CANCELLED.to_hresult() { Elevated::Declined } else { Elevated::Failed };
        }
        if info.hProcess.is_invalid() {
            return Elevated::Failed;
        }
        let mut code = u32::MAX;
        let ok = WaitForSingleObject(info.hProcess, 60_000) == WAIT_OBJECT_0 && GetExitCodeProcess(info.hProcess, &mut code).is_ok() && code == 0;
        let _ = CloseHandle(info.hProcess);
        if ok { Elevated::Done } else { Elevated::Failed }
    }
}

/// The elevated copy: does one request and ends. 0 done, 2 refused, 3 failed.
pub fn helper_main(args: &[String]) -> i32 {
    let done = match restart::read_arguments(args, &rules()) {
        None => return 2,
        Some(Request::Delete(p)) => match deletable(&p) {
            false => return 2,
            true => delete_at_restart(&p),
        },
        Some(Request::Cancel(ps)) => cancel(&ps),
    };
    if done.is_ok() { 0 } else { 3 }
}

/// A file on a drive of this PC, at that very path: nothing on the way leads elsewhere.
pub fn deletable(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file() && !is_link(&m))
        && drive_root(p).is_some_and(|r| fixed_drive(&r))
        && real(p).is_some_and(|r| WinPath::of(&r) == WinPath::of(p))
}

fn delete_at_restart(p: &Path) -> anyhow::Result<()> {
    let path = WinPath::of(p)?;
    let from = wide(path.as_str());
    // SAFETY: a zero-ended text; no new name means delete.
    unsafe { MoveFileExW(PCWSTR(from.as_ptr()), PCWSTR::null(), MOVEFILE_DELAY_UNTIL_REBOOT)? };
    anyhow::ensure!(restart::waits(&pending()?, &path), "Windows did not note it");
    Ok(())
}

fn cancel(ps: &[PathBuf]) -> anyhow::Result<()> {
    let paths = ps.iter().map(|p| WinPath::of(p)).collect::<Result<Vec<_>, _>>()?;
    let key = Key::open(KEY_QUERY_VALUE | KEY_SET_VALUE)?;
    let pairs = restart::parse(&key.read()?).map_err(|_| anyhow::anyhow!("the list is not readable"))?;
    let Some(left) = restart::without(&pairs, &paths) else { return Ok(()) };
    // SAFETY: the value's bytes with their length.
    unsafe {
        match restart::write(&left) {
            None => RegDeleteValueW(key.0, PENDING).ok()?,
            Some(v) => {
                let bytes = std::slice::from_raw_parts(v.as_ptr() as *const u8, v.len() * 2);
                RegSetValueExW(key.0, PENDING, None, REG_MULTI_SZ, Some(bytes)).ok()?;
            }
        }
    }
    let now = pending()?;
    anyhow::ensure!(!paths.iter().any(|p| restart::waits(&now, p)), "it still waits");
    Ok(())
}

/// Against the real Windows, in folders and with programs of their own only. `cargo test -p qamra-clean -- --ignored --nocapture`,
/// on a desktop session of an ordinary user.
#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Dir {
            let d = std::env::temp_dir().join(format!("qamra-win-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&d).unwrap();
            Dir(real(&d).unwrap())
        }
        fn file(&self, name: &str) -> PathBuf {
            let p = self.0.join(name);
            std::fs::write(&p, b"qamra test").unwrap();
            p
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    #[ignore = "uses the real Recycle Bin"]
    fn a_file_goes_to_the_bin_and_comes_back() {
        let d = Dir::new("bin");
        let f = d.file("تقرير.txt");
        let clean::Outcome::Moved(Some(bin)) = trash(&f) else { panic!("not moved, or moved to an unknown place") };
        assert!(!f.exists() && bin.exists());
        assert_eq!(undo(&[(f.clone(), bin)]), (1, 0));
        assert_eq!(std::fs::read(&f).unwrap(), b"qamra test");
    }

    #[test]
    #[ignore = "uses the real Recycle Bin"]
    fn a_held_file_stays_and_its_holder_is_named() {
        let d = Dir::new("held");
        let f = d.file("held.txt");
        let open = std::fs::File::open(&f).unwrap();
        assert!(busy(&f) && busy(&d.0));
        assert_eq!(trash(&f), clean::Outcome::InUse);
        assert!(f.exists());
        let h = holders(&f);
        assert!(h.list.iter().any(|x| x.standing == Standing::Own), "{h:?}");
        drop(open);
        assert!(!busy(&f));
    }

    #[test]
    #[ignore = "makes a junction"]
    fn a_folder_with_a_junction_is_refused() {
        let d = Dir::new("link");
        let precious = d.0.join("precious");
        std::fs::create_dir(&precious).unwrap();
        std::fs::write(precious.join("a.txt"), b"x").unwrap();
        let holder = d.0.join("holder");
        std::fs::create_dir(&holder).unwrap();
        let way = holder.join("way");
        let ok = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&way).arg(&precious).status().unwrap().success();
        assert!(ok);
        assert_eq!(trash(&holder), clean::Outcome::Refused(Refusal::Link));
        assert!(precious.join("a.txt").exists() && way.exists());
        // the junction alone, so that the clean-up of this test does not go through it
        std::fs::remove_dir(&way).unwrap();
    }

    #[test]
    #[ignore = "starts a program and ends it"]
    fn a_program_that_holds_a_file_is_found_and_ended() {
        let d = Dir::new("end");
        let f = d.file("locked.txt");
        let script = format!("$f=[IO.File]::Open('{}','Open','Read','None'); Start-Sleep 60", f.display());
        let mut child = std::process::Command::new("powershell").args(["-NoProfile", "-Command", &script]).spawn().unwrap();
        let mut found = None;
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(250));
            found = holders(&f).list.into_iter().find(|h| h.facts.pid == child.id());
            if found.is_some() {
                break;
            }
        }
        let Some(h) = found else {
            let _ = child.kill();
            panic!("the holder was not found");
        };
        println!("{h:?}");
        // another start time is another program: left alone
        let other = Facts { started: h.facts.started.map(|t| t + 1), ..h.facts.clone() };
        assert!(end(&other).is_err() && running(&h.facts));
        let r = end(&h.facts);
        let _ = child.kill();
        let _ = child.wait();
        r.unwrap();
        assert!(!busy(&f));
    }

    #[test]
    #[ignore = "reads this PC"]
    fn what_a_scan_finds_here() {
        println!("waiting for a restart: {:?}", pending().map(|p| p.len()));
        for p in [r"C:\Windows\explorer.exe", r"C:\Program Files", r"C:\"] {
            assert!(!may_delete(&WinPath::parse(p).unwrap(), &rules()), "{p}");
        }
        let l = scan_caches(&AtomicBool::new(false), &scan::Progress::default());
        for g in Group::CACHES {
            println!("{g:?}: {:?}", l.scan.total(g));
        }
        println!("left: {:?}", l.scan.left);
        for i in &l.scan.items {
            assert!(l.rules.check(&i.path).is_ok(), "{:?} was offered but would be refused", i.path);
        }
        println!("bin: {:?}, free: {:?}", bin_holds(), free_on_system_drive());
    }
}
