//! What touches the PC, behind two traits, so that plans, tools and undo are tested without one.

use std::sync::atomic::AtomicBool;

use serde::{Deserialize, Serialize};

use crate::paths::WinPath;

/// What an item looked like when the user was shown it. A step whose item no longer looks like this is not carried out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    pub dir: bool,
    pub len: u64,
    pub modified: u64,
    pub created: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proc {
    pub pid: u32,
    /// The program's file name (`chrome.exe`).
    pub name: String,
    /// When it started (Windows' own number). A process id is used again after a program ends: the pair is not.
    pub started: u64,
    /// Windows' own, another user's, or Qomra and its parents: never ended.
    pub protected: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartupItem {
    /// Where the entry is, for us only: `run:Name` or `folder:Name.lnk`.
    pub id: String,
    pub name: String,
    pub enabled: bool,
    /// Belongs to the whole PC: switching it off needs an administrator, which this version does not do.
    pub machine: bool,
}

/// The changes. Each one does exactly one thing and never asks or shows anything.
pub trait Ops: Send + Sync {
    /// Where the path really is, with links and short names followed. An error when it is not there.
    fn real(&self, p: &WinPath) -> Result<WinPath, String>;
    fn seen(&self, p: &WinPath) -> Option<Seen>;
    /// To the Recycle Bin, and where it is in it. Fails where Windows would delete for good instead.
    fn recycle(&self, p: &WinPath) -> Result<String, String>;
    fn restore(&self, original: &WinPath, in_bin: &str) -> Result<(), String>;
    /// Moves or renames on one drive. Never replaces.
    fn rename(&self, from: &WinPath, to: &WinPath) -> Result<(), String>;
    fn process(&self, pid: u32) -> Option<Proc>;
    fn end(&self, p: &Proc) -> Result<(), String>;
    fn startup(&self) -> Vec<StartupItem>;
    /// The stored on/off value of an entry (`None`: Windows has none, which means on).
    fn startup_value(&self, id: &str) -> Option<Vec<u8>>;
    fn set_startup_value(&self, id: &str, value: Option<&[u8]>) -> Result<(), String>;
    /// What programs left in the temporary folder and have not touched for a day, with the size of everything in it.
    fn temp_items(&self) -> Vec<(WinPath, Seen, u64)>;
    /// Is this one of the places [`Ops::temp_items`] looks in?
    fn in_temp(&self, p: &WinPath) -> bool;
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Item {
    pub name: String,
    pub path: String,
    pub folder: bool,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Load {
    pub name: String,
    pub pid: u32,
    /// Of the whole processor, 0 to 100.
    pub cpu_percent: f32,
    pub memory_bytes: u64,
    /// The ones the user can do without: not Windows' own.
    pub can_end: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Busy {
    /// How long it was measured for.
    pub seconds: f32,
    pub cpu_percent: f32,
    pub memory_total: u64,
    pub memory_free: u64,
    pub programs: Vec<Load>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Disk {
    pub drive: String,
    pub total: u64,
    pub free: u64,
    pub system: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Copies {
    pub bytes_each: u64,
    pub paths: Vec<String>,
}

/// The reading. Slow calls watch `stop`.
pub trait Reader: Send + Sync {
    fn list(&self, dir: &WinPath, stop: &AtomicBool) -> Result<Vec<Item>, String>;
    /// The folder's own children, biggest first, each with everything in it.
    fn usage(&self, dir: &WinPath, stop: &AtomicBool) -> Result<Vec<Item>, String>;
    fn largest(&self, dir: &WinPath, count: usize, stop: &AtomicBool) -> Result<Vec<Item>, String>;
    fn duplicates(&self, dir: &WinPath, stop: &AtomicBool) -> Result<Vec<Copies>, String>;
    fn busy(&self, stop: &AtomicBool) -> Result<Busy, String>;
    fn disks(&self) -> Vec<Disk>;
    /// Windows' version, processor name and count, uptime in seconds.
    fn system(&self) -> Vec<(&'static str, String)>;
}
