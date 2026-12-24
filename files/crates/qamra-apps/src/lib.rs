//! Installed apps: their files, removal, leftovers and per-app limits (M18).
//!
//! Everything that decides is in plain modules that are tested on any system; `win` asks and changes Windows.
pub mod guard;
pub mod job;
pub mod link;
pub mod listing;
pub mod model;
pub mod names;
pub mod pc;
pub mod proxy;
pub mod record;
pub mod store;
pub mod trial;
pub mod winpath;
#[cfg(windows)]
pub mod win;
