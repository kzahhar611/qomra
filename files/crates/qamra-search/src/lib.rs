//! Searching in what files say, where Windows keeps no index (SC-20), and the searches the user saved.
//!
//! * [`needle`]: does a line hold the words, with Arabic folded as in every other search, or letter by letter.
//! * [`read`]: the lines of text, Word, Excel, PowerPoint and OpenDocument files, also inside a ZIP, and where each stands.
//! * [`scan`]: many files, on a few threads, with progress and a stop.
//! * [`saved`]: the saved searches.
//!
//! Nothing is kept of what was read but the line that matched, and nothing of it is ever logged.

pub mod needle;
pub mod read;
pub mod saved;
pub mod scan;
mod xml;

pub use needle::Needle;
pub use read::{Hit, Place, Unread};
pub use scan::{Event, scan};
