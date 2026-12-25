//! `argus.exe --qomra-setup [+taskmgr] [-sensors] ...`: what the "Defaults" step of Qomra's setup turns on (`+`) or off (`-`), without a
//! window. The answer is the exit code: 256, plus a bit for each of them that is on afterwards, plus 16 when the user said no to
//! Windows' question. With no words it changes nothing and only answers.
//!
//! Everything that needs an administrator is done by one elevated run of this program, so that Windows asks once. It does nothing for
//! another account than the one that asked: where an administrator's password was typed for a standard user, each part asks by itself.

use std::path::Path;
use std::time::Duration;

use argus_core::{actions, details, process};
use argus_service::{ManageServiceAction, ServiceState, taskmgr, taskmgr::TaskmgrState};

use crate::settings::SettingsStore;

const ARG: &str = "--qomra-setup";
const ELEVATED: &str = "--qomra-setup-elevated";
const ANSWER: i32 = 256;
const TASKMGR: i32 = 1;
const SENSORS: i32 = 2;
const ADMIN: i32 = 4;
const AUTOSTART: i32 = 8;
const DECLINED: i32 = 16;
/// The elevated run belongs to another account.
const OTHER_ACCOUNT: u32 = 5;
/// ERROR_CANCELLED: "No" to Windows' question.
const CANCELLED: u32 = 1223;

/// What is asked for: the bits to turn on and those to turn off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Asked {
    on: i32,
    off: i32,
}

impl Asked {
    fn read(words: &[String]) -> Option<Self> {
        let mut asked = Self::default();
        for word in words {
            let (to, name) = match word.split_at_checked(1)? {
                ("+", name) => (&mut asked.on, name),
                ("-", name) => (&mut asked.off, name),
                _ => return None,
            };
            *to |= match name {
                "taskmgr" => TASKMGR,
                "sensors" => SENSORS,
                "admin" => ADMIN,
                "autostart" => AUTOSTART,
                _ => return None,
            };
        }
        (asked.on & asked.off == 0).then_some(asked)
    }

    fn words(self) -> String {
        let mut words = Vec::new();
        for (bit, name) in [(TASKMGR, "taskmgr"), (SENSORS, "sensors"), (ADMIN, "admin"), (AUTOSTART, "autostart")] {
            if self.on & bit != 0 {
                words.push(format!("+{name}"));
            } else if self.off & bit != 0 {
                words.push(format!("-{name}"));
            }
        }
        words.join(" ")
    }

    /// The part an administrator is needed for. Sensors that are turned off are only no longer read: the driver may serve others.
    fn elevated(self) -> Self {
        Self { on: self.on & (TASKMGR | SENSORS | ADMIN), off: self.off & (TASKMGR | ADMIN) }
    }

    fn is_empty(self) -> bool {
        self.on | self.off == 0
    }
}

pub fn run_mode() -> Option<i32> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let (mode, words) = args.split_first()?;
    let id = argus_app::config::identifier();
    match mode.as_str() {
        ARG => {
            let Some(asked) = Asked::read(words) else { return Some(87) };
            // (a test build sets up nothing, and says so)
            Some(if argus_core::TEST_BUILD { ANSWER } else { apply(id, asked) })
        }
        ELEVATED => {
            let Some((account, words)) = words.split_first() else { return Some(87) };
            let Some(asked) = Asked::read(words) else { return Some(87) };
            if argus_core::TEST_BUILD || !argus_core::privilege::is_elevated() {
                return Some(50);
            }
            if argus_service::portable_cleanup::current_account().ok().as_deref() != Some(account.as_str()) {
                return Some(OTHER_ACCOUNT as i32);
            }
            Some(ANSWER + with_administrator(id, asked).0)
        }
        _ => None,
    }
}

fn apply(id: &str, asked: Asked) -> i32 {
    let product = argus_app::config::product_name();
    let (mut ready, mut declined) = (0, false);
    let elevated = asked.elevated();
    if !elevated.is_empty() {
        (ready, declined) = if argus_core::privilege::is_elevated() { with_administrator(id, elevated) } else { elevate(id, elevated) };
    }
    if asked.on & AUTOSTART != 0 {
        if let Err(error) = crate::autostart::enable_for(id, product) {
            argus_core::diagnostics::warn("setup: start with Windows", error);
        }
    } else if asked.off & AUTOSTART != 0 {
        let _ = crate::autostart::disable(product);
    }
    let sensors = if asked.on & SENSORS != 0 {
        (ready & SENSORS != 0).then_some(true)
    } else {
        (asked.off & SENSORS != 0).then_some(false)
    };
    let Some(settings) = store(id) else { return ANSWER + state(id, product, false) };
    if !asked.is_empty() {
        // (a window that is open keeps its own copy of the settings, and would write it over these)
        close_windows();
        let welcomed = crate::frontend::onboarding_version();
        let saved = settings.update(|s| {
            if let Some(on) = sensors {
                s.kernel_sensors = on;
                s.sensor_setup_pending = false;
            }
            // what the welcome would ask was answered here
            s.onboarding = s.onboarding.max(welcomed);
        });
        if let Err(error) = saved {
            argus_core::diagnostics::warn("setup: settings", format!("kind={:?}", error.kind()));
        }
    }
    ANSWER + state(id, product, settings.get().kernel_sensors) + if declined { DECLINED } else { 0 }
}

fn store(id: &str) -> Option<SettingsStore> {
    let dir = crate::native_runtime::Paths::new(id.to_owned()).app_config_dir().ok()?;
    let store = SettingsStore::load_waiting(dir.join("settings.json"), SettingsStore::read_patience(true));
    (!store.unread()).then_some(store)
}

/// What is on now.
fn state(id: &str, product: &str, sensors: bool) -> i32 {
    let mut on = 0;
    if taskmgr::status().is_ok_and(|s| s.state == TaskmgrState::Enabled) {
        on |= TASKMGR;
    }
    if sensors {
        on |= SENSORS;
    }
    if argus_service::admin::status(id).enabled {
        on |= ADMIN;
    }
    if crate::autostart::enabled(product) {
        on |= AUTOSTART;
    }
    on
}

/// One elevated run of this program for all of it: what is ready, and whether the user said no.
fn elevate(id: &str, asked: Asked) -> (i32, bool) {
    let Ok(account) = argus_service::portable_cleanup::current_account() else { return (0, false) };
    match argus_service::run_self_elevated(&format!("{ELEVATED} {account} {}", asked.words())) {
        Ok(OTHER_ACCOUNT) => with_administrator(id, asked),
        Ok(code) if (ANSWER as u32..ANSWER as u32 + 16).contains(&code) => (code as i32 - ANSWER, false),
        Ok(code) => {
            argus_core::diagnostics::warn("setup: elevated step", argus_core::diagnostics::code(code));
            (0, false)
        }
        Err(code) => {
            argus_core::diagnostics::warn("setup: elevation", argus_core::diagnostics::code(code));
            (0, code == CANCELLED)
        }
    }
}

/// The parts that need an administrator. Run without those rights each asks Windows by itself. A part that fails stops only what
/// needs it.
fn with_administrator(id: &str, asked: Asked) -> (i32, bool) {
    let mut ready = 0;
    if asked.on & (TASKMGR | SENSORS) != 0 {
        let action = argus_service::status().ok().and_then(|s| match s.state {
            ServiceState::NotInstalled => Some(ManageServiceAction::Install),
            ServiceState::Stopped => Some(ManageServiceAction::Start),
            _ => None,
        });
        if let Some(action) = action
            && let Err(issue) = argus_service::manage(action)
        {
            argus_core::diagnostics::warn("setup: service", issue.diagnostic());
        }
    }
    if asked.on & SENSORS != 0 {
        match argus_service::driver::ensure_ready(false) {
            Ok(()) => ready |= SENSORS,
            Err(error) => argus_core::diagnostics::warn("setup: sensors", error.diagnostic()),
        }
    }
    if (asked.on | asked.off) & TASKMGR != 0 {
        let on = asked.on & TASKMGR != 0;
        let already = taskmgr::status().is_ok_and(|s| (s.state == TaskmgrState::Enabled) == on);
        let action = if on { taskmgr::ManageTaskmgrAction::Enable } else { taskmgr::ManageTaskmgrAction::Restore };
        if already || taskmgr::manage(action).inspect_err(|f| argus_core::diagnostics::warn("setup: Task Manager", f.error.diagnostic())).is_ok() {
            ready |= TASKMGR;
        }
    }
    if (asked.on | asked.off) & ADMIN != 0 {
        match argus_service::admin::manage(id, asked.on & ADMIN != 0) {
            Ok(_) => ready |= ADMIN,
            Err(error) => argus_core::diagnostics::warn("setup: administrator", error.diagnostic()),
        }
    }
    (ready, false)
}

/// Ends the windows of this same program.
pub(crate) fn close_windows() {
    let Ok(me) = std::env::current_exe() else { return };
    let me = me.to_string_lossy().to_lowercase();
    let mine = std::process::id();
    let open: Vec<_> = process::find_by(|name| name.eq_ignore_ascii_case("argus.exe"))
        .into_iter()
        .filter(|p| p.pid != mine && details::image_path_of(p.pid).is_some_and(|path| Path::new(&path.to_lowercase()) == Path::new(&me)))
        .map(|p| (p.pid, p.create_time))
        .collect();
    actions::end_and_wait(&open, Duration::from_secs(3));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(words: &str) -> Option<Asked> {
        Asked::read(&words.split_whitespace().map(String::from).collect::<Vec<_>>())
    }

    #[test]
    fn the_words_say_what_goes_on_and_off() {
        assert_eq!(read(""), Some(Asked::default()));
        let asked = read("+taskmgr -sensors +autostart").unwrap();
        assert_eq!(asked, Asked { on: TASKMGR | AUTOSTART, off: SENSORS });
        assert_eq!(asked.words(), "+taskmgr -sensors +autostart");
        for wrong in ["taskmgr", "+", "+everything", "+admin -admin", "/admin"] {
            assert_eq!(read(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn only_what_needs_it_asks_for_an_administrator() {
        assert!(read("+autostart -sensors").unwrap().elevated().is_empty());
        assert_eq!(read("+taskmgr +sensors -admin +autostart").unwrap().elevated().words(), "+taskmgr +sensors -admin");
    }
}
