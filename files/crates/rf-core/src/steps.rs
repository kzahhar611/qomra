//! What Qomra changes in Windows, one line in the log before and after each change (target [`TARGET`], written by every build), and
//! the build for finding out what an antivirus stops: it starts with those switches off and waits between two changes, so that a
//! stop can be told apart by its time. Such a build is made on the build machine alone and never released.

/// The log target of the lines.
pub const TARGET: &str = "qomra::step";

/// Whether this is the build for finding out what an antivirus stops.
pub const DIAGNOSTIC: bool = match option_env!("QOMRA_DIAGNOSTIC") {
    Some(v) => !v.is_empty(),
    None => false,
};

/// Between two changes, in that build.
pub const APART: std::time::Duration = std::time::Duration::from_secs(15);

/// The switches that build starts with off.
const SWITCHES: [&str; 3] = ["catch_explorer_windows", "qomra_task_key", "dock_enabled"];

/// Waits between two changes in that build; nothing in any other. Not for the interface thread.
pub fn apart() {
    if DIAGNOSTIC {
        std::thread::sleep(APART);
    }
}

/// The settings file with [`SWITCHES`] off, or `None` when they are off already. Only the file's own values, never a table's.
pub fn switched_off(settings: &str) -> Option<String> {
    let mut changed = false;
    let mut in_table = false;
    let lines: Vec<String> = settings
        .split('\n')
        .map(|line| {
            in_table |= line.trim_start().starts_with('[');
            match line.split_once('=') {
                Some((name, value)) if !in_table && SWITCHES.contains(&name.trim()) && value.trim() == "true" => {
                    changed = true;
                    format!("{} = false", name.trim())
                }
                _ => line.to_string(),
            }
        })
        .collect();
    changed.then(|| lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_three_switches_go_off() {
        let kept = "catch_explorer_windows = true\ndock_enabled = true\nqomra_task_key = false\nrun_in_background = true\n\n[other]\ndock_enabled = true\n";
        let off = "catch_explorer_windows = false\ndock_enabled = false\nqomra_task_key = false\nrun_in_background = true\n\n[other]\ndock_enabled = true\n";
        assert_eq!(switched_off(kept).as_deref(), Some(off));
        assert_eq!(switched_off(off), None);
        assert_eq!(switched_off(""), None);
    }
}
