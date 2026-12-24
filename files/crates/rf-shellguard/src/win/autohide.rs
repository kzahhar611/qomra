//! Explorer's own auto-hide, which the dock turns on while it hides the taskbar (`rf_win::taskbar_autohide` notes the user's own value
//! in the settings folder). When the dock died, nobody else puts that value back. Added for Qomra (OI-14).

use std::path::Path;
use std::time::Duration;

use windows::Win32::Foundation::LPARAM;
use windows::Win32::UI::Shell::{ABM_GETSTATE, ABM_SETSTATE, ABS_ALWAYSONTOP, ABS_AUTOHIDE, APPBARDATA, SHAppBarMessage};

/// The same file as `rf_win::taskbar_autohide::NOTE_FILE`.
const NOTE_FILE: &str = "taskbar-autohide-before";

fn message(msg: u32, lparam: isize) -> usize {
    let mut d = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, lParam: LPARAM(lparam), ..Default::default() };
    // SAFETY: a filled structure of the documented size, alive during the call. The dock is gone, so the taskbar found is Explorer's.
    unsafe { SHAppBarMessage(msg, &mut d) }
}

fn is_on() -> bool {
    message(ABM_GETSTATE, 0) as u32 & ABS_AUTOHIDE != 0
}

/// Puts the noted value back and removes the note. `Ok(false)`: there was no note, so nothing was changed.
pub fn release(dir: &Path) -> Result<bool, String> {
    let note = dir.join(NOTE_FILE);
    let Ok(text) = std::fs::read_to_string(&note) else { return Ok(false) };
    let before = text.trim() == "1";
    for _ in 0..20 {
        if is_on() == before {
            std::fs::remove_file(&note).map_err(|e| e.to_string())?;
            return Ok(true);
        }
        message(ABM_SETSTATE, (if before { ABS_AUTOHIDE } else { 0 } | ABS_ALWAYSONTOP) as isize);
        std::thread::sleep(Duration::from_millis(250));
    }
    Err("Explorer did not take the value".into())
}
