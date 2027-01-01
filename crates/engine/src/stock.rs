//! Laying the files of plans ready in the folders of the clients.
//!
//! Every file is fetched once and written straight to where the clients that need it have the
//! files that wait, all of them at the same time. There is no store in between: that would take
//! room for another copy, and on another drive maybe. What only some of them have from before is
//! copied to the others.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use gmc_game::{Block, Install, ServerError, Stop, Version};

use crate::apply::holds;
use crate::catalog::Catalog;
use crate::client::Slot;
use crate::disk;
use crate::fetch::{self, Failure, Got, Order, time_of};
use crate::hands::{Hands, NewFile, when_free};
use crate::host::Stage;
use crate::meter::Meter;
use crate::names::Names;
use crate::ours::Ours;
use crate::plan::{Plan, Planned, Purpose};
use crate::pool;
use crate::reason::Reason;
use crate::space::reason_of;
use crate::text::Read;
use crate::unpack::{self, Pack, take_from_block, write_empty};

/// Why files could not be taken out of the full install.
type Unpacked = unpack::Failure;

/// A client that files are laid ready for.
pub struct Shelf {
    pub slot: Slot,
    pub dir: PathBuf,
    pub plan: Plan,
    /// The names of the files that lie ready, whole and checked.
    ready: HashSet<String>,
    /// Why nothing more can be laid ready for it.
    pub failed: Option<Reason>,
}

/// Another client that may have some of the files in place.
pub struct Donor {
    pub slot: Slot,
    pub dir: PathBuf,
    pub version: Version,
}

/// Why the files could not all be laid ready, for none of the clients.
#[derive(Debug)]
pub enum Halt {
    Failed(Reason),
    /// A bundle has changed on the server, and with it what there is to do.
    Changed,
}

impl From<Reason> for Halt {
    fn from(reason: Reason) -> Halt {
        Halt::Failed(reason)
    }
}

/// How often a file that was just written may be gone or read back as something else. After
/// that it is the disk that is not to be trusted, or something on the PC takes the file away.
const REREAD: u32 = 3;

pub struct Stock<'a> {
    pub catalog: &'a Catalog<'a>,
    pub hands: &'a Hands<'a>,
    pub stop: Stop<'a>,
    pub meter: &'a Meter<'a>,
    pub donors: Vec<Donor>,
    /// Whether nothing runs from the folder of a donor.
    pub is_off: &'a (dyn Fn(Slot) -> bool + Sync),
    /// The full install, for files that no patch has. `None` where they are not to be fetched.
    pub install: Option<&'a Install>,
}

impl Shelf {
    /// Notes down what is to be laid ready for the client in `dir`. What waits there from
    /// before and is of no use any more is removed.
    pub fn open(slot: Slot, dir: &Path, plan: Plan, hands: &Hands) -> Result<Shelf, Reason> {
        let ours = Ours::of(dir);
        let mut shelf = Shelf { slot, dir: dir.to_path_buf(), plan, ready: HashSet::new(), failed: None };
        let set_up = || {
            ours.make(hands)?;
            hands.folder(&ours.work())?;
            hands.folder(&ours.fresh())?;
            if Plan::read(&ours.plan()) != Read::Whole(shelf.plan.clone()) {
                hands.write(&ours.plan(), &shelf.plan.page())?;
            }
            disk::list(&ours.fresh())
        };
        let there = set_up().map_err(|e| reason_of(dir, "making the app's own folder", &e))?;
        let wanted: HashMap<String, u64> = shelf.plan.all().map(|file| (file.name(), file.size)).collect();
        for item in there {
            let name = item.name.to_string_lossy().into_owned();
            if wanted.get(&name) == Some(&item.len) {
                shelf.ready.insert(name);
            } else {
                // Also what was cut off while it was written.
                let removed = when_free(|| hands.remove_file(&ours.fresh().join(&item.name)));
                removed.map_err(|e| reason_of(dir, "removing a file that is not needed any more", &e))?;
            }
        }
        Ok(shelf)
    }

    fn path(&self, name: &str) -> PathBuf {
        Ours::of(&self.dir).fresh().join(name)
    }

    /// The files that are still to be laid ready. Those that a linked client gets from the main
    /// one are another matter.
    fn lacking(&self) -> impl Iterator<Item = &Planned> {
        let wanted = if self.failed.is_none() { &self.plan.files[..] } else { &[] };
        let is_mending = self.plan.purpose == Purpose::Mend;
        wanted.iter().filter(move |file| (file.version.is_some() || is_mending) && !self.ready.contains(&file.name()))
    }

    /// The lengths of all files that are still to be written, with those of the app's own
    /// that go with them.
    pub fn sizes(&self) -> Vec<u64> {
        let files: Vec<u64> = self.lacking().map(|file| file.size).collect();
        if files.is_empty() {
            return files;
        }
        // The plan, and the journal, which is about as long.
        let own = self.plan.page().len() as u64;
        files.into_iter().chain([own, own, 4096]).collect()
    }

    pub fn has_all(&self) -> bool {
        self.lacking().next().is_none()
    }
}

impl Stock<'_> {
    /// Reads the files that lie ready from an earlier run. Then as now they were checked, but
    /// what the disk has made of them since, a power cut maybe, is not known.
    pub fn verify(&self, shelves: &mut [Shelf]) -> Result<(), Reason> {
        let mut files = Vec::new();
        for (at, shelf) in shelves.iter().enumerate() {
            let there = shelf.plan.files.iter().filter(|file| shelf.ready.contains(&file.name()));
            files.extend(there.map(|file| (at, file.name(), file.size, file.crc)));
        }
        if files.is_empty() {
            return Ok(());
        }
        let total = files.iter().map(|(_, _, size, _)| size).sum();
        self.meter.stage(Stage::Resume, total, files.len() as u32, 0.1);
        let found = pool::map(&files, pool::threads(), |(at, name, size, crc)| {
            if (self.stop)() {
                return Err(Reason::Stopped);
            }
            let path = shelves[*at].path(name);
            // One that cannot be read is as good as none.
            let is_good = holds(&path, *size, *crc).unwrap_or(false);
            self.meter.add(*size, 1);
            Ok(if is_good { Ok(true) } else { when_free(|| self.hands.remove_file(&path)).map(|()| false) })
        })?;
        for ((at, name, ..), found) in files.iter().zip(found) {
            let shelf = &mut shelves[*at];
            match found {
                Ok(true) => {}
                Ok(false) => drop(shelf.ready.remove(name)),
                Err(e) => {
                    shelf.ready.remove(name);
                    shelf.failed.get_or_insert(reason_of(&shelf.dir, "removing a damaged file", &e));
                }
            }
        }
        Ok(())
    }

    /// Lays every file ready for every client. What goes wrong with the drive of one client
    /// ends the work for that one only: the others then get the file for themselves.
    pub fn fill(&self, shelves: &mut [Shelf]) -> Result<(), Halt> {
        self.take_from_donors(shelves)?;
        let mut rereads = 0;
        loop {
            let orders = self.missing_everywhere(shelves);
            let (mut packed, alone): (Vec<_>, Vec<_>) =
                orders.into_iter().partition(|(_, file)| file.version.is_none());
            if !alone.is_empty() {
                // Next to a block of the install, the rest is little.
                self.download(shelves, &alone, if packed.is_empty() { 0.8 } else { 0.1 })?;
                continue;
            }
            if !packed.is_empty() {
                // One of them gets it out of the install, and the others copy it.
                let mut seen = HashSet::new();
                packed.retain(|(_, file)| seen.insert(file.name()));
                self.unpack(shelves, &packed)?;
                continue;
            }
            let copies = copies_between(shelves);
            if copies.is_empty() {
                return Ok(());
            }
            if let Some(why) = self.copy_all(shelves, copies)? {
                rereads += 1;
                if rereads > REREAD {
                    return Err(why.into());
                }
            }
        }
    }

    /// The files that lie ready nowhere, for each of the clients that need them.
    fn missing_everywhere(&self, shelves: &[Shelf]) -> Vec<(usize, Planned)> {
        let is_ready = |name: &String| shelves.iter().any(|shelf| shelf.ready.contains(name));
        let mut orders = Vec::new();
        for (at, shelf) in shelves.iter().enumerate() {
            let mut seen = HashSet::new();
            let lacks = |file: &&Planned| !is_ready(&file.name()) && seen.insert(file.name());
            orders.extend(shelf.lacking().filter(lacks).map(|file| (at, file.clone())));
        }
        orders
    }

    fn download(&self, shelves: &mut [Shelf], files: &[(usize, Planned)], share: f64) -> Result<(), Halt> {
        // What lies ready somewhere has come over the line before, and is not to be shown as
        // if it still had to.
        let mut known = HashSet::new();
        let (mut done, mut total, mut done_files) = (0, 0, 0);
        for shelf in shelves.iter() {
            for file in shelf.plan.files.iter().filter(|file| file.version.is_some()) {
                let name = file.name();
                let is_ready = shelves.iter().any(|shelf| shelf.ready.contains(&name));
                if known.insert(name) {
                    total += file.packed;
                    (done, done_files) =
                        if is_ready { (done + file.packed, done_files + 1) } else { (done, done_files) };
                }
            }
        }
        self.meter.stage(Stage::Download, total, known.len() as u32, share);
        self.meter.add(done, done_files);

        let orders: Vec<Order> = files
            .iter()
            .map(|(at, file)| {
                let (bundle, entry) = self.catalog.entry(file)?;
                Some(Order { bundle, entry, to: shelves[*at].path(&file.name()) })
            })
            .collect::<Option<_>>()
            .ok_or_else(|| Reason::Internal("a file of the plan is in no bundle".to_owned()))?;
        let mut seen = HashSet::new();
        // A file counts once, for however many clients it is.
        let counts: Vec<u32> = files.iter().map(|(_, file)| u32::from(seen.insert(file.name()))).collect();
        let got = Mutex::new(Vec::new());
        let outcome = fetch::fetch(self.catalog.server, &orders, self.hands, self.stop, &|what| match what {
            Got::Bytes(len) => self.meter.add(len, 0),
            Got::File(at) => {
                got.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push(at);
                self.meter.add(0, counts[at]);
            }
        });
        for at in got.into_inner().unwrap_or_else(|poisoned| poisoned.into_inner()) {
            let (shelf, file) = &files[at];
            shelves[*shelf].ready.insert(file.name());
        }
        match outcome {
            Ok(()) => Ok(()),
            Err(Failure::Disk(at, e)) => {
                let (shelf, file) = &files[at];
                let shelf = &mut shelves[*shelf];
                shelf.failed = Some(not_written(&shelf.dir, file, &e));
                Ok(())
            }
            Err(Failure::Changed) => Err(Halt::Changed),
            Err(Failure::Damaged(version, path)) => {
                let is_changed = !self.catalog.changed(&[version], self.stop)?.is_empty();
                Err(if is_changed { Halt::Changed } else { Reason::DamagedPatch { path }.into() })
            }
            Err(Failure::Server(e)) => Err(Reason::from(e).into()),
        }
    }

    /// Takes the files that no patch has out of the full install.
    fn unpack(&self, shelves: &mut [Shelf], files: &[(usize, Planned)]) -> Result<(), Halt> {
        let Some(install) = self.install else {
            for (at, file) in files {
                match &mut shelves[*at].failed {
                    Some(Reason::Incomplete { paths }) => paths.push(file.path.clone()),
                    failed => *failed = Some(Reason::Incomplete { paths: vec![file.path.clone()] }),
                }
            }
            return Ok(());
        };
        let numbers: HashMap<String, usize> =
            files.iter().enumerate().map(|(number, (_, file))| (file.path.key(), number)).collect();
        // By their places in the list.
        let mut wanted: BTreeMap<usize, usize> = BTreeMap::new();
        for (place, packed) in install.files.iter().enumerate() {
            let number = numbers.get(&packed.path.key()).filter(|number| {
                let file = &files[**number].1;
                (file.size, file.crc) == (packed.size, packed.crc)
            });
            wanted.extend(number.map(|number| (place, *number)));
        }
        if wanted.len() < files.len() {
            return Err(Reason::Internal("a file of the plan is not in the full install".to_owned()).into());
        }
        let blocks: Vec<&Block> =
            install.blocks.iter().filter(|block| wanted.range(block.files.clone()).next().is_some()).collect();
        let total = blocks.iter().map(|block| block.packed).sum();
        self.meter.stage(Stage::Unpack, total, files.len() as u32, 0.9);

        let of = |place: usize| &files[wanted[&place]];
        let path = |shelves: &[Shelf], place: usize| {
            let (at, file) = of(place);
            shelves[*at].path(&file.name())
        };
        let mut got = Vec::new();
        let mut outcome = Ok(());
        // Files without contents are in no block.
        for place in wanted.keys().filter(|place| install.files[**place].size == 0) {
            let made = write_empty(&path(shelves, *place), self.hands).map_err(|e| Unpacked::Disk(*place, e));
            match made {
                Ok(()) => got.push(*place),
                Err(e) => outcome = outcome.and(Err(e)),
            }
        }
        for block in blocks {
            if outcome.is_err() {
                break;
            }
            let mut orders: BTreeMap<usize, PathBuf> =
                wanted.range(block.files.clone()).map(|(place, _)| (*place, path(shelves, *place))).collect();
            orders.retain(|place, _| !got.contains(place));
            let pack = Pack { server: self.catalog.server, install, block };
            outcome = take_from_block(&pack, &mut orders, self.hands, self.stop, self.meter, &mut |place| {
                got.push(place);
                self.meter.add(0, 1);
            });
        }
        for place in got {
            let (at, file) = of(place);
            shelves[*at].ready.insert(file.name());
        }
        match outcome {
            Ok(()) => Ok(()),
            Err(Unpacked::Disk(place, e)) => {
                let (shelf, file) = of(place);
                let shelf = &mut shelves[*shelf];
                shelf.failed = Some(not_written(&shelf.dir, file, &e));
                Ok(())
            }
            Err(Unpacked::Server(ServerError::Changed | ServerError::NotThere)) => Err(Halt::Changed),
            Err(Unpacked::Server(e)) => Err(Reason::from(e).into()),
            Err(Unpacked::Damaged(path)) => {
                let is_same = self.catalog.server.is_same(&install.file, self.stop).map_err(Reason::from)?;
                Err(if is_same { Reason::DamagedPatch { path }.into() } else { Halt::Changed })
            }
        }
    }

    /// Copies files that another client has in place already: one of the clients could not be
    /// patched the last time, and the others were. Or files of one were damaged, and those of
    /// the others are not.
    fn take_from_donors(&self, shelves: &mut [Shelf]) -> Result<(), Reason> {
        let mut names: Vec<Names> = self.donors.iter().map(|donor| Names::new(&donor.dir)).collect();
        let mut copies = Vec::new();
        for (to, file) in self.missing_everywhere(shelves) {
            let has_it = |(donor, names): (&Donor, &mut Names)| {
                if file.version > Some(donor.version) || donor.slot == shelves[to].slot {
                    return None;
                }
                // W08: what a linked client has behind its links is not its own.
                let spot = names.find(&file.path).ok()?;
                let is_like_it = spot.there.is_some_and(|item| item.len == file.size);
                is_like_it.then(|| (donor.slot, spot.path.under(&donor.dir)))
            };
            if let Some((slot, from)) = self.donors.iter().zip(&mut names).find_map(has_it) {
                copies.push(Copying { from, donor: Some(slot), source: to, to, file });
            }
        }
        if !copies.is_empty() {
            // One that turns out to be another file is fetched.
            self.copy_all(shelves, copies)?;
        }
        Ok(())
    }

    /// Makes copies. Where one of the files that lay ready turned out not to be what it was, it
    /// is ready no longer, and why comes back.
    fn copy_all(&self, shelves: &mut [Shelf], copies: Vec<Copying>) -> Result<Option<Reason>, Reason> {
        let total = copies.iter().map(|copy| copy.file.size).sum();
        self.meter.stage(Stage::Place, total, copies.len() as u32, 0.5);
        let failed: Vec<Mutex<Option<Reason>>> = shelves.iter().map(|_| Mutex::new(None)).collect();
        let is_failed = |at: usize| failed[at].lock().is_ok_and(|failed| failed.is_some());
        let done = pool::map(&copies, pool::threads(), |copying| {
            let to = &shelves[copying.to];
            if is_failed(copying.to) || copying.donor.is_some_and(|slot| !(self.is_off)(slot)) {
                return Ok(None);
            }
            let name = copying.file.name();
            let copied = copy(&copying.from, &to.path(&name), &copying.file, self.hands, self.stop, self.meter);
            let differs = || {
                let what = format!("{} read back other than it was written", copying.file.path);
                Reason::Disk { code: 0, what }
            };
            match copied {
                Ok(is_right) => Ok(Some(if is_right { Ok(()) } else { Err(differs()) })),
                Err(NotCopied::Stopped) => Err(Reason::Stopped),
                Err(NotCopied::From(e)) if disk::is_taken(&e) => {
                    Ok(Some(Err(Reason::Taken { path: copying.file.path.clone() })))
                }
                Err(NotCopied::From(_)) => Ok(Some(Err(differs()))),
                Err(NotCopied::To(e)) => {
                    if let Ok(mut failed) = failed[copying.to].lock() {
                        failed.get_or_insert(not_written(&to.dir, &copying.file, &e));
                    }
                    Ok(None)
                }
            }
        });
        for (shelf, failed) in shelves.iter_mut().zip(failed) {
            shelf.failed = shelf.failed.take().or(failed.into_inner().unwrap_or(None));
        }
        let mut differed = None;
        for (copying, done) in copies.iter().zip(done?) {
            let name = copying.file.name();
            match done {
                Some(Ok(())) => drop(shelves[copying.to].ready.insert(name)),
                Some(Err(why)) if copying.donor.is_none() => {
                    differed.get_or_insert(why);
                    let shelf = &mut shelves[copying.source];
                    shelf.ready.remove(&name);
                    if let Err(e) = when_free(|| self.hands.remove_file(&shelf.path(&name))) {
                        shelf.failed.get_or_insert(reason_of(&shelf.dir, "removing a damaged file", &e));
                    }
                }
                _ => {}
            }
        }
        Ok(differed)
    }
}

/// Why the new file `file` could not be laid ready for the client in `dir`.
pub fn not_written(dir: &Path, file: &Planned, e: &io::Error) -> Reason {
    if disk::is_taken(e) {
        return Reason::Taken { path: file.path.clone() };
    }
    reason_of(dir, "writing a new file", e)
}

/// A file that is to be copied to where the client numbered `to` has the files that wait.
struct Copying {
    from: PathBuf,
    donor: Option<Slot>,
    /// The client that has it ready.
    source: usize,
    to: usize,
    file: Planned,
}

/// The files that lie ready for one client and not for another that needs them.
fn copies_between(shelves: &[Shelf]) -> Vec<Copying> {
    let mut copies = Vec::new();
    for (to, shelf) in shelves.iter().enumerate() {
        for file in shelf.lacking() {
            let name = file.name();
            if let Some(source) = shelves.iter().position(|shelf| shelf.ready.contains(&name)) {
                copies.push(Copying { from: shelves[source].path(&name), donor: None, source, to, file: file.clone() });
            }
        }
    }
    copies
}

/// Why a file was not copied.
#[derive(Debug)]
pub enum NotCopied {
    /// The file that was to be copied cannot be read.
    From(io::Error),
    To(io::Error),
    Stopped,
}

/// Writes what is in `source` into `new`. Answers how many bytes there were, and their
/// CRC-32. A file that is longer than `most` bytes is given up once that is known.
pub fn pour(
    source: &mut File,
    new: &mut NewFile,
    most: u64,
    stop: Stop,
    meter: &Meter,
) -> Result<(u64, u32), NotCopied> {
    let (mut copied, mut hasher) = (0, crc32fast::Hasher::new());
    let mut buffer = vec![0; (256 << 10).min(most.saturating_add(1)) as usize];
    loop {
        if stop() {
            return Err(NotCopied::Stopped);
        }
        let len = source.read(&mut buffer).map_err(NotCopied::From)?;
        copied += len as u64;
        if len == 0 || copied > most {
            return Ok((copied, hasher.finalize()));
        }
        hasher.update(&buffer[..len]);
        new.write(&buffer[..len]).map_err(NotCopied::To)?;
        meter.add(len as u64, 0);
    }
}

/// Copies a file, and checks on the way that it is the one it should be. Answers whether it
/// is; nothing is left at `to` if it is not.
pub fn copy(
    from: &Path,
    to: &Path,
    file: &Planned,
    hands: &Hands,
    stop: Stop,
    meter: &Meter,
) -> Result<bool, NotCopied> {
    let mut source = disk::open_shared(from).map_err(NotCopied::From)?;
    let modified = disk::look(from).ok().flatten().and_then(|item| time_of(item.modified));
    let mut new = hands.create(to).map_err(NotCopied::To)?;
    let outcome = pour(&mut source, &mut new, file.size, stop, meter).map(|copied| copied == (file.size, file.crc));
    if matches!(outcome, Ok(true)) {
        new.date(modified);
        new.hand_over().map_err(NotCopied::To)?;
        meter.add(0, 1);
    } else {
        drop(new);
        let _ = hands.remove_file(to);
    }
    outcome
}
