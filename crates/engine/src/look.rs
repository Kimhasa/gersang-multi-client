//! Looking at a client's folder without changing anything.

use std::path::Path;

use gmc_game::{GamePath, LAUNCHER, NEXT_LAUNCHER, Version, fold, missing_in};

use crate::apply::LONGEST;
use crate::client::{Client, Kind, Slot};
use crate::disk::{self, Id, Thing, Volume};
use crate::folder::{self, Form, HALVES, Sight, has_drive, version_in};
use crate::ours::{Fitted, Ours};
use crate::plan::Planned;
use crate::reason::{Broken, Reason, Refusal};
use crate::record::Record;
use crate::settle::{Prepared, kept_in, main_dir};

#[cfg(test)]
mod tests;

/// What a client's folder is like.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Look {
    pub state: State,
    /// `None` where the folder is not there or is no client's.
    pub kind: Option<Kind>,
    /// Not to be shown as the client's version while a patch is cut off in it.
    pub version: Option<Version>,
    pub prepared: Option<Prepared>,
    /// Why the engine will not be able to patch this folder, whatever the patch: the app has
    /// no rights to it, or its drive is not NTFS. [`Reason::official_can`] says whether the
    /// official launcher will.
    pub unpatchable: Option<Reason>,
    /// Things to tell of that do not keep the client from being started.
    pub hints: Vec<Hint>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Whole,
    /// A linked client whose own files are not those of the main client's version. It must
    /// not be started before it was fitted: see [`crate::patch`] and [`crate::fit`].
    NeedsFit,
    /// The folder is not there. `drive` says that its drive is not either.
    Gone {
        drive: bool,
    },
    /// It must not be started or patched as it is.
    Broken(Broken),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hint {
    /// The main client's folder here holds less than when the linked client was fitted. Files
    /// were deleted in it, maybe through the linked client's folder.
    SharedDataShrunk { folder: GamePath },
    /// These programs of the main client have changed since the linked client was fitted, and
    /// not by a patch of the app. Fitting it takes them over.
    MainChanged { paths: Vec<GamePath> },
    /// Files that a patch or a mending displaced are kept in the folder.
    Kept { bytes: u64 },
    /// These files a patch brought are not there any more or have another size.
    DeliveredDiffer { paths: Vec<GamePath> },
    /// A cloud service keeps the folder in step with its own copy. It may hold files while
    /// they are patched, or take them away until they are asked for.
    Synced,
}

/// Looks at the folder of `slot`. Reads the folder and changes nothing.
pub fn look(clients: &[Client], slot: Slot, records: &Path) -> Look {
    let nothing =
        |state| Look { state, kind: None, version: None, prepared: None, unpatchable: None, hints: Vec::new() };
    let Some(client) = clients.iter().find(|client| client.slot == slot) else {
        return nothing(State::Gone { drive: false });
    };
    let main = main_dir(clients).filter(|_| slot != Slot::Main);
    let form = match folder::see(&client.dir, slot == Slot::Main, main.as_deref()) {
        Err(e) => return nothing(State::Broken(Broken::Unreadable { code: e.raw_os_error().unwrap_or(0) })),
        Ok(Sight::Nothing) => return nothing(State::Gone { drive: !has_drive(&client.dir) }),
        Ok(Sight::Empty | Sight::Other) => {
            let what = missing_in(&client.dir).unwrap_or(LAUNCHER);
            return nothing(State::Broken(Broken::Missing { what }));
        }
        Ok(Sight::Client(form)) => form,
    };
    let (ours, id) = (Ours::of(&client.dir), Id::of(&client.dir).ok());
    let mut unpatchable = why_unpatchable(&client.dir);
    let state = match &form.broken {
        // The game does not mind where the folder's data comes from. Only patching does.
        Some(Broken::LinkInside { path }) => {
            unpatchable.get_or_insert(Reason::LinkInside { path: path.clone() });
            State::Whole
        }
        Some(broken) => State::Broken(broken.clone()),
        None if form.needs_fit(main.as_deref().and_then(|main| version_in(main).ok().flatten())) => State::NeedsFit,
        None => State::Whole,
    };
    let kept = if ours.exists().is_ok() { kept_in(&ours) } else { 0 };
    let mut hints: Vec<Hint> = (kept > 0).then_some(Hint::Kept { bytes: kept }).into_iter().collect();
    hints.extend(disk::is_synced(&client.dir).then_some(Hint::Synced));
    let mut prepared = None;
    if let (Some(id), None) = (id, &form.broken) {
        prepared = Prepared::read(&ours, id, form.version);
        hints.extend(differing(&client.dir, records, id, form.version));
        if let (Kind::Linked, Some(main)) = (form.kind, &main) {
            hints.extend(main_differs(&ours, id, main, &form));
        }
    }
    Look { state, kind: Some(form.kind), version: form.version, prepared, unpatchable, hints }
}

/// The longest path any file of the game has had so far, counted from its folder.
pub const LONGEST_IN_GAME: usize = 82;

/// Why no patch at all can be put into the folder `dir` by the engine.
pub fn why_unpatchable(dir: &Path) -> Option<Reason> {
    let volume = match Volume::of(dir) {
        Ok(volume) => volume,
        Err(e) => return Some(Reason::disk("asking about the drive", &e)),
    };
    if volume.network {
        return Some(Reason::Refused(Refusal::Network));
    }
    if !volume.is_ntfs() {
        return Some(Reason::FileSystem { name: volume.file_system });
    }
    if dir.as_os_str().to_string_lossy().encode_utf16().count() + 1 + LONGEST_IN_GAME > LONGEST {
        return Some(Reason::PathTooLong { path: dir.to_path_buf() });
    }
    for folder in [dir.to_path_buf()].into_iter().chain(HALVES.iter().map(|half| dir.join(half))) {
        if !folder.is_dir() {
            continue;
        }
        if disk::is_case_sensitive(&folder) {
            return Some(Reason::CaseSensitive { folder });
        }
        if let Err(e) = disk::try_fill(&folder) {
            return Some(crate::ours::no_rights("looking whether files can be made", &e));
        }
    }
    None
}

/// Files of the last patches that are not as they were delivered, going by their lengths.
fn differing(dir: &Path, records: &Path, root: Id, version: Option<Version>) -> Option<Hint> {
    let record = Record::read(records, root, version?)?;
    let is_as_delivered = |path: &GamePath, size: u64| {
        disk::look(&path.under(dir))
            .is_ok_and(|item| item.is_some_and(|item| item.thing == Thing::File && item.len == size))
    };
    // Whoever puts a new launcher in its place takes it away from here.
    let is_to_stay = |file: &Planned| file.path.key() != fold(NEXT_LAUNCHER);
    let differ = record.files.into_iter().filter(|file| is_to_stay(file) && !is_as_delivered(&file.path, file.size));
    let paths: Vec<GamePath> = differ.map(|file| file.path).collect();
    (!paths.is_empty()).then_some(Hint::DeliveredDiffer { paths })
}

/// What has changed in the main client since this one was fitted to it (W03).
fn main_differs(ours: &Ours, root: Id, main: &Path, form: &Form) -> Vec<Hint> {
    let Some(then) = Fitted::read(ours, root).filter(|then| Some(then.version) == form.version) else {
        return Vec::new();
    };
    let now = Fitted::of(root, main, then.version);
    if version_in(main).ok().flatten() != Some(then.version) {
        // The version says so already.
        return Vec::new();
    }
    let count = |folder: &GamePath| now.shared.iter().find(|(path, _)| path == folder).map_or(0, |(_, count)| *count);
    let shrunk = then.shared.iter().filter(|(folder, before)| count(folder) < *before);
    let mut hints: Vec<Hint> = shrunk.map(|(folder, _)| Hint::SharedDataShrunk { folder: folder.clone() }).collect();
    // One that is gone cannot be taken over.
    let changed = now.programs.iter().filter(|stamp| !then.programs.contains(stamp));
    let paths: Vec<GamePath> = changed.map(|stamp| stamp.path.clone()).collect();
    if !paths.is_empty() {
        hints.push(Hint::MainChanged { paths });
    }
    hints
}
