//! Installing the whole game out of the one file its makers have for that.
//!
//! The file has a few dozen blocks that unpack by themselves. One thread fetches them, each
//! into a file of its own beside those of the game, and several others unpack the ones that
//! are there: a single one would be slower than a fast line. What has come over the line is
//! not fetched again, however often the work is paused or cut off.
//!
//! Until the last file is in place the folder says of itself that it is being made, and it
//! has no version. It is then only good for being gone on with or deleted, so its files need
//! no more care than this: a block counts once all its files are on the disk for good, and
//! any other is unpacked again.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fs::File;
use std::io::{self, Read as _};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

use gmc_game::{Block, GamePath, Install, MARK, Packed, Reader, Server, ServerError, Stop, Version, fold};

use crate::apply::{LONGEST, holds};
use crate::catalog::Catalog;
use crate::client::{Client, Kind, Slot};
use crate::disk::{self, Id, Thing, Volume};
use crate::fetch::time_of;
use crate::hands::{Hands, NewFile, when_free};
use crate::host::{Host, Stage};
use crate::judge::{Found, judge, len};
use crate::make::{free_ground, is_install, write_mark};
use crate::meter::Meter;
use crate::ours::{Made, Marker, Ours, no_rights};
use crate::patch::{Patching, Work};
use crate::pool;
use crate::reason::{InUse, Reason};
use crate::run::{ClientOutcome, End, FolderState, Job, Run, Until};
use crate::space::{MARGIN, reason_of};
use crate::stock::Halt;
use crate::text::{self, Read};
use crate::unpack::{Piece, Stuck, Unpacking};
use crate::usage::runs_in;

#[cfg(test)]
mod tests;

/// How often the install is asked for anew because the server has replaced it meanwhile.
const REPLANS: u32 = 3;
/// How often a block that comes damaged is fetched in all, and how often files that are gone
/// again are written.
const TRIES: u32 = 3;
/// How many threads unpack at most. Six of them keep up with a line of a gigabit.
const UNPACKERS: usize = 6;
/// How soon whoever waits for a block hears that the work is to stop.
const LOOK: Duration = Duration::from_millis(50);
/// What nearly every drive hands out its room by.
const CLUSTER: u64 = 4096;

/// What installing the game takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallNeed {
    /// How much has to be fetched, the patches included that came after the install.
    pub download: u64,
    /// The room it takes, with what is left free on top for safety.
    pub room: u64,
    /// The version the install brings, before it is patched.
    pub version: Version,
}

/// How far an install is that was begun in a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstallBegun {
    /// How much was fetched for it already, out of [`InstallNeed::download`].
    pub fetched: u64,
    /// How many files of the game are in place.
    pub files: u32,
}

/// How far the install is that was begun in `dir` and is not finished. `None` where there is
/// none. A folder that lacks nothing but the patches is that of a client already.
///
/// Asks no server and looks at no file of the game. It goes by what was written down, and
/// [`install`] holds that against the folder before it goes on: where a file was deleted
/// since, it has more to do than this says.
pub fn install_begun(dir: &Path) -> Option<InstallBegun> {
    if !is_install(dir) {
        return None;
    }
    let ours = Ours::of(dir);
    let written = text::read_page(&ours.install(), INSTALL).and_then(parse).whole();
    let done = written.map(|written| written.done).unwrap_or_default();
    let lies_packed = |item: &disk::Item| {
        let number: Option<usize> = item.name.to_str().and_then(|name| name.strip_prefix("block-")?.parse().ok());
        number.is_some_and(|number| !done.contains_key(&number))
    };
    let packed = disk::list(&ours.work()).unwrap_or_default().into_iter().filter(lies_packed).map(|item| item.len);
    Some(InstallBegun {
        fetched: done.values().map(|(packed, _)| packed).chain(&packed.collect::<Vec<_>>()).sum(),
        files: done.values().map(|(_, files)| files).sum(),
    })
}

/// Asks the server what installing the game takes.
pub fn install_need(job: &Job, host: &dyn Host) -> Result<InstallNeed, Reason> {
    let install = job.server.install(&|| host.stop())?;
    let version = version_of(&install)?;
    let later = Later::ask(job.server, version, host)?;
    let files: u64 = install.files.iter().map(|file| file.size.next_multiple_of(CLUSTER)).sum();
    let packed: u64 = install.blocks.iter().map(|block| block.packed).sum();
    Ok(InstallNeed {
        download: packed + later.download,
        room: files + later.room.max(largest(&install.blocks)) + MARGIN,
        version,
    })
}

/// Installs the whole game into `dir` and patches it to the newest version. Folders above
/// `dir` that are missing are made.
///
/// Where it was paused, was cut off or has failed, asking for the same again goes on from
/// there. With everything in place and only the patches missing, `dir` is the folder of a
/// whole client already, and [`crate::patch`] does the rest as well. An install that is not
/// to be finished is removed by [`crate::delete`].
pub fn install(job: &Job, dir: &Path, host: &dyn Host) -> Run {
    let (hands, meter) = (Hands::new(host), Meter::new(host));
    let stop = || host.stop();
    let mut begun = false;
    let client = match put_in_place(job, dir, &hands, &meter, &stop, &mut begun) {
        Ok(client) => client,
        Err(reason) => {
            let end = match &reason {
                Reason::Stopped => End::Paused,
                _ if begun => End::Failed(reason.clone()),
                _ => End::Refused(reason.clone()),
            };
            let folder = if begun { FolderState::HalfChanged } else { FolderState::Unchanged };
            let outcome = ClientOutcome { slot: Slot::Main, result: Err(reason), folder, notes: Vec::new() };
            return Run { end, target: None, clients: vec![outcome] };
        }
    };
    // Those that are linked to a folder that was here before are fitted to this one by the
    // next patch. They say by themselves that they need it.
    let others = job.clients.iter().filter(|other| other.slot != Slot::Main).cloned();
    let clients: Vec<Client> = [client].into_iter().chain(others).collect();
    let job = Job { clients: &clients, ..*job };
    let mut patching = Patching::new(&job, vec![Slot::Main], Until::Applied, Work::Patch, &hands, &meter, &stop);
    patching.go();
    patching.end()
}

/// Puts every file of the full install in place, and says which client that has made.
fn put_in_place(
    job: &Job,
    dir: &Path,
    hands: &Hands,
    meter: &Meter,
    stop: Stop,
    begun: &mut bool,
) -> Result<Client, Reason> {
    let judged = judge(dir, Slot::Main, job.clients);
    if judged.refused.is_none() && matches!(judged.found, Found::Client { .. }) {
        return Ok(Client::new(Slot::Main, &judged.dir));
    }
    let (dir, _) = free_ground(judged, Slot::Main, false)?;
    meter.stage(Stage::Plan, 0, 0, 0.01);
    for _ in 0..REPLANS {
        let install = job.server.install(stop)?;
        let version = version_of(&install)?;
        let installing = Installing {
            job,
            dir: &dir,
            ours: Ours::of(&dir),
            install: &install,
            version,
            print: print_of(&install),
            later: Later::ask(job.server, version, hands.host)?.room,
            hands,
            meter,
            stop,
        };
        match installing.go(begun) {
            Ok(()) => return Ok(Client::new(Slot::Main, &dir)),
            Err(Halt::Changed) => {}
            Err(Halt::Failed(reason)) => return Err(reason),
        }
    }
    Err(Reason::NotReady)
}

fn version_of(install: &Install) -> Result<Version, Reason> {
    let unknown = || ServerError::UnknownForm { version: None, detail: "the full install has no version".to_owned() };
    install.version().ok_or_else(|| unknown().into())
}

fn largest<'a>(blocks: impl IntoIterator<Item = &'a Block>) -> u64 {
    blocks.into_iter().map(|block| block.packed).max().unwrap_or(0)
}

fn is_mark(file: &Packed) -> bool {
    file.path.key() == fold(MARK)
}

/// A number that tells this install from any other: from what is in it, and where.
fn print_of(install: &Install) -> u64 {
    let mut bytes = Vec::new();
    for block in &install.blocks {
        [block.at, block.packed, block.size, block.files.end as u64].iter().for_each(|n| bytes.extend(n.to_le_bytes()));
    }
    for file in &install.files {
        bytes.extend(file.path.as_str().as_bytes());
        [file.size, u64::from(file.crc)].iter().for_each(|n| bytes.extend(n.to_le_bytes()));
    }
    text::digest(&bytes)
}

/// What the patches take that came after the install.
struct Later {
    download: u64,
    room: u64,
}

impl Later {
    /// Where it cannot be found out right now, nothing is counted. What is wrong is told once
    /// the game is installed and to be patched.
    fn ask(server: &Server, version: Version, host: &dyn Host) -> Result<Later, Reason> {
        let stop: Stop = &|| host.stop();
        let ask = || {
            let mut catalog = Catalog::open(server, host, false)?;
            let versions = catalog.after(version, stop)?;
            catalog.load(&versions, stop)?;
            Ok(catalog.newest(&versions))
        };
        let files = match ask() {
            Err(Reason::Stopped) => return Err(Reason::Stopped),
            files => files.unwrap_or_default(),
        };
        Ok(Later {
            download: files.iter().map(|file| file.packed).sum(),
            room: files.iter().map(|file| file.size.next_multiple_of(CLUSTER)).sum(),
        })
    }
}

/// The game on its way into a folder.
struct Installing<'a> {
    job: &'a Job<'a>,
    dir: &'a Path,
    ours: Ours,
    install: &'a Install,
    version: Version,
    print: u64,
    /// The room that the patches after it take.
    later: u64,
    hands: &'a Hands<'a>,
    meter: &'a Meter<'a>,
    stop: Stop<'a>,
}

impl Installing<'_> {
    fn go(&self, begun: &mut bool) -> Result<(), Halt> {
        let (dir, hands) = (self.dir, self.hands);
        let too_long = |path: &GamePath| len(dir) + 1 + path.as_str().encode_utf16().count() > LONGEST;
        let mut paths = self.install.files.iter().map(|file| &file.path).chain(&self.install.folders);
        if let Some(path) = paths.find(|path| too_long(path)) {
            return Err(Reason::PathTooLong { path: path.under(dir) }.into());
        }
        self.is_at_rest()?;
        let is_new = !is_install(dir);
        if is_new {
            // Whether there is room is known before the first folder is made.
            self.most_at_once(&BTreeSet::new())?;
            hands.folders(dir).map_err(|e| no_rights("making the folder", &e))?;
        }
        let _lock = self.ours.lock(Slot::Main, hands)?;
        if is_new {
            let root = Id::of(dir).map_err(|e| Reason::disk("looking at the folder", &e))?;
            let marker = Marker { own: true, ..Marker::new(Kind::Main, Made::Making, root) };
            marker.write(&self.ours, hands).map_err(|e| reason_of(dir, "writing down that it is begun", &e))?;
        }
        *begun = true;
        self.make_folders()?;

        let mut done = self.done_before(is_new)?;
        let mut tries = 0;
        while done.len() < self.install.blocks.len() {
            if tries == TRIES {
                return Err(Reason::Incomplete { paths: self.lacking() }.into());
            }
            tries += 1;
            self.fill(&done, self.most_at_once(&done)?)?;
            // Something may take a file away right after it was written, a virus scanner for one.
            done = self.in_place(&|_| true)?;
        }
        Ok(self.finish()?)
    }

    /// Nothing runs from the folder. Whoever starts the official launcher in it, half of the
    /// game there, would have it change what is being written.
    fn is_at_rest(&self) -> Result<(), Reason> {
        let used = runs_in(self.dir, self.job.clients, self.hands.host);
        // A program that hides where it runs from is hardly one that was just unpacked here.
        let used = used.filter(|used| !used.clients.is_empty() || !used.others.is_empty());
        used.map_or(Ok(()), |used| Err(Reason::InUse(InUse { unknown: false, ..used })))
    }

    fn make_folders(&self) -> Result<(), Reason> {
        // In the order of their names each comes after the one it is in.
        let mut folders: BTreeMap<String, GamePath> = BTreeMap::new();
        let above = self.install.files.iter().map(|file| &file.path).chain(&self.install.folders);
        for folder in above.flat_map(GamePath::folders).chain(self.install.folders.iter().cloned()) {
            folders.entry(folder.key()).or_insert(folder);
        }
        folders.into_values().try_for_each(|folder| {
            self.hands.folder(&folder.under(self.dir)).map_err(|e| match e.kind() {
                io::ErrorKind::AlreadyExists => Reason::InTheWay { path: folder.clone() },
                _ => reason_of(self.dir, &format!("making {folder}"), &e),
            })
        })
    }

    // --- What is there already ---

    fn is_there(&self, file: &Packed) -> bool {
        disk::look(&file.path.under(self.dir))
            .is_ok_and(|item| item.is_some_and(|item| item.thing == Thing::File && item.len == file.size))
    }

    /// The files of a block, but for the mark: that one is written last of all.
    fn files_of(&self, number: usize) -> impl Iterator<Item = &Packed> {
        self.install.files[self.install.blocks[number].files.clone()].iter().filter(|file| !is_mark(file))
    }

    /// How much of a block lies on the drive packed.
    fn packed_there(&self, number: usize) -> u64 {
        disk::look(&self.ours.block(number)).ok().flatten().map_or(0, |item| item.len)
    }

    /// The numbers of the blocks for which `is_done` says yes.
    fn blocks(&self, is_done: impl Fn(usize) -> Result<bool, Reason> + Sync) -> Result<BTreeSet<usize>, Reason> {
        let numbers: Vec<usize> = (0..self.install.blocks.len()).collect();
        let done = pool::map(&numbers, pool::threads(), |number| is_done(*number))?;
        Ok(numbers.into_iter().zip(done).filter(|(_, done)| *done).map(|(number, _)| number).collect())
    }

    /// The blocks among those that `counts` names whose files are all there, going by their
    /// lengths.
    fn in_place(&self, counts: &(dyn Fn(usize) -> bool + Sync)) -> Result<BTreeSet<usize>, Reason> {
        self.blocks(|number| Ok(counts(number) && self.files_of(number).all(|file| self.is_there(file))))
    }

    /// The blocks that an earlier run has put in place. There was none where the folder `is_new`.
    fn done_before(&self, is_new: bool) -> Result<BTreeSet<usize>, Reason> {
        let written = text::read_page(&self.ours.install(), INSTALL).and_then(parse);
        let done = match written {
            Read::Newer => return Err(Reason::NewerApp),
            // They were checked, and on the disk, before that was written down.
            Read::Whole(written) if written.print == self.print => {
                return self.in_place(&|number| written.done.contains_key(&number));
            }
            // It was begun with another install, or it is not known any more what was done. Files
            // that are what they should be all the same are not fetched.
            _ => {
                self.clear_work()?;
                if is_new { BTreeSet::new() } else { self.hold_against()? }
            }
        };
        self.write_down(&done)?;
        Ok(done)
    }

    /// The blocks whose files are all there, going by what is in them.
    fn hold_against(&self) -> Result<BTreeSet<usize>, Reason> {
        let (blocks, stop) = (&self.install.blocks, self.stop);
        let count = blocks.iter().map(|block| block.files.len() as u32).sum();
        self.meter.stage(Stage::Resume, blocks.iter().map(|block| block.size).sum(), count, 0.1);
        self.blocks(|number| {
            for file in self.files_of(number) {
                if stop() {
                    return Err(Reason::Stopped);
                }
                // One that cannot be read is as good as none.
                if !holds(&file.path.under(self.dir), file.size, file.crc).unwrap_or(false) {
                    return Ok(false);
                }
                self.meter.add(file.size, 1);
            }
            Ok(true)
        })
    }

    fn write_down(&self, done: &BTreeSet<usize>) -> Result<(), Reason> {
        let line = |number: &usize| {
            let block = &self.install.blocks[*number];
            vec!["block".to_owned(), number.to_string(), block.packed.to_string(), block.files.len().to_string()]
        };
        let head = vec!["of".to_owned(), format!("{:016x}", self.print)];
        let lines: Vec<Vec<String>> = [head].into_iter().chain(done.iter().map(line)).collect();
        let write = || {
            self.hands.folder(&self.ours.work())?;
            self.hands.write(&self.ours.install(), &text::page(INSTALL, lines.iter().map(Vec::as_slice)))
        };
        write().map_err(|e| reason_of(self.dir, "writing down what is in place", &e))
    }

    fn clear_work(&self) -> Result<(), Reason> {
        self.hands.clear(&self.ours.work()).map_err(|(path, e)| match disk::is_in_use(&e) {
            true => Reason::Leftover { path },
            false => Reason::disk("removing files of the app's own", &e),
        })
    }

    fn lacking(&self) -> Vec<GamePath> {
        let files = (0..self.install.blocks.len()).flat_map(|number| self.files_of(number));
        files.filter(|file| !self.is_there(file)).map(|file| file.path.clone()).collect()
    }

    /// How many blocks may lie on the drive packed at a time. Fails where there is not even
    /// room for one, beside all the files that are not in place yet.
    fn most_at_once(&self, done: &BTreeSet<usize>) -> Result<usize, Reason> {
        let volume = Volume::of(self.dir).map_err(|e| Reason::disk("asking about the drive", &e))?;
        let open: Vec<usize> = (0..self.install.blocks.len()).filter(|number| !done.contains(number)).collect();
        // Files that are written again give the room back that they take up now.
        let files = pool::map(&open, pool::threads(), |number| {
            let lacking = self.files_of(*number).filter(|file| !self.is_there(file));
            Ok::<u64, Reason>(lacking.map(|file| volume.room_for(file.size)).sum())
        })?;
        let block = largest(open.iter().map(|number| &self.install.blocks[*number]));
        // So does what was fetched before.
        let packed: u64 = open.iter().map(|number| self.packed_there(*number)).sum();
        let mark = volume.room_for(self.version.mark().len() as u64);
        let needed = files.iter().sum::<u64>() + mark + block.max(self.later).saturating_sub(packed) + MARGIN;
        let free = self.hands.host.room(self.dir, volume.free);
        if needed > free {
            return Err(Reason::NotEnoughSpace { drive: volume.root, needed, free });
        }
        let more = (free - needed) / block.max(1);
        Ok(1 + more.min(unpackers() as u64) as usize)
    }

    // --- Fetching and unpacking ---

    /// Puts the files of all blocks in place that are not among `done`, with up to `most` of
    /// them on the drive packed at a time.
    fn fill(&self, done: &BTreeSet<usize>, most: usize) -> Result<(), Halt> {
        let blocks = &self.install.blocks;
        let (mut to_fetch, mut to_unpack) = (VecDeque::new(), VecDeque::new());
        let (mut bytes, mut files) = (0, 0);
        for (number, block) in blocks.iter().enumerate() {
            let is_done = done.contains(&number);
            let mut there = self.packed_there(number);
            if is_done || there > block.packed {
                let removed = self.hands.remove_file(&self.ours.block(number));
                removed.map_err(|e| Reason::disk("removing a block that is of no use", &e))?;
                there = 0;
            }
            if is_done {
                (bytes, files) = (bytes + block.packed, files + block.files.len() as u32);
                continue;
            }
            bytes += there;
            if there == block.packed {
                to_unpack.push_back(number);
            } else if there > 0 {
                // What was begun comes first.
                to_fetch.push_front(number);
            } else {
                to_fetch.push_back(number);
            }
        }
        let count = blocks.iter().map(|block| block.files.len() as u32).sum();
        self.meter.stage(Stage::Unpack, blocks.iter().map(|block| block.packed).sum(), count, 0.95);
        self.meter.add(bytes, files);

        let queue = Queue {
            on_drive: to_unpack.len(),
            left: to_fetch.len() + to_unpack.len(),
            to_fetch,
            to_unpack,
            done: done.clone(),
            damaged: HashMap::new(),
            failed: None,
        };
        let line =
            Line { at: self, most, queue: Mutex::new(queue), news: Condvar::new(), over: AtomicBool::new(false) };
        std::thread::scope(|scope| {
            // Windows may refuse to start one of them. The others are not to wait for it.
            let _worker = Worker(&line);
            scope.spawn(|| line.fetch_all());
            for _ in 0..unpackers() {
                scope.spawn(|| line.unpack_all());
            }
        });
        let queue = line.queue.into_inner().unwrap_or_else(|poisoned| poisoned.into_inner());
        queue.failed.map_or(Ok(()), Err)
    }

    /// Makes the folder one of a whole client.
    fn finish(&self) -> Result<(), Reason> {
        let (dir, hands) = (self.dir, self.hands);
        let failed = |e: &io::Error| reason_of(dir, "finishing the install", e);
        // Files without contents are in no block.
        for file in self.install.files.iter().filter(|file| file.size == 0 && !self.is_there(file)) {
            let to = file.path.under(dir);
            let made = hands.remove_file(&to).and_then(|()| hands.create(&to)?.hand_over());
            made.map_err(|e| failed(&e))?;
        }
        self.is_at_rest()?;
        write_mark(dir, self.version, hands).map_err(|e| failed(&e))?;
        self.clear_work()?;
        hands.remove_file(&self.ours.marker()).map_err(|e| failed(&e))
    }
}

/// How many threads unpack.
fn unpackers() -> usize {
    let threads = std::thread::available_parallelism().map_or(2, |count| count.get());
    (threads / 2).clamp(1, UNPACKERS)
}

const INSTALL: &str = "install";

/// Which install a folder was begun with, and what of it is in place: by the number of each
/// block how long it was packed, and how many files it has.
struct Written {
    print: u64,
    done: BTreeMap<usize, (u64, u32)>,
}

fn parse(lines: text::Lines) -> Option<Written> {
    let mut lines = lines.iter().map(|line| line.iter().map(String::as_str).collect::<Vec<_>>());
    let ["of", print] = lines.next()?[..] else { return None };
    let print = u64::from_str_radix(print, 16).ok()?;
    let block = |line: Vec<&str>| {
        let ["block", number, packed, files] = line[..] else { return None };
        Some((number.parse().ok()?, (packed.parse().ok()?, files.parse().ok()?)))
    };
    Some(Written { print, done: lines.map(block).collect::<Option<_>>()? })
}

/// The blocks on their way from the server to where their files belong.
struct Line<'a> {
    at: &'a Installing<'a>,
    most: usize,
    queue: Mutex<Queue>,
    news: Condvar,
    /// Something has failed, and nothing more is to be done.
    over: AtomicBool,
}

struct Queue {
    to_fetch: VecDeque<usize>,
    to_unpack: VecDeque<usize>,
    /// How many are being fetched, wait to be unpacked, or are at that.
    on_drive: usize,
    /// How many are not in place yet.
    left: usize,
    done: BTreeSet<usize>,
    /// How often one has come damaged.
    damaged: HashMap<usize, u32>,
    failed: Option<Halt>,
}

/// Why a piece of a file was not taken.
enum Put {
    Stopped,
    Damaged,
    Disk(usize, io::Error),
}

/// Has the others stop where one of the threads ends in a way that nobody has thought of. They
/// would wait for it for ever.
struct Worker<'a>(&'a Line<'a>);

impl Drop for Worker<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.fail(Reason::Internal("a thread of the install has ended".to_owned()).into());
        }
    }
}

impl Line<'_> {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Changes the queue, and has everyone look at it who waits for something.
    fn tell(&self, change: impl FnOnce(&mut Queue)) {
        change(&mut self.queue());
        self.news.notify_all();
    }

    fn fail(&self, halt: Halt) {
        // The first failure is why the others have ended.
        self.tell(|queue| {
            queue.failed.get_or_insert(halt);
        });
        self.over.store(true, Ordering::Relaxed);
    }

    fn is_over(&self) -> bool {
        self.over.load(Ordering::Relaxed) || (self.at.stop)()
    }

    /// Waits until `take` finds something to do. `None` says that there is nothing more.
    fn next(&self, take: impl Fn(&mut Queue) -> Option<usize>) -> Option<usize> {
        let mut queue = self.queue();
        loop {
            if (self.at.stop)() {
                queue.failed.get_or_insert(Reason::Stopped.into());
            }
            if queue.failed.is_some() || queue.left == 0 {
                self.news.notify_all();
                return None;
            }
            if let Some(number) = take(&mut queue) {
                return Some(number);
            }
            queue = self.news.wait_timeout(queue, LOOK).unwrap_or_else(|poisoned| poisoned.into_inner()).0;
        }
    }

    fn fetch_all(&self) {
        let _worker = Worker(self);
        let mut reader = self.at.job.server.reader(&self.at.install.file);
        let take = |queue: &mut Queue| {
            let number = queue.to_fetch.pop_front_if(|_| queue.on_drive < self.most)?;
            queue.on_drive += 1;
            Some(number)
        };
        while let Some(number) = self.next(take) {
            match self.fetch(&mut reader, number) {
                Ok(()) => self.tell(|queue| queue.to_unpack.push_back(number)),
                Err(halt) => return self.fail(halt),
            }
        }
    }

    /// Fetches what is still missing of a block.
    fn fetch(&self, reader: &mut Reader, number: usize) -> Result<(), Halt> {
        let (at, block) = (self.at, &self.at.install.blocks[number]);
        let writing = |e: &io::Error| reason_of(at.dir, "writing what was fetched", e);
        let mut file = when_free(|| at.hands.append(&at.ours.block(number))).map_err(|e| writing(&e))?;
        let mut failed = None;
        let from = block.at + at.packed_there(number);
        let read = reader.read(from, block.at + block.packed, &|| self.is_over(), &mut |bytes| {
            at.meter.add(bytes.len() as u64, 0);
            file.write(bytes).map_err(|e| {
                failed = Some(e);
                // Only to have it read no further.
                ServerError::Stopped
            })
        });
        match (failed, read) {
            (Some(e), _) => Err(writing(&e).into()),
            (None, Ok(())) => Ok(()),
            (None, Err(ServerError::Changed | ServerError::NotThere)) => Err(Halt::Changed),
            (None, Err(e)) => Err(Reason::from(e).into()),
        }
    }

    fn unpack_all(&self) {
        let _worker = Worker(self);
        while let Some(number) = self.next(|queue| queue.to_unpack.pop_front()) {
            let unpacked = self.unpack(number).and_then(|wrong| match wrong {
                None => Ok(self.is_in_place(number)?),
                Some(wrong) => self.is_damaged(number, wrong),
            });
            if let Err(halt) = unpacked {
                return self.fail(halt);
            }
        }
    }

    /// Unpacks a block. Answers which of its files did not come out as it should, if one did
    /// not.
    fn unpack(&self, number: usize) -> Result<Option<usize>, Halt> {
        let at = self.at;
        let reading = |e: &io::Error| Reason::disk("reading what was fetched", e);
        let mut packed: File = disk::open_shared(&at.ours.block(number)).map_err(|e| reading(&e))?;
        let mut unpacking = Unpacking::new(at.install, &at.install.blocks[number]);
        let (mut file, mut buffer) = (None, vec![0; 256 << 10]);
        loop {
            let len = packed.read(&mut buffer).map_err(|e| reading(&e))?;
            if len == 0 {
                return Ok((!unpacking.is_done()).then(|| unpacking.at()));
            }
            match unpacking.feed(&buffer[..len], &mut |piece| self.put(piece, &mut file)) {
                Ok(()) => {}
                Err(Stuck::Damaged | Stuck::Taker(Put::Damaged)) => return Ok(Some(unpacking.at())),
                Err(Stuck::Taker(Put::Stopped)) => return Err(Reason::Stopped.into()),
                Err(Stuck::Taker(Put::Disk(place, e))) => {
                    let what = format!("writing {}", at.install.files[place].path);
                    return Err(reason_of(at.dir, &what, &e).into());
                }
            }
        }
    }

    /// Writes the next bytes of a file to where it belongs, or closes it.
    fn put<'b>(&'b self, piece: Piece, file: &mut Option<NewFile<'b>>) -> Result<(), Put> {
        if self.is_over() {
            return Err(Put::Stopped);
        }
        let (at, hands) = (self.at, self.at.hands);
        let (Piece::Bytes(place, _) | Piece::End(place, _)) = piece;
        let packed = &at.install.files[place];
        let mut write = || match piece {
            _ if is_mark(packed) => Ok(()),
            Piece::Bytes(_, bytes) => {
                if file.is_none() {
                    let to = packed.path.under(at.dir);
                    hands.remove_file(&to)?;
                    *file = Some(when_free(|| hands.create(&to))?);
                }
                file.as_mut().map_or(Ok(()), |file| file.write(bytes))
            }
            Piece::End(..) => {
                let Some(file) = file.take() else { return Ok(()) };
                file.date(packed.modified.and_then(time_of));
                file.hand_over()
            }
        };
        write().map_err(|e| Put::Disk(place, e))?;
        match piece {
            Piece::End(_, false) => return Err(Put::Damaged),
            Piece::End(_, true) => at.meter.add(0, 1),
            Piece::Bytes(..) => {}
        }
        Ok(())
    }

    /// All files of a block were written.
    fn is_in_place(&self, number: usize) -> Result<(), Reason> {
        {
            // Writing this down has the disk write down all that was handed to it before.
            let mut queue = self.queue();
            queue.done.insert(number);
            self.at.write_down(&queue.done)?;
        }
        self.remove(number)?;
        self.tell(|queue| (queue.on_drive, queue.left) = (queue.on_drive - 1, queue.left - 1));
        Ok(())
    }

    /// A block is not what the list says, for the file `wrong` of it. It is fetched again.
    fn is_damaged(&self, number: usize, wrong: usize) -> Result<(), Halt> {
        self.remove(number)?;
        let times = {
            let mut queue = self.queue();
            let times = queue.damaged.entry(number).or_insert(0);
            *times += 1;
            *times
        };
        if times == TRIES {
            let is_same = self.at.job.server.is_same(&self.at.install.file, self.at.stop).map_err(Reason::from)?;
            let path = self.at.install.files[wrong].path.clone();
            return Err(if is_same { Reason::DamagedPatch { path }.into() } else { Halt::Changed });
        }
        self.tell(|queue| {
            queue.on_drive -= 1;
            queue.to_fetch.push_front(number);
        });
        Ok(())
    }

    fn remove(&self, number: usize) -> Result<(), Reason> {
        let removed = when_free(|| self.at.hands.remove_file(&self.at.ours.block(number)));
        removed.map_err(|e| Reason::disk("removing a block that was unpacked", &e))
    }
}
