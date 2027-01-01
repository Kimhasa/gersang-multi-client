//! What a piece of work is given, and what it comes to.

use std::path::Path;

use gmc_game::{GamePath, Server, Version};

use crate::client::{Client, Slot};
use crate::reason::Reason;

/// What nearly every piece of work needs.
#[derive(Clone, Copy, Debug)]
pub struct Job<'a> {
    pub server: &'a Server,
    /// Every client that has a folder, not only those the work is for: who shares files with
    /// whom is worked out from them.
    pub clients: &'a [Client],
    /// A folder of the app's own, outside of the game's. What was applied to a client is
    /// written down there, to notice later that the server has replaced a patch. Nothing
    /// depends on it: what is lost is found out anew.
    pub records: &'a Path,
}

/// How far a patch is to go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Until {
    /// Everything is fetched, checked and laid ready in the folders of the clients, and no
    /// file of the game is changed. The game may run meanwhile. Asking for the same patch
    /// again goes on from there.
    Ready,
    Applied,
}

/// What a piece of work came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub end: End,
    /// The version the clients were to be brought to, once that was known.
    pub target: Option<Version>,
    /// What became of each client the work was for, in the order of their slots.
    pub clients: Vec<ClientOutcome>,
}

/// How a piece of work ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    /// All of it was done, for every client it was for.
    Done,
    /// It stopped because it was asked to. Asking for the same again goes on from there.
    Paused,
    /// Nothing was begun.
    Refused(Reason),
    /// It was not done for all of the clients. For more than one reason, the first is here;
    /// each client has its own.
    Failed(Reason),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientOutcome {
    pub slot: Slot,
    pub result: Result<Done, Reason>,
    /// What the folder is like now, as far as the files of the game in it go.
    pub folder: FolderState,
    /// Things that went another way than usual and hold nothing up.
    pub notes: Vec<Note>,
}

/// What was done for a client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Done {
    /// It is of this version now.
    Patched(Version),
    /// It was of this version already.
    UpToDate(Version),
    /// The patch to this version lies ready in its folder.
    Ready(Version),
    /// So many of its files were mended.
    Mended(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderState {
    /// No file of the game was changed.
    Unchanged,
    /// Files were changed and put back: it is as it was.
    Restored,
    /// The new files are in place.
    Changed,
    /// Files were changed and could not all be put back. [`crate::settle`] tries again. An
    /// install that is not finished is like this too, and [`crate::install`] goes on with it.
    HalfChanged,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Note {
    /// What the patch leaves behind could not all be removed. The next start tries again.
    NotTidied,
    /// The patch brought a folder that is not known, which was made as the client's own.
    NewFolder(GamePath),
    /// The files of this linked client came from the main one and could not be held against
    /// the server.
    NotCompared,
    /// This file of the user's own was replaced by the patch. The old one is kept.
    Kept(GamePath),
    /// This file was there before and could not be put back with the others: something took it
    /// away.
    Gone(GamePath),
}

impl Run {
    /// A piece of work that was not begun.
    pub(crate) fn refused(reason: Reason) -> Run {
        Run { end: End::Refused(reason), target: None, clients: Vec::new() }
    }

    pub fn client(&self, slot: Slot) -> Option<&ClientOutcome> {
        self.clients.iter().find(|client| client.slot == slot)
    }
}
