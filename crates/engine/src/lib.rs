//! Patches the clients of the game, makes new ones, checks and mends them.
//!
//! Everything here blocks until it is done, and is run by the app on a thread of its own.
//! The caller is asked and told things meanwhile through [`Host`]: whether to stop, which
//! programs run, how far the work is.
//!
//! Three things hold wherever a folder is changed:
//!
//! - A file of the game is never overwritten or deleted. The old one is moved aside and the
//!   new one, which was checked before, is put in its place. If that fails or is cut off at
//!   any moment, everything goes back.
//! - The version of a folder is changed last. A folder that says it is up to date is.
//! - What a folder is, is read from the disk each time. Nothing is remembered between two
//!   calls, so nothing remembered can be wrong.
//!
//! Before anything else is asked of a folder, [`settle`] has to have been called for it once
//! since the PC was started: a patch that was cut off in it is finished or undone there.
//! Whatever changes a folder does that by itself.

mod adopt;
mod apply;
mod basis;
mod catalog;
mod check;
mod client;
mod delete;
mod disk;
mod fetch;
mod folder;
mod hands;
mod host;
mod install;
mod journal;
mod judge;
mod listing;
mod look;
mod make;
mod meter;
mod mixed;
mod names;
mod needs;
mod ours;
mod patch;
mod places;
mod plan;
mod pool;
mod reason;
mod record;
mod repair;
mod run;
mod settle;
mod space;
mod stock;
#[cfg(test)]
mod testing;
mod text;
mod unpack;
mod usage;

pub use adopt::adopt;
pub use check::{Checked, ClientCheck, Damage, Differs, Mend, check};
pub use client::{Client, Kind, Slot, Way};
pub use delete::{Deleted, delete};
pub use folder::main_of;
pub use host::{Event, Host, Progress, Running, Stage};
#[doc(hidden)]
pub use host::{Fate, Moment};
pub use install::{InstallBegun, InstallNeed, install, install_begun, install_need};
pub use judge::{Drive, Found, Judged, judge};
pub use look::{Hint, Look, State, look};
pub use make::{Room, make, room};
pub use patch::{Need, Origin, Survey, What, fit, patch, survey};
pub use reason::{Broken, InUse, Overlap, Reason, Refusal};
pub use repair::{Blocks, repair};
pub use run::{ClientOutcome, Done, End, FolderState, Job, Note, Run, Until};
pub use settle::{Prepared, Settled, discard, forget_kept, settle};
