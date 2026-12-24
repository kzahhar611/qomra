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

/// Starts the program named in the environment, or Windows' Task Manager when there is none or it does not start.
pub fn open() {
    let named = std::env::var_os("QAMRA_TASK_MANAGER").filter(|v| !v.is_empty()).map(PathBuf::from);
    let program = named.or_else(|| Some(std::env::current_exe().ok()?.with_file_name("argus.exe")).filter(|p| p.is_file()));
    let Some(program) = program else {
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
