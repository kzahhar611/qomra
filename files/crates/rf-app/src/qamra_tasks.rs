//! Opens the task manager, a program of its own beside this one.
//!
//! `QAMRA_TASK_MANAGER` and `QAMRA_TASK_MANAGER_ARGS` name another one and its arguments, separated by spaces (tests). A second start brings the
//! window that is already open to the front: the task manager keeps one instance itself.

use std::path::PathBuf;

/// The row's text in the interface's language.
pub fn label() -> &'static str {
    match crate::i18n::active().code() {
        "ar" => "مدير المهام",
        "tr" => "Görev Yöneticisi",
        _ => "Task manager",
    }
}

/// The task manager's program: the one named in the environment, or the one beside this program. The setup's check of the PC asks here
/// too: it looked at the environment alone once, and told everyone with an installed copy that the task manager was missing.
pub fn program() -> Option<PathBuf> {
    let named = std::env::var_os("QAMRA_TASK_MANAGER").filter(|v| !v.is_empty()).map(PathBuf::from);
    find(named, std::env::current_exe().ok())
}

fn find(named: Option<PathBuf>, this_program: Option<PathBuf>) -> Option<PathBuf> {
    named.or_else(|| Some(this_program?.with_file_name("argus.exe"))).filter(|p| p.is_file())
}

/// Runs its `--qomra-setup` with these words and waits for it, also while Windows asks for an approval: not for the interface thread.
/// With no words it changes nothing and says what is on.
pub fn set_up(words: &[String]) -> Option<(rf_core::qamra::setup::Parts, bool)> {
    let code = std::process::Command::new(program()?).arg("--qomra-setup").args(words).status().map_err(|e| log::warn!("qamra: the task manager's setup did not start: {e}")).ok()?.code()?;
    let answer = rf_core::qamra::setup::answer(code);
    if answer.is_none() {
        log::warn!("qamra: the task manager's setup ended with {code}");
    }
    answer
}

/// Starts [`program`], or Windows' Task Manager when there is none or it does not start.
pub fn open() {
    let Some(program) = program() else {
        log::warn!("qamra: the task manager is not there, opening Windows' Task Manager");
        return crate::dock::actions::open_task_manager_using(false);
    };
    let args = std::env::var("QAMRA_TASK_MANAGER_ARGS").unwrap_or_default();
    let mut start = std::process::Command::new(&program);
    start.args(args.split_whitespace());
    // (where it finds the colours of the theme in use)
    if let Some(dir) = crate::settings::app_dir() {
        start.env("QAMRA_THEME_FILE", dir.join(qamra_look::shared::FILE));
    }
    if let Err(e) = start.spawn() {
        log::warn!("qamra: cannot start {}: {e}", program.display());
        crate::dock::actions::open_task_manager_using(false);
    }
}

#[cfg(test)]
mod tests {
    use super::find;

    #[test]
    fn an_installed_copy_finds_the_task_manager_beside_it() {
        let dir = std::env::temp_dir().join(format!("qamra-tasks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (me, beside, named) = (dir.join("rustyfiles.exe"), dir.join("argus.exe"), dir.join("another.exe"));
        assert_eq!(find(None, Some(me.clone())), None, "not there");
        std::fs::write(&beside, "").unwrap();
        assert_eq!(find(None, Some(me.clone())), Some(beside.clone()), "with nothing in the environment");
        assert_eq!(find(Some(named.clone()), Some(me.clone())), None, "a named one that is gone is not replaced in a test");
        std::fs::write(&named, "").unwrap();
        assert_eq!(find(Some(named.clone()), Some(me)), Some(named));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
