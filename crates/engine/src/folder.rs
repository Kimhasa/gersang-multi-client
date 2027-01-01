//! What a client's folder is, going by what is on the disk and by nothing else.

use std::io;
use std::path::{Path, PathBuf};

use gmc_game::{GAME, GamePath, LAUNCHER, MARK, NoVersion, Version, fold, is_game_folder, version_of};

use crate::apply::{self, Left};
use crate::client::Kind;
use crate::disk::{self, Id, Item, Thing};
use crate::mixed;
use crate::ours::{FOLDER, Made, Marker, Ours};
use crate::reason::{Broken, Reason};
use crate::text::Read;

/// The folders of game data. A linked client has a link to that of the main client in place
/// of each. They make up all but a few hundred megabytes of the game, and the game only
/// reads them.
pub const SHARED: [&str; 8] = [
    "Online/GameSpr",
    "Online/Interface",
    "Online/Map",
    "Assets/Data",
    "Assets/Shaders",
    "Assets/Sounds",
    "Assets/Textures",
    "DLL",
];

/// The two folders that hold both shared data and files of each client's own. They are
/// real in every client.
pub const HALVES: [&str; 2] = ["Online", "Assets"];

/// What the game and its launcher put into the folder while they run. No client shares or
/// inherits any of it.
const RUN_TIME: [&str; 4] = ["TempFiles", "ScreenShots", "GersangDown", "PatchTemp"];
const RUN_TIME_ENDS: [&str; 3] = [".tmp", ".bmp", ".dmp"];

/// The guard of the game. It is always taken over whole, and never looked into.
pub const GUARD: &str = "XIGNCODE";

/// Whether the folder at `path`, or one above it, is of those that linked clients share.
pub fn is_shared(path: &GamePath) -> bool {
    SHARED.iter().any(|folder| path.is_in(folder)) || SHARED.iter().any(|folder| path.key() == fold(folder))
}

/// Whether what is called `name` at the top of a client's folder comes from running the game.
pub fn is_run_time(name: &str) -> bool {
    let name = fold(name);
    RUN_TIME.iter().any(|known| fold(known) == name) || RUN_TIME_ENDS.iter().any(|end| name.ends_with(end))
}

/// Whether the file is one of the programs at the top of the folder, or of what they
/// read right when they start. These belong to a version, wherever they came from.
pub fn is_program(path: &GamePath) -> bool {
    let key = path.key();
    !key.contains('/') && [".exe", ".dll", ".gcs", ".gts"].iter().any(|end| key.ends_with(end))
}

/// Whether the file is one that each client has its own settings in.
pub fn is_setting(path: &GamePath) -> bool {
    let key = path.key();
    path.is_in("Assets/Config") || !key.contains('/') && key.ends_with(".ini")
}

/// What is found where a client's folder is said to be.
#[derive(Debug)]
pub enum Sight {
    Nothing,
    Empty,
    /// Something, but nothing that says that it is a client's folder.
    Other,
    Client(Form),
}

/// A client's folder.
#[derive(Debug)]
pub struct Form {
    pub kind: Kind,
    pub version: Option<Version>,
    pub broken: Option<Broken>,
    /// Shared folders the main client has and this linked one does not. They came with a
    /// patch that this client has not followed yet.
    pub lacking: Vec<GamePath>,
    pub marker: Read<Marker>,
}

impl Form {
    pub fn marker(&self) -> Option<&Marker> {
        if let Read::Whole(marker) = &self.marker { Some(marker) } else { None }
    }

    /// Whether this linked client has to be fitted to the main one, which is of the version
    /// `main`, before it may be started.
    pub fn needs_fit(&self, main: Option<Version>) -> bool {
        self.kind == Kind::Linked
            && (self.version != main
                || !self.lacking.is_empty()
                || self.marker == Read::Damaged
                || self.marker().is_some_and(|marker| marker.unfit.is_some()))
    }
}

/// What is right in the folder, in `Online` and in `Assets`. That is where links are, and
/// everything a client is known by.
struct Upper {
    top: Vec<Item>,
    items: Vec<(GamePath, Thing)>,
}

impl Upper {
    fn read(dir: &Path) -> io::Result<Upper> {
        let top = disk::list(dir)?;
        let mut items: Vec<(GamePath, Thing)> = Vec::new();
        for item in &top {
            // What has a name that no path of the game can have is none of the game's.
            let Ok(path) = GamePath::new(&item.name.to_string_lossy()) else { continue };
            if HALVES.iter().any(|half| fold(half) == path.key()) && item.thing.is_like_folder() {
                // A link that leads nowhere has nothing in it.
                for inner in disk::list(&path.under(dir)).unwrap_or_default() {
                    if let Ok(path) = path.join(&inner.name.to_string_lossy()) {
                        items.push((path, inner.thing));
                    }
                }
            }
            items.push((path, item.thing));
        }
        Ok(Upper { top, items })
    }

    fn at(&self, path: &str) -> Option<Thing> {
        let key = fold(path);
        self.items.iter().find(|(path, _)| path.key() == key).map(|(_, thing)| *thing)
    }

    fn is_file(&self, path: &str) -> bool {
        self.at(path) == Some(Thing::File)
    }

    fn is_folder(&self, path: &str) -> bool {
        self.at(path).is_some_and(Thing::is_like_folder)
    }

    /// Whether this was a client's folder once, however much of it is left. Such a folder can
    /// be deleted from the app, so what counts is only what no other folder has: a file called
    /// `Run.exe` or a folder called `Assets` is in many places.
    fn has_traces(&self, version: bool) -> bool {
        let any = |paths: &[&str]| paths.iter().any(|path| self.is_folder(path));
        let traces = [
            version,
            self.is_file(GAME),
            self.is_file(LAUNCHER),
            any(&SHARED[..3]),
            any(&SHARED[3..7]),
            self.is_folder(GUARD),
        ];
        (version || self.is_file(GAME) && self.is_folder("Online")) && traces.iter().filter(|trace| **trace).count() > 1
    }

    /// The links that stand for folders of the game, and the first link of a single file.
    fn game_links(&self) -> (Vec<GamePath>, Option<GamePath>) {
        let (mut folders, mut file) = (Vec::new(), None);
        for (path, thing) in &self.items {
            if !thing.is_link() || is_run_time(path.top()) {
                continue;
            }
            if thing.is_like_folder() {
                folders.push(path.clone());
            } else {
                file.get_or_insert(path.clone());
            }
        }
        (folders, file)
    }
}

/// Looks at `dir`. `main` is the folder of the main client, and `None` where `dir` is to be
/// that one itself or where there is none.
///
/// An error says that the folder cannot be read.
pub fn see(dir: &Path, as_main: bool, main: Option<&Path>) -> io::Result<Sight> {
    match disk::look(dir)? {
        None => return Ok(Sight::Nothing),
        Some(item) if item.thing != Thing::Folder => return Ok(Sight::Other),
        Some(_) => {}
    }
    let (upper, id, ours) = (Upper::read(dir)?, Id::of(dir)?, Ours::of(dir));
    let marker = if ours.exists().is_ok() { Marker::read(&ours, id) } else { Read::Missing };
    let version = version_of(dir);
    if !matches!(marker, Read::Whole(_)) {
        if upper.top.iter().all(|item| item.name.to_string_lossy() == FOLDER) {
            return Ok(Sight::Empty);
        }
        if !upper.has_traces(version.is_ok()) {
            return Ok(Sight::Other);
        }
    }

    let (links, linked_file) = upper.game_links();
    let kind = match (&marker, links.is_empty()) {
        _ if as_main => Kind::Main,
        // One that is worked on may have no link yet, or none any more.
        (Read::Whole(marker), true) if marker.made != Made::Whole => marker.kind,
        (_, true) => Kind::Copied,
        (_, false) => Kind::Linked,
    };
    let lacking = match main {
        Some(main) if kind == Kind::Linked => SHARED
            .iter()
            .filter(|folder| upper.at(folder).is_none() && main.join(folder).is_dir())
            .filter_map(|folder| GamePath::new(folder).ok())
            .collect(),
        _ => Vec::new(),
    };
    let broken = why_broken(&upper, &marker, dir, id, &ours, &lacking)
        .or_else(|| linked_file.map(|_| Broken::OldLayout))
        .or_else(|| match kind {
            Kind::Main => links.first().map(|path| Broken::LinkInside { path: path.clone() }),
            Kind::Linked => lost_link(&upper, &links, dir, main),
            Kind::Copied => None,
        })
        .or_else(|| match &version {
            Ok(version) if *version < Version::LAYOUT => Some(Broken::OldLayout),
            Ok(_) => None,
            // It takes its version from the main client, and can be fitted to it (F04).
            Err(_) if kind == Kind::Linked => None,
            Err(NoVersion::NoMark) => Some(Broken::Missing { what: MARK }),
            Err(_) => Some(Broken::VersionUnreadable),
        });
    Ok(Sight::Client(Form { kind, version: version.ok(), broken, lacking, marker }))
}

/// The folder every version of the game has had. In a linked client it is one of the links.
const MAP: &str = "Online/Map";

fn why_broken(
    upper: &Upper,
    marker: &Read<Marker>,
    dir: &Path,
    id: Id,
    ours: &Ours,
    lacking: &[GamePath],
) -> Option<Broken> {
    match marker {
        Read::Newer => return Some(Broken::NewerApp),
        Read::Whole(marker) => match marker.made {
            Made::Making => return Some(Broken::Unfinished),
            Made::Deleting => return Some(Broken::HalfDeleted),
            Made::Adopting => {
                let first = lacking.first().cloned().or_else(|| GamePath::new(MAP).ok())?;
                return Some(Broken::LinkLost { path: first });
            }
            Made::Whole => {}
        },
        _ => {}
    }
    let cut = match Left::read(ours) {
        Err(reason) => return Some(apply::broken_by(&reason)),
        Ok(Left::Cut) => apply::why_cut(dir, id, ours),
        Ok(_) => None,
    };
    match mixed::is_mixed(ours) {
        Err(reason) => return Some(apply::broken_by(&reason)),
        Ok(true) if cut != Some(Broken::NewerApp) => return Some(Broken::ChangedOutside),
        Ok(_) if cut.is_some() => return cut,
        Ok(_) => {}
    }
    for what in [LAUNCHER, GAME] {
        match upper.at(what) {
            Some(Thing::File) => {}
            Some(thing) if thing.is_link() => return Some(Broken::OldLayout),
            _ => return Some(Broken::Missing { what }),
        }
    }
    // A link that a linked client lacks is made when it is fitted.
    let is_lacking = |what: &str| lacking.iter().any(|path| path.key() == fold(what));
    let is_missing = |what: &&&str| !upper.is_folder(what) && !is_lacking(what);
    HALVES.iter().chain(&[MAP]).find(is_missing).map(|what| Broken::Missing { what })
}

/// The first link that does not do what it is there for.
fn lost_link(upper: &Upper, links: &[GamePath], dir: &Path, main: Option<&Path>) -> Option<Broken> {
    let Some(main) = main.filter(|main| main.is_dir()) else { return Some(Broken::MainGone) };
    // Told first, for setting links anew does not help with it. What is seen behind a link
    // is not this folder's.
    let is_behind_link = |folder: &str| links.iter().any(|link| fold(folder).starts_with(&(link.key() + "/")));
    let own = SHARED.iter().find(|folder| upper.at(folder) == Some(Thing::Folder) && !is_behind_link(folder));
    if let Some(path) = own.and_then(|own| GamePath::new(own).ok()) {
        return Some(Broken::Mixed { path });
    }
    for path in links {
        if HALVES.iter().any(|half| fold(half) == path.key()) {
            return Some(Broken::LinkedWhole { path: path.clone() });
        }
        if !leads_to_same(dir, main, path) {
            return Some(Broken::LinkLost { path: path.clone() });
        }
    }
    None
}

/// The links in the folder `dir` that take the place of something of the game's, or of what
/// the game makes while it runs. Where they lead is not looked at.
pub fn links_in(dir: &Path) -> io::Result<Vec<GamePath>> {
    let upper = Upper::read(dir)?;
    Ok(upper.items.into_iter().filter(|(_, thing)| thing.is_link()).map(|(path, _)| path).collect())
}

/// Whether `path` in both folders is one and the same folder in the end.
pub fn leads_to_same(dir: &Path, main: &Path, path: &GamePath) -> bool {
    match (Id::of(&path.under(dir)), Id::of(&path.under(main))) {
        (Ok(id), Ok(main)) => id == main,
        _ => false,
    }
}

/// Whether `dir` takes data from the folder `main`: a link in it leads there. That holds
/// for a client that is broken in some other way, and for folders the app was never told of.
pub fn leans_on(dir: &Path, main: &Path) -> bool {
    let is_link = |path: &Path| disk::look(path).is_ok_and(|item| item.is_some_and(|item| item.thing.is_link()));
    HALVES.iter().chain(&SHARED).any(|folder| {
        is_link(&dir.join(folder)) && GamePath::new(folder).is_ok_and(|path| leads_to_same(dir, main, &path))
    })
}

/// The folder of the main client, going from that of any client: a linked one leads there by
/// its links, whoever made it. `None` where that is no folder of the game.
pub fn main_of(dir: &Path) -> Option<PathBuf> {
    let links = |dir: &Path| {
        let links = links_in(dir).ok()?;
        Some(links.into_iter().filter(|link| !is_run_time(link.top())).collect::<Vec<_>>())
    };
    let own = links(dir)?;
    if own.is_empty() {
        return is_game_folder(dir).then(|| dir.to_owned());
    }
    own.iter().find_map(|link| {
        let there = disk::final_path(&link.under(dir)).ok()?;
        let main = there.ancestors().nth(link.key().split('/').count())?;
        (is_game_folder(main) && links(main)?.is_empty()).then(|| main.to_owned())
    })
}

/// Whether the drive of a path is there.
pub fn has_drive(dir: &Path) -> bool {
    dir.ancestors().last().is_some_and(Path::exists)
}

/// The version of a folder. `None` where it does not say.
pub fn version_in(dir: &Path) -> Result<Option<Version>, Reason> {
    match version_of(dir) {
        Ok(version) => Ok(Some(version)),
        Err(NoVersion::Unreadable(e)) => Err(Reason::disk("reading the version", &e)),
        Err(NoVersion::NoMark | NoVersion::Unknown) => Ok(None),
    }
}
