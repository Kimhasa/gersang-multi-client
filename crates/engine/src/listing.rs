//! What is in the main client's folder, as far as other clients are made from it.

use std::path::Path;

use gmc_game::{GamePath, MARK, Stop, fold};

use crate::disk::{self, Thing};
use crate::folder::{GUARD, HALVES, SHARED, is_run_time};
use crate::ours::{FOLDER, Stamp};
use crate::reason::Reason;

/// The files and folders another client gets from the main one. What running the game leaves
/// behind is not among them, nor is the mark that says the version: that one is written last.
#[derive(Debug, Default)]
pub struct Listing {
    /// The folders that linked clients share, in the letters they have in this one.
    pub shared: Vec<GamePath>,
    /// Folders that are none of those known. They are copied for every client: one that is
    /// linked and should not be mixes up the clients in ways that are hard to find, and one
    /// that is copied only takes room.
    pub unknown: Vec<GamePath>,
    /// The folders, those above others first.
    pub folders: Vec<GamePath>,
    pub files: Vec<Stamp>,
}

impl Listing {
    /// Lists the main client. What is in its shared folders is only gone through `with_shared`.
    ///
    /// Fails where there is a link in it: what is behind that belongs to something else.
    pub fn of(main: &Path, with_shared: bool, stop: Stop) -> Result<Listing, Reason> {
        let mut listing = Listing::default();
        listing.go_in(main, None, with_shared, stop)?;
        Ok(listing)
    }

    fn go_in(&mut self, main: &Path, at: Option<&GamePath>, with_shared: bool, stop: Stop) -> Result<(), Reason> {
        if stop() {
            return Err(Reason::Stopped);
        }
        let dir = at.map_or_else(|| main.to_path_buf(), |at| at.under(main));
        let items = disk::list(&dir).map_err(|e| Reason::disk("listing the main client", &e))?;
        for item in items {
            let name = item.name.to_string_lossy();
            if at.is_none() && (is_run_time(&name) || fold(&name) == fold(FOLDER)) {
                continue;
            }
            // What has a name that no path of the game can have is none of the game's.
            let Ok(path) = at.map_or_else(|| GamePath::new(&name), |at| at.join(&name)) else { continue };
            match item.thing {
                Thing::File if path.key() == fold(MARK) => {}
                Thing::File => self.files.push(Stamp { path, len: item.len, modified: item.modified }),
                Thing::Folder => {
                    let is_shared = SHARED.iter().any(|folder| fold(folder) == path.key());
                    if is_shared {
                        self.shared.push(path.clone());
                        if !with_shared {
                            continue;
                        }
                    } else if is_unknown(&path) {
                        self.unknown.push(path.clone());
                    }
                    self.folders.push(path.clone());
                    self.go_in(main, Some(&path), with_shared, stop)?;
                }
                Thing::Junction | Thing::Symlink { .. } => return Err(Reason::LinkInside { path }),
                Thing::Other(tag) => return Err(Reason::UnknownKind { path, tag }),
            }
        }
        Ok(())
    }
}

/// Whether a folder that is not shared is none of those the game is known to have. What is
/// further down belongs to the folder it is in.
fn is_unknown(path: &GamePath) -> bool {
    let is = |known: &str| fold(known) == path.key();
    let is_in_half = HALVES.iter().any(|half| path.parent().is_some_and(|parent| parent.key() == fold(half)));
    match path.parts().count() {
        1 => !is(GUARD) && !HALVES.iter().any(|half| is(half)),
        2 => is_in_half && !is("Assets/Config"),
        _ => false,
    }
}
