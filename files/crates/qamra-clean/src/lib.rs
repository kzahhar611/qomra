//! Finding what can be cleaned, and what holds a locked file.
//!
//! Every decision (what may be touched, what counts as old, which program may be ended, how Windows' list of work for the next
//! restart is read and written) is plain Rust with tests that run anywhere. Only [`win`] talks to Windows.

pub mod clean;
pub mod large;
pub mod lock;
pub mod paths;
pub mod places;
pub mod restart;
pub mod routine;
pub mod scan;
#[cfg(windows)]
pub mod win;
