//! Turning an app off is a trial first (SEC-13): unless the user says "keep it off" in time, everything goes back as it was.
//!
//! Who takes it back:
//! 1. The page, when its countdown ends.
//! 2. The elevated copy that did the administrator's part. It stays until the answer, so neither answer needs a second prompt, and it
//!    does not need the page: with Qomra closed it takes its part back by itself.
//! 3. A task of Windows ("the net"), registered before the first change: for a PC that restarts, or a Qomra that is killed. It
//!    runs Windows' own tools from System32 with fixed arguments, never anything of Qomra's, and deletes itself.
//!
//! The administrator's net can be read but not changed, run or deleted by other programs: only the elevated copy cancels it, and all
//! it takes from outside is one word, "keep" or "undo", about the limit it has just set. The user's own part has a net of its own,
//! which runs with the user's rights.

use serde::{Deserialize, Serialize};

use crate::job::{self, Op};
use crate::model::{Hive, View};

/// How long the user has to say that everything still works.
pub const CONFIRM_SECS: i64 = 60;
/// How much longer the elevated copy waits than the page, so an answer in the last second still counts.
pub const HELPER_MORE: i64 = 5;
/// When the net runs, counted from the change: after both of the others had their turn.
pub const NET_SECS: i64 = CONFIRM_SECS + 20;
/// When the net runs while the change is still being made (Windows' question may be open).
pub const SETUP_SECS: i64 = 600;
/// Windows allows 32 actions in one task; the last one deletes the task.
const PER_TASK: usize = 31;
/// A longer command line may not fit.
const LONGEST: usize = 8000;

/// A change that waits for "keep it off".
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trial {
    pub id: String,
    /// Without an answer by then, it is undone.
    pub by: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Keep,
    Undo,
}

impl Answer {
    pub fn file(self, id: &str) -> String {
        format!("answer-{id}.{}", if self == Self::Keep { "keep" } else { "undo" })
    }
}

/// What the elevated copy does next. Both answers at once, or none in time: undo.
pub fn decide(keep: bool, undo: bool, waited: i64) -> Option<Answer> {
    if undo || (!keep && waited >= CONFIRM_SECS + HELPER_MORE) {
        Some(Answer::Undo)
    } else {
        keep.then_some(Answer::Keep)
    }
}

/// Whose rights a net runs with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    User,
    System,
}

/// Who may change a program's file and the folders above it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    /// Administrators and Windows only.
    Closed,
    /// The user may change the file's rights without the administrator.
    Mine,
    /// Others may swap it: nothing with administrator rights may come back to this path later.
    Open,
}

/// Whether `back` is what takes `op` back, and nothing else.
pub fn undoes(back: &Op, op: &Op) -> bool {
    match (back, op) {
        (Op::Deny { exe: a, on: false }, Op::Deny { exe: b, on: true }) => a == b,
        (Op::Startup { key: a, name: n, .. }, Op::Startup { key: b, name: m, .. }) => a == b && n == m,
        (Op::Service { name: a, .. }, Op::Service { name: b, start: 4 }) => a == b,
        (Op::Task { path: a, enabled: true }, Op::Task { path: b, enabled: false }) => a == b,
        _ => false,
    }
}

/// Every change has its way back, one to one, and there is nothing beside them.
pub fn sound(ops: &[Op], back: &[Op]) -> bool {
    !ops.is_empty() && ops.len() == back.len() && ops.iter().zip(back).all(|(o, b)| undoes(b, o))
}

/// Text that stands for itself between quotes, in a command line and in a task (which fills in `%x%` and `$(x)`).
fn plain(s: &str) -> bool {
    !s.is_empty() && !s.ends_with('\\') && !s.contains(['"', '%', '\u{fffe}', '\u{ffff}']) && !s.contains("$(") && !s.chars().any(char::is_control)
}

/// One step back as a command of Windows' own: (program in System32, arguments). `None`: it cannot be written safely.
/// `delayed`: whether an automatic service starts some time after Windows does.
pub fn command(back: &Op, delayed: &dyn Fn(&str) -> bool) -> Option<(&'static str, String)> {
    let (tool, args) = match back {
        // (*S-1-1-0: Everyone, in every language of Windows)
        Op::Deny { exe, on: false } if plain(exe) => ("icacls.exe", format!("\"{exe}\" /remove:d *S-1-1-0 /Q")),
        Op::Startup { key, name, value } if plain(name) && plain(&key.path) => {
            let hive = if key.hive == Hive::User { "HKCU" } else { "HKLM" };
            let view = if key.view == View::Wow32 { "32" } else { "64" };
            let at = format!("\"{hive}\\{}\" /v \"{name}\"", key.path);
            ("reg.exe", match value {
                Some(v) => format!("add {at} /t REG_BINARY /d {} /f /reg:{view}", v.iter().map(|b| format!("{b:02x}")).collect::<String>()),
                None => format!("delete {at} /f /reg:{view}"),
            })
        }
        Op::Service { name, start } if plain(name) => {
            let start = match start {
                2 if delayed(name) => "delayed-auto",
                2 => "auto",
                3 => "demand",
                4 => "disabled",
                _ => return None,
            };
            ("sc.exe", format!("config \"{name}\" start= {start}"))
        }
        Op::Task { path, enabled: true } if plain(path) => ("schtasks.exe", format!("/Change /TN \"{path}\" /ENABLE")),
        _ => return None,
    };
    (args.len() <= LONGEST).then_some((tool, args))
}

/// A net's tasks are named after the change: "Undo <id> u0", "Undo <id> s0"...
pub fn net_name(id: &str, level: Level, n: usize) -> String {
    format!("Undo {id} {}{n}", if level == Level::User { 'u' } else { 's' })
}

/// How many tasks a net of so many steps has.
pub fn net_size(steps: usize) -> usize {
    steps.div_ceil(PER_TASK)
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The tasks that take `back` at `at` (or when the PC next runs), as (name, definition). `dir` is the task folder they will be in,
/// ending with a backslash.
pub fn net(id: &str, level: Level, back: &[Op], at: i64, system32: &str, dir: &str, delayed: &dyn Fn(&str) -> bool) -> Option<Vec<(String, String)>> {
    if !job::valid_id(id) || !plain(system32) {
        return None;
    }
    let steps: Vec<(&str, String)> = back.iter().map(|o| command(o, delayed)).collect::<Option<_>>()?;
    let (start, end) = (job::utc(at), job::utc(at + 366 * 86_400));
    Some(steps.chunks(PER_TASK).enumerate().map(|(n, some)| {
        let name = net_name(id, level, n);
        let itself = ("schtasks.exe", format!("/Delete /TN \"{dir}{name}\" /F"));
        let run: String = some.iter().chain([&itself]).map(|(tool, args)| format!("<Exec><Command>{}\\{tool}</Command><Arguments>{}</Arguments></Exec>", xml(system32), xml(args))).collect();
        let (boot, who) = match level {
            // (a task that starts with the PC is the administrator's to make; the user's own runs once the user is signed in again)
            Level::User => (String::new(), "<LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel>"),
            Level::System => (format!("<BootTrigger><EndBoundary>{end}</EndBoundary><Enabled>true</Enabled></BootTrigger>"), "<UserId>S-1-5-18</UserId><RunLevel>HighestAvailable</RunLevel>"),
        };
        (name, format!(
            r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Author>Qomra</Author><Description>Turns an app back on, because nobody confirmed in Qomra that everything still works.</Description></RegistrationInfo>
  <Triggers>{boot}<TimeTrigger><StartBoundary>{start}</StartBoundary><EndBoundary>{end}</EndBoundary><Enabled>true</Enabled></TimeTrigger></Triggers>
  <Principals><Principal id="Author">{who}</Principal></Principals>
  <Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><StartWhenAvailable>true</StartWhenAvailable><ExecutionTimeLimit>PT5M</ExecutionTimeLimit><DeleteExpiredTaskAfter>P1D</DeleteExpiredTaskAfter></Settings>
  <Actions Context="Author">{run}</Actions>
</Task>"#
        ))
    }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::KeyRef;

    const ID: &str = "0123456789abcdef";
    const SYS: &str = r"C:\Windows\System32";

    fn deny(p: &str, on: bool) -> Op {
        Op::Deny { exe: p.into(), on }
    }

    fn cmd(o: &Op) -> Option<(&'static str, String)> {
        command(o, &|s| s == "late")
    }

    #[test]
    fn no_answer_in_time_is_undo() {
        let end = CONFIRM_SECS + HELPER_MORE;
        assert_eq!(decide(false, false, 0), None);
        assert_eq!(decide(false, false, end - 1), None);
        assert_eq!(decide(false, false, end), Some(Answer::Undo));
        assert_eq!(decide(true, false, 1), Some(Answer::Keep));
        assert_eq!(decide(true, false, end), Some(Answer::Keep), "said in the last second");
        assert_eq!(decide(false, true, 1), Some(Answer::Undo));
        assert_eq!(decide(true, true, 1), Some(Answer::Undo), "both: the safe one");
        const { assert!(NET_SECS > CONFIRM_SECS + HELPER_MORE && SETUP_SECS > NET_SECS) }
    }

    #[test]
    fn only_the_exact_way_back_is_taken() {
        let key = KeyRef::new(Hive::User, View::Native, "K");
        let ops = [deny("a", true), Op::Service { name: "s".into(), start: 4 }, Op::Task { path: "t".into(), enabled: false }, Op::Startup { key: key.clone(), name: "n".into(), value: Some(vec![3; 12]) }];
        let back = [deny("a", false), Op::Service { name: "s".into(), start: 2 }, Op::Task { path: "t".into(), enabled: true }, Op::Startup { key, name: "n".into(), value: None }];
        assert!(sound(&ops, &back));
        assert!(!sound(&ops, &back[..3]));
        assert!(!sound(&[], &[]));
        for (i, other) in [(0, deny("b", false)), (0, deny("a", true)), (1, Op::Service { name: "x".into(), start: 2 }), (2, Op::Task { path: "t".into(), enabled: false }), (3, Op::Unblock { id: ID.into() })] {
            let mut b = back.to_vec();
            b[i] = other;
            assert!(!sound(&ops, &b), "{i}");
        }
        assert!(!undoes(&Op::Service { name: "s".into(), start: 2 }, &Op::Service { name: "s".into(), start: 3 }), "only a switched off service");
    }

    #[test]
    fn steps_back_as_windows_own_commands() {
        assert_eq!(cmd(&deny(r"C:\Program Files\A&B\a.exe", false)), Some(("icacls.exe", r#""C:\Program Files\A&B\a.exe" /remove:d *S-1-1-0 /Q"#.into())));
        assert_eq!(cmd(&Op::Service { name: "late".into(), start: 2 }).unwrap().1, "config \"late\" start= delayed-auto");
        assert_eq!(cmd(&Op::Service { name: "my svc".into(), start: 2 }).unwrap().1, "config \"my svc\" start= auto");
        assert_eq!(cmd(&Op::Task { path: r"\App\Up".into(), enabled: true }), Some(("schtasks.exe", r#"/Change /TN "\App\Up" /ENABLE"#.into())));
        let k = KeyRef::new(Hive::User, View::Native, r"Software\Run");
        assert_eq!(cmd(&Op::Startup { key: k.clone(), name: "App".into(), value: Some(vec![2, 0, 255]) }).unwrap().1, r#"add "HKCU\Software\Run" /v "App" /t REG_BINARY /d 0200ff /f /reg:64"#);
        assert_eq!(cmd(&Op::Startup { key: k, name: "App".into(), value: None }).unwrap().1, r#"delete "HKCU\Software\Run" /v "App" /f /reg:64"#);
    }

    #[test]
    fn nothing_that_could_break_out_of_its_quotes() {
        for p in ["C:\\a\" /grant x", r"C:\%PATH%\a.exe", r"C:\$(Arg0)\a.exe", "C:\\a\n.exe", "", r"C:\a\"] {
            assert_eq!(cmd(&deny(p, false)), None, "{p}");
            assert!(net(ID, Level::System, &[deny(p, false)], 1, SYS, r"\Qomra\", &|_| false).is_none());
        }
        assert_eq!(cmd(&deny(&format!(r"C:\{}.exe", "a".repeat(9000)), false)), None);
        // a net only takes back: it never closes, deletes or blocks
        for o in [deny(r"C:\a.exe", true), Op::Task { path: r"\a".into(), enabled: false }, Op::Unblock { id: ID.into() }, Op::DeleteKey(KeyRef::new(Hive::Machine, View::Native, "x"))] {
            assert_eq!(cmd(&o), None, "{o:?}");
        }
        assert!(net("bad", Level::User, &[deny(r"C:\a.exe", false)], 1, SYS, r"\", &|_| false).is_none());
    }

    #[test]
    fn a_net_deletes_itself_and_starts_with_the_pc() {
        let back: Vec<Op> = (0..70).map(|i| deny(&format!(r"C:\Program Files\A&B\{i}.exe"), false)).collect();
        let s = net(ID, Level::System, &back, 1_798_761_599, SYS, r"\Qomra\", &|_| false).unwrap();
        assert_eq!((s.len(), net_size(70)), (3, 3));
        assert_eq!((net_size(0), net_size(31), net_size(32)), (0, 1, 2));
        for (i, (name, x)) in s.iter().enumerate() {
            assert_eq!(*name, format!("Undo {ID} s{i}"));
            assert!(x.matches("<Exec>").count() <= 32);
            assert!(x.ends_with(&format!("<Arguments>/Delete /TN \"\\Qomra\\{name}\" /F</Arguments></Exec></Actions>\n</Task>")));
            assert!(x.contains("<BootTrigger>") && x.contains("<UserId>S-1-5-18</UserId>") && x.contains("<StartBoundary>2026-12-31T23:59:59Z<"));
            assert!(!x.replace("&amp;", "").contains('&'));
        }
        assert_eq!(s.iter().map(|t| t.1.matches("icacls.exe").count()).sum::<usize>(), 70);
        let u = &net(ID, Level::User, &back[..1], 1, SYS, r"\", &|_| false).unwrap()[0].1;
        assert!(u.contains("LeastPrivilege") && !u.contains("BootTrigger") && !u.contains("S-1-5-18"));
    }
}
