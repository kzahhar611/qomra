//! An idea, a problem or a question sent to Qomra's makers (SC-97), without the network and without the screen: both are the app's.
//!
//! * [`request`]: what was written, checked, and as the server takes it; one key for each written request.
//! * [`answer`]: the server's answers, read as untrusted input.
//! * [`pc`]: the one line about the PC, which the user sees before it is sent.
//!
//! Nothing here writes a log: the texts are the user's.

pub mod answer;
pub mod pc;
pub mod request;

pub use answer::{Answer, Status, Trouble};
pub use pc::Pc;
pub use request::{Draft, Kind, Outbox, Refusal};
