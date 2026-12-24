//! What is on this PC: apps, places, services, tasks, start-up entries, shortcuts and firewall rules. Reads only.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::TaskScheduler::{IExecAction, ITaskFolder, ITaskService, TASK_ENUM_HIDDEN, TaskScheduler};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::*;
use windows::core::{BSTR, GUID, HSTRING, Interface};

use super::reg;
use crate::guard::Roots;
use crate::link::Look;
use crate::model::*;
use crate::record;
use crate::winpath;

fn folder(id: &GUID) -> String {
    unsafe {
        let Ok(p) = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) else { return String::new() };
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0.cast()));
        s
    }
}

/// Windows' places on this PC, asked of Windows each time and never taken from a file or a command line.
pub fn roots() -> Roots {
    let some = |ids: &[&GUID]| ids.iter().map(|i| folder(i)).filter(|s| !s.is_empty()).collect::<Vec<_>>();
    let mut program_files = some(&[&FOLDERID_ProgramFilesX64, &FOLDERID_ProgramFiles, &FOLDERID_ProgramFilesX86]);
    program_files.sort();
    program_files.dedup();
    let mut qamra: Vec<String> = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let dir = plain(dir);
        // (installed copies run from `<folder>\current`)
        if winpath::name(&dir).eq_ignore_ascii_case("current")
            && let Some(up) = winpath::parent(&dir)
        {
            qamra.push(up.to_string());
        }
        qamra.push(dir);
    }
    // its settings, and the task manager's
    for base in [folder(&FOLDERID_RoamingAppData), folder(&FOLDERID_LocalAppData)].iter().filter(|b| !b.is_empty()) {
        qamra.extend(["Qomra", "app.qomra.taskmanager"].map(|n| format!(r"{base}\{n}")));
    }
    Roots {
        windows: folder(&FOLDERID_Windows),
        program_files,
        program_data: folder(&FOLDERID_ProgramData),
        profile: folder(&FOLDERID_Profile),
        local: folder(&FOLDERID_LocalAppData),
        local_low: folder(&FOLDERID_LocalAppDataLow),
        roaming: folder(&FOLDERID_RoamingAppData),
        user_content: some(&[&FOLDERID_Documents, &FOLDERID_Pictures, &FOLDERID_Music, &FOLDERID_Videos, &FOLDERID_SavedGames, &FOLDERID_SkyDrive]),
        other: some(&[&FOLDERID_Desktop, &FOLDERID_Downloads, &FOLDERID_Public, &FOLDERID_PublicDocuments, &FOLDERID_UserProfiles, &FOLDERID_Favorites]),
        shortcut_dirs: some(&[&FOLDERID_Programs, &FOLDERID_CommonPrograms, &FOLDERID_StartMenu, &FOLDERID_CommonStartMenu, &FOLDERID_Desktop, &FOLDERID_PublicDesktop, &FOLDERID_QuickLaunch]),
        qamra,
        security: security(),
    }
}

/// The folders of the security products registered with Windows' Security Center.
fn security() -> Vec<String> {
    let mut out = Vec::new();
    for kind in ["Av", "Fw", "As"] {
        let list = KeyRef::new(Hive::Machine, View::Native, format!(r"SOFTWARE\Microsoft\Security Center\Provider\{kind}"));
        for (id, _) in reg::subkeys(&list) {
            let v = reg::values(&KeyRef::new(list.hive, list.view, format!(r"{}\{id}", list.path)));
            for n in ["productexe", "reportingexe"] {
                if let Some(record::Value::Text(t)) = v.get(n)
                    && let Some(dir) = winpath::program_of(t).as_deref().and_then(winpath::parent)
                    && winpath::depth(dir) > 1
                {
                    out.push(dir.to_string());
                }
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

pub fn plain(p: &Path) -> String {
    let s = p.to_string_lossy();
    s.strip_prefix(r"\\?\").filter(|r| !r.starts_with("UNC")).unwrap_or(&s).to_string()
}

/// The long spelling of a path: old installers write `C:\PROGRA~1\...`.
pub fn long(path: &str) -> String {
    use windows::Win32::Storage::FileSystem::GetLongPathNameW;
    if !path.contains('~') {
        return path.to_string();
    }
    let mut buf = vec![0u16; 32_768];
    let n = unsafe { GetLongPathNameW(&HSTRING::from(path), Some(&mut buf)) } as usize;
    if n == 0 || n >= buf.len() { path.to_string() } else { String::from_utf16_lossy(&buf[..n]) }
}

const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";

/// Every app with an uninstall entry, then every Store package of this user.
pub fn apps() -> Vec<App> {
    let mut out = Vec::new();
    for (hive, view) in [(Hive::Machine, View::Native), (Hive::Machine, View::Wow32), (Hive::User, View::Native)] {
        let list = KeyRef::new(hive, view, UNINSTALL);
        for (id, written) in reg::subkeys(&list) {
            let key = KeyRef::new(hive, view, format!(r"{UNINSTALL}\{id}"));
            if let Some(mut a) = record::app(&key, &reg::values(&key), Some(written)) {
                a.location = a.location.map(|l| long(&l));
                out.push(a);
            }
        }
    }
    match packages() {
        Ok(p) => out.extend(p),
        Err(e) => log::warn!("apps: Store packages could not be listed: {e}"),
    }
    record::distinct(out)
}

fn packages() -> windows::core::Result<Vec<App>> {
    use windows::ApplicationModel::PackageSignatureKind;
    use windows::Management::Deployment::PackageManager;
    rf_win::shell::ensure_com();
    let mut out = Vec::new();
    for p in PackageManager::new()?.FindPackagesByUserSecurityId(&HSTRING::new())? {
        if p.IsFramework().unwrap_or(true) || p.IsResourcePackage().unwrap_or(true) || p.IsOptional().unwrap_or(false) {
            continue;
        }
        let Ok(id) = p.Id() else { continue };
        let (Ok(full), Ok(family)) = (id.FullName(), id.FamilyName()) else { continue };
        let name = p.DisplayName().map(|s| s.to_string()).unwrap_or_default();
        // (a package without a name for people is a part of Windows, not an app)
        if name.trim().is_empty() || name.starts_with("ms-resource:") {
            continue;
        }
        let version = id.Version().map(|v| format!("{}.{}.{}.{}", v.Major, v.Minor, v.Build, v.Revision)).unwrap_or_default();
        let mut a = App::named(&name, &p.PublisherDisplayName().map(|s| s.to_string()).unwrap_or_default());
        a.id = format!("store|{}", family.to_string().to_lowercase());
        a.kind = Kind::Store;
        a.version = version;
        a.location = p.InstalledPath().ok().map(|s| s.to_string()).filter(|s| !s.is_empty());
        a.installed = p.InstalledDate().ok().map(|d| (d.UniversalTime - 116_444_736_000_000_000) / 10_000_000);
        a.package = Some(Package { full_name: full.to_string(), family: family.to_string(), system: p.SignatureKind().is_ok_and(|k| k == PackageSignatureKind::System) });
        out.push(a);
    }
    Ok(out)
}

/// A program that runs without installing, from the folder the user picked.
pub fn portable(dir: &str) -> Option<App> {
    let meta = std::fs::metadata(dir).ok().filter(|m| m.is_dir())?;
    let mut a = App::named(winpath::name(dir), "");
    a.id = format!("folder|{}", winpath::norm(dir)?);
    a.kind = Kind::Portable;
    a.location = Some(dir.to_string());
    a.installed = meta.created().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64);
    Some(a)
}

pub fn facts() -> Facts {
    let mut f = Facts { services: services(), startup: startup(), shortcuts: shortcuts(), app_paths: app_paths(), ..Default::default() };
    match tasks() {
        Ok(t) => f.tasks = t,
        Err(e) => log::warn!("apps: scheduled tasks could not be read: {e}"),
    }
    match super::firewall::rules() {
        Ok(r) => f.rules = r,
        Err(e) => log::warn!("apps: firewall rules could not be read: {e}"),
    }
    f
}

pub fn service(name: &str) -> Option<Service> {
    let v = reg::values(&KeyRef::new(Hive::Machine, View::Native, format!(r"SYSTEM\CurrentControlSet\Services\{name}")));
    let number = |n: &str| if let Some(record::Value::Number(x)) = v.get(n) { Some(*x) } else { None };
    let text = |n: &str| if let Some(record::Value::Text(x)) = v.get(n) { Some(x.clone()) } else { None };
    let kind = number("type")?;
    Some(Service {
        name: name.to_string(),
        title: text("displayname").filter(|t| !t.starts_with('@')).unwrap_or_default(),
        image: text("imagepath").map(|i| i.trim_start_matches(r"\??\").to_string())?,
        start: number("start")?,
        // 1, 2, 4, 8: drivers; 0x10, 0x20: programs
        driver: kind & 0x30 == 0,
    })
}

fn services() -> Vec<Service> {
    reg::subkeys(&KeyRef::new(Hive::Machine, View::Native, r"SYSTEM\CurrentControlSet\Services")).iter().filter_map(|(n, _)| service(n)).collect()
}

fn startup() -> Vec<Startup> {
    rf_win::startup::system::list()
        .into_iter()
        .filter(|e| !e.program.is_empty())
        .map(|e| Startup {
            // the user's own switch: it counts for machine-wide entries too, and needs no administrator
            switch: e.source.user_approval_key().map(|p| KeyRef::new(Hive::User, View::Native, p)),
            enabled: !e.disabled(),
            name: e.name.clone(),
            program: e.program.clone(),
        })
        .collect()
}

fn app_paths() -> Vec<(KeyRef, String)> {
    let mut out = Vec::new();
    for hive in [Hive::User, Hive::Machine] {
        let list = KeyRef::new(hive, View::Native, r"Software\Microsoft\Windows\CurrentVersion\App Paths");
        for (n, _) in reg::subkeys(&list) {
            let k = KeyRef::new(hive, View::Native, format!(r"{}\{n}", list.path));
            if let Some(p) = reg::text(&k, "").and_then(|t| winpath::program_of(&t)) {
                out.push((k, p));
            }
        }
    }
    out
}

/// The `.lnk` files of the Start menus and the desktops, with what each opens.
fn shortcuts() -> Vec<Shortcut> {
    let mut files: Vec<PathBuf> = Vec::new();
    let mut dirs: Vec<(PathBuf, u32)> = roots().shortcut_dirs.iter().map(|d| (PathBuf::from(d), 0)).collect();
    while let Some((d, deep)) = dirs.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            let Ok(t) = e.file_type() else { continue };
            if t.is_dir() && deep < 5 {
                dirs.push((p, deep + 1));
            } else if t.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) && files.len() < 3000 && !files.contains(&p) {
                files.push(p);
            }
        }
    }
    rf_win::sta::call(Duration::from_secs(30), move || {
        let start = Instant::now();
        files
            .into_iter()
            .take_while(|_| start.elapsed() < Duration::from_secs(25))
            .filter_map(|p| {
                let d = rf_win::shortcut::details(&p).ok()?;
                let target = reg::expand(&d.target);
                winpath::norm(&target)?;
                Some(Shortcut { path: plain(&p), target })
            })
            .collect()
    })
    .unwrap_or_default()
}

pub fn task_service() -> windows::core::Result<ITaskService> {
    rf_win::shell::ensure_com();
    unsafe {
        let s: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        let e = VARIANT::default();
        s.Connect(&e, &e, &e, &e)?;
        Ok(s)
    }
}

/// The first program each task starts. Windows' own folder of tasks is not opened.
fn tasks() -> windows::core::Result<Vec<Task>> {
    fn walk(f: &ITaskFolder, out: &mut Vec<Task>, deep: u32) -> windows::core::Result<()> {
        unsafe {
            let list = f.GetTasks(TASK_ENUM_HIDDEN.0)?;
            for i in 1..=list.Count()? {
                let Ok(t) = list.get_Item(&VARIANT::from(i)) else { continue };
                let (Ok(path), Ok(enabled)) = (t.Path(), t.Enabled()) else { continue };
                let Ok(actions) = t.Definition().and_then(|d| d.Actions()) else { continue };
                let mut n = 0;
                let _ = actions.Count(&mut n);
                for j in 1..=n {
                    if let Ok(x) = actions.get_Item(j).and_then(|a| a.cast::<IExecAction>()) {
                        let mut p = BSTR::new();
                        if x.Path(&mut p).is_ok()
                            && let Some(program) = winpath::program_of(&reg::expand(&p.to_string()))
                        {
                            out.push(Task { path: path.to_string(), program, enabled: enabled.as_bool() });
                            break;
                        }
                    }
                }
            }
            if deep < 6 {
                let folders = f.GetFolders(0)?;
                for i in 1..=folders.Count()? {
                    let Ok(s) = folders.get_Item(&VARIANT::from(i)) else { continue };
                    if s.Path().is_ok_and(|p| !p.to_string().eq_ignore_ascii_case(r"\Microsoft")) {
                        let _ = walk(&s, out, deep + 1);
                    }
                }
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(&unsafe { task_service()?.GetFolder(&BSTR::from("\\"))? }, &mut out, 0)?;
    Ok(out)
}

/// The disk and the registry, for `link::links`.
pub struct Disk;

/// A real folder: not a junction or a link, which may lead anywhere.
pub fn real_dir(p: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && m.file_attributes() & 0x400 == 0)
}

impl Look for Disk {
    fn dirs(&self, path: &str) -> Vec<String> {
        std::fs::read_dir(path).into_iter().flatten().flatten().filter(|e| real_dir(&e.path())).map(|e| e.file_name().to_string_lossy().into_owned()).collect()
    }
    fn is_dir(&self, path: &str) -> bool {
        real_dir(Path::new(path))
    }
    fn subkeys(&self, key: &KeyRef) -> Vec<String> {
        reg::subkeys(key).into_iter().map(|k| k.0).collect()
    }
    fn has_key(&self, key: &KeyRef) -> bool {
        reg::exists(key)
    }
}

/// The programs in a folder. `None`: more than can be covered, or the folder could not be read to its end.
pub fn programs(dir: &str) -> Option<Vec<String>> {
    let (mut out, mut dirs, mut seen) = (Vec::new(), vec![(PathBuf::from(dir), 0u32)], 0u32);
    while let Some((d, deep)) = dirs.pop() {
        for e in std::fs::read_dir(&d).ok()?.flatten() {
            seen += 1;
            if seen > 500_000 {
                return None;
            }
            let p = e.path();
            if real_dir(&p) {
                if deep < 40 {
                    dirs.push((p, deep + 1));
                }
            } else if winpath::is_exe(&p.to_string_lossy()) && e.file_type().is_ok_and(|t| t.is_file()) {
                out.push(plain(&p));
                if out.len() > crate::job::MAX_PROGRAMS {
                    return None;
                }
            }
        }
    }
    out.sort();
    Some(out)
}

/// The app's own program: the one its record takes the icon from, else the one named like the app, else the only one there.
pub fn main_program(app: &App, programs: &[String]) -> Option<String> {
    if let Some(i) = app.icon_file().filter(|i| winpath::is_exe(i) && Path::new(i).is_file()) {
        let uninstaller = app.uninstaller().is_some_and(|u| winpath::same(&u, &i));
        if !uninstaller && !winpath::name(&i).to_lowercase().starts_with("unins") {
            return Some(i);
        }
    }
    let key = crate::names::key(&app.name);
    let named = programs.iter().find(|p| crate::names::raw(winpath::name(p).trim_end_matches(".exe").trim_end_matches(".EXE")) == key);
    named.or(if programs.len() == 1 { programs.first() } else { None }).cloned()
}
