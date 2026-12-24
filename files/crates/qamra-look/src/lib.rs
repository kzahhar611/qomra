//! Icon packs and company themes (M15, SC-91 and SC-07).
//!
//! * [`color`]: colours, contrast, and the fix that makes a colour readable.
//! * [`describe`]: colour codes and names in a pasted text or a document.
//! * [`document`]: the colours of a Word or PowerPoint document.
//! * [`logo`]: the colours of a logo, from its pixels.
//! * [`theme`]: a light and a dark theme from a company's colours, in the format the files window reads (`theme.toml`).
//! * [`pack`]: the icon packs that ship with the app, and the business pack in a company's colours.
//! * [`file`]: a company theme as one file, for other PCs: names, colours and a picture, no code.
//! * [`choice`]: what is in use, and the way back to the original.
//! * [`shared`]: the theme in use, for the task manager.
//!
//! Everything here works without the network: a logo and a document never leave the PC (BRL-26).

pub mod choice;
pub mod color;
pub mod describe;
pub mod document;
pub mod file;
pub mod logo;
pub mod pack;
pub mod shared;
pub mod theme;
