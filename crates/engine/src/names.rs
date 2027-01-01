//! Where the files of a patch go in a folder, under the names the folder already has.
//!
//! Patches and folders do not agree on the case of letters: `Online\map\map.gcs` is delivered
//! for a file that lies in `Online\Map`. And a file can have a second name that looks like
//! no name of it at all. So a file is looked for in the listing of its folder, and what is
//! found there decides.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gmc_game::{GamePath, fold};

use crate::disk::{self, Item, Thing};
use crate::reason::Reason;

/// The folders of a client as far as they were looked into.
pub struct Names<'a> {
    root: &'a Path,
    folders: HashMap<String, Folder>,
}

struct Folder {
    items: HashMap<String, Item>,
    there: bool,
}

/// Where a file goes.
#[derive(Debug, Clone)]
pub struct Spot {
    /// Its path, in the letters the folder has it in. What is not there yet is written as
    /// the patch writes it.
    pub path: GamePath,
    /// What is there now.
    pub there: Option<Item>,
    /// The folders that have to be made for it, the topmost first. Those that were named for
    /// an earlier file are not named again.
    pub missing: Vec<GamePath>,
}

impl<'a> Names<'a> {
    pub fn new(root: &'a Path) -> Names<'a> {
        Names { root, folders: HashMap::new() }
    }

    /// Finds the place of `path`. A link on the way there is an error: what is behind it
    /// belongs to another folder.
    pub fn find(&mut self, path: &GamePath) -> Result<Spot, Reason> {
        let mut missing = Vec::new();
        let mut at: Option<GamePath> = None;
        let mut parts = path.parts().peekable();
        while let Some(part) = parts.next() {
            let last = parts.peek().is_none();
            let root = self.root;
            let folder = self.folder(at.as_ref())?;
            let Some(item) = folder.items.get(&fold(part)) else {
                let path = join(at.as_ref(), part)?;
                // Windows finds something under a name that is not in the listing: it is
                // the second name of something that is.
                if folder.there && look(root, &path)?.is_some() {
                    return Err(Reason::SameFile { path });
                }
                if last {
                    return Ok(Spot { path, there: None, missing });
                }
                let made = Item { name: part.into(), thing: Thing::Folder, len: 0, modified: 0, read_only: false };
                folder.items.insert(fold(part), made);
                self.folders.insert(path.key(), Folder { items: HashMap::new(), there: false });
                missing.push(path.clone());
                at = Some(path);
                continue;
            };
            let path = join(at.as_ref(), &item.name.to_string_lossy())?;
            match item.thing {
                Thing::File if last => return Ok(Spot { path, there: Some(item.clone()), missing }),
                Thing::Folder if !last => at = Some(path),
                Thing::File | Thing::Folder => return Err(Reason::InTheWay { path }),
                Thing::Junction | Thing::Symlink { .. } => return Err(Reason::LinkInside { path }),
                Thing::Other(tag) => return Err(Reason::UnknownKind { path, tag }),
            }
        }
        // A path has at least one part, and the last one returns.
        Err(Reason::Internal(format!("{path} has no parts")))
    }

    /// The folders that are there and that a file was looked for in.
    pub fn seen(&self) -> impl Iterator<Item = PathBuf> {
        self.folders.iter().filter(|(_, folder)| folder.there).map(|(key, _)| self.root.join(key))
    }

    fn folder(&mut self, path: Option<&GamePath>) -> Result<&mut Folder, Reason> {
        let key = path.map(GamePath::key).unwrap_or_default();
        if !self.folders.contains_key(&key) {
            let dir = path.map_or_else(|| self.root.to_path_buf(), |path| path.under(self.root));
            let items = disk::list(&dir).map_err(|e| Reason::disk(format!("listing {key:?}"), &e))?;
            let items = items.into_iter().map(|item| (fold(&item.name.to_string_lossy()), item)).collect();
            self.folders.insert(key.clone(), Folder { items, there: true });
        }
        Ok(self.folders.get_mut(&key).expect("it was put there if it was not"))
    }
}

fn join(at: Option<&GamePath>, part: &str) -> Result<GamePath, Reason> {
    let joined = at.map_or_else(|| GamePath::new(part), |at| at.join(part));
    // Something in the folder has a name no patch would use, and a patch asks for it.
    joined.map_err(|bad| Reason::Internal(format!("the name {:?}", bad.0)))
}

fn look(root: &Path, path: &GamePath) -> Result<Option<Item>, Reason> {
    disk::look(&path.under(root)).map_err(|e| Reason::disk(format!("looking at {path}"), &e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn path(text: &str) -> GamePath {
        GamePath::new(text).unwrap()
    }

    #[test]
    fn files_are_found_under_the_names_the_folder_has() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("Online/Map")).unwrap();
        fs::write(dir.path().join("Online/Map/MAP.gcs"), "map").unwrap();
        let mut names = Names::new(dir.path());
        let spot = names.find(&path("online/map/map.gcs")).unwrap();
        assert_eq!((spot.path.as_str(), spot.there.unwrap().len), ("Online/Map/MAP.gcs", 3));

        // A new folder is made once, in the letters it is first asked for in.
        let spot = names.find(&path("ONLINE/New/Deep/a.gcs")).unwrap();
        assert_eq!(spot.missing, [path("Online/New"), path("Online/New/Deep")]);
        assert!(spot.there.is_none());
        let spot = names.find(&path("Online/NEW/deep/b.gcs")).unwrap();
        assert_eq!((spot.path.as_str(), spot.missing.len()), ("Online/New/Deep/b.gcs", 0));
        assert_eq!(names.seen().count(), 3);
    }

    #[test]
    fn what_is_in_the_way_is_told_apart() {
        let (dir, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        fs::create_dir_all(dir.path().join("Online/folder")).unwrap();
        fs::write(dir.path().join("file"), "").unwrap();
        disk::make_junction(&dir.path().join("Assets"), other.path()).unwrap();
        let mut names = Names::new(dir.path());
        assert_eq!(names.find(&path("Online/Folder")).unwrap_err(), Reason::InTheWay { path: path("Online/folder") });
        assert_eq!(names.find(&path("File/a")).unwrap_err(), Reason::InTheWay { path: path("file") });
        for behind in ["assets/a.AGF", "Assets"] {
            assert_eq!(names.find(&path(behind)).unwrap_err(), Reason::LinkInside { path: path("Assets") });
        }
    }
}
