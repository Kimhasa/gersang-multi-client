//! What the app asks of Windows itself. Everything here goes by what Windows offers any
//! program: the list of processes, the windows on the screen, hotkeys, the area the mouse may
//! move in. Nothing opens the game's process, reads its memory or puts anything into it.
#![cfg(windows)]

pub mod clipboard;
pub mod game;
pub mod hotkeys;
pub mod mouse;
pub mod programs;
pub mod rights;
pub mod secret;
pub mod shell;
pub mod startup;
pub mod toast;
pub mod windows_of;

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

/// `text` for a call into Windows: its units and the zero that ends them.
fn to_wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

/// What a debug build is given for a test, by its name in the environment, in place of what is
/// on this PC or on the net. A release takes nothing of that.
pub fn given(name: &str) -> Option<String> {
    if cfg!(debug_assertions) { std::env::var(name).ok() } else { None }
}
