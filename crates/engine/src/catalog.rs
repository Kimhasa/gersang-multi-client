//! Which patches the server has, what is in them, and whether they are all there.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gmc_game::{
    Bundle, Entry, GamePath, LAUNCHER, Latest, MARK, Manifest, NEXT_LAUNCHER, Server, ServerError, Stop, Version, fold,
    wait,
};

use crate::host::{Event, Host, Stage};
use crate::ours::FOLDER;
use crate::plan::{Planned, Source};
use crate::pool;
use crate::reason::Reason;

/// How many questions are put to the server at once. They are small, and there are many.
const ASKED_AT_ONCE: usize = 4;
/// The server takes about twenty seconds to put up a patch, one file after the other. For
/// this long after that, what does not fit together is taken for one that is not all there
/// yet, and not for one of an unknown form.
const YOUNG: Duration = Duration::from_secs(30 * 60);
/// How long is waited between two looks at a patch that is being put up, and for how long in
/// all. In units of the first wait of [`gmc_game::Patience`], which is half a second.
const WAITS: [u32; 5] = [10, 20, 40, 80, 120];
const WAITED_FOR: u32 = 1200;
/// More versions than this between two were never there. The folder is of some other game,
/// or of long ago.
const FARTHEST: u32 = 20_000;

/// What the server has, as far as it was asked.
pub struct Catalog<'a> {
    pub server: &'a Server,
    pub latest: Version,
    /// The numbers that were asked for, and the list of each. `None` where the server says
    /// that there is no such version.
    lists: BTreeMap<Version, Option<Manifest>>,
    bundles: BTreeMap<Version, Arc<Bundle>>,
    /// The versions the server's notes tell of. `None` where there are no notes.
    notes: Option<Option<Vec<Version>>>,
    /// Whether the newest version is only just there.
    young: bool,
}

/// Why the newest version cannot be used.
enum NotYet {
    /// It is being put up.
    ComesLater,
    Never(Reason),
}

impl From<ServerError> for NotYet {
    fn from(e: ServerError) -> NotYet {
        NotYet::Never(e.into())
    }
}

fn is_young(age: Option<Duration>) -> bool {
    age.is_some_and(|age| age < YOUNG)
}

impl<'a> Catalog<'a> {
    /// Asks the server for the newest version. Where that one is just being put up, it is
    /// waited for if `patient` says so.
    pub fn open(server: &'a Server, host: &dyn Host, patient: bool) -> Result<Catalog<'a>, Reason> {
        let stop = &|| host.stop();
        let unit = server.patience().first_wait;
        let begun = Instant::now();
        let mut looks = 0;
        loop {
            match Catalog::try_open(server, stop) {
                Ok(catalog) => return Ok(catalog),
                Err(NotYet::Never(reason)) => return Err(reason),
                Err(NotYet::ComesLater) if !patient || begun.elapsed() > unit * WAITED_FOR => {
                    return Err(Reason::NotReady);
                }
                Err(NotYet::ComesLater) => {
                    host.event(Event::Stage(Stage::Wait));
                    wait(unit * WAITS[looks.min(WAITS.len() - 1)], stop)?;
                    looks += 1;
                    host.event(Event::Stage(Stage::Plan));
                }
            }
        }
    }

    fn try_open(server: &'a Server, stop: Stop) -> Result<Catalog<'a>, NotYet> {
        let Latest { version, file } = server.latest(stop)?;
        let (list, age) = match server.manifest_with_age(version, stop) {
            Ok(list) => list,
            Err(ServerError::NotThere) => return Err(NotYet::ComesLater),
            Err(ServerError::UnknownForm { .. }) if is_young(file.age) => return Err(NotYet::ComesLater),
            Err(e) => return Err(e.into()),
        };
        let young = is_young(file.age) || is_young(age);
        let bundle = match read_bundle(server, &list, stop) {
            Ok(bundle) => bundle,
            Err(ServerError::NotThere | ServerError::Changed) => return Err(NotYet::ComesLater),
            Err(e @ ServerError::UnknownForm { .. }) => {
                // It may be put up a second time, long after the mark was.
                let young = young || is_young(server.bundle_age(version, stop)?);
                return Err(if young { NotYet::ComesLater } else { e.into() });
            }
            Err(e) => return Err(e.into()),
        };
        // F12: one that is still growing or being replaced is another one a moment later.
        if (young || is_young(bundle.file.age)) && !server.is_same(&bundle.file, stop)? {
            return Err(NotYet::ComesLater);
        }
        Ok(Catalog {
            server,
            latest: version,
            lists: BTreeMap::from([(version, Some(list))]),
            bundles: BTreeMap::from([(version, Arc::new(bundle))]),
            notes: None,
            young,
        })
    }

    /// The versions between `from` and the newest one, that one included, the oldest first.
    ///
    /// Numbers are left out now and then, and the server takes old patches down after a
    /// while. The two look the same: there is no list. So it takes evidence that no patch is
    /// missing, and without it the folder is not patched: it would say afterwards that it is
    /// up to date, and lack files.
    pub fn after(&mut self, from: Version, stop: Stop) -> Result<Vec<Version>, Reason> {
        if from >= self.latest {
            return Ok(Vec::new());
        }
        if from < Version::LAYOUT && self.latest >= Version::LAYOUT || self.latest.number() - from.number() > FARTHEST {
            return Err(Reason::TooOld { version: from });
        }
        let numbers = (from.number()..self.latest.number()).filter_map(Version::new);
        self.ask(numbers.collect(), stop)?;
        if self.young {
            // The parts of a server do not all learn of new files at the same moment.
            let absent = self.lists.range(from..self.latest).filter(|(_, list)| list.is_none());
            let absent: Vec<Version> = absent.map(|(version, _)| *version).collect();
            for version in &absent {
                self.lists.remove(version);
            }
            self.ask(absent, stop)?;
        }

        let has = |version: &Version| self.lists.get(version).is_some_and(Option::is_some);
        // The list of the folder's own version says that the server still goes back that far.
        let mut is_whole = has(&from);
        if let Some(notes) = read_notes(&mut self.notes, self.server, stop)? {
            let told = notes.iter().filter(|version| (from..=self.latest).contains(version) && **version != from);
            if !told.clone().all(has) {
                return Err(Reason::MissingPatches { version: from });
            }
            is_whole |= notes.iter().min().is_some_and(|oldest| *oldest <= from);
        }
        if !is_whole {
            return Err(Reason::MissingPatches { version: from });
        }
        Ok(self
            .lists
            .range(from..)
            .filter(|(version, list)| **version != from && list.is_some())
            .map(|(v, _)| *v)
            .collect())
    }

    /// Asks for the lists of `numbers` as far as they are not known.
    fn ask(&mut self, mut numbers: Vec<Version>, stop: Stop) -> Result<(), Reason> {
        numbers.retain(|version| !self.lists.contains_key(version));
        let found = pool::map(&numbers, ASKED_AT_ONCE, |version| match self.server.manifest(*version, stop) {
            Ok(list) => Ok(Some(list)),
            // This answer and no other says that there is no such version.
            Err(ServerError::NotThere) => Ok(None),
            Err(e) => Err(Reason::from(e)),
        })?;
        self.lists.extend(numbers.into_iter().zip(found));
        Ok(())
    }

    /// Reads what is in the bundles of `versions`, which [`Catalog::after`] has found.
    pub fn load(&mut self, versions: &[Version], stop: Stop) -> Result<(), Reason> {
        let missing: Vec<Version> =
            versions.iter().filter(|version| !self.bundles.contains_key(version)).copied().collect();
        self.ask(missing.clone(), stop)?;
        let bundles = pool::map(&missing, ASKED_AT_ONCE, |version| {
            let Some(Some(list)) = self.lists.get(version) else {
                return Err(Reason::Server(ServerError::NotThere));
            };
            Ok(Arc::new(read_bundle(self.server, list, stop)?))
        })?;
        self.bundles.extend(missing.into_iter().zip(bundles));
        Ok(())
    }

    /// The newest versions up to `upto` that the server has, `upto` first, and no more than
    /// `count` of them.
    pub fn recent(&mut self, upto: Version, count: usize, stop: Stop) -> Result<Vec<Version>, Reason> {
        // The notes say where to look. Going back number by number would take long.
        let mut told: Vec<Version> = read_notes(&mut self.notes, self.server, stop)?.cloned().unwrap_or_default();
        told.retain(|version| *version < upto);
        told.sort_unstable_by_key(|version| std::cmp::Reverse(*version));
        let versions: Vec<Version> = [upto].into_iter().chain(told).take(count).collect();
        self.ask(versions.clone(), stop)?;
        Ok(versions.into_iter().filter(|version| self.lists.get(version).is_some_and(Option::is_some)).collect())
    }

    /// The versions up to `upto` that the notes tell of and the server still has, the oldest
    /// first, with what is in them. One that cannot be read is left out, for these are only asked
    /// where files are looked for that no newer patch has.
    pub fn older(&mut self, upto: Version, stop: Stop) -> Result<Vec<Version>, Reason> {
        let mut versions = self.recent(upto, usize::MAX, stop)?;
        versions.reverse();
        let missing: Vec<Version> =
            versions.iter().filter(|version| !self.bundles.contains_key(version)).copied().collect();
        let found = pool::map(&missing, ASKED_AT_ONCE, |version| {
            let Some(Some(list)) = self.lists.get(version) else { return Ok(None) };
            match read_bundle(self.server, list, stop) {
                Ok(bundle) => Ok(Some(Arc::new(bundle))),
                Err(ServerError::NotThere | ServerError::Changed | ServerError::UnknownForm { .. }) => Ok(None),
                Err(e) => Err(Reason::from(e)),
            }
        })?;
        let found = missing.into_iter().zip(found);
        self.bundles.extend(found.filter_map(|(version, bundle)| Some((version, bundle?))));
        versions.retain(|version| self.bundles.contains_key(version));
        Ok(versions)
    }

    /// Whether every version from `from` to `to` that the notes tell of was loaded. Between
    /// two for which that does not hold, a patch may have been that nobody can look into.
    pub fn is_unbroken(&self, from: Version, to: Version) -> bool {
        let Some(Some(notes)) = &self.notes else { return false };
        notes.iter().filter(|version| (from..=to).contains(version)).all(|version| self.bundles.contains_key(version))
    }

    /// The bundle of a version that was loaded.
    pub fn bundle(&self, version: Version) -> Option<&Arc<Bundle>> {
        self.bundles.get(&version)
    }

    /// What the patches of `versions` come to together: of every file the newest.
    ///
    /// F02: a new launcher is delivered as `run2.exe`, for the one that patches cannot replace
    /// itself. In the full install that came after such a patch it is `Run.exe`, the same byte
    /// by byte, and there is no `run2.exe`. So that is what it is here from the start.
    pub fn newest(&self, versions: &[Version]) -> Vec<Planned> {
        let mut files: BTreeMap<String, Planned> = BTreeMap::new();
        for version in versions {
            let entries = self.bundle(*version).into_iter().flat_map(|bundle| &bundle.directory.entries);
            // Where one patch has both names, the new one is the launcher.
            let (next, others): (Vec<&Entry>, Vec<&Entry>) =
                entries.partition(|entry| entry.path.key() == fold(NEXT_LAUNCHER));
            for entry in others.into_iter().chain(next) {
                let mut file = planned(entry, *version);
                if is_launcher(&file.path)
                    && let Ok(path) = GamePath::new(LAUNCHER)
                {
                    file.path = path;
                }
                // The version of a folder is written by the engine, when all else is done.
                if file.path.key() != fold(MARK) {
                    files.insert(file.path.key(), file);
                }
            }
        }
        files.into_values().collect()
    }

    pub fn sources(&self, versions: &[Version]) -> Vec<Source> {
        versions.iter().filter_map(|version| self.bundle(*version)).map(|bundle| Source::of(bundle)).collect()
    }

    /// Finds a file of a plan in its bundle. The launcher may be there under either name.
    pub fn entry(&self, file: &Planned) -> Option<(&Arc<Bundle>, &Entry)> {
        let bundle = self.bundle(file.version?)?;
        let key = file.path.key();
        let is_it = |entry: &&Entry| {
            let is_named = entry.path.key() == key || is_launcher(&entry.path) && is_launcher(&file.path);
            (entry.crc, entry.size) == (file.crc, file.size) && is_named
        };
        Some((bundle, bundle.directory.entries.iter().find(is_it)?))
    }

    /// The versions among `versions` whose bundles are not what they were when they were
    /// loaded. A server that does not answer right now says nothing about that.
    pub fn changed(&self, versions: &[Version], stop: Stop) -> Result<Vec<Version>, Reason> {
        let same = pool::map(versions, ASKED_AT_ONCE, |version| {
            let Some(bundle) = self.bundle(*version) else { return Ok(true) };
            match self.server.is_same(&bundle.file, stop) {
                Err(ServerError::NoAnswer(_)) => Ok(true),
                Err(ServerError::NotThere) => Ok(false),
                same => same.map_err(Reason::from),
            }
        })?;
        Ok(versions.iter().zip(same).filter(|(_, same)| !same).map(|(version, _)| *version).collect())
    }
}

/// The versions the notes tell of. Asked for once.
fn read_notes<'a>(
    notes: &'a mut Option<Option<Vec<Version>>>,
    server: &Server,
    stop: Stop,
) -> Result<Option<&'a Vec<Version>>, Reason> {
    if notes.is_none() {
        *notes = Some(match server.notes(stop) {
            Ok(versions) => Some(versions).filter(|versions| !versions.is_empty()),
            Err(ServerError::Stopped) => return Err(Reason::Stopped),
            // They are written for people. What they say helps, and is not needed.
            Err(_) => None,
        });
    }
    Ok(notes.as_ref().and_then(Option::as_ref))
}

/// Reads what is in the bundle that `list` tells of, and refuses one that is not a patch
/// as they all have been.
fn read_bundle(server: &Server, list: &Manifest, stop: Stop) -> Result<Bundle, ServerError> {
    let bundle = server.bundle(list.version, stop)?;
    let unknown = |detail: String| ServerError::UnknownForm { version: Some(list.version), detail };
    let entries = &bundle.directory.entries;
    if entries.first().is_none_or(|entry| entry.crc != list.first_crc) {
        return Err(unknown("the bundle is not the one the list tells of".to_owned()));
    }
    for entry in entries {
        if entry.path.key() == fold(MARK) && (entry.size, entry.crc) != (4, list.version.mark_crc()) {
            return Err(unknown("the bundle brings the mark of another version".to_owned()));
        }
        if fold(entry.path.top()) == fold(FOLDER) {
            return Err(unknown(format!("the bundle brings {}", entry.path)));
        }
    }
    Ok(bundle)
}

/// Whether a file is the launcher, by the name it is used by or the one it is delivered under.
fn is_launcher(path: &GamePath) -> bool {
    [LAUNCHER, NEXT_LAUNCHER].iter().any(|name| fold(name) == path.key())
}

fn planned(entry: &Entry, version: Version) -> Planned {
    Planned {
        path: GamePath::clone(&entry.path),
        size: entry.size,
        crc: entry.crc,
        packed: entry.end - entry.at,
        version: Some(version),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Caller, quick, v};
    use gmc_stage::{Fault, Game, Stage as Made, bundle_path, list_path};

    const GO: Stop = &|| false;

    fn numbers(versions: &[Version]) -> Vec<u32> {
        versions.iter().map(|version| version.number()).collect()
    }

    /// What is found between `from` and the newest version, after `change` was done to the
    /// server.
    fn after(from: u32, change: impl FnOnce(&Made)) -> Result<Vec<u32>, Reason> {
        let made = Made::new(&Game::new());
        change(&made);
        let server = quick(&made);
        let mut catalog = Catalog::open(&server, &Caller::new(), true)?;
        catalog.after(v(from), GO).map(|versions| numbers(&versions))
    }

    #[test]
    fn versions_are_found_across_numbers_that_are_left_out() {
        assert_eq!(after(34_804, |_| ()), Ok(vec![]));
        assert_eq!(after(34_803, |_| ()), Ok(vec![34_804]));
        assert_eq!(after(34_799, |_| ()), Ok(vec![34_800, 34_801, 34_803, 34_804]));
        // A number that is not there itself, and lies after the oldest the notes tell of.
        assert_eq!(after(34_802, |_| ()), Ok(vec![34_803, 34_804]));
        assert_eq!(after(34_099, |_| ()), Err(Reason::TooOld { version: v(34_099) }));
    }

    #[test]
    fn gap_that_could_be_a_missing_patch_is_not_passed_over() {
        let missing = |version| Err(Reason::MissingPatches { version: v(version) });
        // The notes tell of a version the server does not have.
        assert_eq!(after(34_800, |made| made.remove_patch(34_803)), missing(34_800));
        // The server does not go back as far as the folder does.
        assert_eq!(after(34_798, |_| ()), missing(34_798));
        // Without notes, only the list of the folder's own version says that it does.
        let no_notes = |made: &Made| made.remove("Gersang/Patch/Gersang_Server/Client_Readme/readme.txt");
        assert_eq!(after(34_801, no_notes), Ok(vec![34_803, 34_804]));
        assert_eq!(after(34_802, no_notes), missing(34_802));
        // A server that has trouble has not said that there is no such version.
        for status in [403, 429, 500, 503] {
            let found = after(34_801, |made| made.fault(&list_path(34_802), Fault::Status(status)));
            assert!(matches!(found, Err(Reason::Server(ServerError::NoAnswer(_)))), "{status}: {found:?}");
        }
    }

    /// F12: the mark is there first, then the list and the bundle, piece by piece.
    #[test]
    fn f12_patch_that_is_being_put_up_is_waited_for() {
        let mut game = Game::new();
        let made = Made::new(&game);
        game.patch(34_805, &[("Gersang.exe", 184_000), ("Korean.gts", 32_000)]);
        let whole = Made::new(&game).get(&bundle_path(34_805)).unwrap();
        made.put_newest(34_805);
        let server = quick(&made);
        let impatient = Catalog::open(&server, &Caller::new(), false).err();
        assert_eq!(impatient, Some(Reason::NotReady));

        // A part of the bundle comes with the second look, the rest with the fourth.
        let half = whole[..whole.len() / 2].to_vec();
        let minute = Duration::from_secs(60);
        let list = Made::new(&game).get(&list_path(34_805)).unwrap();
        made.at_request("vsn.dat.gsz", 2, move |made| {
            made.put_aged(&list_path(34_805), list, minute);
            made.put_aged(&bundle_path(34_805), half, minute);
        });
        made.at_request("vsn.dat.gsz", 4, move |made| made.put_aged(&bundle_path(34_805), whole, minute));
        let catalog = Catalog::open(&server, &Caller::new(), true).unwrap();
        assert_eq!((catalog.latest, catalog.bundle(v(34_805)).unwrap().directory.entries.len()), (v(34_805), 2));

        // One that stays like that is given up.
        made.put_aged(&bundle_path(34_805), b"PK".to_vec(), minute);
        assert_eq!(Catalog::open(&server, &Caller::new(), true).err(), Some(Reason::NotReady));
        // One that has been like that for long is of a form that is not known.
        made.put_newest(34_805);
        made.put(&list_path(34_805), made.get(&list_path(34_805)).unwrap());
        made.put(&bundle_path(34_805), b"PK".to_vec());
        let found = Catalog::open(&server, &Caller::new(), true).err();
        assert!(matches!(found, Some(Reason::Server(ServerError::UnknownForm { .. }))), "{found:?}");
    }

    #[test]
    fn newest_versions_are_found_without_asking_for_every_number() {
        let made = Made::new(&Game::new());
        let server = quick(&made);
        let mut catalog = Catalog::open(&server, &Caller::new(), true).unwrap();
        let mut recent = |upto, count| numbers(&catalog.recent(v(upto), count, GO).unwrap());
        assert_eq!(recent(34_804, 3), [34_804, 34_803, 34_801]);
        assert_eq!(recent(34_801, 3), [34_801, 34_800, 34_799]);
        assert_eq!(recent(34_802, 1), []);
    }

    #[test]
    fn newest_of_every_file_is_taken() {
        let game = Game::new();
        let made = Made::new(&game);
        let server = quick(&made);
        let mut catalog = Catalog::open(&server, &Caller::new(), true).unwrap();
        let versions = catalog.after(v(34_800), GO).unwrap();
        catalog.load(&versions, GO).unwrap();
        let files = catalog.newest(&versions);
        let of = |path: &str| files.iter().find(|file| file.path.as_str() == path).unwrap();
        assert_eq!(files.len(), 10);
        assert_eq!((of("Gersang.exe").version, of("Gersang.exe").size), (Some(v(34_804)), 183_000));
        assert_eq!(
            (of("gersang.gcs").version, of("Assets/Data/Table/item.tbl").version),
            (Some(v(34_803)), Some(v(34_803)))
        );
        assert!(files.iter().all(|file| catalog.entry(file).is_some()));
    }

    #[test]
    fn bundle_that_would_write_into_the_apps_own_folder_is_refused() {
        for path in [".gersang-multi-client/work/plan", ".GERSANG-multi-client/marker", "Online/VSN.dat"] {
            let mut game = Game::new();
            game.patch(34_805, &[("Gersang.exe", 100), (path, 4)]);
            let made = Made::new(&game);
            let found = Catalog::open(&quick(&made), &Caller::new(), true).err();
            assert!(matches!(found, Some(Reason::Server(ServerError::UnknownForm { .. }))), "{path}: {found:?}");
        }
    }
}
