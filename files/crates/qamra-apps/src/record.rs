//! Uninstall entries of the registry, read into apps. Pure: the values come in as a map.

use std::collections::BTreeMap;

use crate::model::*;

/// A value as the entry holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Text(String),
    Number(u32),
}

pub type Values = BTreeMap<String, Value>;

/// The entry's values by lower-case name. `written`: when the key was last changed (seconds since 1970), used when the entry has no date.
pub fn app(key: &KeyRef, v: &Values, written: Option<i64>) -> Option<App> {
    let text = |n: &str| match v.get(n) {
        Some(Value::Text(s)) => Some(s.trim_matches(['\0', ' ']).to_string()).filter(|s| !s.is_empty()),
        _ => None,
    };
    let number = |n: &str| match v.get(n) {
        Some(Value::Number(x)) => Some(*x),
        Some(Value::Text(s)) => s.trim().parse().ok(),
        None => None,
    };
    let name = text("displayname")?;
    // updates of an app, not apps
    if text("parentkeyname").is_some() || text("releasetype").is_some_and(|r| r.to_lowercase().contains("update") || r.eq_ignore_ascii_case("hotfix")) {
        return None;
    }
    let id = crate::winpath::name(&key.path).to_string();
    let guid = is_guid(&id);
    let uninstall = text("uninstallstring");
    let by_installer = guid && (number("windowsinstaller") == Some(1) || uninstall.as_deref().is_some_and(|u| u.to_lowercase().trim_start_matches('"').contains("msiexec")));
    Some(App {
        id: format!("{:?}|{:?}|{}", key.hive, key.view, id.to_lowercase()),
        kind: Kind::Desktop,
        name,
        version: text("displayversion").unwrap_or_default(),
        publisher: text("publisher").unwrap_or_default(),
        location: text("installlocation"),
        uninstall,
        msi: by_installer.then(|| id.clone()),
        icon: text("displayicon"),
        size: number("estimatedsize").filter(|s| *s > 0).map(|kb| u64::from(kb) * 1024),
        installed: text("installdate").and_then(|d| date(&d)).or(written),
        key: Some(key.clone()),
        hidden: number("systemcomponent") == Some(1),
        no_remove: number("noremove") == Some(1),
        package: None,
    })
}

/// `{8-4-4-4-12}`, and nothing else: it goes onto Windows Installer's command line.
pub fn is_guid(s: &str) -> bool {
    let Some(b) = s.strip_prefix('{').and_then(|s| s.strip_suffix('}')) else { return false };
    let parts: Vec<&str> = b.split('-').collect();
    parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12]) && parts.iter().all(|p| p.bytes().all(|c| c.is_ascii_hexdigit()))
}

/// "20240115" as seconds since 1970 (noon, so the day is the same in every time zone nearby).
fn date(s: &str) -> Option<i64> {
    if s.len() != 8 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (y, m, d): (i64, i64, i64) = (s[..4].parse().ok()?, s[4..6].parse().ok()?, s[6..].parse().ok()?);
    if !(1990..2200).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    Some((era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468) * 86_400 + 43_200)
}

/// One row per app: the same entry seen through both registry views is one.
pub fn distinct(apps: Vec<App>) -> Vec<App> {
    let mut out: Vec<App> = Vec::with_capacity(apps.len());
    for a in apps {
        if !out.iter().any(|o| o.name == a.name && o.version == a.version && o.publisher == a.publisher && o.uninstall == a.uninstall && o.location == a.location && o.kind == a.kind && o.package == a.package) {
            out.push(a);
        }
    }
    out
}

/// How the app's own uninstaller is started: the program and its arguments, never through a command shell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Start {
    pub program: String,
    pub arguments: String,
}

/// The uninstaller's start. `system`: the System32 folder. Windows Installer is always the one of Windows, told to remove the product
/// (the record often says `/I`, which opens "change" instead). `None`: there is no command that names a program.
pub fn uninstaller(app: &App, system: &str) -> Option<Start> {
    if let Some(code) = app.msi.as_deref().filter(|c| is_guid(c)) {
        return Some(Start { program: crate::winpath::join(system, "msiexec.exe"), arguments: format!("/X{code}") });
    }
    let cmd = app.uninstall.as_deref()?;
    let program = crate::winpath::program_of(cmd)?;
    // ("rundll32.exe x,y": a program of Windows named without its folder; anything else without a folder is not looked for)
    let program = if crate::winpath::norm(&program).is_some() {
        program
    } else if !program.contains(['\\', '/', ':']) && matches!(program.to_lowercase().as_str(), "rundll32.exe" | "msiexec.exe") {
        crate::winpath::join(system, &program)
    } else {
        return None;
    };
    Some(Start { program, arguments: crate::winpath::arguments_of(cmd) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(v: &[(&str, Value)]) -> Values {
        v.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
    }
    fn t(s: &str) -> Value {
        Value::Text(s.into())
    }
    fn key(id: &str) -> KeyRef {
        KeyRef::new(Hive::Machine, View::Native, format!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{id}"))
    }
    const GUID: &str = "{12345678-ABCD-1234-abcd-1234567890AB}";

    #[test]
    fn an_entry_becomes_an_app() {
        let a = app(&key("Foo"), &values(&[("displayname", t("Foo 1")), ("estimatedsize", Value::Number(2048)), ("installdate", t("20240115")), ("systemcomponent", Value::Number(1))]), Some(5)).unwrap();
        assert_eq!((a.size, a.hidden, a.installed), (Some(2 << 20), true, Some(1_705_320_000)));
        let b = app(&key("Foo"), &values(&[("displayname", t("Foo")), ("installdate", t("15/01/2024"))]), Some(5)).unwrap();
        assert_eq!(b.installed, Some(5), "a date in another form is not guessed");
        assert!(!b.has_uninstaller());
    }

    #[test]
    fn entries_that_are_no_apps() {
        assert!(app(&key("x"), &values(&[]), None).is_none());
        assert!(app(&key("x"), &values(&[("displayname", t("  "))]), None).is_none());
        assert!(app(&key("KB1"), &values(&[("displayname", t("Fix")), ("parentkeyname", t("Foo"))]), None).is_none());
        assert!(app(&key("KB1"), &values(&[("displayname", t("Fix")), ("releasetype", t("Security Update"))]), None).is_none());
    }

    #[test]
    fn windows_installer_is_told_to_remove() {
        let a = app(&key(GUID), &values(&[("displayname", t("Foo")), ("uninstallstring", t(&format!("MsiExec.exe /I{GUID}")))]), None).unwrap();
        assert_eq!(uninstaller(&a, r"C:\Windows\System32"), Some(Start { program: r"C:\Windows\System32\msiexec.exe".into(), arguments: format!("/X{GUID}") }));
        assert!(!is_guid("{x} /qn"));
        assert!(!is_guid("{12345678-ABCD-1234-abcd-1234567890AB} "));
    }

    #[test]
    fn the_makers_command_is_split_and_never_goes_through_a_shell() {
        let mut a = App::named("Foo", "");
        let start = |a: &App| uninstaller(a, r"C:\Windows\System32");
        a.uninstall = Some(r#""C:\Program Files\Foo\unins000.exe" /LOG"#.into());
        assert_eq!(start(&a), Some(Start { program: r"C:\Program Files\Foo\unins000.exe".into(), arguments: "/LOG".into() }));
        a.uninstall = Some(r"RunDll32.exe C:\x\y.dll,Remove".into());
        assert_eq!(start(&a).unwrap().program, r"C:\Windows\System32\RunDll32.exe");
        for bad in ["unins000.exe", "cmd /c del x", r"\\server\x\un.exe", "", "powershell.exe -c x"] {
            a.uninstall = Some(bad.into());
            assert_eq!(start(&a), None, "{bad}");
        }
    }

    #[test]
    fn one_row_per_app() {
        let a = App::named("Foo", "Acme");
        let mut b = a.clone();
        b.id = "other view".into();
        let mut c = a.clone();
        c.version = "2".into();
        assert_eq!(distinct(vec![a, b, c]).len(), 2);
    }
}
