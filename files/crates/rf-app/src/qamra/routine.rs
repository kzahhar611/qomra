//! The routine look: once after the install and every three months, Qomra finds duplicate files and what the user's folder takes, by
//! itself, while nobody uses the PC. It only reads. It moves and deletes nothing, sends nothing, and says something only when there is a
//! reason: a lot of duplicates, or a nearly full drive.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use qamra_clean::routine::{due, read_from, worth_saying};
pub use qamra_clean::routine::{Found, State};
use rf_core::qamra::tr;
use rf_win::diskusage::{DiskScan, Metric};
use rf_win::duplicates::DupScan;

/// Nobody touched the keyboard or the mouse for this long before it starts.
const IDLE: Duration = Duration::from_secs(5 * 60);
/// Back at the PC: it stops, and starts over another time.
const BACK: Duration = Duration::from_secs(5);
/// Another program works harder than this: not now.
const BUSY: f32 = 25.;
/// The smallest file compared, the same as the assistant's.
const MIN_COPY: u64 = 1 << 20;

fn file() -> Option<PathBuf> {
    crate::settings::local_data_dir().map(|d| d.join("qamra").join("routine.json"))
}

pub fn read() -> State {
    file().map_or(State { on: false, last: None }, |f| read_from(&f))
}

fn write(s: &State) -> std::io::Result<()> {
    let f = file().ok_or(std::io::ErrorKind::NotFound)?;
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d)?;
    }
    let new = f.with_extension("new");
    std::fs::write(&new, serde_json::to_vec_pretty(s)?)?;
    std::fs::rename(&new, &f)
}

pub fn set_on(on: bool) -> std::io::Result<()> {
    write(&State { on, ..read() })
}

/// Waits for `take` while the user is away; `None` when they came back.
fn wait<T>(take: impl Fn() -> Option<T>) -> Option<T> {
    loop {
        if let Some(t) = take() {
            return Some(t);
        }
        if rf_win::indexer::idle_for() < BACK {
            return None;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn look(home: &Path) -> Option<Found> {
    // (dropping a scan stops it)
    let scan = DiskScan::start(home.to_path_buf());
    let tree = wait(|| scan.take())?;
    let bytes = tree.weight(0, Metric::OnDisk);
    let copies = DupScan::start(Arc::new(tree), 0, MIN_COPY);
    let out = wait(|| copies.take())?;
    if out.cancelled {
        return None;
    }
    let letter = rf_win::diskusage::drive_letter(home);
    let drive = rf_win::drives::list_drives().into_iter().find(|d| Some(d.letter.to_ascii_uppercase()) == letter.map(|l| l.to_ascii_uppercase()));
    let worth: Vec<u64> = out.groups.iter().map(|g| g.wasted()).filter(|w| *w > 0).collect();
    Some(Found {
        at: qamra_assistant::now_ms(),
        home: bytes,
        groups: worth.len() as u64,
        wasted: worth.iter().sum(),
        free: drive.as_ref().map_or(0, |d| d.free),
        total: drive.as_ref().map_or(0, |d| d.total),
    })
}

/// Not on a battery.
fn mains() -> bool {
    let b = rf_win::sysstatus::power::read();
    !b.present || b.on_ac
}

/// On mains power, nobody at the PC and nothing else at work.
fn quiet() -> bool {
    use qamra_assistant::ops::Reader as _;
    rf_win::indexer::idle_for() >= IDLE
        && mains()
        && qamra_assistant::win::Pc::default().busy(&AtomicBool::new(false)).is_ok_and(|b| b.cpu_percent < BUSY)
}

/// One thread for the whole program, for as long as it runs.
pub(crate) fn init() {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::Relaxed) {
        return;
    }
    let started = std::thread::Builder::new().name("qamra-routine".into()).spawn(|| {
        // (the start of the PC is never the time for it)
        std::thread::sleep(Duration::from_secs(10 * 60));
        loop {
            if !due(&read(), qamra_assistant::now_ms()) {
                std::thread::sleep(Duration::from_secs(60 * 60));
                continue;
            }
            if quiet()
                && let Some(home) = dirs::home_dir()
                && let Some(found) = look(&home)
            {
                // (read again: the switch may have been turned off meanwhile)
                let now = read();
                if !now.on {
                    continue;
                }
                let say = worth_saying(&found);
                match write(&State { last: Some(found), ..now }) {
                    Ok(()) => {
                        if let Some(text) = say {
                            rf_win::tray::notify(tr("قمرة خلّصت الفحص الدوري", "Qomra finished its routine check"), &text);
                        }
                    }
                    Err(e) => {
                        // (it would be due again at once)
                        log::warn!("routine look: not saved, no more in this run: {e}");
                        return;
                    }
                }
            }
            std::thread::sleep(Duration::from_secs(60));
        }
    });
    if let Err(e) = started {
        log::warn!("routine look: {e}");
    }
}
