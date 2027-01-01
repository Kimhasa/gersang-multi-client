//! Putting the files of a plan in place, all of them or none, and undoing what was cut off.
//!
//! For every file, the old one is moved aside and the new one into its place. Both moves stay
//! on the drive of the folder, so neither copies anything, and no file is ever there in
//! part. The mark that says the version comes last. After any end, whatever caused it, the
//! folder and the journal together say what is where, and [`Site::settle`] brings it to
//! exactly the old state or exactly the new one.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::convert::Infallible;
use std::fs::File;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use gmc_game::{GamePath, LAUNCHER, NoVersion, Version, fold, version_of};

use crate::disk::{self, ACCESS_DENIED, Id, Thing};
use crate::folder::{is_setting, version_in};
use crate::hands::{Hands, when_free};
use crate::journal::{self, Head, Journal, Move, Steps};
use crate::make::write_mark;
use crate::names::Names;
use crate::ours::{Ours, no_rights};
use crate::plan::{Plan, Planned, Purpose, Turn, contents_of};
use crate::pool;
use crate::reason::{Broken, Reason};
use crate::run::FolderState;
use crate::text::{self, Read};

/// How many folders are filled at once. See [`Site::put_all`].
const MOVERS: usize = 4;

/// The longest path the game can open, in the units Windows counts in. The app itself could
/// go beyond that, and would make files the game does not find.
pub const LONGEST: usize = 259;

/// The folder of one client, while something is done to it.
pub struct Site<'a> {
    pub root: PathBuf,
    pub id: Id,
    pub ours: Ours,
    pub hands: &'a Hands<'a>,
}

/// What applying a plan came to where it did not succeed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failed {
    pub reason: Reason,
    pub state: FolderState,
    /// The files that were there before and are not any more, though the rest was put back.
    pub lost: Vec<GamePath>,
}

/// Where all the files of a plan go.
#[derive(Debug, Default)]
pub struct Moves {
    pub folders: Vec<GamePath>,
    pub files: Vec<Move>,
}

/// What became of what a finished plan has left behind.
#[derive(Debug, PartialEq, Eq)]
pub struct Tidied {
    /// Whether nothing is left of it. What another program holds stays until later.
    pub is_done: bool,
    /// The files that are kept, as they were before.
    pub kept: Vec<GamePath>,
}

/// What an earlier run left in the folder.
#[derive(Debug, PartialEq, Eq)]
pub enum Left {
    Nothing,
    /// Files that wait to be put in place, and nothing else.
    Waiting,
    /// Something was cut off.
    Cut,
}

impl Left {
    pub fn read(ours: &Ours) -> Result<Left, Reason> {
        if !ours.exists()? {
            return Ok(Left::Nothing);
        }
        let there = |path: PathBuf| {
            let found = disk::look(&path).map_err(|e| Reason::disk("looking at the app's own files", &e));
            found.map(|item| item.is_some())
        };
        if there(ours.journal())? || there(ours.committed())? || first_file(&ours.aside()).is_some() {
            return Ok(Left::Cut);
        }
        Ok(if there(ours.plan())? || there(ours.fresh())? { Left::Waiting } else { Left::Nothing })
    }
}

/// What became of what was left.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Finished {
        version: Version,
        /// Files of the plan that are not in place any more.
        lost: Vec<GamePath>,
        /// Whether nothing is left of it.
        tidy: bool,
    },
    Restored {
        version: Option<Version>,
        /// The plan that was undone.
        plan: u64,
        /// The files that were there before and are not any more.
        lost: Vec<GamePath>,
    },
}

/// Whether a file holds what it should. Its length is looked at first, which mostly settles
/// it.
pub fn holds(path: &Path, size: u64, crc: u32) -> io::Result<bool> {
    let file = match disk::open_shared(path) {
        Ok(file) => file,
        Err(e) if disk::is_missing(&e) => return Ok(false),
        Err(e) => return Err(e),
    };
    Ok(file.metadata()?.len() == size && crc_of(file)? == crc)
}

/// The CRC-32 of a file.
pub fn crc_of(mut file: File) -> io::Result<u32> {
    let (mut hasher, mut buffer) = (crc32fast::Hasher::new(), vec![0; 256 << 10]);
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok(hasher.finalize()),
            len => hasher.update(&buffer[..len]),
        }
    }
}

/// What has to be done to undo a move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Undo {
    /// It was not made, or is undone already.
    Nothing,
    /// The old file goes back.
    Back,
    /// The new file goes out.
    Out,
    /// The new file goes out and the old one back.
    Both,
}

impl<'a> Site<'a> {
    pub fn new(root: &Path, hands: &'a Hands<'a>) -> io::Result<Site<'a>> {
        Ok(Site { root: root.to_path_buf(), id: Id::of(root)?, ours: Ours::of(root), hands })
    }

    // --- Before anything is moved ---

    /// Finds the place of every file of the plan, and everything that would keep it from
    /// getting there, short of what other programs do at the moment.
    pub fn find_moves(&self, plan: &Plan) -> Result<Moves, Reason> {
        let mut names = Names::new(&self.root);
        let mut moves = Moves::default();
        let root_len = self.root.as_os_str().encode_wide_len();
        for file in plan.all() {
            let spot = names.find(&file.path)?;
            let path = spot.path.under(&self.root);
            if root_len + 1 + spot.path.as_str().encode_utf16().count() > LONGEST {
                return Err(Reason::PathTooLong { path });
            }
            moves.folders.extend(spot.missing);
            moves.files.push(Move { path: spot.path, name: file.name(), had: Some(spot.there.is_some()) });
        }
        for folder in names.seen() {
            if disk::is_case_sensitive(&folder) {
                return Err(Reason::CaseSensitive { folder });
            }
            disk::try_fill(&folder).map_err(|e| no_rights("looking whether files can be made", &e))?;
        }
        Ok(moves)
    }

    /// Finds out whether every file that is to be moved can be, and that no two of them are
    /// one and the same.
    fn try_moves(&self, moves: &Moves) -> Result<(), Reason> {
        let there: Vec<&Move> = moves.files.iter().filter(|step| step.had == Some(true)).collect();
        let found = pool::map(&there, pool::threads(), |step| {
            when_free(|| disk::try_move(&step.path.under(&self.root))).map_err(|e| self.held(&step.path, &e))
        })?;
        let mut seen = HashSet::new();
        for (step, (id, names)) in there.iter().zip(found) {
            // A file that really has several names may turn up under more than one of them.
            if !seen.insert(id) && names < 2 {
                return Err(Reason::SameFile { path: step.path.clone() });
            }
        }
        Ok(())
    }

    fn held(&self, path: &GamePath, e: &io::Error) -> Reason {
        match e.raw_os_error() {
            Some(ACCESS_DENIED) => Reason::NotWritable { code: ACCESS_DENIED },
            _ if disk::is_in_use(e) => Reason::Held { path: path.clone() },
            _ if disk::is_taken(e) => Reason::Taken { path: path.clone() },
            _ => Reason::disk(format!("moving {path}"), e),
        }
    }

    /// F15: nothing new is begun over what an earlier run has left. A file that lies aside
    /// would otherwise be taken for the one that is moved aside now.
    pub fn check_clear(&self) -> Result<(), Reason> {
        let left = self.left()?;
        if left == Left::Cut {
            let path = first_file(&self.ours.aside()).unwrap_or_else(|| self.ours.committed());
            return Err(Reason::Leftover { path });
        }
        Ok(())
    }

    pub fn left(&self) -> Result<Left, Reason> {
        Left::read(&self.ours)
    }

    // --- Putting in place ---

    /// Puts the files of the plan in place. All of them have to lie ready. `clear` is asked
    /// at the last moment whether nothing runs from the folder: by then the launcher is held,
    /// so that nobody starts it any more.
    ///
    /// Returns the files that were in place and are not any more: something took them away
    /// after the version was changed. The folder is only tidied by [`Site::tidy`].
    pub fn apply(&self, plan: &Plan, clear: &dyn Fn() -> Result<(), Reason>) -> Result<Vec<GamePath>, Failed> {
        let unchanged = |reason| Failed { reason, state: FolderState::Unchanged, lost: Vec::new() };
        self.check_clear().map_err(unchanged)?;
        let moves = self.find_moves(plan).map_err(unchanged)?;
        self.lay_mark(plan).map_err(unchanged)?;
        self.check_ready(plan).map_err(unchanged)?;
        let held = Mutex::new(self.hold_launcher().map_err(unchanged)?);
        self.try_moves(&moves).map_err(unchanged)?;
        clear().map_err(unchanged)?;

        let begun = Journal::begin(&self.ours, plan, self.hands);
        let mut journal = match begun {
            Ok(journal) => journal,
            Err(e) => {
                // Nothing was moved, so it says nothing.
                let _ = self.hands.remove_file(&self.ours.journal());
                return Err(unchanged(Reason::disk("beginning the journal", &e)));
            }
        };
        let moved = self.move_all(plan, &moves, &mut journal, &held);
        // Others can read the files again, and the journal can be deleted.
        drop((journal, held));
        let Err(reason) = moved else { return Ok(self.lost(plan)) };
        match self.undo(&Steps { folders: moves.folders, moves: moves.files }) {
            Ok(lost) => Err(Failed { reason, state: FolderState::Restored, lost }),
            Err(why) => {
                let reason = Reason::NotRestored(Box::new(why));
                Err(Failed { reason, state: FolderState::HalfChanged, lost: Vec::new() })
            }
        }
    }

    /// Lays the file ready that says the new version.
    pub fn lay_mark(&self, plan: &Plan) -> Result<(), Reason> {
        let Some(mark) = plan.mark() else { return Ok(()) };
        let path = self.ours.fresh().join(mark.name());
        let lay = || {
            if holds(&path, mark.size, mark.crc)? {
                return Ok(());
            }
            self.hands.remove_file(&path)?;
            let mut file = self.hands.create(&path)?;
            file.write(&plan.target.mark())?;
            file.hand_over()
        };
        lay().map_err(|e| Reason::disk("writing the new version", &e))
    }

    /// Every file of the plan still lies ready. What is in them was checked when they were laid
    /// there.
    fn check_ready(&self, plan: &Plan) -> Result<(), Reason> {
        let files: Vec<Planned> = plan.all().collect();
        pool::each(&files, pool::threads(), |file| {
            let found = disk::look(&self.ours.fresh().join(file.name()))
                .map_err(|e| Reason::disk("looking at a new file", &e))?;
            if found.is_none_or(|item| item.thing != Thing::File || item.len != file.size) {
                return Err(Reason::Taken { path: file.path.clone() });
            }
            Ok(())
        })
    }

    /// Keeps the launcher from being started. Being moved is no trouble for it.
    fn hold_launcher(&self) -> Result<Vec<File>, Reason> {
        let path = GamePath::new(LAUNCHER).map_err(|bad| Reason::Internal(bad.0))?;
        match when_free(|| disk::hold(&path.under(&self.root))) {
            Ok(file) => Ok(vec![file]),
            Err(e) if disk::is_missing(&e) => Ok(Vec::new()),
            Err(e) => Err(self.held(&path, &e)),
        }
    }

    fn move_all(
        &self,
        plan: &Plan,
        moves: &Moves,
        journal: &mut Journal,
        held: &Mutex<Vec<File>>,
    ) -> Result<(), Reason> {
        moves.folders.iter().for_each(|folder| journal.folder(folder));
        moves.files.iter().for_each(|step| journal.note(step));
        journal.flush().map_err(|e| Reason::disk("writing the journal", &e))?;
        for folder in &moves.folders {
            self.hands.folder(&folder.under(&self.root)).map_err(|e| Reason::disk(format!("making {folder}"), &e))?;
        }
        self.make_aside(&moves.files).map_err(|e| Reason::disk("making a folder", &e))?;

        let marks = usize::from(plan.mark().is_some());
        let (files, mark) = moves.files.split_at(moves.files.len() - marks);
        for turn in files.chunk_by(|a, b| Turn::of(&a.path) == Turn::of(&b.path)) {
            self.put_all(turn, held)?;
        }
        // F06: whatever a virus scanner took away meanwhile is missed before the folder says
        // that it is of the new version.
        if let Some(path) = self.lost_of(&plan.files).into_iter().next() {
            return Err(Reason::Taken { path });
        }
        mark.iter().try_for_each(|step| self.put(step, held, true))?;
        self.commit(plan.id()).map_err(|e| Reason::disk("writing down that all is in place", &e))
    }

    /// Makes the folders the old files are moved to.
    fn make_aside(&self, steps: &[Move]) -> io::Result<()> {
        let (aside, mut made) = (self.ours.aside(), HashSet::new());
        self.hands.folder(&aside)?;
        for folder in steps.iter().filter(|step| step.had == Some(true)).flat_map(|step| step.path.folders()) {
            if made.insert(folder.key()) {
                self.hands.folder(&folder.under(&aside))?;
            }
        }
        Ok(())
    }

    /// Puts new files in the place of old ones, side by side in different folders. Where two
    /// threads move files into the same folder, Windows has them wait for each other so long that
    /// all of it takes many times what one of them needs alone.
    fn put_all(&self, steps: &[Move], held: &Mutex<Vec<File>>) -> Result<(), Reason> {
        let mut folders: BTreeMap<Option<String>, Vec<&Move>> = BTreeMap::new();
        for step in steps {
            folders.entry(step.path.parent().map(|folder| folder.key())).or_default().push(step);
        }
        let mut folders: Vec<Vec<&Move>> = folders.into_values().collect();
        // The one with the most files would be the last to be done otherwise.
        folders.sort_by_key(|steps| Reverse(steps.len()));
        pool::each(&folders, MOVERS, |steps| steps.iter().try_for_each(|step| self.put(step, held, false)))
    }

    /// Moves the old file aside and the new one into its place. With `through`, both are on the
    /// disk when this returns, and with them everything that was moved before.
    fn put(&self, step: &Move, held: &Mutex<Vec<File>>, through: bool) -> Result<(), Reason> {
        let (path, new) = (step.path.under(&self.root), self.ours.fresh().join(&step.name));
        if fold(step.path.as_str()) == fold(LAUNCHER) {
            let launcher = when_free(|| disk::hold(&new)).map_err(|e| self.held(&step.path, &e))?;
            held.lock().unwrap_or_else(PoisonError::into_inner).push(launcher);
        }
        let rename = |from: &Path, to: &Path| {
            when_free(|| if through { self.hands.rename_through(from, to) } else { self.hands.rename(from, to) })
                .map_err(|e| self.held(&step.path, &e))
        };
        if step.had == Some(true) {
            rename(&path, &step.path.under(&self.ours.aside()))?;
        }
        rename(&new, &path)
    }

    fn commit(&self, plan: u64) -> io::Result<()> {
        self.hands.write(&self.ours.committed(), &text::page("committed", [&[format!("{plan:016x}")][..]]))
    }

    /// The files of the plan that are not in place, going by their lengths.
    pub fn lost(&self, plan: &Plan) -> Vec<GamePath> {
        self.lost_of(&plan.all().collect::<Vec<_>>())
    }

    fn lost_of(&self, files: &[Planned]) -> Vec<GamePath> {
        let is_there = |file: &Planned| {
            disk::look(&file.path.under(&self.root))
                .is_ok_and(|item| item.is_some_and(|item| item.thing == Thing::File && item.len == file.size))
        };
        let Ok(there) = pool::map(files, pool::threads(), |file| Ok::<_, Infallible>(is_there(file)));
        files.iter().zip(there).filter(|(_, there)| !there).map(|(file, _)| file.path.clone()).collect()
    }

    // --- Undoing ---

    /// Moves everything back. First it is made sure that everything found in the folder is
    /// either a file of the plan or was not touched. If anything is not, something else has
    /// changed the folder since, and nothing at all is moved.
    ///
    /// F06: a file that something has taken away does not keep the others from going back.
    /// Answers which of those that were there before are not any more.
    fn undo(&self, steps: &Steps) -> Result<Vec<GamePath>, Reason> {
        // On a drive that is gone, everything would look as if it was taken away.
        let is_here = || Id::of(&self.root).map(drop).map_err(|e| Reason::disk("looking at the folder", &e));
        is_here()?;
        let mut moves = steps.moves.clone();
        moves.extend(self.strays(&moves)?);
        let undo = pool::map(&moves, pool::threads(), |step| self.undo_of(step))?;
        // Backwards, so that the mark is the first to be back.
        for (step, undo) in moves.iter().zip(undo).rev() {
            let (path, new) = (step.path.under(&self.root), self.ours.fresh().join(&step.name));
            let rename = |from: &Path, to: &Path| match when_free(|| self.hands.rename(from, to)) {
                // It was still there a moment ago.
                Err(_) if disk::look(from).is_ok_and(|item| item.is_none()) => Ok(()),
                renamed => renamed.map_err(|e| self.held(&step.path, &e)),
            };
            if matches!(undo, Undo::Out | Undo::Both) {
                rename(&path, &new)?;
            }
            if matches!(undo, Undo::Back | Undo::Both) {
                rename(&step.path.under(&self.ours.aside()), &path)?;
            }
        }
        for folder in steps.folders.iter().rev() {
            // One that has something in it by now stays.
            let _ = self.hands.remove_folder(&folder.under(&self.root));
        }
        let had = moves.iter().filter(|step| step.had == Some(true)).map(|step| &step.path);
        let lost = had.filter(|path| disk::look(&path.under(&self.root)).is_ok_and(|item| item.is_none()));
        let lost = lost.cloned().collect();
        is_here()?;
        // The folders in it are empty now. With the journal gone, the plan is one that waits.
        self.cleared(&self.ours.aside()).map_err(|(_, e)| Reason::disk("removing an empty folder", &e))?;
        when_free(|| self.hands.remove_file(&self.ours.journal()))
            .map_err(|e| Reason::disk("removing the journal", &e))?;
        Ok(lost)
    }

    /// Deletes a folder of the app's own. A virus scanner may look into what was moved there
    /// a moment ago.
    fn cleared(&self, folder: &Path) -> Result<(), (PathBuf, io::Error)> {
        let mut at = PathBuf::new();
        let clear = || {
            self.hands.clear(folder).map_err(|(path, e)| {
                at = path;
                e
            })
        };
        when_free(clear).map_err(|e| (at, e))
    }

    /// Finds out how a move is undone, from what is where now.
    fn undo_of(&self, step: &Move) -> Result<Undo, Reason> {
        let look = |path: PathBuf| disk::look(&path).map_err(|e| Reason::disk(format!("looking at {}", step.path), &e));
        let waits = !step.name.is_empty() && look(self.ours.fresh().join(&step.name))?.is_some();
        let aside = look(step.path.under(&self.ours.aside()))?.is_some();
        let path = step.path.under(&self.root);
        let there = look(path.clone())?;
        match (waits, there, aside) {
            (true, _, false) | (false, None, false) => Ok(Undo::Nothing),
            (_, None, true) => Ok(Undo::Back),
            (true, Some(_), true) => Err(Reason::ChangedOutside),
            (false, Some(_), aside) => {
                let ours = match contents_of(&step.name) {
                    Some((crc, size)) => {
                        holds(&path, size, crc).map_err(|e| Reason::disk(format!("reading {}", step.path), &e))?
                    }
                    None => false,
                };
                match (ours, aside) {
                    (true, true) => Ok(Undo::Both),
                    (true, false) => Ok(Undo::Out),
                    // Its turn had not come yet, and the new one is gone from where it waited.
                    (false, false) if step.had == Some(true) => Ok(Undo::Nothing),
                    _ => Err(Reason::ChangedOutside),
                }
            }
        }
    }

    /// Files that lie aside and that nothing tells of. They go back if their places are free.
    fn strays(&self, moves: &[Move]) -> Result<Vec<Move>, Reason> {
        let known: HashSet<String> = moves.iter().map(|step| step.path.key()).collect();
        let mut files = Vec::new();
        files_in(&self.ours.aside(), "", &mut files).map_err(|e| Reason::disk("looking at what lies aside", &e))?;
        files
            .into_iter()
            .filter(|(path, _)| !known.contains(&fold(path)))
            .map(|(path, _)| {
                let path = GamePath::new(&path).map_err(|_| Reason::ChangedOutside)?;
                Ok(Move { path, name: String::new(), had: Some(true) })
            })
            .collect()
    }

    // --- Settling ---

    /// Finishes or undoes what was cut off here. `record` is called with the plan of what is
    /// finished and the files of it that are lost, before that plan is deleted.
    ///
    /// W01, F01: which way it goes, the version of the folder decides. Between the end of the
    /// last run and this one, the official launcher may have patched the folder. Moving old
    /// files back over that would mix two versions.
    pub fn settle(&self, record: &mut dyn FnMut(&Plan, &[GamePath])) -> Result<Outcome, Reason> {
        if self.left()? != Left::Cut {
            return Ok(Outcome::Nothing);
        }
        let of_here = |plan: Plan| (plan.root == self.id).then_some(plan);
        let (committed, journal) = (committed(&self.ours), journal::read(&self.ours));
        let plan = Plan::read(&self.ours.plan()).and_then(of_here);
        // F17: a later version of the app knows more about this than this one does.
        if committed == Read::Newer || journal == Read::Newer || plan == Read::Newer {
            return Err(Reason::NewerApp);
        }
        let (journal, plan) = (journal.whole(), plan.whole());
        let id = plan.as_ref().map(Plan::id);

        if let Read::Whole(committed) = committed {
            let differs = |other: Option<u64>| other.is_some_and(|other| other != committed);
            if differs(id) || differs(journal.as_ref().map(|(head, _)| head.plan)) {
                return Err(Reason::ChangedOutside);
            }
            return self.finish(plan.as_ref(), record);
        }

        // The journal knows best what was moved. Without it, the plan says what was to be.
        let (head, steps) = match (journal, &plan) {
            (Some((head, steps)), _) if head.root == self.id => (head, steps),
            (_, Some(plan)) => {
                let moves = plan.all().map(|file| Move { path: file.path.clone(), name: file.name(), had: None });
                (Head::of(plan), Steps { folders: Vec::new(), moves: moves.collect() })
            }
            _ => return Err(Reason::ChangedOutside),
        };
        let now = version_in(&self.root)?;
        let start = match self.version_aside()? {
            // The mark was moved away and the new one is not there yet.
            Some(aside) if now.is_none() && Some(aside) == head.start => now,
            _ => head.start,
        };
        if now == start {
            let lost = self.undo(&steps)?;
            return Ok(Outcome::Restored { version: head.start, plan: head.plan, lost });
        }
        match plan {
            // The app was ended between the last file and writing down that it was the last,
            // or the official launcher has brought the folder to the same version.
            Some(plan) if now == Some(head.target) && plan.id() == head.plan && self.is_all_in_place(&plan)? => {
                self.commit(head.plan).map_err(|e| Reason::disk("writing down that all is in place", &e))?;
                self.finish(Some(&plan), record)
            }
            _ => Err(Reason::ChangedOutside),
        }
    }

    fn version_aside(&self) -> Result<Option<Version>, Reason> {
        match version_of(&self.ours.aside()) {
            Ok(version) => Ok(Some(version)),
            Err(NoVersion::Unreadable(e)) => Err(Reason::disk("reading the version", &e)),
            Err(_) => Ok(None),
        }
    }

    fn is_all_in_place(&self, plan: &Plan) -> Result<bool, Reason> {
        let files: Vec<Planned> = plan.all().collect();
        let found = pool::map(&files, pool::threads(), |file| {
            holds(&file.path.under(&self.root), file.size, file.crc)
                .map_err(|e| Reason::disk(format!("reading {}", file.path), &e))
        })?;
        Ok(found.into_iter().all(|holds| holds))
    }

    /// Finishes a plan all of whose files were in place once.
    fn finish(&self, plan: Option<&Plan>, record: &mut dyn FnMut(&Plan, &[GamePath])) -> Result<Outcome, Reason> {
        let now = version_in(&self.root)?;
        let mut lost = Vec::new();
        // Where the folder was patched any further since, it lacks nothing of this plan.
        if let Some(plan) = plan.filter(|plan| now.is_none_or(|now| now == plan.target)) {
            for file in plan.all() {
                // One that the power cut has cost its place can still lie where it waited.
                let (path, new) = (file.path.under(&self.root), self.ours.fresh().join(file.name()));
                let waits = || holds(&new, file.size, file.crc);
                let gone = disk::look(&path).map(|item| item.is_none());
                if gone.and_then(|gone| Ok(gone && waits()?)).map_err(|e| Reason::disk("looking at a file", &e))? {
                    when_free(|| self.hands.rename(&new, &path)).map_err(|e| self.held(&file.path, &e))?;
                }
            }
            if version_in(&self.root)?.is_none() {
                // What it said is known.
                write_mark(&self.root, plan.target, self.hands).map_err(|e| Reason::disk("writing the version", &e))?;
            }
            lost = self.lost(plan);
            record(plan, &lost);
        }
        let version = version_in(&self.root)?.ok_or(Reason::VersionUnreadable)?;
        let tidy = self.tidy(plan, &lost).is_done;
        Ok(Outcome::Finished { version, lost, tidy })
    }

    /// Removes what a finished plan has left.
    ///
    /// What says that everything is in place goes last. Until then the rest is known for
    /// what it is, and removed by the next start if this one is ended.
    pub fn tidy(&self, plan: Option<&Plan>, lost: &[GamePath]) -> Tidied {
        let removed = |path: PathBuf| when_free(|| self.hands.remove_file(&path)).is_ok();
        // Nothing is undone any more. What is left without it is in nobody's way.
        let is_over = removed(self.ours.journal());
        let mended = plan.is_some_and(|plan| plan.purpose == Purpose::Mend);
        // Without a new file in its place, the old one may be all the user has of it. The
        // same goes for a file with settings, and for one that was only taken to be damaged.
        let is_kept = |path: &GamePath| mended || is_setting(path) || lost.contains(path);
        let paths = plan.into_iter().flat_map(Plan::all).map(|file| file.path).filter(is_kept);
        let (mut kept, mut are_kept) = (Vec::new(), true);
        for path in paths {
            match self.keep(&path) {
                Ok(true) => kept.push(path),
                Ok(false) => {}
                Err(_) => are_kept = false,
            }
        }
        // One that could not be kept stays where it is until the next time.
        let steps =
            [is_over, are_kept && self.cleared(&self.ours.aside()).is_ok(), self.cleared(&self.ours.fresh()).is_ok()];
        let is_done = !steps.contains(&false) && removed(self.ours.plan()) && removed(self.ours.committed());
        // It stays where files are kept in it.
        let _ = self.hands.remove_folder(&self.ours.work());
        Tidied { is_done, kept }
    }

    /// Throws away what a cut off patch has left, without finishing or undoing it. Only for
    /// where each file of the folder is held against the server's instead.
    ///
    /// Of the files that lie aside, those that `is_kept` names are kept, for the server cannot
    /// give them back. Those that `plan` needs join the ones that wait for it: where the folder
    /// still says the old version, they are just what it lacks.
    pub fn give_up(&self, plan: Option<&Plan>, is_kept: &dyn Fn(&GamePath) -> bool) -> Result<(), Reason> {
        // Without these nothing is ever moved back. That has to be so before the first of the
        // files is gone that would have to be.
        for path in [self.ours.committed(), self.ours.plan(), self.ours.journal()] {
            self.hands.remove_file(&path).map_err(|e| Reason::disk("removing a file of the app's own", &e))?;
        }
        let mut aside = Vec::new();
        files_in(&self.ours.aside(), "", &mut aside).map_err(|e| Reason::disk("looking at what lies aside", &e))?;
        let wanted: HashMap<String, Planned> =
            plan.into_iter().flat_map(Plan::all).map(|file| (file.path.key(), file)).collect();
        if !aside.is_empty() && !wanted.is_empty() {
            self.hands.folder(&self.ours.fresh()).map_err(|e| Reason::disk("making a folder", &e))?;
        }
        for (path, len) in aside {
            let Ok(path) = GamePath::new(&path) else { continue };
            if is_kept(&path) {
                self.keep(&path).map_err(|e| Reason::disk("keeping a file that lies aside", &e))?;
            } else if let Some(file) = wanted.get(&path.key()).filter(|file| file.size == len) {
                // What is in it is looked at before it is used. One that waits already stays.
                let _ = self.hands.rename(&path.under(&self.ours.aside()), &self.ours.fresh().join(file.name()));
            }
        }
        self.clear(&self.ours.aside())?;
        if plan.is_none() {
            self.clear(&self.ours.fresh())?;
        }
        // It stays where anything is in it.
        let _ = self.hands.remove_folder(&self.ours.work());
        Ok(())
    }

    fn clear(&self, folder: &Path) -> Result<(), Reason> {
        self.cleared(folder).map_err(|(path, e)| match disk::is_in_use(&e) {
            true => Reason::Leftover { path },
            false => Reason::disk("removing files of the app's own", &e),
        })
    }

    /// Puts a file that lies aside among those that are kept. One that was kept before stays,
    /// for it is nearer to what the user had. Answers whether it is kept now.
    fn keep(&self, path: &GamePath) -> io::Result<bool> {
        let (aside, kept) = (path.under(&self.ours.aside()), path.under(&self.ours.kept()));
        if disk::look(&aside)?.is_none() {
            return Ok(false);
        }
        let make = || {
            self.hands.folder(&self.ours.kept())?;
            path.folders().try_for_each(|folder| self.hands.folder(&folder.under(&self.ours.kept())))?;
            when_free(|| self.hands.rename(&aside, &kept))
        };
        match make() {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(false),
            made => made.map(|()| true),
        }
    }

    /// Whether the mark in the folder is still the one the plan was made for.
    pub fn is_still_at(&self, version: Option<Version>) -> Result<bool, Reason> {
        Ok(version_in(&self.root)? == version)
    }
}

/// The plan whose files are all in place, where that was written down.
fn committed(ours: &Ours) -> Read<u64> {
    text::read_page(&ours.committed(), "committed").and_then(|lines| match &lines[..] {
        [line] => u64::from_str_radix(line.first()?, 16).ok(),
        _ => None,
    })
}

/// What is wrong with the folder `root`, in which something was cut off, as far as that can
/// be told without going through its files. [`Site::settle`] looks closer.
///
/// Nothing is where a patch is in place and only what it left behind could not be removed.
pub fn why_cut(root: &Path, id: Id, ours: &Ours) -> Option<Broken> {
    let committed = committed(ours);
    let (journal, plan) = (journal::read(ours), Plan::read(&ours.plan()));
    if committed == Read::Newer || journal == Read::Newer || plan == Read::Newer {
        return Some(Broken::NewerApp);
    }
    if let Read::Whole(_) = committed {
        return (journal != Read::Missing).then_some(Broken::CutOff);
    }
    let head = journal.whole().map(|(head, _)| head).filter(|head| head.root == id);
    let Some(head) = head.or_else(|| Some(Head::of(&plan.whole().filter(|plan| plan.root == id)?))) else {
        return Some(Broken::ChangedOutside);
    };
    match version_in(root) {
        Ok(Some(now)) if Some(now) != head.start && now != head.target => Some(Broken::ChangedOutside),
        _ => Some(Broken::CutOff),
    }
}

/// The first file found in `dir` or the folders in it. Links count as files.
pub fn first_file(dir: &Path) -> Option<PathBuf> {
    disk::list(dir).ok()?.into_iter().find_map(|item| {
        let path = dir.join(&item.name);
        if item.thing == Thing::Folder { first_file(&path) } else { Some(path) }
    })
}

/// Every file in `dir` and the folders in it, by its path from there, with its length.
pub fn files_in(dir: &Path, from: &str, files: &mut Vec<(String, u64)>) -> io::Result<()> {
    let items = match disk::list(dir) {
        Ok(items) => items,
        Err(e) if disk::is_missing(&e) => return Ok(()),
        Err(e) => return Err(e),
    };
    for item in items {
        let name = format!("{from}{}", item.name.to_string_lossy());
        if item.thing == Thing::Folder {
            files_in(&dir.join(&item.name), &format!("{name}/"), files)?;
        } else {
            files.push((name, item.len));
        }
    }
    Ok(())
}

trait WideLen {
    fn encode_wide_len(&self) -> usize;
}

impl WideLen for std::ffi::OsStr {
    fn encode_wide_len(&self) -> usize {
        std::os::windows::ffi::OsStrExt::encode_wide(self).count()
    }
}

/// Why a client that is cut off cannot be used.
pub fn broken_by(reason: &Reason) -> Broken {
    match reason {
        Reason::NewerApp => Broken::NewerApp,
        Reason::ChangedOutside => Broken::ChangedOutside,
        Reason::Broken(broken) => broken.clone(),
        _ => Broken::CutOff,
    }
}

#[cfg(test)]
mod tests;
