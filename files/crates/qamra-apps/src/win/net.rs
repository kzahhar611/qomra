//! The tasks of Windows that take a change back when nobody confirms it (`trial`).

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND};
use windows::Win32::System::TaskScheduler::{ITaskFolder, TASK_CREATE_OR_UPDATE, TASK_LOGON_INTERACTIVE_TOKEN, TASK_LOGON_SERVICE_ACCOUNT};
use windows::Win32::System::Variant::VARIANT;
use windows::core::BSTR;

use super::look;
use crate::job::Op;
use crate::model::{Hive, KeyRef, View};
use crate::record::Value;
use crate::trial::{self, Level};

/// Where nets may be: the user may be kept out of the first one when an administrator made it.
const PLACES: [&str; 2] = [r"\Qomra", "\\"];
/// Windows and administrators may do anything with the task; everybody else may look at it. Nobody else may change, run or delete it.
const LOOK_ONLY: &str = "D:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;FR;;;AU)";

fn folder(path: &str, make: bool) -> windows::core::Result<ITaskFolder> {
    let s = look::task_service()?;
    unsafe {
        match s.GetFolder(&BSTR::from(path)) {
            Err(_) if make && path != "\\" => s.GetFolder(&BSTR::from("\\"))?.CreateFolder(&BSTR::from(&path[1..]), &VARIANT::default()),
            r => r,
        }
    }
}

fn missing(e: &windows::core::Error) -> bool {
    [ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND].iter().any(|k| e.code() == k.to_hresult())
}

fn delayed(service: &str) -> bool {
    let v = super::reg::values(&KeyRef::new(Hive::Machine, View::Native, format!(r"SYSTEM\CurrentControlSet\Services\{service}")));
    matches!(v.get("delayedautostart"), Some(Value::Number(1)))
}

/// Whether every one of these steps can be put in a net.
pub fn possible(back: &[Op]) -> bool {
    back.iter().all(|o| trial::command(o, &delayed).is_some())
}

/// Registers the net, or moves it to another moment. All of it or an error.
pub fn set(id: &str, level: Level, back: &[Op], at: i64) -> anyhow::Result<()> {
    if back.is_empty() {
        return Ok(());
    }
    let mut last = anyhow::anyhow!("no place for the task");
    for place in PLACES {
        let dir = if place == "\\" { place.to_string() } else { format!("{place}\\") };
        let tasks = trial::net(id, level, back, at, &super::admin::system32(), &dir, &delayed).ok_or_else(|| anyhow::anyhow!("a step cannot be put in a task"))?;
        let made = (|| -> windows::core::Result<()> {
            let f = folder(place, true)?;
            let e = VARIANT::default();
            for (name, xml) in &tasks {
                let (logon, rights) = match level {
                    Level::User => (TASK_LOGON_INTERACTIVE_TOKEN, VARIANT::default()),
                    Level::System => (TASK_LOGON_SERVICE_ACCOUNT, VARIANT::from(LOOK_ONLY)),
                };
                unsafe { f.RegisterTask(&BSTR::from(name.as_str()), &BSTR::from(xml.as_str()), TASK_CREATE_OR_UPDATE.0, &e, &e, logon, &rights)? };
            }
            Ok(())
        })();
        match made {
            Ok(()) => return Ok(()),
            Err(e) => last = e.into(),
        }
    }
    Err(last)
}

/// Takes the net away; whether none of it is left. `steps`: at most how many it has.
pub fn drop_net(id: &str, level: Level, steps: usize) -> bool {
    for place in PLACES {
        if let Ok(f) = folder(place, false) {
            for n in 0..trial::net_size(steps) {
                let _ = unsafe { f.DeleteTask(&BSTR::from(trial::net_name(id, level, n)), 0) };
            }
        }
    }
    gone(id, level, steps)
}

/// Only what Windows says is not there counts as gone: a task that cannot be read is there.
pub fn gone(id: &str, level: Level, steps: usize) -> bool {
    PLACES.iter().all(|place| match folder(place, false) {
        Ok(f) => (0..trial::net_size(steps)).all(|n| unsafe { f.GetTask(&BSTR::from(trial::net_name(id, level, n))) }.is_err_and(|e| missing(&e))),
        Err(e) => missing(&e),
    })
}

/// Whether the net stands with this moment in it: the elevated copy moves it there when its steps are done.
pub fn stands_at_or_before(id: &str, level: Level, at: i64) -> bool {
    PLACES.iter().any(|place| {
        let Ok(t) = folder(place, false).and_then(|f| unsafe { f.GetTask(&BSTR::from(trial::net_name(id, level, 0))) }) else { return false };
        let Ok(xml) = (unsafe { t.Xml() }) else { return false };
        let xml = xml.to_string();
        // (moments of one form, in UTC: they sort as text)
        xml.split_once("<StartBoundary>").and_then(|(_, r)| r.split_once('<')).is_some_and(|(m, _)| m <= crate::job::utc(at).as_str())
    })
}
