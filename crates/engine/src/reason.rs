//! Why something was not done.

use std::fmt;
use std::io;
use std::path::PathBuf;

use gmc_game::{GamePath, ServerError, Version};

use crate::client::Slot;

/// Why something was not done, in a form the app can put into words and offer a way out of.
///
/// Every reason that calls for another next step is one of its own. The text in some of them
/// is for a log: it is English and names no path of this PC beyond the ones the user chose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    // What the server says.
    /// The server gave no usable answer. Also an unknown form of patch, for which the
    /// official launcher is the way out.
    Server(ServerError),
    /// The server is in the middle of putting up a new patch and did not finish while it was
    /// waited for.
    NotReady,
    /// Files of the patch came damaged however often they were fetched.
    DamagedPatch {
        path: GamePath,
    },
    /// The versions between this one and the newest cannot be shown to be all there. The
    /// server removes old patches after a while, and going on without one of them would leave
    /// a folder that says it is up to date and is not.
    MissingPatches {
        version: Version,
    },
    /// The folder is from before the game was laid out anew. It has to be installed again.
    TooOld {
        version: Version,
    },
    /// The folder is of a version the server does not have yet.
    NewerThanServer {
        version: Version,
        latest: Version,
    },

    // What the folder is like.
    /// There is no such folder. `drive` says that the drive is not there either.
    NoFolder {
        drive: bool,
    },
    /// The folder is no folder of a client. `missing` is what it lacks.
    NotAClient {
        missing: &'static str,
    },
    VersionUnreadable,
    /// The folder is not one the app may use for this client.
    Refused(Refusal),
    /// Something is wrong with the folder that has to be put right first.
    Broken(Broken),
    /// The path is longer than the game can open.
    PathTooLong {
        path: PathBuf,
    },
    /// Windows was told to take `Map` and `map` in this folder for two names.
    CaseSensitive {
        folder: PathBuf,
    },
    /// There is a link where the files of a client have to be its own.
    LinkInside {
        path: GamePath,
    },
    /// Something is there that is neither file, folder nor link. `tag` is the number Windows
    /// has for its kind.
    UnknownKind {
        path: GamePath,
        tag: u32,
    },
    /// A folder is where a file belongs, or a file where a folder does.
    InTheWay {
        path: GamePath,
    },
    /// Two files of the patch are one and the same file in the folder.
    SameFile {
        path: GamePath,
    },

    // What the PC says.
    /// Nothing can be written to the folder with the rights the app has.
    NotWritable {
        code: i32,
    },
    /// The file system of the drive is not one whose moves survive a power cut.
    FileSystem {
        name: String,
    },
    NotEnoughSpace {
        drive: PathBuf,
        needed: u64,
        free: u64,
    },
    /// Something went wrong with a file or a drive. `code` is the error of Windows; 0 where
    /// there is none.
    Disk {
        code: i32,
        what: String,
    },

    // What is in the way at the moment.
    /// The game or one of its programs runs from the folders this would change.
    InUse(InUse),
    /// Another program holds this file open and lets nobody move it.
    Held {
        path: GamePath,
    },
    /// Something took this file away while a patch was put in place, a virus scanner most
    /// likely. What the patch had changed until then was put back.
    Taken {
        path: GamePath,
    },
    /// Another piece of work is going on in the folder of this client.
    Busy {
        slot: Slot,
    },
    /// The client takes its data from the main one, which has to be patched first.
    MainFirst,
    /// The files that are missing can only come from the main client, which is running.
    MainMustBeOff,

    // What an earlier run left behind.
    /// This file is left from an earlier patch and cannot be removed, so that no new patch
    /// can be begun. It is most often held open until the PC is started anew.
    Leftover {
        path: PathBuf,
    },
    /// A newer version of the app was cut off in this folder. Only that one knows what to do.
    NewerApp,
    /// Something else changed the folder after a patch of this app was cut off in it. Nothing
    /// was moved. Checking and mending the client puts it right.
    ChangedOutside,
    /// A cut off patch could not be undone, for the reason that is inside.
    NotRestored(Box<Reason>),
    /// All of it is done but for these files: something took them away. Those of a patch have
    /// to be mended. Making a client goes on with them when it is asked for again.
    Incomplete {
        paths: Vec<GamePath>,
    },

    /// The caller asked to stop.
    Stopped,
    /// The engine itself failed. The text says how, for a log.
    Internal(String),
}

/// What runs in the way.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InUse {
    /// The clients it runs from.
    pub clients: Vec<Slot>,
    /// Folders no client was made of, that take their data from the main client.
    pub others: Vec<PathBuf>,
    /// Whether a program of the game runs of which Windows does not say from where. It could
    /// be any client's.
    pub unknown: bool,
}

/// Why a folder the user picked is not used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// Not a full path of a folder on a drive of this PC, such as `D:\Gersang2`.
    NotAPath,
    /// A part of the path is no name Windows takes as it is written.
    BadName {
        part: String,
    },
    DriveRoot,
    NoDrive,
    /// The folder it is to be made in does not exist.
    NoParent,
    TooLong,
    Network,
    /// A cloud service keeps this folder in step with its own copy.
    Synced,
    /// It is the folder of another client, lies in it or holds it.
    OtherClient {
        slot: Slot,
        how: Overlap,
    },
    /// It is a link to somewhere else.
    Link,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overlap {
    Same,
    Inside,
    Around,
}

/// What is wrong with a client's folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Broken {
    /// Making it was cut off. It can be made anew or deleted.
    Unfinished,
    /// Deleting it was cut off.
    HalfDeleted,
    /// A patch was cut off in it. [`crate::settle`] finishes or undoes it.
    CutOff,
    /// Something else changed it after a patch was cut off in it: see
    /// [`Reason::ChangedOutside`].
    ChangedOutside,
    /// A newer version of the app was cut off in it.
    NewerApp,
    /// The folder cannot be read. `code` is the error of Windows.
    Unreadable {
        code: i32,
    },
    /// The main client takes a folder of its own from somewhere else, by a link.
    LinkInside {
        path: GamePath,
    },
    /// Its link at `path` does not lead to the same folder of the main client.
    LinkLost {
        path: GamePath,
    },
    /// All of `Online` or `Assets` is one link, so that it has no version or no settings of
    /// its own.
    LinkedWhole {
        path: GamePath,
    },
    /// The main client's folder is not there, so its links lead nowhere.
    MainGone,
    /// Some of its data folders are links and some are not.
    Mixed {
        path: GamePath,
    },
    VersionUnreadable,
    /// It lacks something every client has.
    Missing {
        what: &'static str,
    },
    /// It was made before the game was laid out anew, or links single files.
    OldLayout,
    /// The folder the app keeps its own files in is not one it made.
    NotOurs,
}

impl Broken {
    /// Whether [`crate::adopt`] can put it right.
    pub fn adopting_helps(&self) -> bool {
        matches!(self, Broken::CutOff | Broken::LinkLost { .. } | Broken::LinkedWhole { .. })
    }
}

impl Reason {
    /// Whether the official launcher can do what the engine does not: patch a folder the app
    /// has no rights to, or a patch of an unknown form. It can only be offered for the main
    /// client and for copies. A linked client that it patched would have it write into the
    /// data of the main one.
    pub fn official_can(&self) -> bool {
        match self {
            Reason::Server(ServerError::UnknownForm { .. } | ServerError::Certificate(_))
            | Reason::DamagedPatch { .. }
            | Reason::MissingPatches { .. }
            | Reason::PathTooLong { .. }
            | Reason::CaseSensitive { .. }
            | Reason::LinkInside { .. }
            | Reason::UnknownKind { .. }
            | Reason::InTheWay { .. }
            | Reason::SameFile { .. }
            | Reason::NotWritable { .. }
            | Reason::FileSystem { .. } => true,
            Reason::Refused(refusal) => matches!(refusal, Refusal::Network | Refusal::Synced | Refusal::TooLong),
            _ => false,
        }
    }

    /// An error of the file system, met while doing `what`.
    pub(crate) fn disk(what: impl Into<String>, e: &io::Error) -> Reason {
        Reason::Disk { code: e.raw_os_error().unwrap_or(0), what: format!("{}: {e}", what.into()) }
    }
}

impl From<ServerError> for Reason {
    fn from(e: ServerError) -> Reason {
        match e {
            ServerError::Stopped => Reason::Stopped,
            other => Reason::Server(other),
        }
    }
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Reason::Server(e) => write!(f, "{e}"),
            Reason::DamagedPatch { path } => write!(f, "the patch file {path} is damaged on the server"),
            Reason::Disk { code, what } => write!(f, "{what} (error {code})"),
            Reason::NotEnoughSpace { needed, free, .. } => write!(f, "{needed} bytes are needed and {free} are free"),
            Reason::Held { path } => write!(f, "{path} is held open by another program"),
            Reason::Taken { path } => write!(f, "{path} was taken away meanwhile"),
            Reason::NotRestored(why) => write!(f, "the folder could not be put back: {why}"),
            Reason::Internal(detail) => write!(f, "the engine failed: {detail}"),
            other => write!(f, "{other:?}"),
        }
    }
}

impl std::error::Error for Reason {}

#[cfg(test)]
mod tests {
    use super::*;

    /// W05, F08: whatever is in the way as long as the folder or the patch is what it is. All
    /// the rest passes, or is put right in the app.
    #[test]
    fn w05_f08_official_launcher_is_the_way_out_where_trying_again_is_of_no_use() {
        let path = || GamePath::new("Online/Map").unwrap();
        let dir = || PathBuf::from("D:/Gersang");
        let version = Version::new(34_804).unwrap();
        let form = ServerError::UnknownForm { version: None, detail: String::new() };
        let lasting = [
            Reason::Server(form),
            Reason::Server(ServerError::Certificate(String::new())),
            Reason::DamagedPatch { path: path() },
            Reason::MissingPatches { version },
            Reason::PathTooLong { path: dir() },
            Reason::CaseSensitive { folder: dir() },
            Reason::LinkInside { path: path() },
            Reason::UnknownKind { path: path(), tag: 1 },
            Reason::InTheWay { path: path() },
            Reason::SameFile { path: path() },
            Reason::NotWritable { code: 5 },
            Reason::FileSystem { name: "exFAT".to_owned() },
            Reason::Refused(Refusal::Network),
            Reason::Refused(Refusal::Synced),
            Reason::Refused(Refusal::TooLong),
        ];
        assert_eq!(lasting.iter().find(|reason| !reason.official_can()), None);
        let others = [
            Reason::Server(ServerError::NoAnswer(String::new())),
            Reason::Server(ServerError::Odd(String::new())),
            Reason::NotReady,
            Reason::TooOld { version },
            Reason::NewerThanServer { version, latest: version },
            Reason::NoFolder { drive: true },
            Reason::NotAClient { missing: "Run.exe" },
            Reason::VersionUnreadable,
            Reason::Refused(Refusal::DriveRoot),
            Reason::Broken(Broken::CutOff),
            Reason::NotEnoughSpace { drive: dir(), needed: 2, free: 1 },
            Reason::Disk { code: 23, what: String::new() },
            Reason::InUse(InUse::default()),
            Reason::Held { path: path() },
            Reason::Taken { path: path() },
            Reason::Busy { slot: Slot::Main },
            Reason::MainFirst,
            Reason::MainMustBeOff,
            Reason::Leftover { path: dir() },
            Reason::NewerApp,
            Reason::ChangedOutside,
            Reason::NotRestored(Box::new(Reason::NotWritable { code: 5 })),
            Reason::Incomplete { paths: vec![path()] },
            Reason::Stopped,
            Reason::Internal(String::new()),
        ];
        assert_eq!(others.iter().find(|reason| reason.official_can()), None);
    }
}
