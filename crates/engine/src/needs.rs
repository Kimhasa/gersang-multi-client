//! What each client needs to be of the newest version.

use std::collections::HashMap;
use std::path::Path;

use gmc_game::{GamePath, LAUNCHER, NEXT_LAUNCHER, Stop, Version, fold};

use crate::apply::{crc_of, holds};
use crate::catalog::Catalog;
use crate::client::{Client, Kind};
use crate::disk::{self, Id, Thing};
use crate::folder::{Form, GUARD, HALVES, is_program, is_shared, leads_to_same};
use crate::listing::Listing;
use crate::names::Names;
use crate::plan::{Plan, Planned, Purpose, Source};
use crate::reason::{Broken, Reason};
use crate::record::{REMEMBERED, Record};
use crate::run::Note;

/// What a client needs.
#[derive(Debug, Clone)]
pub enum Goal {
    /// It is of this version, and nothing has to be done.
    UpToDate(Version),
    Do(Task),
}

/// What is to be done to a client.
#[derive(Debug, Clone)]
pub struct Task {
    pub plan: Plan,
    /// What has to come from the main client, once nothing runs from that one.
    pub from_main: FromMain,
    /// Whether it is the replacement of a patch the client has.
    pub is_renewal: bool,
    pub notes: Vec<Note>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FromMain {
    Nothing,
    /// Every program that differs. The server cannot say what is missing (F04).
    Programs,
    /// Those, and every other file of its own that the client lacks.
    All,
}

pub struct Planner<'a> {
    pub records: &'a Path,
    /// The folder of the main client.
    pub main: Option<&'a Path>,
    pub stop: Stop<'a>,
}

impl Planner<'_> {
    /// Works out what `client` needs. `main` is the version the main client is of by the time
    /// this one is changed.
    pub fn plan(
        &self,
        catalog: &mut Catalog,
        client: &Client,
        form: &Form,
        main: Option<Version>,
    ) -> Result<Goal, Reason> {
        if let Some(broken) = &form.broken {
            return Err(match broken {
                Broken::LinkInside { path } => Reason::LinkInside { path: path.clone() },
                broken => Reason::Broken(broken.clone()),
            });
        }
        let id = Id::of(&client.dir).map_err(|e| Reason::disk("looking at the folder", &e))?;
        match form.kind {
            Kind::Linked => self.plan_linked(catalog, client, form, id, main),
            Kind::Main | Kind::Copied => self.plan_whole(catalog, client, form, id),
        }
    }

    fn plan_whole(&self, catalog: &mut Catalog, client: &Client, form: &Form, id: Id) -> Result<Goal, Reason> {
        let version = form.version.ok_or(Reason::VersionUnreadable)?;
        let latest = catalog.latest;
        if version > latest {
            return Err(Reason::NewerThanServer { version, latest });
        }
        if version == latest {
            return self.renewed(catalog, client, version, id, |_| Ok(true));
        }
        let versions = catalog.after(version, self.stop)?;
        catalog.load(&versions, self.stop)?;
        let files = with_both_names(&client.dir, catalog.newest(&versions));
        let mut plan = Plan::new(Purpose::Patch, id, Some(version), latest, files);
        plan.sources = catalog.sources(&versions);
        Ok(Goal::Do(Task { plan, from_main: FromMain::Nothing, is_renewal: false, notes: Vec::new() }))
    }

    fn plan_linked(
        &self,
        catalog: &mut Catalog,
        client: &Client,
        form: &Form,
        id: Id,
        main: Option<Version>,
    ) -> Result<Goal, Reason> {
        let (Some(target), Some(main_dir)) = (main, self.main) else { return Err(Reason::MainFirst) };
        let from_main = || {
            let plan = Plan::new(Purpose::Fit, id, form.version, target, Vec::new());
            Ok(Goal::Do(Task { plan, from_main: FromMain::Programs, is_renewal: false, notes: Vec::new() }))
        };
        let versions: Vec<Version> = match form.version {
            Some(version) if version < target => match catalog.after(version, self.stop) {
                Ok(versions) => versions.into_iter().filter(|version| *version <= target).collect(),
                Err(Reason::Stopped) => return Err(Reason::Stopped),
                Err(_) => return from_main(),
            },
            Some(version) if version == target => {
                if !form.needs_fit(Some(target)) {
                    let mut names = Names::new(&client.dir);
                    return self
                        .renewed(catalog, client, version, id, |path| is_own(&mut names, &client.dir, main_dir, path));
                }
                // The main client was changed without another version. What the last patches
                // have brought is held against what is there.
                match catalog.recent(target, REMEMBERED, self.stop)? {
                    versions if versions.first() == Some(&target) => versions.into_iter().rev().collect(),
                    _ => return from_main(),
                }
            }
            // It says no version, or one the main client is not of yet.
            _ => return from_main(),
        };
        match catalog.load(&versions, self.stop) {
            Ok(()) => {}
            Err(Reason::Stopped) => return Err(Reason::Stopped),
            Err(_) => return from_main(),
        }

        let mut names = Names::new(&client.dir);
        let (mut files, mut notes) = (Vec::new(), Vec::new());
        for file in with_both_names(&client.dir, catalog.newest(&versions)) {
            if !is_own(&mut names, &client.dir, main_dir, &file.path)? {
                continue;
            }
            if form.version == Some(target) && is_there(&client.dir, &file)? {
                continue;
            }
            if let Some(folder) = unknown_folder(&client.dir, &file.path)
                && !notes.contains(&Note::NewFolder(folder.clone()))
            {
                notes.push(Note::NewFolder(folder));
            }
            files.push(file);
        }
        let mut plan = Plan::new(Purpose::Fit, id, form.version, target, files);
        plan.sources = catalog.sources(&versions);
        Ok(Goal::Do(Task { plan, from_main: FromMain::Nothing, is_renewal: false, notes }))
    }

    /// A client that is up to date, unless the server has other files for its version than
    /// those that were applied. `is_own` says whether a path is this client's.
    fn renewed(
        &self,
        catalog: &mut Catalog,
        client: &Client,
        version: Version,
        id: Id,
        mut is_own: impl FnMut(&GamePath) -> Result<bool, Reason>,
    ) -> Result<Goal, Reason> {
        let up_to_date = Ok(Goal::UpToDate(version));
        let Some(record) = Record::read(self.records, id, version) else { return up_to_date };
        let versions: Vec<Version> = record.sources.iter().rev().map(|source| source.version).collect();
        let known = catalog.recent(version, REMEMBERED, self.stop)?;
        let versions: Vec<Version> = versions.into_iter().filter(|version| known.contains(version)).collect();
        // Only the newest was looked into so far. The others cost a request each, and an old
        // patch is of no use to compare with.
        catalog.load(&versions, self.stop)?;
        let sources: Vec<Source> = catalog.sources(&versions);
        if sources.iter().all(|source| record.sources.contains(source)) {
            return up_to_date;
        }
        let known: HashMap<String, (u64, u32)> =
            record.files.iter().map(|file| (file.path.key(), (file.size, file.crc))).collect();
        let mut files = Vec::new();
        for file in with_both_names(&client.dir, catalog.newest(&versions)) {
            let is_known = known.get(&file.path.key()) == Some(&(file.size, file.crc));
            if !is_known && is_own(&file.path)? && !is_there(&client.dir, &file)? {
                files.push(file);
            }
        }
        if files.is_empty() {
            return up_to_date;
        }
        let mut plan = Plan::new(Purpose::Patch, id, Some(version), version, files);
        plan.sources = sources;
        Ok(Goal::Do(Task { plan, from_main: FromMain::Nothing, is_renewal: true, notes: Vec::new() }))
    }
}

/// F02: where a launcher still lies in the folder under the name it is delivered by, it is
/// replaced together with the one that is used. Whoever puts it in the place of that one
/// would bring back an old one otherwise.
fn with_both_names(dir: &Path, mut files: Vec<Planned>) -> Vec<Planned> {
    let launcher = files.iter().find(|file| file.path.key() == fold(LAUNCHER)).cloned();
    if let (Some(launcher), Ok(path)) = (launcher, GamePath::new(NEXT_LAUNCHER))
        && path.under(dir).is_file()
    {
        files.push(Planned { path, ..launcher });
    }
    files
}

/// Whether a file that is delivered goes into the linked client `dir`, or into the main one
/// by which both have it. The links in the folder decide that, and not a list: other programs
/// have made clients with more links than this one makes.
pub fn is_own(names: &mut Names, dir: &Path, main: &Path, path: &GamePath) -> Result<bool, Reason> {
    match names.find(path) {
        // A shared folder that this client does not have yet is made as a link.
        Ok(spot) => Ok(spot.there.is_some() || !is_shared(path)),
        Err(Reason::LinkInside { path: link }) if leads_to_same(dir, main, &link) => Ok(false),
        Err(Reason::LinkInside { path: link }) => Err(Reason::Broken(Broken::LinkLost { path: link })),
        Err(reason) => Err(reason),
    }
}

/// Whether a file is in place with the contents it should have.
pub fn is_there(dir: &Path, file: &Planned) -> Result<bool, Reason> {
    holds(&file.path.under(dir), file.size, file.crc).map_err(|e| Reason::disk(format!("reading {}", file.path), &e))
}

/// The folder a file goes into, where a linked client has none like it and none is known.
fn unknown_folder(dir: &Path, path: &GamePath) -> Option<GamePath> {
    let folder = path.folders().last()?;
    let first_missing = path.folders().find(|folder| !folder.under(dir).is_dir())?;
    let is_known = HALVES.iter().any(|half| fold(half) == folder.key()) || folder.is_in("Assets/Config");
    (!is_known).then_some(first_missing)
}

/// The programs of the main client that a linked one does not have as they are there, and
/// all of the game's guard. `which` says whether it is given what it lacks of the rest too.
///
/// Everything is read, so nothing may run from the main client while this goes on.
pub fn differing_from_main(dir: &Path, main: &Path, which: FromMain, stop: Stop) -> Result<Vec<Planned>, Reason> {
    let mut names = Names::new(dir);
    let mut paths: Vec<GamePath> = Vec::new();
    if which == FromMain::All {
        for file in Listing::of(main, false, stop)?.files {
            let is_lacking = match names.find(&file.path) {
                Ok(spot) => spot.there.is_none(),
                // Whoever made the client had it share this folder too.
                Err(Reason::LinkInside { .. }) => false,
                Err(reason) => return Err(reason),
            };
            // Those that are looked at anyway are not to be there twice.
            let is_looked_at = is_program(&file.path) || file.path.is_in(GUARD);
            if is_lacking && !is_looked_at {
                paths.push(file.path);
            }
        }
    }
    match which {
        FromMain::Nothing => {}
        FromMain::Programs | FromMain::All => {
            let items = disk::list(main).map_err(|e| Reason::disk("listing the main client", &e))?;
            let files = items.into_iter().filter(|item| item.thing == Thing::File);
            let programs = files.filter_map(|item| GamePath::new(&item.name.to_string_lossy()).ok());
            // What a launcher was delivered as is of no use here.
            paths.extend(programs.filter(|path| is_program(path) && path.key() != fold(NEXT_LAUNCHER)));
            let mut guard = Vec::new();
            crate::apply::files_in(&main.join(GUARD), &format!("{GUARD}/"), &mut guard)
                .map_err(|e| Reason::disk("listing the main client", &e))?;
            for (path, _) in guard {
                paths.push(GamePath::new(&path).map_err(|_| Reason::Internal(format!("the name {path:?}")))?);
            }
        }
    }
    let mut files = Vec::new();
    for path in paths {
        if stop() {
            return Err(Reason::Stopped);
        }
        if !is_own(&mut names, dir, main, &path)? {
            continue;
        }
        let reading = |e: &std::io::Error| Reason::disk(format!("reading {path} of the main client"), e);
        let source = disk::open_shared(&path.under(main)).map_err(|e| reading(&e))?;
        let size = source.metadata().map_err(|e| reading(&e))?.len();
        let crc = crc_of(source).map_err(|e| reading(&e))?;
        let file = Planned { path: path.clone(), size, crc, packed: 0, version: None };
        if !is_there(dir, &file)? {
            files.push(file);
        }
    }
    Ok(files)
}
