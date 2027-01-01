//! The folder the app keeps its own files in, inside the folder of a client.
//!
//! It is inside, and not among the app's own data, for three reasons: files can only be moved
//! into place from the same drive; what a client's folder is and what was cut off in it is
//! known also after the app was deleted and installed again; and it moves along when the
//! user moves the folder.
//!
//! ```text
//! .gersang-multi-client/
//!   lock        while something is being done to the client
//!   marker      how the client was made, and whether it is whole
//!   fitted      what the main client was like when this one was last fitted to it
//!   mixed       while nobody knows of what version each file is
//!   work/
//!     plan      what is to be put in place
//!     new/      the files for that, once they are fetched and checked
//!     journal   what was moved, or is about to be
//!     aside/    the files whose places were taken
//!     committed says that everything is in place
//!     kept/     files that were mended, as they were before
//!     install   which blocks of the full install are in place, while the game is installed
//!     block-00  such a block, as far as it was fetched
//! ```

use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use gmc_game::{GamePath, Version};
use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE;

use crate::client::{Kind, Slot};
use crate::disk::{self, ACCESS_DENIED, Id, Thing};
use crate::folder::{SHARED, is_program};
use crate::hands::Hands;
use crate::reason::{Broken, Reason};
use crate::text::{self, Lines, Read};

pub const FOLDER: &str = ".gersang-multi-client";

/// Where the app's own files are in the folder of one client.
#[derive(Debug, Clone)]
pub struct Ours {
    pub dir: PathBuf,
}

impl Ours {
    pub fn of(root: &Path) -> Ours {
        Ours { dir: root.join(FOLDER) }
    }

    pub fn marker(&self) -> PathBuf {
        self.dir.join("marker")
    }

    pub fn fitted(&self) -> PathBuf {
        self.dir.join("fitted")
    }

    /// Where a link is made ready that takes the place of another.
    pub fn link(&self) -> PathBuf {
        self.dir.join("link")
    }

    /// Where `Online` or `Assets` is made ready for a client that had a link for all of it.
    pub fn half(&self) -> PathBuf {
        self.dir.join("half")
    }

    /// Says that the files of the folder may be of two versions: see [`crate::mixed`].
    pub fn mixed(&self) -> PathBuf {
        self.dir.join("mixed")
    }

    pub fn work(&self) -> PathBuf {
        self.dir.join("work")
    }

    pub fn plan(&self) -> PathBuf {
        self.work().join("plan")
    }

    /// Where files wait to be put in place.
    pub fn fresh(&self) -> PathBuf {
        self.work().join("new")
    }

    pub fn journal(&self) -> PathBuf {
        self.work().join("journal")
    }

    pub fn aside(&self) -> PathBuf {
        self.work().join("aside")
    }

    pub fn committed(&self) -> PathBuf {
        self.work().join("committed")
    }

    pub fn kept(&self) -> PathBuf {
        self.work().join("kept")
    }

    pub fn install(&self) -> PathBuf {
        self.work().join("install")
    }

    pub fn block(&self, number: usize) -> PathBuf {
        self.work().join(format!("block-{number:02}"))
    }

    /// Whether the folder is there. W11: it, and those in it that are gone into, have to be
    /// folders. A link in their place would lead whatever is deleted here to another place,
    /// to the main client's files maybe.
    pub fn exists(&self) -> Result<bool, Reason> {
        let mut found = false;
        for dir in [self.dir.clone(), self.work(), self.fresh(), self.aside(), self.kept()] {
            match disk::look(&dir).map_err(|e| Reason::disk("looking at the app's own folder", &e))? {
                None => {}
                Some(item) if item.thing == Thing::Folder => found = true,
                Some(_) => return Err(Reason::Broken(Broken::NotOurs)),
            }
        }
        Ok(found)
    }

    pub fn make(&self, hands: &Hands) -> io::Result<()> {
        hands.hidden_folder(&self.dir)
    }

    /// Makes sure that nothing else is done to the client while this is held, by another
    /// copy of the app for one.
    pub fn lock<'a>(&self, slot: Slot, hands: &'a Hands<'a>) -> Result<Lock<'a>, Reason> {
        self.exists()?;
        self.make(hands).map_err(|e| no_rights("making the app's own folder", &e))?;
        // It goes away with whoever holds it, even if that one is ended.
        let opened = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
            .open(self.dir.join("lock"));
        match opened {
            Ok(file) => Ok(Lock { hands, dir: self.dir.clone(), file: Some(file) }),
            Err(e) if disk::is_in_use(&e) => Err(Reason::Busy { slot }),
            Err(e) => Err(no_rights("locking the folder", &e)),
        }
    }
}

/// An error where being denied something means that the app has no rights to the folder.
pub fn no_rights(what: &str, e: &io::Error) -> Reason {
    match e.raw_os_error() {
        Some(ACCESS_DENIED) => Reason::NotWritable { code: ACCESS_DENIED },
        _ => Reason::disk(what, e),
    }
}

/// The right to change a client's folder.
pub struct Lock<'a> {
    hands: &'a Hands<'a>,
    dir: PathBuf,
    file: Option<File>,
}

impl Drop for Lock<'_> {
    fn drop(&mut self) {
        // Closed first, which deletes it: a folder cannot go before what is in it (W02).
        drop(self.file.take());
        // Nothing is left behind where there is nothing to say. With anything in it this
        // does nothing.
        let _ = self.hands.remove_folder(&self.dir);
    }
}

/// How far a client is that this app has made or taken over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Made {
    Making,
    /// Its links are being set anew.
    Adopting,
    Whole,
    Deleting,
}

impl Made {
    const ALL: [(Made, &'static str); 4] =
        [(Made::Making, "making"), (Made::Adopting, "adopting"), (Made::Whole, "whole"), (Made::Deleting, "deleting")];
}

/// What a client's folder says of itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marker {
    pub kind: Kind,
    pub made: Made,
    /// The folder it was written for. A folder that was copied in Explorer has the marker of
    /// the one it was copied from, which says nothing about it.
    pub root: Id,
    /// The plan of the main client that made it necessary to fit this one, from the moment
    /// that one is begun.
    pub unfit: Option<u64>,
    /// Whether the app has made the folder. In one it has not made, there may be things of
    /// the user's that it knows nothing of.
    pub own: bool,
}

const MARKER: &str = "marker";
const KINDS: [(Kind, &str); 3] = [(Kind::Main, "main"), (Kind::Linked, "linked"), (Kind::Copied, "copied")];

impl Marker {
    /// Stands for a plan of the main client in a folder that was just taken over: it has to
    /// be fitted, and no patch is what made that necessary.
    pub const TAKEN_OVER: u64 = 0;

    pub fn new(kind: Kind, made: Made, root: Id) -> Marker {
        Marker { kind, made, root, unfit: None, own: false }
    }

    /// The marker the folder has, or one that says nothing of it yet.
    pub fn known(ours: &Ours, kind: Kind, root: Id) -> Marker {
        Marker::read(ours, root).whole().unwrap_or(Marker::new(kind, Made::Whole, root))
    }

    /// Reads the marker of the folder `root`. One of another folder counts as none.
    pub fn read(ours: &Ours, root: Id) -> Read<Marker> {
        let read = text::read_page(&ours.marker(), MARKER).and_then(|lines| {
            let [line] = &lines[..] else { return None };
            let line: Vec<&str> = line.iter().map(String::as_str).collect();
            let [kind, made, root, unfit, own] = line[..] else { return None };
            Some(Marker {
                kind: KINDS.iter().find(|(_, text)| *text == kind)?.0,
                made: Made::ALL.iter().find(|(_, text)| *text == made)?.0,
                root: root.parse().ok()?,
                unfit: if unfit == "-" { None } else { Some(u64::from_str_radix(unfit, 16).ok()?) },
                own: match own {
                    "own" => true,
                    "found" => false,
                    _ => return None,
                },
            })
        });
        match read {
            Read::Whole(marker) if marker.root != root => Read::Missing,
            read => read,
        }
    }

    pub fn write(&self, ours: &Ours, hands: &Hands) -> io::Result<()> {
        let line = [
            KINDS.iter().find(|(kind, _)| *kind == self.kind).map_or("", |(_, text)| text).to_owned(),
            Made::ALL.iter().find(|(made, _)| *made == self.made).map_or("", |(_, text)| text).to_owned(),
            self.root.to_string(),
            self.unfit.map_or("-".to_owned(), |plan| format!("{plan:016x}")),
            if self.own { "own" } else { "found" }.to_owned(),
        ];
        ours.make(hands)?;
        hands.write(&ours.marker(), &text::page(MARKER, [&line[..]]))
    }
}

/// A file as it was seen once, without looking into it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stamp {
    pub path: GamePath,
    pub len: u64,
    pub modified: u64,
}

/// What the main client was like when a linked one was last fitted to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fitted {
    pub root: Id,
    pub version: Version,
    /// How many things there are right in each folder that is shared.
    pub shared: Vec<(GamePath, u64)>,
    /// The main client's own programs.
    pub programs: Vec<Stamp>,
}

const FITTED: &str = "fitted";

impl Fitted {
    /// What the main client `main` is like now, for the linked client `root`.
    pub fn of(root: Id, main: &Path, version: Version) -> Fitted {
        let count = |folder: &&str| {
            let path = GamePath::new(folder).ok()?;
            Some((path, disk::list(&main.join(folder)).ok()?.len() as u64))
        };
        let program = |item: disk::Item| {
            let path = GamePath::new(&item.name.to_string_lossy()).ok()?;
            let is_program = item.thing == Thing::File && is_program(&path);
            is_program.then_some(Stamp { path, len: item.len, modified: item.modified })
        };
        let mut programs: Vec<Stamp> = disk::list(main).unwrap_or_default().into_iter().filter_map(program).collect();
        programs.sort_by_cached_key(|stamp| stamp.path.key());
        Fitted { root, version, shared: SHARED.iter().filter_map(count).collect(), programs }
    }

    pub fn read(ours: &Ours, root: Id) -> Option<Fitted> {
        let lines = text::read_page(&ours.fitted(), FITTED).whole()?;
        let mut lines = lines.iter().map(|line| line.iter().map(String::as_str).collect::<Vec<_>>());
        let head = lines.next()?;
        let ["of", folder, version] = head[..] else { return None };
        let mut fitted = Fitted {
            root: folder.parse().ok()?,
            version: Version::new(version.parse().ok()?)?,
            shared: Vec::new(),
            programs: Vec::new(),
        };
        for line in lines {
            match line[..] {
                ["shared", path, count] => fitted.shared.push((GamePath::new(path).ok()?, count.parse().ok()?)),
                ["program", path, len, modified] => fitted.programs.push(Stamp {
                    path: GamePath::new(path).ok()?,
                    len: len.parse().ok()?,
                    modified: modified.parse().ok()?,
                }),
                _ => return None,
            }
        }
        (fitted.root == root).then_some(fitted)
    }

    pub fn write(&self, ours: &Ours, hands: &Hands) -> io::Result<()> {
        let head = vec!["of".to_owned(), self.root.to_string(), self.version.to_string()];
        let shared =
            self.shared.iter().map(|(path, count)| vec!["shared".to_owned(), path.to_string(), count.to_string()]);
        let programs = self.programs.iter().map(|stamp| {
            vec!["program".to_owned(), stamp.path.to_string(), stamp.len.to_string(), stamp.modified.to_string()]
        });
        let lines: Lines = [head].into_iter().chain(shared).chain(programs).collect();
        ours.make(hands)?;
        hands.write(&ours.fitted(), &text::page(FITTED, lines.iter().map(Vec::as_slice)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{Host, Running};

    struct Idle;
    impl Host for Idle {
        fn running(&self) -> Running {
            Running::default()
        }
    }

    #[test]
    fn marker_of_another_folder_says_nothing() {
        let (dir, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (ours, hands) = (Ours::of(dir.path()), Hands::new(&Idle));
        let root = Id::of(dir.path()).unwrap();
        assert_eq!(Marker::read(&ours, root), Read::Missing);
        for (unfit, own) in [(None, true), (Some(7), false)] {
            let marker = Marker { unfit, own, ..Marker::new(Kind::Linked, Made::Adopting, root) };
            marker.write(&ours, &hands).unwrap();
            assert_eq!(Marker::read(&ours, root), Read::Whole(marker));
        }
        assert_eq!(Marker::read(&ours, Id::of(other.path()).unwrap()), Read::Missing);
        std::fs::write(ours.marker(), "rubbish").unwrap();
        assert_eq!(Marker::read(&ours, root), Read::Damaged);

        let fitted = Fitted {
            root,
            version: Version::new(34_804).unwrap(),
            shared: vec![(GamePath::new("Online/Map").unwrap(), 5)],
            programs: vec![Stamp { path: GamePath::new("Gersang.exe").unwrap(), len: 3, modified: 9 }],
        };
        fitted.write(&ours, &hands).unwrap();
        assert_eq!(Fitted::read(&ours, root), Some(fitted));
    }

    #[test]
    fn folder_is_locked_once_and_nothing_is_left_of_that() {
        let dir = tempfile::tempdir().unwrap();
        let (ours, hands) = (Ours::of(dir.path()), Hands::new(&Idle));
        let lock = ours.lock(Slot::Main, &hands).unwrap();
        assert_eq!(ours.lock(Slot::Main, &hands).err(), Some(Reason::Busy { slot: Slot::Main }));
        drop(lock);
        assert!(!ours.dir.exists());
        drop(ours.lock(Slot::Main, &hands).unwrap());
    }

    /// W11: whatever is deleted in the app's own folder would be deleted where a link leads.
    #[test]
    fn w11_link_in_place_of_the_apps_own_folder_is_not_gone_into() {
        for place in ["", "work", "work/new", "work/aside", "work/kept"] {
            let (dir, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
            let (ours, hands) = (Ours::of(dir.path()), Hands::new(&Idle));
            let link = ours.dir.join(place);
            std::fs::create_dir_all(link.parent().unwrap()).unwrap();
            disk::make_junction(link.components().as_path(), other.path()).unwrap();
            assert_eq!(ours.exists(), Err(Reason::Broken(Broken::NotOurs)), "{place:?}");
            assert_eq!(ours.lock(Slot::Main, &hands).err(), Some(Reason::Broken(Broken::NotOurs)));
        }
    }
}
