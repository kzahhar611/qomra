//! What only the build for finding out what an antivirus stops does (see `rf_core::steps`): the first start turns the switches off that
//! touch Windows, whatever the kept settings say, and a line every two seconds says how long the program ran.

use rf_core::steps::{DIAGNOSTIC, TARGET, switched_off};

/// First thing once the log is there, before any setting is read.
pub fn before_start() {
    if !DIAGNOSTIC {
        return;
    }
    let version = crate::installer::VERSION;
    let args: Vec<String> = std::env::args().skip(1).filter(|a| a.starts_with("--")).collect();
    log::info!(target: TARGET, "diagnostic build {version} started, process {} {args:?}", std::process::id());
    let Some(dir) = crate::settings::app_dir() else { return };
    let done = dir.join(format!("diagnostic-{version}"));
    if done.exists() {
        return;
    }
    let settings = dir.join("settings.toml");
    let went = match std::fs::read_to_string(&settings) {
        Ok(text) => match switched_off(&text) {
            // (the copy first: without it nothing is changed)
            Some(off) => std::fs::copy(&settings, dir.join(format!("settings.before-{version}.toml"))).and_then(|_| std::fs::write(&settings, off)).map(|()| "turned off, the settings before are kept beside them"),
            None => Ok("off already"),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok("off, there are no settings yet"),
        Err(e) => Err(e),
    };
    match went.and_then(|how| std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&done, "")).map(|()| how)) {
        Ok(how) => log::info!(target: TARGET, "folders, keys and the Dock: {how}"),
        Err(e) => {
            // (with them on, a stop would say nothing)
            log::error!(target: TARGET, "folders, keys and the Dock could not be turned off, so this build ends here: {e}");
            std::process::exit(1);
        }
    }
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
