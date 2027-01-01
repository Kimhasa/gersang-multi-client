//! What a folder the user has picked is good for.
//!
//! Nothing is changed and nothing is made for that, so it can be asked as often as the user
//! picks another folder.

use std::path::{Path, PathBuf};

use gmc_game::{Version, is_name};

use crate::apply::LONGEST;
use crate::client::{Client, Kind, Slot};
use crate::disk::{self, Id, Volume};
use crate::folder::{self, Sight};
use crate::look::LONGEST_IN_GAME;
use crate::places::is_reserved;
use crate::reason::{Broken, Overlap, Refusal};
use crate::settle::main_dir;

#[cfg(test)]
mod tests;

/// What a folder the user picked is good for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Judged {
    /// The folder as Windows names it once links and substituted drives are followed. This
    /// is the path to keep. One that is no path at all is given back as it was.
    pub dir: PathBuf,
    /// Why it cannot be used, whatever is in it.
    pub refused: Option<Refusal>,
    /// `None` where there is no such drive.
    pub drive: Option<Drive>,
    pub found: Found,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drive {
    /// `D:\`
    pub root: PathBuf,
    pub file_system: String,
    /// Whether clients can be made on it and patched.
    pub usable: bool,
    /// Whether a client there can be made by links.
    pub links: bool,
    pub network: bool,
    pub removable: bool,
    /// Whether the app may write to the folder, or make it where it is to be.
    pub writable: bool,
    pub free: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    /// There is no such folder. It is made.
    Nothing,
    Empty,
    /// A client. [`crate::adopt`] takes it over, and puts right what is wrong with its links.
    Client {
        kind: Kind,
        version: Version,
    },
    /// A client's folder that something is wrong with. It can be deleted from the app.
    Broken {
        why: Broken,
        version: Option<Version>,
    },
    /// Something else. The app neither uses nor deletes it.
    Other,
    Unreadable {
        code: i32,
    },
    /// It is, holds or lies in the folder of another client.
    Protected {
        slot: Slot,
        how: Overlap,
    },
}

/// Judges the folder `dir` for the client `slot`.
///
/// The main client is judged more leniently than the others where it is there already: the
/// game runs in it as it is, and nothing is made or deleted there.
pub fn judge(dir: &Path, slot: Slot, clients: &[Client]) -> Judged {
    let refused = |refusal, drive, found| Judged { dir: dir.to_path_buf(), refused: Some(refusal), drive, found };
    let (root, names) = match taken_apart(dir) {
        Ok(parts) => parts,
        Err(refusal) => return refused(refusal, None, Found::Nothing),
    };
    let named: PathBuf = [root].into_iter().chain(names.iter().map(PathBuf::from)).collect();
    let main = main_dir(clients).filter(|_| slot != Slot::Main);
    let Some(drive) = Drive::of(&named, main.as_deref()) else {
        return refused(Refusal::NoDrive, None, Found::Nothing);
    };
    if names.is_empty() {
        return refused(Refusal::DriveRoot, Some(drive), Found::Other);
    }

    let there = match disk::look(&named) {
        Ok(there) => there,
        Err(e) => {
            let found = Found::Unreadable { code: e.raw_os_error().unwrap_or(0) };
            return Judged { dir: named, refused: None, drive: Some(drive), found };
        }
    };
    // The folder of the game may be a link by which it was moved to another drive. Only what
    // it leads to counts then.
    let is_link = there.as_ref().is_some_and(|item| item.thing.is_link());
    let dir = if drive.network { named } else { final_name(&named, is_link && slot != Slot::Main) };

    let overlap = overlapping(&dir, clients.iter().filter(|client| client.slot != slot));
    let found = match overlap {
        Some((slot, how)) => Found::Protected { slot, how },
        None => found_in(&dir, slot, main.as_deref()),
    };
    let is_new = matches!(found, Found::Nothing | Found::Empty);
    let why = || {
        if drive.network {
            return Some(Refusal::Network);
        }
        if let Some((slot, how)) = overlap {
            return Some(Refusal::OtherClient { slot, how });
        }
        if slot == Slot::Main && !is_new {
            return None;
        }
        if is_link {
            return Some(Refusal::Link);
        }
        if is_reserved(&dir) {
            return Some(Refusal::NotAPath);
        }
        // What is picked for a client is beside something that is there. The folders above
        // that of the game are made along with it.
        if found == Found::Nothing && slot != Slot::Main && !dir.parent().is_some_and(Path::is_dir) {
            return Some(Refusal::NoParent);
        }
        if len(&dir) + 1 + LONGEST_IN_GAME > LONGEST {
            return Some(Refusal::TooLong);
        }
        (is_new && disk::is_synced(&dir)).then_some(Refusal::Synced)
    };
    Judged { refused: why(), dir, drive: Some(drive), found }
}

/// What is in the folder `dir`, for the client `slot`.
fn found_in(dir: &Path, slot: Slot, main: Option<&Path>) -> Found {
    let form = match folder::see(dir, slot == Slot::Main, main) {
        Err(e) => return Found::Unreadable { code: e.raw_os_error().unwrap_or(0) },
        Ok(Sight::Nothing) => return Found::Nothing,
        Ok(Sight::Empty) => return Found::Empty,
        Ok(Sight::Other) => return Found::Other,
        Ok(Sight::Client(form)) => form,
    };
    // A client with links is of the version of the main one, or will be once it is taken over.
    let of_main = || main.filter(|_| form.kind == Kind::Linked).and_then(|main| folder::version_in(main).ok()?);
    match (form.broken, form.version.or_else(of_main)) {
        (Some(why), _) if !why.adopting_helps() => Found::Broken { why, version: form.version },
        (_, Some(version)) => Found::Client { kind: form.kind, version },
        (why, None) => Found::Broken { why: why.unwrap_or(Broken::VersionUnreadable), version: None },
    }
}

/// The drive of a full path such as `D:\Games\Gersang2`, and the names behind it.
pub fn taken_apart(dir: &Path) -> Result<(PathBuf, Vec<String>), Refusal> {
    // Windows takes either stroke, and what is typed or pasted has both.
    let text = dir.to_str().ok_or(Refusal::NotAPath)?.replace('/', r"\");
    if text.starts_with(r"\\?\") || text.starts_with(r"\\.\") {
        return Err(Refusal::NotAPath);
    }
    if text.starts_with(r"\\") {
        return Err(Refusal::Network);
    }
    // Without the stroke behind the colon it would start from wherever the app is.
    let (drive, rest) = text.split_once(r":\").ok_or(Refusal::NotAPath)?;
    if drive.len() != 1 || !drive.starts_with(|letter: char| letter.is_ascii_alphabetic()) {
        return Err(Refusal::NotAPath);
    }
    let root = PathBuf::from(format!(r"{}:\", drive.to_ascii_uppercase()));
    let rest = rest.strip_suffix('\\').unwrap_or(rest);
    if rest.is_empty() {
        return Ok((root, Vec::new()));
    }
    let names: Vec<String> = rest.split('\\').map(str::to_owned).collect();
    if names.iter().any(|name| name.is_empty() || name == "." || name == "..") {
        return Err(Refusal::NotAPath);
    }
    match names.iter().find(|name| !is_name(name)) {
        Some(part) => Err(Refusal::BadName { part: part.clone() }),
        None => Ok((root, names)),
    }
}

/// `path` with every link on the way to it followed. What is not there yet stays as it is
/// written, and so does a link that the path itself is, where that is asked for.
pub fn final_name(path: &Path, keep_link: bool) -> PathBuf {
    let from = if keep_link { path.parent().unwrap_or(path) } else { path };
    let followed = disk::nearest(from).and_then(|there| {
        let rest = path.strip_prefix(there).ok()?;
        let there = disk::final_path(there).ok()?;
        // Joined with nothing it would end in a stroke.
        Some(if rest.as_os_str().is_empty() { there } else { there.join(rest) })
    });
    followed.unwrap_or_else(|| path.to_path_buf())
}

/// The first of `clients` whose folder is `dir`, lies in it or holds it.
///
/// W07: that is told by what the folders are, and by their paths only where one of them is
/// not there: the same folder can be reached by many.
pub fn overlapping<'a>(dir: &Path, clients: impl Iterator<Item = &'a Client>) -> Option<(Slot, Overlap)> {
    let own = Id::of(dir).ok();
    let above = disk::ids_above(dir).unwrap_or_default();
    let mut clients: Vec<&Client> = clients.collect();
    clients.sort_by_key(|client| client.slot);
    clients.into_iter().find_map(|client| {
        let how = match Id::of(&client.dir) {
            Ok(id) if own == Some(id) => Overlap::Same,
            Ok(id) if above.contains(&id) => Overlap::Inside,
            Ok(_) if own.is_some_and(|own| disk::ids_above(&client.dir).is_ok_and(|above| above.contains(&own))) => {
                Overlap::Around
            }
            Ok(_) if own.is_some() => return None,
            _ => match (disk::is_inside(dir, &client.dir), disk::is_inside(&client.dir, dir)) {
                (true, true) => Overlap::Same,
                (true, false) => Overlap::Inside,
                (false, true) => Overlap::Around,
                (false, false) => return None,
            },
        };
        Some((client.slot, how))
    })
}

/// The length of a path in the units Windows counts in.
pub fn len(path: &Path) -> usize {
    std::os::windows::ffi::OsStrExt::encode_wide(path.as_os_str()).count()
}

impl Drive {
    /// The drive of `dir`, which need not be there itself.
    fn of(dir: &Path, main: Option<&Path>) -> Option<Drive> {
        let volume = Volume::of(dir).ok()?;
        let there = disk::nearest(dir)?;
        let usable = volume.is_ntfs() && !volume.network && !disk::is_case_sensitive(there);
        // A link can lead to another drive of this PC, and to no other PC's.
        let can_lead_to = |main: &Path| Volume::of(main).is_ok_and(|volume| volume.links);
        let may_write = if there == dir { disk::try_fill(dir) } else { disk::try_make_folder(there) };
        Some(Drive {
            usable,
            links: usable && volume.links && main.is_none_or(can_lead_to),
            network: volume.network,
            removable: volume.removable,
            writable: may_write.is_ok(),
            free: volume.free,
            file_system: volume.file_system,
            root: volume.root,
        })
    }
}
