//! Making a client's folder out of the main client's.
//!
//! The folder says of itself that it is being made before the first file of the game is in it,
//! and that it is whole after the last. In between it is good for nothing but for being gone
//! on with or deleted, so its files need no care beyond that.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gmc_game::{GAME, GamePath, MARK, Stop, Version};

use crate::apply::{LONGEST, crc_of};
use crate::client::{Client, Kind, Slot, Way};
use crate::delete;
use crate::disk::{self, Id, Thing, Volume};
use crate::fetch::time_of;
use crate::folder::{self, HALVES, Sight, is_shared, leads_to_same};
use crate::hands::Hands;
use crate::host::{Host, Stage};
use crate::judge::{Found, Judged, judge, len};
use crate::listing::Listing;
use crate::meter::Meter;
use crate::ours::{Fitted, Lock, Made, Marker, Ours, Stamp, no_rights};
use crate::pool;
use crate::reason::{Broken, InUse, Reason};
use crate::settle;
use crate::space::{self, MARGIN, Want, reason_of};
use crate::stock::{NotCopied, pour};
use crate::text::Read;
use crate::usage::{Usage, Watch};

#[cfg(test)]
mod tests;

/// How much room a client takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Room {
    /// By links and by copy, with what is left free on top for safety.
    pub links: u64,
    pub copy: u64,
    /// Folders of the main client that are not known and are copied either way.
    pub unknown: Vec<(GamePath, u64)>,
}

/// Adds up how much room a client made from the main one takes. Goes through all of the main
/// client's folder, which takes a while on a slow drive.
pub fn room(main: &Path, host: &dyn Host) -> Result<Room, Reason> {
    let volume = Volume::of(main).map_err(|e| Reason::disk("asking about the drive", &e))?;
    let listing = Listing::of(main, true, &|| host.stop())?;
    let mut sizes: HashMap<String, u64> = HashMap::new();
    let (mut own, mut all) = (0, 0);
    for file in &listing.files {
        let size = volume.room_for(file.len);
        all += size;
        if !is_shared(&file.path) {
            own += size;
            for folder in file.path.folders() {
                *sizes.entry(folder.key()).or_default() += size;
            }
        }
    }
    let unknown = listing.unknown.into_iter().map(|path| {
        let size = sizes.get(&path.key()).copied().unwrap_or(0);
        (path, size)
    });
    Ok(Room { links: own + MARGIN, copy: all + MARGIN, unknown: unknown.collect() })
}

/// The main client, if others can be made from it as it is.
pub fn whole_main(clients: &[Client]) -> Result<(&Client, Version), Reason> {
    let main = settle::find(clients, Slot::Main)?;
    match folder::see(&main.dir, true, None).map_err(|e| Reason::disk("reading the main client", &e))? {
        Sight::Nothing => Err(Reason::NoFolder { drive: false }),
        Sight::Empty | Sight::Other => {
            Err(Reason::NotAClient { missing: gmc_game::missing_in(&main.dir).unwrap_or(gmc_game::LAUNCHER) })
        }
        Sight::Client(form) => match (form.broken, form.version) {
            (Some(Broken::LinkInside { path }), _) => Err(Reason::LinkInside { path }),
            (Some(why), _) => Err(Reason::Broken(why)),
            (None, Some(version)) => Ok((main, version)),
            (None, None) => Err(Reason::VersionUnreadable),
        },
    }
}

/// The right to read a client while nothing changes it. Where the app has no rights to the
/// folder, it could not be changing it either.
pub fn lock_if_allowed<'a>(client: &Client, hands: &'a Hands<'a>) -> Result<Option<Lock<'a>>, Reason> {
    match Ours::of(&client.dir).lock(client.slot, hands) {
        Ok(lock) => Ok(Some(lock)),
        Err(Reason::NotWritable { .. }) => Ok(None),
        Err(reason) => Err(reason),
    }
}

/// Makes sure that nothing runs from the main client, whose files are about to be read.
pub fn main_is_off(clients: &[Client], host: &dyn Host) -> Result<(), Reason> {
    let usage = Usage::read(clients, host);
    if usage.is_off(Slot::Main) {
        return Ok(());
    }
    let unknown = usage.of(Slot::Main).filter(|used| used.unknown);
    Err(unknown.map_or(Reason::MainMustBeOff, |_| Reason::InUse(InUse { unknown: true, ..InUse::default() })))
}

/// Makes a client in `dir` out of the main one.
///
/// Where it fails, what was made stays, and asking for the same again goes on from there.
/// Stopping it removes what was made. A folder that cannot be told apart from a client's by
/// what is in it is not touched.
pub fn make(clients: &[Client], slot: Slot, dir: &Path, way: Way, host: &dyn Host) -> Result<Client, Reason> {
    if slot == Slot::Main {
        return Err(Reason::Internal("the main client is installed and not made".to_owned()));
    }
    let hands = Hands::new(host);
    let (main, version) = whole_main(clients)?;
    let (dir, was_there) = free_ground(judge(dir, slot, clients), slot, way == Way::Links)?;
    main_is_off(clients, host)?;
    let _lock = lock_if_allowed(main, &hands)?;

    let stop = || host.stop();
    let making = Making {
        clients,
        main: &main.dir,
        version,
        client: Client::new(slot, &dir),
        way,
        hands: &hands,
        stop: &stop,
        meter: &Meter::new(host),
        watch: &Watch::new(clients, host),
    };
    match making.go() {
        Err(Reason::Stopped) => {
            making.undo(was_there);
            Err(Reason::Stopped)
        }
        Err(reason) => Err(reason),
        Ok(()) => Ok(making.client),
    }
}

/// The folder that was judged, if a client can be made there or one that was begun there can
/// be gone on with. Says whether it was there, and empty.
pub fn free_ground(judged: Judged, slot: Slot, with_links: bool) -> Result<(PathBuf, bool), Reason> {
    if let Some(refusal) = judged.refused {
        return Err(Reason::Refused(refusal));
    }
    let was_there = match judged.found {
        Found::Nothing => false,
        Found::Empty => true,
        // An install of the game is not gone on with as a client that is made from it, nor the
        // other way round.
        Found::Broken { why: Broken::Unfinished, .. } if is_install(&judged.dir) == (slot == Slot::Main) => false,
        Found::Broken { why, .. } => return Err(Reason::Broken(why)),
        Found::Unreadable { code } => return Err(Reason::Disk { code, what: "reading the folder".to_owned() }),
        Found::Client { .. } | Found::Other | Found::Protected { .. } => {
            let name = judged.dir.file_name().unwrap_or_default().to_string_lossy();
            let path = GamePath::new(&name).map_err(|bad| Reason::Internal(format!("the name {:?}", bad.0)))?;
            return Err(Reason::InTheWay { path });
        }
    };
    let drive = judged.drive.ok_or(Reason::NoFolder { drive: true })?;
    if !drive.usable || with_links && !drive.links {
        return Err(Reason::FileSystem { name: drive.file_system });
    }
    if !drive.writable {
        return Err(Reason::NotWritable { code: disk::ACCESS_DENIED });
    }
    Ok((judged.dir, was_there))
}

/// Whether the game is being installed in the folder.
pub fn is_install(dir: &Path) -> bool {
    let marker = Id::of(dir).ok().and_then(|root| Marker::read(&Ours::of(dir), root).whole());
    marker.is_some_and(|marker| marker.kind == Kind::Main && marker.made == Made::Making)
}

/// Writes the file that says the version of a folder. It is on the disk when this returns.
pub fn write_mark(dir: &Path, version: Version, hands: &Hands) -> std::io::Result<()> {
    let path = dir.join(MARK);
    hands.remove_file(&path)?;
    let mut file = hands.create(&path)?;
    file.write(&version.mark())?;
    file.flush()
}

struct Making<'a> {
    clients: &'a [Client],
    main: &'a Path,
    version: Version,
    client: Client,
    way: Way,
    hands: &'a Hands<'a>,
    stop: Stop<'a>,
    meter: &'a Meter<'a>,
    watch: &'a Watch<'a>,
}

impl Making<'_> {
    fn go(&self) -> Result<(), Reason> {
        let (dir, hands) = (&self.client.dir, self.hands);
        self.meter.stage(Stage::Copy, 0, 0, 0.0);
        let listing = Listing::of(self.main, self.way == Way::Copy, self.stop)?;
        let too_long = |path: &GamePath| len(dir) + 1 + path.as_str().encode_utf16().count() > LONGEST;
        let mut paths = listing.files.iter().map(|file| &file.path).chain(&listing.folders);
        if let Some(path) = paths.find(|path| too_long(path)) {
            return Err(Reason::PathTooLong { path: path.under(dir) });
        }
        let missing = listing.files.iter().filter(|file| !looks_like(&file.path.under(dir), file));
        let want = Want { dir: dir.clone(), sizes: missing.map(|file| file.len).collect() };
        space::check(&[want], hands.host).remove(0)?;

        hands.folder(dir).map_err(|e| no_rights("making the folder", &e))?;
        let ours = Ours::of(dir);
        let _lock = ours.lock(self.client.slot, hands)?;
        let root = Id::of(dir).map_err(|e| Reason::disk("looking at the folder", &e))?;
        self.begin(&ours, root)?;

        // The links come first: whether they can be made is known before anything is copied.
        for half in HALVES {
            hands.folder(&dir.join(half)).map_err(|e| reason_of(dir, "making a folder", &e))?;
        }
        if self.way == Way::Links {
            listing.shared.iter().try_for_each(|path| set_link(dir, self.main, path, hands))?;
        }
        for folder in &listing.folders {
            hands.folder(&folder.under(dir)).map_err(|e| self.not_made(folder, &e))?;
        }
        let total = listing.files.iter().map(|file| file.len).sum();
        self.meter.stage(Stage::Copy, total, listing.files.len() as u32, 1.0);
        pool::each(&listing.files, pool::threads(), |file| self.copy(file))?;

        // Until now it could have been started or patched by whoever is no part of this app.
        main_is_off(self.clients, hands.host)?;
        if folder::version_in(self.main)? != Some(self.version) {
            return Err(Reason::Disk { code: 0, what: "the main client was changed meanwhile".to_owned() });
        }
        self.is_all_there(&listing)?;
        self.check_self(&listing)?;
        write_mark(dir, self.version, hands).map_err(|e| reason_of(dir, "writing the version", &e))?;
        let written = || {
            if self.way == Way::Links {
                Fitted::of(root, self.main, self.version).write(&ours, hands)?;
            }
            Marker { own: true, ..Marker::new(self.way.kind(), Made::Whole, root) }.write(&ours, hands)
        };
        written().map_err(|e| reason_of(dir, "writing down that all is there", &e))?;
        self.meter.end();
        Ok(())
    }

    /// Writes down that the client is being made. One that was begun in the other way is
    /// emptied first.
    fn begin(&self, ours: &Ours, root: Id) -> Result<(), Reason> {
        let kind = self.way.kind();
        match Marker::read(ours, root) {
            Read::Whole(marker) if marker.made == Made::Making && marker.kind == kind => return Ok(()),
            Read::Whole(marker) if marker.made == Made::Making && marker.own => {
                delete::empty(&self.client.dir, &|_| true, &|| Ok(()), self.hands, self.stop, self.meter)?;
            }
            _ => {}
        }
        let marker = Marker { own: true, ..Marker::new(kind, Made::Making, root) };
        marker.write(ours, self.hands).map_err(|e| reason_of(&self.client.dir, "writing down that it is begun", &e))
    }

    fn not_made(&self, path: &GamePath, e: &std::io::Error) -> Reason {
        match e.kind() {
            std::io::ErrorKind::AlreadyExists => Reason::InTheWay { path: path.clone() },
            _ => reason_of(&self.client.dir, &format!("making {path}"), e),
        }
    }

    fn copy(&self, file: &Stamp) -> Result<(), Reason> {
        if (self.stop)() {
            return Err(Reason::Stopped);
        }
        // F18: the game may be started at any moment.
        if !self.watch.is_off(Slot::Main) {
            return Err(Reason::MainMustBeOff);
        }
        copy_own(file, self.main, &self.client.dir, self.hands, self.stop, self.meter)
    }

    /// F06: something may take a file away right after it was written, a virus scanner for one.
    fn is_all_there(&self, listing: &Listing) -> Result<(), Reason> {
        let is_there = |file: &Stamp| {
            disk::look(&file.path.under(&self.client.dir))
                .is_ok_and(|item| item.is_some_and(|item| item.thing == Thing::File && item.len == file.len))
        };
        let there = pool::map(&listing.files, pool::threads(), |file| Ok::<_, Reason>(is_there(file)))?;
        let lost = listing.files.iter().zip(there).filter(|(_, there)| !there);
        let paths: Vec<GamePath> = lost.map(|(file, _)| file.path.clone()).collect();
        if paths.is_empty() { Ok(()) } else { Err(Reason::Incomplete { paths }) }
    }

    /// Finds out whether the folder is what it is taken for: the programs are its own files,
    /// and its links lead into the main client.
    fn check_self(&self, listing: &Listing) -> Result<(), Reason> {
        let dir = &self.client.dir;
        for path in listing.shared.iter().filter(|_| self.way == Way::Links) {
            let is_link = disk::look(&path.under(dir)).is_ok_and(|item| item.is_some_and(|item| item.thing.is_link()));
            if !is_link || !leads_to_same(dir, self.main, path) {
                return Err(Reason::Broken(Broken::LinkLost { path: path.clone() }));
            }
        }
        let ids = [dir, self.main].map(|dir| Id::of(&dir.join(GAME)));
        match ids {
            [Ok(own), Ok(main)] if own != main => Ok(()),
            _ => Err(Reason::Broken(Broken::Missing { what: GAME })),
        }
    }

    /// Removes everything that was made.
    fn undo(&self, was_there: bool) {
        let dir = &self.client.dir;
        let ours = Ours::of(dir);
        let Ok(root) = Id::of(dir) else { return };
        let is_begun =
            Marker::read(&ours, root).whole().is_some_and(|marker| marker.own && marker.made == Made::Making);
        if is_begun {
            // What cannot be removed stays, and the folder says that it is unfinished.
            let _ = delete::remove_own(&self.client, self.hands, self.meter, !was_there);
        } else if !was_there {
            // It was made a moment ago, and there is nothing in it.
            let _ = self.hands.remove_folder(dir);
        }
    }
}

/// Copies a file of the main client into the folder `dir`, unless it is there already.
pub fn copy_own(file: &Stamp, main: &Path, dir: &Path, hands: &Hands, stop: Stop, meter: &Meter) -> Result<(), Reason> {
    let (from, to) = (file.path.under(main), file.path.under(dir));
    let reading = |e: &std::io::Error| Reason::disk(format!("reading {} of the main client", file.path), e);
    let writing = |e: &std::io::Error| reason_of(dir, &format!("writing {}", file.path), e);
    // One from before a power cut can have its length and its time and not what was in it.
    if looks_like(&to, file) {
        let crc = |path: &Path| disk::open_shared(path).and_then(crc_of);
        if crc(&from).map_err(|e| reading(&e))? == crc(&to).map_err(|e| writing(&e))? {
            meter.add(file.len, 1);
            return Ok(());
        }
    }
    hands.remove_file(&to).map_err(|e| writing(&e))?;
    let mut source = disk::open_shared(&from).map_err(|e| reading(&e))?;
    let mut new = hands.create(&to).map_err(|e| writing(&e))?;
    let copied = pour(&mut source, &mut new, file.len, stop, meter);
    let changed = || Reason::Disk { code: 0, what: format!("{} of the main client changed meanwhile", file.path) };
    match copied {
        Ok((len, _)) if len == file.len && looks_like(&from, file) => {}
        Ok(_) => return Err(changed()),
        Err(NotCopied::Stopped) => return Err(Reason::Stopped),
        Err(NotCopied::From(e)) => return Err(reading(&e)),
        Err(NotCopied::To(e)) => return Err(writing(&e)),
    }
    // Last of all, for the time is what it is known again by.
    new.date(time_of(file.modified));
    new.hand_over().map_err(|e| writing(&e))?;
    meter.add(0, 1);
    Ok(())
}

/// Whether there is a file with the length and the time of `file`.
fn looks_like(path: &Path, file: &Stamp) -> bool {
    disk::look(path)
        .ok()
        .flatten()
        .is_some_and(|item| item.thing == Thing::File && (item.len, item.modified) == (file.len, file.modified))
}

/// Makes the link `path` of the folder `dir` lead to the same folder of the main client.
/// What stands in its place is only replaced if it is a link itself. The app's own folder has
/// to be there.
pub fn set_link(dir: &Path, main: &Path, path: &GamePath, hands: &Hands) -> Result<(), Reason> {
    let (link, target) = (path.under(dir), path.under(main));
    let failed = |e: &std::io::Error| reason_of(dir, &format!("making the link {path}"), e);
    match disk::look(&link).map_err(|e| failed(&e))?.map(|item| item.thing) {
        None => {}
        Some(Thing::Junction) if leads_to_same(dir, main, path) => return Ok(()),
        Some(thing) if thing.is_link() && thing.is_like_folder() => {}
        Some(_) => return Err(Reason::InTheWay { path: path.clone() }),
    }
    // It is made elsewhere: until it leads somewhere, a link is an empty folder. And if none
    // can be made here, the old one is not lost.
    let ready = Ours::of(dir).link();
    let swap = || {
        hands.remove_folder(&ready)?;
        hands.junction(&ready, &target)?;
        hands.remove_folder(&link)?;
        hands.rename(&ready, &link)
    };
    swap().map_err(|e| failed(&e))
}
