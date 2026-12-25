//! A new install starts with the switches off that touch Windows, whatever settings an older one left: the setup's "Defaults" step asks
//! for them. The build for finding out what an antivirus stops (see `rf_core::steps`) does so at its own first start, and says every two
//! seconds how long it ran.

use std::path::Path;

use rf_core::steps::{DIAGNOSTIC, TARGET, switched_off};

/// First thing once the log is there, before any setting is read.
pub fn before_start() {
    if !DIAGNOSTIC {
        return before_setup();
    }
    let version = crate::installer::VERSION;
    let args: Vec<String> = std::env::args().skip(1).filter(|a| a.starts_with("--")).collect();
    log::info!(target: TARGET, "diagnostic build {version} started, process {} {args:?}", std::process::id());
    let Some(dir) = crate::settings::app_dir() else { return };
    let done = dir.join(format!("diagnostic-{version}"));
    if done.exists() {
        return;
    }
    match turn_off(&dir, &format!("settings.before-{version}.toml")).and_then(|how| std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&done, "")).map(|()| how)) {
        Ok(how) => log::info!(target: TARGET, "folders, keys and the Dock: {how}"),
        Err(e) => {
            // (with them on, a stop would say nothing)
            log::error!(target: TARGET, "folders, keys and the Dock could not be turned off, so this build ends here: {e}");
            std::process::exit(1);
        }
    }
}

/// The setup is about to open for the first time: what an older install left on waits for its "Defaults" step. Only in the program
/// itself, not in a helper of it.
fn before_setup() {
    if std::env::args().nth(1).is_some_and(|a| a.starts_with("--") && a != crate::background::START_ARG) || !super::setup::first_time() {
        return;
    }
    let Some(dir) = crate::settings::app_dir() else { return };
    match turn_off(&dir, "settings.before-setup.toml") {
        Ok(how) => log::info!(target: TARGET, "a new install, folders, keys and the Dock: {how}"),
        Err(e) => log::warn!("a new install: folders, keys and the Dock stay as the older one left them: {e}"),
    }
}

/// Turns the switches off in the settings file, after a copy of it under the name `kept`. What was done, for the log.
fn turn_off(dir: &Path, kept: &str) -> std::io::Result<&'static str> {
    let settings = dir.join("settings.toml");
    let text = match std::fs::read_to_string(&settings) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok("off, there are no settings yet"),
        text => text?,
    };
    let Some(off) = switched_off(&text) else { return Ok("off already") };
    // (the copy first: without it nothing is changed)
    std::fs::copy(&settings, dir.join(kept))?;
    std::fs::write(&settings, off)?;
    Ok("turned off, the settings before are kept beside them")
}

/// Once the main process does its work: a line every two seconds, so that the log shows when it was ended.
pub fn keep_time() {
    if !DIAGNOSTIC {
        return;
    }
    let since = std::time::Instant::now();
    let _ = std::thread::Builder::new().name("diagnostic-time".into()).spawn(move || {
        loop {
            log::info!(target: TARGET, "running for {} s", since.elapsed().as_secs());
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_settings_before_are_kept() {
        let dir = std::env::temp_dir().join(format!("qomra-turn-off-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let read = |n: &str| std::fs::read_to_string(dir.join(n)).unwrap();
        assert!(super::turn_off(&dir, "kept.toml").is_ok() && !dir.join("settings.toml").exists(), "nothing to turn off, nothing written");
        std::fs::write(dir.join("settings.toml"), "dock_enabled = true\n").unwrap();
        super::turn_off(&dir, "kept.toml").unwrap();
        assert_eq!((read("settings.toml").as_str(), read("kept.toml").as_str()), ("dock_enabled = false\n", "dock_enabled = true\n"));
        super::turn_off(&dir, "kept.toml").unwrap();
        assert_eq!(read("kept.toml"), "dock_enabled = true\n", "the copy is not written over by a second look");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
