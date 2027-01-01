//! Deleting the folder of a client, and nothing that is behind a link in it.
//!
//! Whatever is deleted goes through [`empty`], here and where the making of a client is
//! undone. It takes every link out of the folder before it deletes the first file, so that
//! from then on no way leads out of the folder any more, and it keeps every folder it is in
//! open, so that nobody can put a link in the place of one meanwhile.

use std::fs::File;
use std::path::{Path, PathBuf};

use gmc_game::{GAME, GamePath, LAUNCHER, NEXT_LAUNCHER, PATCHER, Stop, fold};

use crate::client::{Client, Slot};
use crate::disk::{self, Id, Item, Thing, Volume};
use crate::folder::{self, GUARD, HALVES, Sight, has_drive, is_run_time, leads_to_same};
use crate::hands::{Hands, when_free};
use crate::host::{Host, Stage};
use crate::judge::{final_name, overlapping, taken_apart};
use crate::meter::Meter;
use crate::ours::{FOLDER, Lock, Made, Marker, Ours, no_rights};
use crate::places::is_reserved;
use crate::pool;
use crate::reason::{Broken, Overlap, Reason, Refusal};
use crate::settle::main_dir;
use crate::usage::runs_in;

#[cfg(test)]
mod tests;

/// What deleting a folder left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deleted {
    /// Things in the folder that are none of the game's. They are still there, and so is the
    /// folder.
    pub left: Vec<String>,
}

/// The files the game is known to have at the top of its folder, or to have had there, and
/// what Windows adds to any folder. What else is there may be the user's own.
const TOP: [&str; 15] = [
    GAME,
    LAUNCHER,
    NEXT_LAUNCHER,
    PATCHER,
    "zlib.dll",
    "gersang.gcs",
    "system.gcs",
    "system.gts",
    "Korean.gts",
    "GerSangKR.ini",
    "ServerProfile.ini",
    "run.ico",
    "config.ln",
    "Thumbs.db",
    "desktop.ini",
];

/// Deletes a client's folder, never through a link and never anything of the main client.
/// `dir` need not be a client's yet: the folder that is in the way of a new one is deleted
/// with this too. Stopping it leaves the folder half deleted; it is then only good for being
/// deleted.
///
/// A folder the app has made goes with everything in it. From another only what is known to be
/// the game's goes, and what is left is told of.
pub fn delete(clients: &[Client], dir: &Path, host: &dyn Host) -> Result<Deleted, Reason> {
    let hands = Hands::new(host);
    let meter = Meter::new(host);
    let stop = || host.stop();
    meter.stage(Stage::Delete, 0, 0, 0.0);
    let dir = &may_delete(clients, dir)?;
    if let Some(used) = runs_in(dir, clients, host) {
        return Err(Reason::InUse(used));
    }
    let failed = |e: &std::io::Error| no_rights("looking at the folder", e);
    let root = Id::of(dir).map_err(|e| failed(&e))?;
    let slot = clients.iter().find(|client| Id::of(&client.dir).is_ok_and(|id| id == root)).map(|client| client.slot);
    let client = Client::new(slot.unwrap_or(Slot::Second), dir);

    let ours = Ours::of(dir);
    unlink_ours(&ours, &hands)?;
    let lock = ours.lock(client.slot, &hands)?;
    let kind = match folder::see(dir, false, None) {
        Ok(Sight::Client(form)) => form.kind,
        _ => return Err(Reason::ChangedOutside),
    };
    let known = Marker::known(&ours, kind, root);

    let main = main_dir(clients).unwrap_or_default();
    let names: Vec<String> = disk::list(&main).unwrap_or_default().iter().map(|item| key(&item.name)).collect();
    let is_known = |item: &Item| {
        let name = item.name.to_string_lossy();
        if known.own {
            return true;
        }
        if item.thing.is_link() {
            // One that leads into the main client was set by whoever made this one, whatever
            // it is called. Another may be the user's.
            let is_like_main = GamePath::new(&name).is_ok_and(|path| leads_to_same(dir, &main, &path));
            return is_like_main || is_of_game(&name);
        }
        is_of_game(&name) || item.thing == Thing::File && names.contains(&key(&item.name))
    };
    let begin = || begin(known.clone(), &ours, &hands);
    let left = empty(dir, &is_known, &begin, &hands, &stop, &meter)?;
    close(dir, lock, &hands)?;
    if left.is_empty() {
        // Someone may have it open, and then it stays as an empty one.
        let _ = hands.remove_folder(dir);
    }
    meter.end();
    Ok(Deleted { left })
}

/// Has the folder say that it is being deleted, before the first thing in it goes. It would
/// pass for a client otherwise, with half of its files gone.
fn begin(marker: Marker, ours: &Ours, hands: &Hands) -> Result<(), Reason> {
    let written = Marker { made: Made::Deleting, ..marker }.write(ours, hands);
    written.map_err(|e| no_rights("writing down that it is deleted", &e))
}

/// Whether something of this name at the top of a client's folder is the game's.
fn is_of_game(name: &str) -> bool {
    let is = |known: &&str| fold(known) == fold(name);
    is_run_time(name) || HALVES.iter().chain(&["DLL", GUARD]).chain(&TOP).any(is)
}

fn key(name: &std::ffi::OsStr) -> String {
    fold(&name.to_string_lossy())
}

/// Finds out whether the folder is one that may be deleted, and where it really is.
fn may_delete(clients: &[Client], dir: &Path) -> Result<PathBuf, Reason> {
    let refused = |refusal| Err(Reason::Refused(refusal));
    let (root, names) = taken_apart(dir).map_err(Reason::Refused)?;
    if names.is_empty() {
        return refused(Refusal::DriveRoot);
    }
    let named: PathBuf = [root].into_iter().chain(names.into_iter().map(PathBuf::from)).collect();
    let failed = |e: &std::io::Error| Reason::disk("looking at the folder", e);
    match disk::look(&named).map_err(|e| failed(&e))? {
        None => return Err(Reason::NoFolder { drive: !has_drive(&named) }),
        Some(item) if item.thing.is_link() => return refused(Refusal::Link),
        Some(_) => {}
    }
    if Volume::of(&named).map_err(|e| failed(&e))?.network {
        // Who runs what on another PC cannot be found out.
        return refused(Refusal::Network);
    }
    let dir = final_name(&named, false);
    // The folder of another client than the main one is what is deleted here. It is not to
    // hold one, or to lie in one.
    if let Some((slot, how)) = overlapping(&dir, clients.iter())
        && (slot == Slot::Main || how != Overlap::Same)
    {
        return refused(Refusal::OtherClient { slot, how });
    }
    if is_reserved(&dir) {
        return refused(Refusal::NotAPath);
    }
    let main = main_dir(clients);
    match folder::see(&dir, false, main.as_deref()).map_err(|e| failed(&e))? {
        Sight::Client(_) => {}
        Sight::Nothing => return Err(Reason::NoFolder { drive: false }),
        Sight::Empty | Sight::Other => {
            return Err(Reason::NotAClient { missing: gmc_game::missing_in(&dir).unwrap_or(LAUNCHER) });
        }
    }
    let root = Id::of(&dir).map_err(|e| failed(&e))?;
    for client in clients.iter().filter(|client| Id::of(&client.dir).ok() != Some(root)) {
        let links = folder::links_in(&client.dir).unwrap_or_default();
        let leads_here =
            |link: &GamePath| disk::ids_above(&link.under(&client.dir)).is_ok_and(|above| above.contains(&root));
        if links.iter().any(leads_here) {
            return refused(Refusal::OtherClient { slot: client.slot, how: Overlap::Around });
        }
    }
    Ok(dir)
}

/// Takes away links that stand in the place of the app's own folder. Others link whatever is
/// at the top of the main client's folder.
pub fn unlink_ours(ours: &Ours, hands: &Hands) -> Result<(), Reason> {
    for dir in [ours.dir.clone(), ours.work(), ours.fresh(), ours.aside(), ours.kept()] {
        let failed = |e: &std::io::Error| no_rights("looking at the app's own folder", e);
        let found = disk::look(&dir).map_err(|e| failed(&e))?;
        if found.is_some_and(|item| item.thing.is_link() && item.thing.is_like_folder()) {
            hands.remove_folder(&dir).map_err(|e| failed(&e))?;
        }
    }
    Ok(())
}

/// Removes a folder the app has made itself, with everything in it.
pub fn remove_own(client: &Client, hands: &Hands, meter: &Meter, with_root: bool) -> Result<(), Reason> {
    let (dir, ours) = (&client.dir, Ours::of(&client.dir));
    let lock = ours.lock(client.slot, hands)?;
    let root = Id::of(dir).map_err(|e| Reason::disk("looking at the folder", &e))?;
    let marker =
        Marker::read(&ours, root).whole().filter(|marker| marker.own).ok_or(Reason::Broken(Broken::NotOurs))?;
    let begin = || begin(marker.clone(), &ours, hands);
    // Whoever asked for it to stop wants just this.
    empty(dir, &|_| true, &begin, hands, &|| false, meter)?;
    close(dir, lock, hands)?;
    if with_root {
        let _ = hands.remove_folder(dir);
    }
    Ok(())
}

/// Removes the app's own folder. What says that the client is being deleted goes last.
fn close(root: &Path, lock: Lock, hands: &Hands) -> Result<(), Reason> {
    drop(lock);
    let ours = Ours::of(root);
    let marker = ours.marker();
    let left = |path: &Path, e: &std::io::Error| match disk::is_in_use(e) {
        true => Reason::Leftover { path: path.to_path_buf() },
        false => Reason::disk("removing the app's own files", e),
    };
    for item in disk::list(&ours.dir).map_err(|e| left(&ours.dir, &e))? {
        let path = ours.dir.join(&item.name);
        if path == marker {
            continue;
        }
        let removed = match item.thing {
            Thing::Folder => hands.clear(&path),
            thing if thing.is_like_folder() => hands.remove_folder(&path).map_err(|e| (path, e)),
            _ => hands.remove_file(&path).map_err(|e| (path, e)),
        };
        removed.map_err(|(path, e)| left(&path, &e))?;
    }
    hands.remove_file(&marker).map_err(|e| left(&marker, &e))?;
    hands.remove_folder(&ours.dir).map_err(|e| left(&ours.dir, &e))
}

/// What is in a folder.
#[derive(Default)]
struct Inside {
    /// The folders in it, those in others first, each kept open.
    folders: Vec<(PathBuf, File)>,
    links: Vec<(PathBuf, Thing)>,
    files: Vec<PathBuf>,
    /// What is at the top and is not to be deleted.
    left: Vec<String>,
}

/// Deletes what is in the folder `root`, but for the app's own folder and what `is_known`
/// says no to of the things at its top. Those are named in the answer. `begin` is called once
/// everything was looked at, right before the first thing is deleted.
///
/// Nothing is deleted if there is anything in it that is redirected in another way than by a
/// link, for nobody knows where to.
pub fn empty(
    root: &Path,
    is_known: &dyn Fn(&Item) -> bool,
    begin: &dyn Fn() -> Result<(), Reason>,
    hands: &Hands,
    stop: Stop,
    meter: &Meter,
) -> Result<Vec<String>, Reason> {
    let held = disk::hold_folder(root).map_err(|e| failed(root, root, &e))?;
    let first = inside(root, is_known, stop)?;
    begin()?;
    for (link, thing) in &first.links {
        let removed = match thing.is_like_folder() {
            true => hands.remove_folder(link),
            false => hands.remove_file(link),
        };
        removed.map_err(|e| failed(root, link, &e))?;
    }
    // Looked at once more, for from here on every file that is found goes.
    let found = inside(root, is_known, stop)?;
    if let Some((link, _)) = found.links.first() {
        return Err(Reason::LinkInside { path: name_of(root, link)? });
    }
    drop(first);
    meter.stage(Stage::Delete, 0, (found.files.len() + found.folders.len()) as u32, 1.0);
    pool::each(&found.files, pool::threads(), |file| {
        if stop() {
            return Err(Reason::Stopped);
        }
        when_free(|| hands.remove_file(file)).map_err(|e| failed(root, file, &e))?;
        meter.add(0, 1);
        Ok(())
    })?;
    for (folder, held) in found.folders {
        if stop() {
            return Err(Reason::Stopped);
        }
        drop(held);
        when_free(|| hands.remove_folder(&folder)).map_err(|e| failed(root, &folder, &e))?;
        meter.add(0, 1);
    }
    drop(held);
    Ok(found.left)
}

fn inside(root: &Path, is_known: &dyn Fn(&Item) -> bool, stop: Stop) -> Result<Inside, Reason> {
    let mut inside = Inside::default();
    for item in disk::list(root).map_err(|e| failed(root, root, &e))? {
        if key(&item.name) == fold(FOLDER) {
            continue;
        }
        if is_known(&item) {
            inside.add(root, root, &item, stop)?;
        } else {
            inside.left.push(item.name.to_string_lossy().into_owned());
        }
    }
    Ok(inside)
}

impl Inside {
    fn add(&mut self, root: &Path, dir: &Path, item: &Item, stop: Stop) -> Result<(), Reason> {
        let path = dir.join(&item.name);
        match item.thing {
            Thing::File => self.files.push(path),
            Thing::Junction | Thing::Symlink { .. } => self.links.push((path, item.thing)),
            Thing::Other(tag) => return Err(Reason::UnknownKind { path: name_of(root, &path)?, tag }),
            Thing::Folder => {
                if stop() {
                    return Err(Reason::Stopped);
                }
                // By now it may be another one than the one that was listed.
                let held = disk::hold_folder(&path).map_err(|e| failed(root, &path, &e))?;
                for item in disk::list(&path).map_err(|e| failed(root, &path, &e))? {
                    self.add(root, &path, &item, stop)?;
                }
                self.folders.push((path, held));
            }
        }
        Ok(())
    }
}

/// The path of something in the folder `root`, for whoever is told of it.
fn name_of(root: &Path, path: &Path) -> Result<GamePath, Reason> {
    let inside = path.strip_prefix(root).unwrap_or(path).to_string_lossy();
    GamePath::new(&inside).map_err(|bad| Reason::Disk { code: 0, what: format!("deleting {:?}", bad.0) })
}

fn failed(root: &Path, path: &Path, e: &std::io::Error) -> Reason {
    match name_of(root, path) {
        Ok(path) if disk::is_in_use(e) => Reason::Held { path },
        _ => Reason::disk("deleting the folder", e),
    }
}
