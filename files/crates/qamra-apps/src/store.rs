//! What Qomra changed and how to change it back: the limits on apps and the removals. Kept in Qomra's data folder, written before
//! the change is made, so a crash in the middle never loses the way back.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::job::{Op, Tree};
use crate::model::{Item, KeyRef, Link};
use crate::trial::Trial;

/// How start-up entries, services and tasks were before Qomra switched them off.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Switched {
    /// (its switch's key, its name, the switch's old value).
    pub startup: Vec<(KeyRef, String, Option<Vec<u8>>)>,
    /// (name, old start type).
    pub services: Vec<(String, u32)>,
    pub tasks: Vec<String>,
}

/// The value that says "switched off" the way Task Manager writes it. `now`: a FILETIME.
fn off_value(now: u64) -> Vec<u8> {
    rf_startup::approved::encode(false, now).to_vec()
}

impl Switched {
    /// What of `links` is on now and can be switched off. `old` reads a start-up switch's present value.
    pub fn of<'a>(links: impl IntoIterator<Item = &'a Link>, old: &dyn Fn(&KeyRef, &str) -> Option<Vec<u8>>) -> Self {
        let mut s = Self::default();
        for l in links.into_iter().filter(|l| l.act() == crate::model::Act::SwitchOff) {
            match &l.item {
                Item::Startup(e) => {
                    if let Some(k) = &e.switch {
                        s.startup.push((k.clone(), e.name.clone(), old(k, &e.name)));
                    }
                }
                Item::Service(v) => s.services.push((v.name.clone(), v.start)),
                Item::Task(t) => s.tasks.push(t.path.clone()),
                _ => {}
            }
        }
        s
    }

    pub fn is_empty(&self) -> bool {
        self.startup.is_empty() && self.services.is_empty() && self.tasks.is_empty()
    }

    pub fn off(&self, now: u64) -> Vec<Op> {
        let mut v: Vec<Op> = self.startup.iter().map(|(k, n, _)| Op::Startup { key: k.clone(), name: n.clone(), value: Some(off_value(now)) }).collect();
        v.extend(self.services.iter().map(|(n, _)| Op::Service { name: n.clone(), start: 4 }));
        v.extend(self.tasks.iter().map(|t| Op::Task { path: t.clone(), enabled: false }));
        v
    }

    pub fn back(&self) -> Vec<Op> {
        let mut v: Vec<Op> = self.startup.iter().map(|(k, n, old)| Op::Startup { key: k.clone(), name: n.clone(), value: old.clone() }).collect();
        v.extend(self.services.iter().map(|(n, s)| Op::Service { name: n.clone(), start: *s }));
        v.extend(self.tasks.iter().map(|t| Op::Task { path: t.clone(), enabled: true }));
        v
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LimitKind {
    /// Turned off: its programs do not start, and what starts them is switched off.
    Off { denied: Vec<String>, switched: Switched },
    /// Its internet is blocked, for good or until a moment.
    Offline { programs: Vec<String>, until: Option<i64> },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limit {
    pub id: String,
    pub app_id: String,
    pub app_name: String,
    /// The app's folder when the limit was set: its programs are looked for there again.
    pub folder: String,
    pub since: i64,
    pub kind: LimitKind,
    /// Programs of the folder that the limit does not cover on purpose (its uninstaller), so they are not taken for new ones.
    #[serde(default)]
    pub left_out: Vec<String>,
    /// Not confirmed yet: it is undone by itself when nobody says "keep it off".
    #[serde(default)]
    pub trial: Option<Trial>,
}

/// What a limit looks like now, read from Windows and not from our own notes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Now {
    Active,
    /// Windows no longer holds it: its time is over, or somebody took it away.
    Ended,
    /// The app changed: programs that the limit does not cover (an update), or covered ones that are gone.
    Review { new: Vec<String> },
}

impl Limit {
    pub fn is_off(&self) -> bool {
        matches!(self.kind, LimitKind::Off { .. })
    }

    pub fn programs(&self) -> &[String] {
        match &self.kind {
            LimitKind::Off { denied, .. } => denied,
            LimitKind::Offline { programs, .. } => programs,
        }
    }

    pub fn apply(&self, now: u64) -> Vec<Op> {
        match &self.kind {
            LimitKind::Off { denied, switched } => denied.iter().map(|e| Op::Deny { exe: e.clone(), on: true }).chain(switched.off(now)).collect(),
            LimitKind::Offline { programs, until } => vec![Op::Block { id: self.id.clone(), exes: programs.clone(), until: *until }],
        }
    }

    pub fn undo(&self) -> Vec<Op> {
        match &self.kind {
            LimitKind::Off { denied, switched } => denied.iter().map(|e| Op::Deny { exe: e.clone(), on: false }).chain(switched.back()).collect(),
            LimitKind::Offline { .. } => vec![Op::Unblock { id: self.id.clone() }],
        }
    }

    /// The question about it is still open.
    pub fn on_trial(&self, time: i64) -> Option<&Trial> {
        self.trial.as_ref().filter(|t| t.by > time)
    }

    /// `held`: the programs Windows holds the limit on now. `programs`: those the app has now.
    pub fn now(&self, held: &[String], programs: &[String], time: i64) -> Now {
        let has = |list: &[String], p: &String| list.iter().any(|h| crate::winpath::same(h, p));
        if held.is_empty() || matches!(self.kind, LimitKind::Offline { until: Some(t), .. } if t <= time) {
            // (an app that was updated into another folder has nothing held but has programs again)
            let gone = !self.programs().iter().any(|p| has(programs, p));
            let new: Vec<String> = programs.iter().filter(|p| !has(&self.left_out, p)).cloned().collect();
            if self.is_off() && gone && !new.is_empty() {
                return Now::Review { new };
            }
            return Now::Ended;
        }
        let new: Vec<String> = programs.iter().filter(|p| !has(held, p) && !has(&self.left_out, p)).cloned().collect();
        if new.is_empty() { Now::Active } else { Now::Review { new } }
    }
}

/// A finished removal: what went to the Recycle Bin and what is needed to put the rest back.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Removal {
    pub id: String,
    pub app_name: String,
    pub when: i64,
    /// (where it was, where it is in the Recycle Bin).
    pub files: Vec<(String, String)>,
    pub keys: Vec<(KeyRef, Tree)>,
    pub switched: Switched,
}

impl Removal {
    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.keys.is_empty() && self.switched.is_empty()
    }

    /// The steps that put the registry and the switches back (the files come back from the bin).
    pub fn restore(&self) -> Vec<Op> {
        self.keys.iter().map(|(k, t)| Op::RestoreKey { key: k.clone(), tree: t.clone() }).chain(self.switched.back()).collect()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notes {
    #[serde(default)]
    pub limits: Vec<Limit>,
    #[serde(default)]
    pub removals: Vec<Removal>,
    /// Folders of programs that run without installing, added by the user.
    #[serde(default)]
    pub folders: Vec<String>,
}

/// How many removals keep their way back in the list (their `.reg` files stay).
const REMOVALS: usize = 20;

pub struct Store {
    pub dir: PathBuf,
}

/// Two tabs of one program must not write over each other's notes.
static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

impl Store {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    fn file(&self) -> PathBuf {
        self.dir.join("apps.json")
    }

    /// The notes. A file that cannot be read is an error, never an empty list: it may hold the only way back.
    pub fn read(&self) -> anyhow::Result<Notes> {
        match std::fs::read(self.file()) {
            Ok(b) => Ok(serde_json::from_slice(&b)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Notes::default()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn change(&self, f: impl FnOnce(&mut Notes)) -> anyhow::Result<()> {
        let _one = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut n = self.read()?;
        f(&mut n);
        if n.removals.len() > REMOVALS {
            let extra = n.removals.len() - REMOVALS;
            n.removals.drain(..extra);
        }
        std::fs::create_dir_all(&self.dir)?;
        write_whole(&self.file(), &serde_json::to_vec_pretty(&n)?)
    }

    /// Writes the `.reg` copy of keys about to be removed and says where it is.
    pub fn back_up(&self, id: &str, app: &str, keys: &[(KeyRef, Tree)]) -> anyhow::Result<PathBuf> {
        let dir = self.dir.join("registry-backups");
        std::fs::create_dir_all(&dir)?;
        let safe: String = app.chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_')).take(60).collect();
        let path = dir.join(format!("{} {id}.reg", safe.trim()).trim_start().to_string());
        let mut bytes = vec![0xff, 0xfe];
        bytes.extend(crate::job::reg_file(keys).encode_utf16().flat_map(u16::to_le_bytes));
        write_whole(&path, &bytes)?;
        Ok(path)
    }
}

/// The new file is complete before it takes the old one's place.
fn write_whole(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// A new id for a limit or a removal.
pub fn new_id() -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    crate::job::sha256(format!("{t} {} {}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)).as_bytes())[..16].to_string()
}

pub fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Now as Windows counts it.
pub fn now_filetime() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64 / 100 + 116_444_736_000_000_000)
}

/// "18:30", "6:05": hours and minutes, or nothing.
pub fn clock(text: &str) -> Option<(u32, u32)> {
    let t: String = text.trim().chars().map(|c| match c {
        '٠'..='٩' => char::from(b'0' + (c as u32 - '٠' as u32) as u8),
        c => c,
    }).collect();
    let (h, m) = t.split_once(':')?;
    let two = |s: &str| (1..=2).contains(&s.len()).then(|| s.parse::<u32>().ok()).flatten().filter(|_| s.bytes().all(|b| b.is_ascii_digit()));
    let (h, m) = (two(h)?, two(m)?);
    (h < 24 && m < 60).then_some((h, m))
}

/// How many seconds from `now` (hours, minutes, seconds on the PC's clock) to the next time it shows `at`.
pub fn seconds_until(at: (u32, u32), now: (u32, u32, u32)) -> i64 {
    let (a, n) = (i64::from(at.0 * 3600 + at.1 * 60), i64::from(now.0 * 3600 + now.1 * 60 + now.2));
    if a > n { a - n } else { a - n + 86_400 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    fn off() -> Limit {
        let run = KeyRef::new(Hive::User, View::Native, r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run");
        Limit {
            id: "0123456789abcdef".into(),
            app_id: "a".into(),
            app_name: "App".into(),
            folder: r"C:\Program Files\App".into(),
            since: 1,
            kind: LimitKind::Off { denied: s(&[r"C:\Program Files\App\a.exe"]), switched: Switched { startup: vec![(run, "App".into(), None)], services: vec![("svc".into(), 2)], tasks: s(&[r"\App up"]) } },
            left_out: s(&[r"C:\Program Files\App\unins000.exe"]),
            trial: None,
        }
    }

    #[test]
    fn turning_on_again_brings_back_exactly_what_was() {
        let l = off();
        assert_eq!(l.apply(7).len(), 4);
        let undo = l.undo();
        assert!(undo.contains(&Op::Deny { exe: r"C:\Program Files\App\a.exe".into(), on: false }));
        assert!(undo.contains(&Op::Service { name: "svc".into(), start: 2 }), "automatic again, not by hand");
        assert!(undo.iter().any(|o| matches!(o, Op::Startup { value: None, .. })), "no switch was there before");
        assert!(crate::trial::sound(&l.apply(7), &undo), "each step has its way back beside it");
        for op in l.apply(7).iter().chain(&undo) {
            assert_eq!(crate::job::check(op, &crate::guard::tests::roots(), false), Ok(()), "{op:?}");
        }
    }

    #[test]
    fn things_that_were_off_before_stay_off_after() {
        let svc = |start| Link { item: Item::Service(Service { name: format!("s{start}"), title: String::new(), image: String::new(), start, driver: false }), sure: Sure::Certain, why: Why::RunsFromFolder, size: None };
        let task = |enabled| Link { item: Item::Task(Task { path: format!(r"\t{enabled}"), program: String::new(), enabled }), sure: Sure::Certain, why: Why::RunsFromFolder, size: None };
        let got = Switched::of(&[svc(2), svc(4), task(true), task(false)], &|_, _| None);
        assert_eq!(got.services, vec![("s2".to_string(), 2)]);
        assert_eq!(got.tasks, vec![r"\ttrue".to_string()]);
    }

    #[test]
    fn a_limit_is_what_windows_holds() {
        let l = off();
        let a = s(&[r"C:\Program Files\App\a.exe"]);
        assert_eq!(l.now(&a, &a, 5), Now::Active);
        assert_eq!(l.now(&[], &a, 5), Now::Ended);
        assert_eq!(l.now(&a, &s(&[r"C:\Program Files\App\a.exe", r"C:\Program Files\App\unins000.exe"]), 5), Now::Active, "its uninstaller was left out on purpose");
        assert_eq!(l.now(&[], &l.left_out, 5), Now::Ended, "only the uninstaller is there");
        let two = s(&[r"C:\Program Files\App\a.exe", r"C:\Program Files\App\new.exe"]);
        assert_eq!(l.now(&a, &two, 5), Now::Review { new: s(&[r"C:\Program Files\App\new.exe"]) });
        let moved = s(&[r"C:\Program Files\App\v2\a.exe"]);
        assert_eq!(l.now(&[], &moved, 5), Now::Review { new: moved.clone() }, "updated into another folder");
        assert_eq!(l.now(&[], &[], 5), Now::Ended, "the app is gone");
        let timed = Limit { kind: LimitKind::Offline { programs: a.clone(), until: Some(10) }, ..l };
        assert_eq!(timed.now(&a, &a, 9), Now::Active);
        assert_eq!(timed.now(&a, &a, 10), Now::Ended);
    }

    #[test]
    fn notes_come_back_and_a_damaged_file_is_not_written_over() {
        let dir = std::env::temp_dir().join(format!("qamra-apps-{}", new_id()));
        let st = Store::new(&dir);
        assert_eq!(st.read().unwrap(), Notes::default());
        st.change(|n| n.limits.push(off())).unwrap();
        assert_eq!(st.read().unwrap().limits, vec![off()]);
        std::fs::write(dir.join("apps.json"), b"{").unwrap();
        assert!(st.change(|n| n.limits.clear()).is_err());
        assert_eq!(std::fs::read(dir.join("apps.json")).unwrap(), b"{");
        let p = st.back_up("0123456789abcdef", r"A/..\b:App", &[]).unwrap();
        assert_eq!(p.file_name().unwrap().to_str().unwrap(), "AbApp 0123456789abcdef.reg");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_question_is_open_until_its_moment_and_old_notes_have_none() {
        let l = Limit { trial: Some(Trial { id: "0123456789abcdef".into(), by: 10 }), ..off() };
        assert!(l.on_trial(9).is_some());
        assert!(l.on_trial(10).is_none());
        let mut v = serde_json::to_value(off()).unwrap();
        v.as_object_mut().unwrap().remove("trial");
        assert_eq!(serde_json::from_value::<Limit>(v).unwrap(), off());
    }

    #[test]
    fn times_of_the_day() {
        assert_eq!(clock(" 18:30 "), Some((18, 30)));
        assert_eq!(clock("٦:٠٥"), Some((6, 5)));
        for bad in ["", "18", "24:00", "7:60", "-1:00", "1:2:3", "+1:00"] {
            assert_eq!(clock(bad), None, "{bad}");
        }
        assert_eq!(seconds_until((18, 0), (17, 59, 30)), 30);
        assert_eq!(seconds_until((6, 0), (18, 0, 0)), 12 * 3600, "tomorrow");
        assert_eq!(seconds_until((6, 0), (6, 0, 0)), 86_400);
    }

    #[test]
    fn ids_differ_and_are_valid() {
        let (a, b) = (new_id(), new_id());
        assert_ne!(a, b);
        assert!(crate::job::valid_id(&a));
    }
}
