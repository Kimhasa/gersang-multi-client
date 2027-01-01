//! What the files of a client should be, going by what the server has for its version.
//!
//! The list of the full install tells it of every file, and the patches since then of those
//! they have brought. A file that neither tells of is not known, and nothing is said about it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use gmc_game::{GamePath, Install, LAUNCHER, MARK, PROGRAMS, Packed, Server, ServerError, Stop, Version, fold};

use crate::catalog::Catalog;
use crate::folder::{is_program, is_shared};
use crate::plan::Planned;
use crate::reason::Reason;

/// Files Windows itself makes and changes. Some of them got into the game by mistake.
const OF_WINDOWS: [&str; 2] = ["thumbs.db", "desktop.ini"];

/// What the files of a client of one version should be.
#[derive(Debug, Default)]
pub struct Basis {
    /// By the keys of their paths.
    files: HashMap<String, Due>,
    /// Everything the server has ever delivered as the launcher. It is not of the folder's
    /// version: it brings itself up to date before it does anything for the folder.
    launchers: Vec<(u64, u32)>,
}

/// What a file should be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Due {
    /// With the patch it can be fetched from by itself, if there is one.
    pub file: Planned,
    /// The block of the full install it can only be had from, where there is no such patch.
    pub block: Option<u32>,
    /// F05: whether nothing is wrong where it is not there. Patches have brought some files
    /// that a game installed since then does not have.
    pub can_lack: bool,
}

impl Due {
    /// Whether the file is one that has to hold what was delivered. The others are settings,
    /// and the game's guard, which brings itself up to date.
    pub fn is_fixed(&self) -> bool {
        is_fixed(&self.file.path)
    }

    /// Whether these are the length and the CRC-32 it should have.
    fn is(&self, size: u64, crc: u32) -> bool {
        (self.file.size, self.file.crc) == (size, crc)
    }
}

/// Whether the file at `path` holds what was delivered as long as nothing damages it.
pub fn is_fixed(path: &GamePath) -> bool {
    is_shared(path) || is_program(path)
}

/// Whether nothing is said about the file at `path`, whatever the server has of it: the mark,
/// which says what all the others should be, and what is not the game's.
pub fn is_nobodys(path: &GamePath) -> bool {
    path.key() == fold(MARK) || OF_WINDOWS.contains(&fold(path.name()).as_str())
}

impl Basis {
    /// Works out what the files of a client of `version` should be. `install` is the list of
    /// the full install, if there is one that can be read.
    ///
    /// Fails with [`Reason::MissingPatches`] where a patch between the install and the client
    /// may be missing on the server: what is in it nobody can say.
    pub fn of(catalog: &mut Catalog, install: Option<&Install>, version: Version, stop: Stop) -> Result<Basis, Reason> {
        match install.and_then(|install| Some((install, install.version()?))) {
            Some((install, installed)) => Basis::over(catalog, install, installed, version, stop),
            None => Basis::of_patches(catalog, version, stop),
        }
    }

    /// What a file should be. `None` where that is not known.
    pub fn get(&self, path: &GamePath) -> Option<&Due> {
        self.files.get(&path.key())
    }

    pub fn files(&self) -> impl Iterator<Item = (&String, &Due)> {
        self.files.iter()
    }

    /// The lengths and CRC-32s with which a file is what it should be: several where it is the
    /// launcher, and one for every other.
    pub fn contents(&self, due: &Due) -> impl Iterator<Item = (u64, u32)> {
        let is_launcher = due.file.path.key() == fold(LAUNCHER);
        let others = if is_launcher { &self.launchers[..] } else { &[] };
        [(due.file.size, due.file.crc)].into_iter().chain(others.iter().copied())
    }

    fn put(&mut self, mut due: Due) {
        if is_nobodys(&due.file.path) {
            return;
        }
        let key = due.file.path.key();
        // Patches do not mind the case of letters. The install has them as they are used.
        if let Some(known) = self.files.get(&key) {
            due.file.path = known.file.path.clone();
        }
        self.files.insert(key, due);
    }

    fn note_launcher(&mut self, catalog: &Catalog, version: Version) {
        let launchers = catalog.newest(&[version]).into_iter().filter(|file| file.path.key() == fold(LAUNCHER));
        self.launchers.extend(launchers.map(|file| (file.size, file.crc)));
    }

    /// The install, with the patches between its version and that of the client on top of it
    /// or taken away from it.
    fn over(
        catalog: &mut Catalog,
        install: &Install,
        installed: Version,
        version: Version,
        stop: Stop,
    ) -> Result<Basis, Reason> {
        let mut basis = Basis::default();
        let mut in_blocks = 0;
        for (block, number) in install.blocks.iter().zip(0..) {
            in_blocks = in_blocks.max(block.files.end);
            for file in install.files.get(block.files.clone()).unwrap_or_default() {
                basis.put(due(file, Some(number)));
            }
        }
        for file in install.files.get(in_blocks..).unwrap_or_default() {
            basis.put(due(file, None));
        }
        let launcher = basis.files.get(&fold(LAUNCHER)).map(|due| (due.file.size, due.file.crc));
        basis.launchers.extend(launcher);

        let (from, to) = (installed.min(version), installed.max(version));
        let mut between = catalog.after(from, stop)?;
        between.retain(|version| *version <= to);
        catalog.load(&between, stop)?;
        let older = catalog.older(from, stop)?;
        older.iter().chain(&between).for_each(|version| basis.note_launcher(catalog, *version));

        // What the older patches have brought is in the install. A few files of theirs are
        // not: the game does without them by now.
        let mut can_lack = HashSet::new();
        for file in catalog.newest(&older) {
            match basis.files.get_mut(&file.path.key()) {
                Some(due) if due.is(file.size, file.crc) => {
                    let path = due.file.path.clone();
                    (due.file, due.block) = (Planned { path, ..file }, None);
                }
                Some(_) => {}
                None => drop(can_lack.insert(file.path.key())),
            }
        }
        let later = catalog.newest(&between);
        if version >= installed {
            for file in later {
                let can_lack = can_lack.contains(&file.path.key());
                basis.put(Due { file, block: None, can_lack });
            }
            return Ok(basis);
        }

        // The client is behind the install. Files that were patched since are not those of the
        // install yet. What they were before, only an older patch can tell.
        let older: Vec<Version> = older.into_iter().filter(|older| catalog.is_unbroken(*older, version)).collect();
        let mut before: HashMap<String, Planned> =
            catalog.newest(&older).into_iter().map(|file| (file.path.key(), file)).collect();
        for file in later {
            let key = file.path.key();
            match before.remove(&key) {
                Some(file) => basis.put(Due { file, block: None, can_lack: can_lack.contains(&key) }),
                None => drop(basis.files.remove(&key)),
            }
        }
        Ok(basis)
    }

    /// Without the list of an install, only what patches have brought is known. Whether the
    /// game still has all of it is not.
    fn of_patches(catalog: &mut Catalog, version: Version, stop: Stop) -> Result<Basis, Reason> {
        let mut basis = Basis::default();
        let versions = catalog.older(version, stop)?;
        let versions: Vec<Version> =
            versions.into_iter().filter(|older| catalog.is_unbroken(*older, version)).collect();
        versions.iter().for_each(|version| basis.note_launcher(catalog, *version));
        for file in catalog.newest(&versions) {
            let is_needed = is_shared(&file.path) || PROGRAMS.iter().any(|program| fold(program) == file.path.key());
            basis.put(Due { file, block: None, can_lack: !is_needed });
        }
        Ok(basis)
    }
}

/// The list of the full install, and what was worked out from it for each version so far.
pub struct Bases {
    pub install: Option<Install>,
    made: BTreeMap<Version, Arc<Basis>>,
}

impl Bases {
    /// Asks the server for the list of the full install. Without one, less is known. A server
    /// that does not answer is another matter: it would not do to say of nearly every file
    /// that nothing is known about it because of that.
    pub fn ask(server: &Server, stop: Stop) -> Result<Bases, Reason> {
        let install = match server.install(stop) {
            Ok(install) => Some(install),
            Err(ServerError::NotThere | ServerError::UnknownForm { .. }) => None,
            Err(e) => return Err(e.into()),
        };
        Ok(Bases { install, made: BTreeMap::new() })
    }

    pub fn of(&mut self, catalog: &mut Catalog, version: Version, stop: Stop) -> Result<Arc<Basis>, Reason> {
        if let Some(basis) = self.made.get(&version) {
            return Ok(basis.clone());
        }
        let basis = Arc::new(Basis::of(catalog, self.install.as_ref(), version, stop)?);
        self.made.insert(version, basis.clone());
        Ok(basis)
    }
}

fn due(file: &Packed, block: Option<u32>) -> Due {
    let file = Planned { path: file.path.clone(), size: file.size, crc: file.crc, packed: 0, version: None };
    Due { file, block, can_lack: false }
}
