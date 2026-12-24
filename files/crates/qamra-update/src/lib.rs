//! The update notice (SC-93), without the network and without the screen: both are the app's.
//!
//! * [`release`]: GitHub's answer read as untrusted input, the newest release that can be installed, its notes in two languages.
//! * [`file`]: the fingerprint published beside the program, and the file that must match it.
//! * [`memory`]: when to look again, and what the user put off or skipped.

pub mod file;
pub mod memory;
pub mod release;
pub mod version;

pub use memory::Memory;
pub use release::{Release, newest};
