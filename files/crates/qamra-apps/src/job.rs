//! What the worker does to Windows, one small step at a time, and which of those steps are allowed.
//!
//! The steps that need administrator rights are handed to a copy of Qomra started through Windows' prompt (`win::admin`). That copy
//! runs only these steps and checks each one itself with [`check`]: the page's own checks count for nothing there.

use serde::{Deserialize, Serialize};

use crate::guard::{self, Roots};
use crate::model::{Hive, KeyRef};

/// A registry key with everything in it, as it was before it was deleted.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tree {
    /// (name, type, data). The key's default value has an empty name.
    pub values: Vec<(String, u32, Vec<u8>)>,
    pub keys: Vec<(String, Tree)>,
}

impl Tree {
    pub fn size(&self) -> u64 {
        self.values.iter().map(|v| (v.0.len() + v.2.len()) as u64).sum::<u64>() + self.keys.iter().map(|k| k.0.len() as u64 + k.1.size()).sum::<u64>()
    }

    fn sound(&self, deep: u32) -> bool {
        deep < 64 && self.keys.iter().all(|(n, t)| !n.is_empty() && !n.contains('\\') && !n.chars().any(char::is_control) && t.sound(deep + 1))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Op {
    DeleteKey(KeyRef),
    RestoreKey { key: KeyRef, tree: Tree },
    /// A start-up entry's switch; `None` takes the switch away, which is how it was before anybody used it.
    Startup { key: KeyRef, name: String, value: Option<Vec<u8>> },
    /// A service's start type; 4 also stops it.
    Service { name: String, start: u32 },
    Task { path: String, enabled: bool },
    /// Windows refuses to start this program, whoever asks (an access rule on the file), or no longer does.
    Deny { exe: String, on: bool },
    /// Firewall rules named after the limit, in and out, for each program; with `until`, a task of Windows removes them then.
    Block { id: String, exes: Vec<String>, until: Option<i64> },
    Unblock { id: String },
}

/// The most programs one limit covers. An app with more is refused rather than half blocked.
pub const MAX_PROGRAMS: usize = 400;
pub const MAX_OPS: usize = 2000;
/// The largest registry key that is backed up; a larger one is left alone.
pub const MAX_TREE: u64 = 8 << 20;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    pub version: u32,
    pub ops: Vec<Op>,
    /// Set: the steps are a trial. The elevated copy stays for the user's answer and takes them back without one (`trial`).
    #[serde(default)]
    pub confirm: Option<Confirm>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Confirm {
    pub id: String,
    /// The way back of each step, in the same order.
    pub back: Vec<Op>,
}

pub const VERSION: u32 = 2;

/// A limit's id: 16 hexadecimal digits. It is part of a firewall rule's name and of a command line, so nothing else passes.
pub fn valid_id(id: &str) -> bool {
    id.len() == 16 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The name of a limit's firewall rules. They all share it, so one name takes them all away.
pub fn rule_name(id: &str) -> String {
    format!("Qomra limit {id}")
}

pub fn id_of_rule(name: &str) -> Option<&str> {
    name.strip_prefix("Qomra limit ").filter(|i| valid_id(i))
}

/// Whether a step may be done. A service's program is asked of Windows by the caller (`image`), not taken from the step.
pub fn check(op: &Op, roots: &Roots, elevated: bool) -> Result<(), &'static str> {
    let key_ok = |k: &KeyRef| if elevated && k.hive != Hive::Machine { Err("a user's key is not the administrator's to change") } else { Ok(()) };
    match op {
        Op::DeleteKey(k) => {
            key_ok(k)?;
            if guard::may_change_key(k) { Ok(()) } else { Err("not an app's key") }
        }
        Op::RestoreKey { key, tree } => {
            key_ok(key)?;
            if guard::may_change_key(key) && tree.sound(0) && tree.size() <= MAX_TREE { Ok(()) } else { Err("not an app's key") }
        }
        Op::Startup { key, name, value } => {
            key_ok(key)?;
            let sound = !name.is_empty() && name.len() < 16_000 && value.as_ref().is_none_or(|v| v.len() == 12);
            if guard::is_startup_switch(key) && sound { Ok(()) } else { Err("not a start-up switch") }
        }
        Op::Service { name, start } => {
            let sound = !name.is_empty() && name.len() <= 256 && !name.contains(['\\', '/']) && !name.chars().any(char::is_control);
            if sound && (2..=4).contains(start) { Ok(()) } else { Err("not a service's switch") }
        }
        Op::Task { path, .. } => if guard::may_switch_task(path) { Ok(()) } else { Err("not an app's task") },
        Op::Deny { exe, .. } => if roots.may_limit(exe) { Ok(()) } else { Err("not an app's program") },
        Op::Block { id, exes, until } => {
            if !valid_id(id) || exes.is_empty() || exes.len() > MAX_PROGRAMS || until.is_some_and(|t| t <= 0) {
                return Err("not a limit");
            }
            if exes.iter().all(|e| roots.may_limit(e)) { Ok(()) } else { Err("not an app's program") }
        }
        Op::Unblock { id } => if valid_id(id) { Ok(()) } else { Err("not a limit") },
    }
}

/// Reads a job the way the elevated copy does: the bytes must have the digest the prompt was given.
pub fn read(bytes: &[u8], digest: &str) -> Result<Job, &'static str> {
    if sha256(bytes) != digest {
        return Err("the job is not the one that was approved");
    }
    let job: Job = serde_json::from_slice(bytes).map_err(|_| "the job cannot be read")?;
    if job.version != VERSION || job.ops.is_empty() || job.ops.len() > MAX_OPS {
        return Err("the job is not one of this version");
    }
    if job.confirm.as_ref().is_some_and(|c| !valid_id(&c.id) || !crate::trial::sound(&job.ops, &c.back)) {
        return Err("the way back is not that of the steps");
    }
    Ok(job)
}

pub fn sha256(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// A moment as Task Scheduler reads it, in UTC.
pub fn utc(secs: i64) -> String {
    let (days, rest) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // (Howard Hinnant's days-to-civil)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rest / 3600, rest / 60 % 60, rest % 60)
}

/// The task that ends a timed limit even when Qomra is closed or gone: Windows' own `netsh`, started by Windows at that moment (or
/// at the next start of the PC), removes the rules of that name. `netsh` is given as its full path in System32. Nothing of Qomra
/// runs with those rights: its folder can be written by the user.
pub fn end_task_xml(id: &str, until: i64, netsh: &str) -> Option<String> {
    let safe = |s: &str| !s.chars().any(|c| c.is_control() || matches!(c, '<' | '>' | '&' | '"' | '\''));
    if !valid_id(id) || !safe(netsh) {
        return None;
    }
    Some(format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Author>Qomra</Author><Description>Ends an internet block that was set in Qomra for a limited time.</Description></RegistrationInfo>
  <Triggers><TimeTrigger><StartBoundary>{}</StartBoundary><EndBoundary>{}</EndBoundary><Enabled>true</Enabled></TimeTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>S-1-5-18</UserId><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><StartWhenAvailable>true</StartWhenAvailable><ExecutionTimeLimit>PT5M</ExecutionTimeLimit><DeleteExpiredTaskAfter>P1D</DeleteExpiredTaskAfter></Settings>
  <Actions Context="Author"><Exec><Command>{netsh}</Command><Arguments>advfirewall firewall delete rule name="{}"</Arguments></Exec></Actions>
</Task>"#,
        utc(until),
        // (a PC that stays off for months still ends the limit at its next start)
        utc(until + 366 * 86_400),
        rule_name(id)
    ))
}

/// A `.reg` file of removed keys, which Windows itself can put back with a double click: the user does not need Qomra for it.
pub fn reg_file(keys: &[(KeyRef, Tree)]) -> String {
    let mut out = String::from("Windows Registry Editor Version 5.00\r\n");
    fn quoted(s: &str) -> String {
        format!("\"{}\"", s.replace('\\', r"\\").replace('"', "\\\""))
    }
    fn text(data: &[u8]) -> Option<String> {
        let (pairs, rest) = data.as_chunks::<2>();
        let units: Vec<u16> = pairs.iter().map(|p| u16::from_le_bytes(*p)).collect();
        let body = units.strip_suffix(&[0])?;
        let s = String::from_utf16(body).ok()?;
        (rest.is_empty() && !s.chars().any(char::is_control)).then_some(s)
    }
    fn one(out: &mut String, path: &str, tree: &Tree) {
        out.push_str(&format!("\r\n[{path}]\r\n"));
        for (name, ty, data) in &tree.values {
            let name = if name.is_empty() { "@".to_string() } else { quoted(name) };
            let value = match (ty, text(data)) {
                (1, Some(s)) => quoted(&s),
                (4, _) if data.len() == 4 => format!("dword:{:08x}", u32::from_le_bytes([data[0], data[1], data[2], data[3]])),
                _ => {
                    let kind = if *ty == 3 { "hex".to_string() } else { format!("hex({ty:x})") };
                    format!("{kind}:{}", data.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(","))
                }
            };
            out.push_str(&format!("{name}={value}\r\n"));
        }
        for (name, sub) in &tree.keys {
            one(out, &format!("{path}\\{name}"), sub);
        }
    }
    for (key, tree) in keys {
        let hive = if key.hive == Hive::User { "HKEY_CURRENT_USER" } else { "HKEY_LOCAL_MACHINE" };
        one(&mut out, &format!("{hive}\\{}", key.full()), tree);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guard::tests::roots;
    use crate::model::View;

    const ID: &str = "0123456789abcdef";

    fn hklm(p: &str) -> KeyRef {
        KeyRef::new(Hive::Machine, View::Native, p)
    }

    #[test]
    fn the_elevated_copy_does_only_app_steps() {
        let r = roots();
        let exe = r"C:\Program Files\App\a.exe".to_string();
        let good = [
            Op::DeleteKey(hklm(r"SOFTWARE\Vendor\App")),
            Op::RestoreKey { key: hklm(r"SOFTWARE\Vendor\App"), tree: Tree::default() },
            Op::Startup { key: hklm(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"), name: "App".into(), value: Some(vec![3; 12]) },
            Op::Service { name: "app svc".into(), start: 4 },
            Op::Task { path: r"\App\Update".into(), enabled: false },
            Op::Deny { exe: exe.clone(), on: true },
            Op::Block { id: ID.into(), exes: vec![exe.clone()], until: Some(5) },
            Op::Unblock { id: ID.into() },
        ];
        for op in &good {
            assert_eq!(check(op, &r, true), Ok(()), "{op:?}");
        }
        let odd = Tree { values: vec![], keys: vec![(r"a\b".into(), Tree::default())] };
        let bad = [
            Op::DeleteKey(hklm(r"SOFTWARE\Microsoft\Windows")),
            Op::DeleteKey(KeyRef::new(Hive::User, View::Native, r"Software\Vendor\App")),
            Op::RestoreKey { key: hklm(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run"), tree: Tree::default() },
            Op::RestoreKey { key: hklm(r"SOFTWARE\Vendor\App"), tree: odd },
            Op::Startup { key: hklm(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run"), name: "x".into(), value: Some(vec![3; 12]) },
            Op::Startup { key: hklm(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"), name: "x".into(), value: Some(vec![3; 13]) },
            Op::Service { name: r"..\x".into(), start: 4 },
            Op::Service { name: "x".into(), start: 0 },
            Op::Task { path: r"\Microsoft\Windows\Defrag\x".into(), enabled: false },
            Op::Deny { exe: r"C:\Windows\explorer.exe".into(), on: true },
            Op::Block { id: "x\" dir=in".into(), exes: vec![exe.clone()], until: None },
            Op::Block { id: ID.into(), exes: vec![], until: None },
            Op::Block { id: ID.into(), exes: vec![exe.clone(), r"C:\Windows\System32\svchost.exe".into()], until: None },
            Op::Block { id: ID.into(), exes: vec![exe; MAX_PROGRAMS + 1], until: None },
            Op::Unblock { id: "all".into() },
        ];
        for op in &bad {
            assert!(check(op, &r, true).is_err(), "{op:?}");
        }
        assert_eq!(check(&bad[1], &r, false), Ok(()), "the user's own key, without administrator rights");
    }

    #[test]
    fn a_changed_job_is_refused() {
        let bytes = serde_json::to_vec(&Job { version: VERSION, ops: vec![Op::Unblock { id: ID.into() }], confirm: None }).unwrap();
        let digest = sha256(&bytes);
        assert!(read(&bytes, &digest).is_ok());
        let other = serde_json::to_vec(&Job { version: VERSION, ops: vec![Op::Unblock { id: "ffffffffffffffff".into() }], confirm: None }).unwrap();
        assert!(read(&other, &digest).is_err());
        assert!(read(b"{}", &sha256(b"{}")).is_err());
    }

    #[test]
    fn a_trial_with_another_way_back_is_refused() {
        let deny = |exe: &str, on| Op::Deny { exe: exe.into(), on };
        let ask = |id: &str, back| {
            let b = serde_json::to_vec(&Job { version: VERSION, ops: vec![deny("a", true)], confirm: Some(Confirm { id: id.into(), back }) }).unwrap();
            read(&b, &sha256(&b)).is_ok()
        };
        assert!(ask(ID, vec![deny("a", false)]));
        assert!(!ask("../x", vec![deny("a", false)]));
        assert!(!ask(ID, vec![deny("b", false)]));
        assert!(!ask(ID, vec![]));
        assert!(!ask(ID, vec![deny("a", false), deny("b", false)]));
    }

    #[test]
    fn moments_in_utc() {
        assert_eq!(utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(utc(1_798_761_599), "2026-12-31T23:59:59Z");
    }

    #[test]
    fn the_end_of_a_timed_limit_is_windows_own_program() {
        let x = end_task_xml(ID, 1_798_761_599, r"C:\Windows\System32\netsh.exe").unwrap();
        assert!(x.contains(r"<Command>C:\Windows\System32\netsh.exe</Command>"));
        assert!(x.contains(r#"delete rule name="Qomra limit 0123456789abcdef""#));
        assert!(x.contains("2026-12-31T23:59:59Z"));
        assert!(end_task_xml("bad id", 1, "x").is_none());
        assert!(end_task_xml(ID, 1, "a&b").is_none());
    }

    #[test]
    fn a_rule_of_ours_is_known_by_its_name() {
        assert_eq!(id_of_rule(&rule_name(ID)), Some(ID));
        assert_eq!(id_of_rule("Qomra limit x"), None);
        assert_eq!(id_of_rule("Chrome"), None);
    }

    #[test]
    fn the_backup_is_a_reg_file_windows_can_read() {
        let sz = |s: &str| s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        let tree = Tree {
            values: vec![(String::new(), 1, sz("x")), ("Path".into(), 1, sz(r#"C:\a "b""#)), ("N".into(), 4, vec![1, 2, 0, 0]), ("B".into(), 3, vec![0xab, 1]), ("E".into(), 2, vec![0x25, 0, 0, 0]), ("Lines".into(), 1, sz("a\nb"))],
            keys: vec![("Sub".into(), Tree::default())],
        };
        let f = reg_file(&[(KeyRef::new(Hive::Machine, View::Wow32, r"Software\V\A"), tree)]);
        assert!(f.starts_with("Windows Registry Editor Version 5.00\r\n\r\n[HKEY_LOCAL_MACHINE\\Software\\WOW6432Node\\V\\A]\r\n@=\"x\"\r\n"));
        assert!(f.contains("\"Path\"=\"C:\\\\a \\\"b\\\"\"\r\n"));
        assert!(f.contains("\"N\"=dword:00000201\r\n"));
        assert!(f.contains("\"B\"=hex:ab,01\r\n"));
        assert!(f.contains("\"E\"=hex(2):25,00,00,00\r\n"));
        assert!(f.contains("\"Lines\"=hex(1):61,00,0a,00,62,00,00,00\r\n"), "a line break cannot stand in quotes");
        assert!(f.contains("[HKEY_LOCAL_MACHINE\\Software\\WOW6432Node\\V\\A\\Sub]\r\n"));
    }
}
