//! A made-up game folder and a server for its patches, to try the app and its engine on.
//!
//! The server is laid out as the game's own is, answers as that one was seen to answer, and
//! goes wrong on demand: connections that break, bytes that change on the way, files that
//! are replaced while they are fetched.

mod game;
mod lists;
mod pack;
mod server;
mod seven;

pub use game::{Files, Game, MARK, contents};
pub use lists::{list, mark, mark_file, notes};
pub use pack::{Raw, TIME, bundle, bundle_with};
pub use server::{Asked, Fault, Stage, bundle_path, install_path, list_path};
pub use seven::install;
