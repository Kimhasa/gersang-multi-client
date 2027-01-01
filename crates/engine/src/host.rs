//! What the engine asks of its caller while it works, and what it tells it.

use std::path::Path;

pub use gmc_game::Running;
use gmc_game::Version;

use crate::client::Slot;
use crate::run::ClientOutcome;

/// The caller of a piece of work. The methods are called from the thread the work was
/// started on and from threads the work starts itself.
pub trait Host: Sync {
    /// Whether the work is to stop. It is asked all the time, and heard within a moment while
    /// files are fetched, copied, read or deleted. While the folders of clients are being
    /// changed it is not: the work then stops once those are done, before the next ones.
    fn stop(&self) -> bool {
        false
    }

    /// The programs that run now. The engine asks right before it changes a folder, and works
    /// out by itself which client each of them belongs to, those included that run from a
    /// folder no client was made of. [`gmc_game::running`] answers this.
    fn running(&self) -> Running;

    fn event(&self, _event: Event) {}

    /// For tests: decides what becomes of the next thing that would change the disk.
    #[doc(hidden)]
    fn fate(&self, _moment: Moment) -> Fate {
        Fate::Go
    }

    /// For tests: how much room there is on the drive of `dir`, of which `free` bytes are free.
    #[doc(hidden)]
    fn room(&self, _dir: &Path, free: u64) -> u64 {
        free
    }
}

/// Something the caller may want to show.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The work goes on to its next part.
    Stage(Stage),
    /// The work got on. Told often: whoever draws it need not draw every one.
    Progress(Progress),
    /// The version the clients are being brought to is known.
    Target(Version),
    /// What became of a client is settled. It comes up again in what the work returns.
    Client(ClientOutcome),
}

/// The parts a piece of work has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// What an earlier run left behind is finished or undone.
    Settle,
    /// The server is asked which patches there are and what is in them.
    Plan,
    /// The server is in the middle of putting up a new patch, and is waited for.
    Wait,
    /// Files that were fetched before are read once more, to use only what is whole.
    Resume,
    Download,
    /// The new files are copied into the folders of the clients, beside the files of the game.
    Place,
    /// The files of this client are changed. Asking to stop is not heard until it is done.
    /// Several of them may begin one right after the other, and are then changed at the same
    /// time: each until [`Event::Client`] tells what became of it.
    Apply(Slot),
    /// The files of the main client are listed, copied and linked, for a client that is made.
    Copy,
    /// The files of this client are read and held against what they should be.
    Check(Slot),
    /// The files of the full install are fetched and unpacked.
    Unpack,
    Delete,
}

/// How far the work is.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Progress {
    /// Bytes of the part the work is at, and how many it has. For a download these are the
    /// bytes that come over the line; what lay on the disk already counts as done.
    pub done: u64,
    pub total: u64,
    /// The same in files of the game.
    pub files: u32,
    pub of_files: u32,
    /// How far all of the work is, from 0 to 1. It never goes back, also where the work has
    /// to be planned anew.
    pub overall: f64,
}

/// A thing that would change the disk, for [`Host::fate`].
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moment<'a> {
    Create(&'a Path),
    Write(&'a Path),
    Flush(&'a Path),
    Move(&'a Path, &'a Path),
    Remove(&'a Path),
    Folder(&'a Path),
    Link(&'a Path),
}

/// What becomes of it.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fate {
    Go,
    /// It fails with this error of Windows.
    Fail(i32),
    /// The app is killed before it happens. Nothing that would change the disk happens in
    /// this piece of work after that.
    Die,
}
