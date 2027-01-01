//! What is known of the game: its folders, its versions and the server its patches come from.
//!
//! Nothing here changes anything. Reading a folder is a matter of a few files; whatever is
//! asked of the server blocks until it has answered or was given up, and hears within a
//! moment that the caller wants to stop.
//!
//! The files of the server are of one plain kind each. One that is not is refused with
//! [`ServerError::UnknownForm`]: applying the part of a patch that is understood would leave
//! a folder that says it is up to date and is not.

mod error;
mod folder;
mod full;
mod manifest;
mod net;
mod path;
mod running;
mod server;
mod version;
mod zip;

pub use error::ServerError;
pub use folder::{GAME, LAUNCHER, NEXT_LAUNCHER, PATCHER, PROGRAMS, is_game_folder, missing_in};
pub use full::{Block, Install, Packed};
pub use manifest::Manifest;
pub use net::{Each, Patience, Reader, RemoteFile, Stop, wait};
pub use path::{BadPath, GamePath, fold, is_name, is_plain};
pub use running::{Running, running};
pub use server::{BadAddress, Bundle, Latest, Server};
pub use version::{MARK, NoVersion, Version, version_of};
pub use zip::{Directory, DosTime, Entry, Method, Unknown};
