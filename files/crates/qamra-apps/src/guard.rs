//! What Qomra never touches, asked again right before anything is done (SEC-02, SEC-04): by the page when it builds a list, by the
//! worker before it acts, and by the elevated copy, which trusts nothing it is given.

use crate::model::{App, Hive, Kind, KeyRef};
use crate::names;
use crate::winpath::{depth, inside, is_exe, join, name, norm, same, same_or_inside};

/// Windows' own places on this PC, and Qomra's.
#[derive(Clone, Debug, Default)]
pub struct Roots {
    pub windows: String,
    /// Program Files and Program Files (x86).
    pub program_files: Vec<String>,
    pub program_data: String,
    /// `C:\Users\name`.
    pub profile: String,
    pub local: String,
    pub local_low: String,
    pub roaming: String,
    /// Documents, Pictures...: the user's own work.
    pub user_content: Vec<String>,
    /// Folders that only hold others: Desktop, Downloads, the shared profile.
    pub other: Vec<String>,
    /// Where shortcuts live: the Start menus and desktops.
    pub shortcut_dirs: Vec<String>,
    /// Qomra's program folder and its data.
    pub qamra: Vec<String>,
    /// The folders of the security products Windows knows about.
    pub security: Vec<String>,
}

impl Roots {
    /// Where programs keep their data.
    pub fn data(&self) -> [&str; 4] {
        [&self.local, &self.local_low, &self.roaming, &self.program_data]
    }

    fn containers(&self) -> Vec<String> {
        let mut v = vec![self.windows.clone(), self.program_data.clone(), self.profile.clone(), self.local.clone(), self.local_low.clone(), self.roaming.clone()];
        v.extend(self.program_files.iter().chain(&self.user_content).chain(&self.other).chain(&self.shortcut_dirs).chain(&self.qamra).chain(&self.security).cloned());
        v.extend([join(&self.local, "Programs"), join(&self.local, "Temp"), join(&self.local, "Packages")]);
        v.retain(|p| norm(p).is_some());
        v
    }

    /// Whole folders of Windows and of parts many apps share.
    fn closed(&self) -> Vec<String> {
        let mut v = vec![self.windows.clone()];
        for pf in &self.program_files {
            for n in ["Common Files", "WindowsApps", "ModifiableWindowsApps", "InstallShield Installation Information", "Windows Defender", "Windows Defender Advanced Threat Protection", "Windows NT", "Windows Mail", "Windows Security", "Internet Explorer", "Windows Media Player", "Windows Photo Viewer", "WindowsPowerShell", "Microsoft Update Health Tools", "dotnet"] {
                v.push(join(pf, n));
            }
        }
        for d in self.data() {
            v.push(join(d, "Microsoft"));
        }
        v.extend([join(&self.local, "Packages"), join(&self.local, "Temp"), join(&self.program_data, "Package Cache"), join(&self.program_data, "Packages")]);
        v.extend(self.qamra.iter().chain(&self.security).cloned());
        v.retain(|p| norm(p).is_some());
        v
    }

    /// Whether a folder is off limits: a drive, a folder of Windows, one that holds others' data, anything above or inside those.
    pub fn forbidden(&self, path: &str) -> bool {
        if norm(path).is_none() || depth(path) == 0 {
            return true;
        }
        // (without the real places nothing can be judged)
        if norm(&self.windows).is_none() || self.program_files.is_empty() {
            return true;
        }
        // names Windows keeps in the root of every drive
        const DRIVE: &[&str] = &["$recycle.bin", "system volume information", "recovery", "boot", "efi", "perflogs", "users", "windows", "windows.old", "$windows.~bt", "$windows.~ws", "$winreagent", "documents and settings", "msocache"];
        let whole = norm(path).unwrap_or_default();
        let first = whole[3..].split('\\').next().unwrap_or_default();
        if DRIVE.contains(&first) && (depth(path) == 1 || first != "users") {
            return true;
        }
        self.containers().iter().any(|c| same_or_inside(c, path)) || self.closed().iter().any(|c| same_or_inside(path, c))
    }

    /// Whether a leftover folder may go to the Recycle Bin.
    pub fn may_recycle_folder(&self, path: &str) -> bool {
        !self.forbidden(path)
    }

    /// Whether a shortcut may: a `.lnk` in a Start menu or on a desktop, nothing else there.
    pub fn may_recycle_shortcut(&self, path: &str) -> bool {
        norm(path).is_some_and(|p| p.ends_with(".lnk")) && self.shortcut_dirs.iter().any(|d| inside(path, d))
    }

    /// Whether a limit may name this program: an `.exe` outside every closed folder.
    pub fn may_limit(&self, exe: &str) -> bool {
        is_exe(exe) && norm(exe).is_some() && depth(exe) >= 2 && !self.closed().iter().any(|c| same_or_inside(exe, c)) && !crate::winpath::parent(exe).is_none_or(|d| self.containers().iter().any(|c| same(c, d)))
    }
}

/// Whether a registry key may be removed or put back: an app's own key under `Software`, an uninstall entry, or an `App Paths`
/// entry. Never a whole hive, a vendor's key of Windows, or a policy.
pub fn may_change_key(k: &KeyRef) -> bool {
    let parts: Vec<String> = k.path.split('\\').map(str::to_lowercase).collect();
    if parts.len() < 2 || parts[0] != "software" || k.path.len() > 1000 || parts.iter().any(|p| p.trim().is_empty() || p.chars().any(char::is_control)) {
        return false;
    }
    let p: Vec<&str> = parts.iter().map(String::as_str).collect();
    if let ["software", "microsoft", "windows", "currentversion", list, _] = p[..] {
        return list == "uninstall" || (list == "app paths" && p[5].ends_with(".exe"));
    }
    const WINDOWS: &[&str] = &["microsoft", "classes", "policies", "windows", "wow6432node", "wow64node", "clients", "registeredapplications", "odbc", "khronos", "openssh", "partner", "defaultuserenvironment", "intel", "nvidia corporation", "amd", "realtek", "appdatalow", "netscape", "gelenmedya", "qomra", "qamra", "rustyfiles", "velopack"];
    !WINDOWS.contains(&p[1])
}

/// The keys whose values switch start-up entries off, as Task Manager does it.
pub fn is_startup_switch(k: &KeyRef) -> bool {
    let p = k.path.to_lowercase();
    [r"software\microsoft\windows\currentversion\explorer\startupapproved\run", r"software\microsoft\windows\currentversion\explorer\startupapproved\run32", r"software\microsoft\windows\currentversion\explorer\startupapproved\startupfolder"].contains(&p.as_str())
}

/// Whether a scheduled task may be switched: not one of Windows' own, nor Qomra's.
pub fn may_switch_task(path: &str) -> bool {
    let p = path.to_lowercase();
    p.starts_with('\\') && p.len() > 1 && !p.starts_with(r"\microsoft\") && !p.starts_with(r"\qomra\") && !p.starts_with(r"\qomra start") && !p.starts_with(r"\qamra\") && !p.contains("..") && !p.contains('/') && !p.chars().any(char::is_control)
}

/// Whether a service may be switched: its program is an app's (`Roots::may_limit`), and it is no driver.
pub fn may_switch_service(image: &str, driver: bool, roots: &Roots) -> bool {
    !driver && crate::winpath::program_of(image).is_some_and(|p| roots.may_limit(&p))
}

/// Why an app is protected (BRL-24): it can be looked at, and nothing else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protected {
    Windows,
    Security,
    Driver,
    /// A part other apps need to run (Visual C++, .NET).
    SharedPart,
    Qomra,
}

/// Brands of security software, as whole words of a name or publisher.
const SECURITY: &[&str] = &[
    "avast", "avg", "avira", "bitdefender", "bullguard", "carbonblack", "clamav", "clamwin", "comodo", "crowdstrike", "cylance", "cybereason", "defender", "drweb", "emsisoft", "eset", "fsecure", "f-secure", "gdata", "kaspersky", "malwarebytes",
    "mcafee", "nod32", "norton", "nortonlifelock", "sentinelone", "sophos", "symantec", "trellix", "webroot", "withsecure", "zonealarm",
];
/// The ones whose name is several words.
const SECURITY_PHRASES: &[&str] = &["360totalsecurity", "pandasecurity", "pandadome", "trendmicro", "quickheal", "k7computing", "k7totalsecurity", "doctorweb", "carbonblack", "checkpointendpoint", "cortexxdr", "sentinelagent", "aheadlabv3", "ahnlab"];

pub fn protected(app: &App, roots: &Roots) -> Option<Protected> {
    let key = names::key(&app.name);
    let publisher = names::publisher(&app.publisher);
    let words = |s: &str| s.split(|c: char| !(c.is_alphanumeric() || c == '-')).map(str::to_lowercase).collect::<Vec<_>>();
    let name_words = words(&app.name);
    let places: Vec<String> = app.location.iter().cloned().chain(app.uninstaller()).chain(app.icon_file()).collect();

    if key == "qomra" || key == "qamra" || places.iter().any(|p| roots.qamra.iter().any(|q| same_or_inside(p, q))) || app.location.as_deref().is_some_and(|l| roots.qamra.iter().any(|q| same_or_inside(q, l) && depth(l) > 1 && !roots.program_files.iter().any(|f| same(f, l)))) {
        return Some(Protected::Qomra);
    }
    if app.package.as_ref().is_some_and(|p| p.system) {
        return Some(Protected::Windows);
    }
    let brand = |ws: &[String]| ws.iter().any(|w| SECURITY.contains(&w.as_str()));
    if brand(&name_words)
        || brand(&words(&app.publisher))
        || SECURITY_PHRASES.iter().any(|p| key.contains(p) || publisher.contains(p))
        || places.iter().any(|p| roots.security.iter().any(|s| same_or_inside(p, s)))
        || app.location.as_deref().is_some_and(|l| !roots.forbidden(l) && roots.security.iter().any(|s| inside(s, l)))
    {
        return Some(Protected::Security);
    }
    let tool = app.uninstaller().map(|u| name(&u).to_lowercase()).unwrap_or_default();
    if key.ends_with("driver") || key.ends_with("drivers") || key.starts_with("windowsdriverpackage") || name_words.iter().any(|w| w == "chipset" || w == "firmware") || matches!(tool.as_str(), "dpinst.exe" | "pnputil.exe") {
        return Some(Protected::Driver);
    }
    if publisher.starts_with("microsoft") {
        if key.starts_with("microsoftvisualc++") || key.starts_with("microsoft.net") || key.starts_with("microsoftnet") || key.starts_with("microsoftasp") || key.starts_with("microsoftwindowsdesktop") || key.contains("directxruntime") {
            return Some(Protected::SharedPart);
        }
        let kit = key.contains("softwaredevelopmentkit") || key.contains("driverkit") || key.contains("terminal") || app.kind == Kind::Store;
        if key.starts_with("microsoftedge") || key.contains("webview2") || key.contains("updatehealthtools") || (key.starts_with("windows") && !kit) || key.starts_with("updatefor") || key.starts_with("securityupdate") {
            return Some(Protected::Windows);
        }
    }
    if app.no_remove {
        return Some(Protected::Windows);
    }
    // (an entry without a maker whose program is in the Windows folder: a part of Windows)
    if app.location.as_deref().is_some_and(|l| same_or_inside(l, &roots.windows)) {
        return Some(Protected::Windows);
    }
    None
}

/// Machine-wide keys need the elevated copy; the user's own do not.
pub fn needs_admin(k: &KeyRef) -> bool {
    k.hive == Hive::Machine
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::model::{Package, View};

    pub(crate) fn roots() -> Roots {
        let s = |v: &str| v.to_string();
        Roots {
            windows: s(r"C:\Windows"),
            program_files: vec![s(r"C:\Program Files"), s(r"C:\Program Files (x86)")],
            program_data: s(r"C:\ProgramData"),
            profile: s(r"C:\Users\Sara"),
            local: s(r"C:\Users\Sara\AppData\Local"),
            local_low: s(r"C:\Users\Sara\AppData\LocalLow"),
            roaming: s(r"C:\Users\Sara\AppData\Roaming"),
            user_content: vec![s(r"D:\Docs"), s(r"C:\Users\Sara\Pictures"), s(r"C:\Users\Sara\Saved Games")],
            other: vec![s(r"C:\Users\Sara\Desktop"), s(r"C:\Users\Sara\Downloads"), s(r"C:\Users\Public")],
            shortcut_dirs: vec![s(r"C:\Users\Sara\AppData\Roaming\Microsoft\Windows\Start Menu"), s(r"C:\ProgramData\Microsoft\Windows\Start Menu"), s(r"C:\Users\Sara\Desktop")],
            qamra: vec![s(r"C:\Users\Sara\AppData\Local\Qomra"), s(r"C:\Users\Sara\AppData\Roaming\Qomra")],
            security: vec![s(r"C:\Program Files\Guardian AV")],
        }
    }

    #[test]
    fn places_that_hold_other_things_are_never_removed() {
        let r = roots();
        for p in [
            r"C:\", "D:", r"D:\", r"C:\Windows", r"C:\Windows\System32\x", r"C:\Program Files", r"c:\program files (x86)\", r"C:\ProgramData", r"C:\Users", r"C:\Users\Sara", r"C:\Users\Sara\AppData",
            r"C:\Users\Sara\AppData\Local", r"C:\Users\Sara\AppData\Local\Programs", r"C:\Users\Sara\AppData\Local\Temp\x", r"C:\Users\Sara\AppData\Roaming", r"C:\Users\Sara\AppData\Local\Microsoft\Foo",
            r"C:\Program Files\Common Files", r"C:\Program Files\Common Files\Adobe", r"C:\Program Files\WindowsApps\x", r"C:\ProgramData\Package Cache\{1}", r"D:\Docs", r"C:\Users\Sara\Pictures",
            r"C:\Users\Sara\Desktop", r"C:\Users\Sara\AppData\Local\Qomra\current", r"C:\Program Files\Guardian AV\bin", r"D:\$RECYCLE.BIN", r"D:\System Volume Information\x", r"\\server\share\app", "", "app",
            r"C:\Program Files\App\..\..\Windows", r"C:\Program Files.", r"D:\Windows\System32",
        ] {
            assert!(r.forbidden(p), "{p}");
        }
        for p in [r"C:\Program Files\App", r"C:\Users\Sara\AppData\Local\Programs\App", r"C:\Users\Sara\AppData\Roaming\App", r"D:\Games\App", r"D:\Docs\App", r"C:\ProgramData\Vendor\App"] {
            assert!(!r.forbidden(p), "{p}");
        }
    }

    #[test]
    fn nothing_is_allowed_when_windows_places_are_unknown() {
        assert!(Roots::default().forbidden(r"C:\Program Files\App"));
    }

    #[test]
    fn only_shortcuts_go_from_the_start_menu() {
        let r = roots();
        assert!(r.may_recycle_shortcut(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\App\App.lnk"));
        assert!(!r.may_recycle_shortcut(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\App"));
        assert!(!r.may_recycle_shortcut(r"C:\Users\Sara\Desktop\work.docx"));
        assert!(!r.may_recycle_shortcut(r"C:\Program Files\App\App.lnk"));
    }

    #[test]
    fn limits_name_app_programs_only() {
        let r = roots();
        assert!(r.may_limit(r"C:\Program Files\App\app.exe"));
        for p in [r"C:\Windows\System32\cmd.exe", r"C:\Program Files\App\app.dll", r"C:\setup.exe", r"C:\Users\Sara\Downloads\setup.exe", r"C:\Program Files\Guardian AV\av.exe", r"C:\Users\Sara\AppData\Local\Qomra\qamra.exe", r"C:\Program Files\Common Files\x\y.exe"] {
            assert!(!r.may_limit(p), "{p}");
        }
    }

    #[test]
    fn keys_of_windows_and_whole_hives_stay() {
        let ok = |p: &str| may_change_key(&KeyRef::new(Hive::Machine, View::Native, p));
        for p in [
            "", "SOFTWARE", r"SOFTWARE\", r"SYSTEM\CurrentControlSet", r"SOFTWARE\Microsoft", r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run", r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\", r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\x\y", r"SOFTWARE\Classes\.txt", r"SOFTWARE\Policies\Foo\Bar", r"SOFTWARE\WOW6432Node",
            r"SOFTWARE\WOW6432Node\Microsoft\Windows", r"SOFTWARE\\Foo", "SOFTWARE\\Fo\0o", r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\x", r"Software\Qomra",
        ] {
            assert!(!ok(p), "{p}");
        }
        for p in [r"SOFTWARE\Vendor\App", r"Software\App", r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{GUID}", r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\x.exe"] {
            assert!(ok(p), "{p}");
        }
    }

    #[test]
    fn tasks_and_services_of_windows_stay() {
        assert!(may_switch_task(r"\Vendor\Update"));
        for p in [r"\Microsoft\Windows\Defrag\ScheduledDefrag", "", r"\", "Vendor", r"\Qomra\limit", r"\Qomra start (Sara)", r"\Vendor\..\Microsoft\x", r"\Vendor/x"] {
            assert!(!may_switch_task(p), "{p}");
        }
        let r = roots();
        assert!(may_switch_service(r#""C:\Program Files\App\svc.exe" -s"#, false, &r));
        assert!(!may_switch_service(r"C:\Windows\System32\svchost.exe -k netsvcs", false, &r));
        assert!(!may_switch_service(r"C:\Program Files\App\x.exe", true, &r));
        assert!(!may_switch_service(r"\SystemRoot\System32\drivers\x.sys", false, &r));
    }

    fn app(name: &str, publisher: &str) -> App {
        App::named(name, publisher)
    }

    #[test]
    fn windows_drivers_security_and_qamra_are_protected() {
        let r = roots();
        let is = |n: &str, p: &str| protected(&app(n, p), &r);
        assert_eq!(is("Microsoft Edge", "Microsoft Corporation"), Some(Protected::Windows));
        assert_eq!(is("Microsoft Edge WebView2 Runtime", "Microsoft Corporation"), Some(Protected::Windows));
        assert_eq!(is("Microsoft Visual C++ 2015-2022 Redistributable (x64) - 14.38", "Microsoft Corporation"), Some(Protected::SharedPart));
        assert_eq!(is("NVIDIA Graphics Driver 551.23", "NVIDIA Corporation"), Some(Protected::Driver));
        assert_eq!(is("Intel(R) Chipset Device Software", "Intel"), Some(Protected::Driver));
        assert_eq!(is("ESET Security", "ESET, spol. s r.o."), Some(Protected::Security));
        assert_eq!(is("Kaspersky Free", "AO Kaspersky Lab"), Some(Protected::Security));
        assert_eq!(is("Qomra", "x"), Some(Protected::Qomra));
        assert_eq!(is("Visual Studio Code", "Microsoft Corporation"), None);
        assert_eq!(is("Reset Tool", "Someone"), None, "eset inside a word is no brand");
        assert_eq!(is("Driver Booster 11", "IObit"), None, "an app about drivers is an app");
        assert_eq!(is("Old photo editor", ""), None);
        let mut a = app("Guard", "G");
        a.location = Some(r"C:\Program Files\Guardian AV".into());
        assert_eq!(protected(&a, &r), Some(Protected::Security), "Windows itself says it is a security product");
        a.location = Some(r"C:\Program Files".into());
        assert_eq!(protected(&a, &r), None, "a record that names Program Files does not make everything in it this app's");
        let mut s = app("Calculator", "Microsoft Corporation");
        s.package = Some(Package { full_name: "x".into(), family: "y".into(), system: true });
        assert_eq!(protected(&s, &r), Some(Protected::Windows));
    }
}
