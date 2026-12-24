//! What may be done with a program that holds a file.

use crate::paths::WinPath;

/// What is known about a process.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    pub pid: u32,
    /// The name to show ("Microsoft Word").
    pub name: String,
    /// Its program file, when Windows says.
    pub exe: Option<String>,
    /// Whether ending it stops Windows; `None` when it could not be asked.
    pub critical: Option<bool>,
    /// 0 is where services and Windows' own programs run.
    pub session: Option<u32>,
    /// Qomra itself.
    pub own: bool,
    /// When it started, as Windows counts: with the number it names one process for good, since numbers are used again.
    pub started: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// An ordinary program of the user: it can be asked to close, and ended if it does not.
    Closable,
    /// Qomra itself.
    Own,
    /// Part of Windows, or security software: never closed.
    Protected,
    /// A service or a program of another session: closing it is not for this page.
    Service,
    /// Windows does not let this user look at it (it runs with administrator rights or as another user).
    NoAccess,
}

/// Programs of Windows (and its security) that a user sees as Windows itself. Ending one takes the desktop, the sound or the
/// protection with it, though Windows would let it happen.
const WINDOWS_OWN: [&str; 44] = [
    "system", "system idle process", "registry", "secure system", "memory compression", "smss.exe", "csrss.exe", "wininit.exe", "winlogon.exe", "services.exe",
    "lsass.exe", "lsaiso.exe", "svchost.exe", "fontdrvhost.exe", "dwm.exe", "explorer.exe", "windows explorer", "sihost.exe", "ctfmon.exe", "taskhostw.exe",
    "runtimebroker.exe", "shellexperiencehost.exe", "startmenuexperiencehost.exe", "shellhost.exe", "searchhost.exe", "searchindexer.exe", "searchapp.exe",
    "textinputhost.exe", "logonui.exe", "lockapp.exe", "userinit.exe", "audiodg.exe", "spoolsv.exe", "conhost.exe", "wudfhost.exe", "consent.exe", "msmpeng.exe",
    "mpdefendercoreservice.exe", "nissrv.exe", "securityhealthservice.exe", "securityhealthsystray.exe", "sgrmbroker.exe", "trustedinstaller.exe", "tiworker.exe",
];

fn file_name(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_lowercase()
}

/// What may be done with the process. Whatever is not known counts against closing it.
pub fn standing(f: &Facts) -> Standing {
    if f.own {
        return Standing::Own;
    }
    let named = |n: String| WINDOWS_OWN.contains(&n.as_str());
    if f.pid <= 4 || f.critical == Some(true) || named(f.name.trim().to_lowercase()) || f.exe.as_deref().is_some_and(|e| named(file_name(e))) {
        return Standing::Protected;
    }
    if f.session == Some(0) {
        return Standing::Service;
    }
    if f.exe.is_none() || f.critical.is_none() || f.session.is_none() || f.started.is_none() {
        return Standing::NoAccess;
    }
    Standing::Closable
}

/// The same process as before: numbers are given again after a process ends.
pub fn same_process(before: &Facts, now: &Facts) -> bool {
    before.pid == now.pid && before.started.is_some() && before.started == now.started
}

/// Whether this file is one the page may delete now or at the next restart: never what belongs to Windows or to installed programs.
/// Those are still shown with the programs that hold them.
pub fn may_delete(path: &WinPath, rules: &crate::paths::Rules) -> bool {
    !path.is_drive() && !rules.is_system(path) && !rules.system.iter().any(|s| s.inside(path)) && !rules.kept.iter().any(|k| k == path || k.inside(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::Rules;

    fn word() -> Facts {
        Facts {
            pid: 4321,
            name: "Microsoft Word".into(),
            exe: Some(r"C:\Program Files\Microsoft Office\root\Office16\WINWORD.EXE".into()),
            critical: Some(false),
            session: Some(1),
            own: false,
            started: Some(77),
        }
    }

    #[test]
    fn an_ordinary_program_can_be_closed() {
        assert_eq!(standing(&word()), Standing::Closable);
        let console = Facts { exe: Some(r"C:\Windows\System32\cmd.exe".into()), name: "cmd.exe".into(), ..word() };
        assert_eq!(standing(&console), Standing::Closable, "a program the user opened, though it is in the Windows folder");
    }

    #[test]
    fn windows_is_never_closed() {
        for exe in ["explorer.exe", "LSASS.EXE", "csrss.exe", "svchost.exe", "MsMpEng.exe", "dwm.exe", "winlogon.exe"] {
            let f = Facts { exe: Some(format!(r"C:\Windows\System32\{exe}")), name: "Anything".into(), ..word() };
            assert_eq!(standing(&f), Standing::Protected, "{exe}");
        }
        assert_eq!(standing(&Facts { name: "Windows Explorer".into(), ..word() }), Standing::Protected);
        assert_eq!(standing(&Facts { critical: Some(true), ..word() }), Standing::Protected);
        for pid in [0, 4] {
            assert_eq!(standing(&Facts { pid, ..word() }), Standing::Protected);
        }
        // known by name even when nothing else may be asked
        assert_eq!(standing(&Facts { pid: 700, name: "lsass.exe".into(), ..Facts::default() }), Standing::Protected);
    }

    #[test]
    fn what_is_not_known_is_not_closed() {
        assert_eq!(standing(&Facts { session: Some(0), ..word() }), Standing::Service);
        assert_eq!(standing(&Facts { exe: None, ..word() }), Standing::NoAccess);
        assert_eq!(standing(&Facts { critical: None, ..word() }), Standing::NoAccess);
        assert_eq!(standing(&Facts { session: None, ..word() }), Standing::NoAccess);
        assert_eq!(standing(&Facts { started: None, ..word() }), Standing::NoAccess);
        assert_eq!(standing(&Facts { own: true, ..word() }), Standing::Own);
    }

    #[test]
    fn a_number_used_again_is_another_process() {
        assert!(same_process(&word(), &word()));
        assert!(!same_process(&word(), &Facts { started: Some(78), ..word() }));
        assert!(!same_process(&Facts { started: None, ..word() }, &Facts { started: None, ..word() }));
    }

    #[test]
    fn system_files_are_shown_but_never_deleted() {
        let w = |s: &str| WinPath::parse(s).unwrap();
        let r = Rules { roots: vec![], system: vec![w(r"C:\Windows")], kept: vec![w(r"C:\Users\Mona\Documents")] };
        assert!(may_delete(&w(r"C:\Users\Mona\Documents\a.docx"), &r));
        assert!(may_delete(&w(r"D:\a.log"), &r));
        for s in [r"C:\", r"C:\Windows\a.dll", r"C:\Users\Mona\Documents", r"C:\Users", r"C:\Program Files\A\a.exe", r"C:\pagefile.sys"] {
            assert!(!may_delete(&w(s), &r), "{s}");
        }
    }
}
