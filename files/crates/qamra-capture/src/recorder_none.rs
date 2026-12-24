//! The recorder where there is none: starting it says so, so a page needs no other code for these systems.

use std::time::Duration;

use crate::steps::{Session, Store};

pub struct Options {
    pub ignored: Vec<String>,
    pub arabic: bool,
    pub now: u64,
}

/// Cannot be made.
pub enum Recorder {}

impl Recorder {
    pub fn start(_: Store, _: Options, _: Option<Session>) -> anyhow::Result<Recorder> {
        anyhow::bail!("steps are recorded on Windows only")
    }

    pub fn set_bar(&self, _: isize) {
        match *self {}
    }

    pub fn steps(&self) -> usize {
        match *self {}
    }

    pub fn elapsed(&self) -> Duration {
        match *self {}
    }

    pub fn paused(&self) -> bool {
        match *self {}
    }

    pub fn pause(&self, _: bool) {
        match *self {}
    }

    pub fn take_error(&self) -> Option<String> {
        match *self {}
    }

    pub fn finish(self) -> anyhow::Result<Session> {
        match self {}
    }
}
