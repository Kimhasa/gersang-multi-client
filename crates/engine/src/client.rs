//! The clients, and how their folders are made.

use std::path::{Path, PathBuf};

/// Which client a folder is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Slot {
    /// The folder the game was installed into. The folders of the other clients come from it.
    Main,
    Second,
    Third,
}

impl Slot {
    pub const ALL: [Slot; 3] = [Slot::Main, Slot::Second, Slot::Third];

    /// 0 for the main client, and so on.
    pub const fn index(self) -> usize {
        self as usize
    }

    pub fn from_index(index: usize) -> Option<Slot> {
        Slot::ALL.get(index).copied()
    }
}

/// A client that has a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Client {
    pub slot: Slot,
    pub dir: PathBuf,
}

impl Client {
    pub fn new(slot: Slot, dir: impl AsRef<Path>) -> Client {
        Client { slot, dir: dir.as_ref().to_path_buf() }
    }
}

/// What a client's folder is. It is read from the disk each time and from no setting: a
/// folder can have been made by another program, or have been changed by hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Main,
    /// The folders of game data in it are links to those of the main client. The programs,
    /// the settings and the version are files of its own.
    Linked,
    /// Everything in it is a file of its own.
    Copied,
}

/// How a client is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Way {
    Links,
    Copy,
}

impl Way {
    pub fn kind(self) -> Kind {
        match self {
            Way::Links => Kind::Linked,
            Way::Copy => Kind::Copied,
        }
    }
}
