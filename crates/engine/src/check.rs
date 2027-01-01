//! Holding the files of clients against what the server has for their versions.
//!
//! What is found is only told. A file that differs from the server's is not called broken:
//! the makers of the game were seen to hand out a fix by other ways than a patch.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Read as _};
use std::path::Path;
use std::sync::Arc;

use gmc_game::{GamePath, Install, Stop, Version, fold};

use crate::apply::Site;
use crate::basis::{Bases, Basis, Due, is_nobodys};
use crate::catalog::Catalog;
use crate::client::{Client, Kind, Slot};
use crate::disk::{self, ACCESS_DENIED, Thing};
use crate::folder::{self, Sight, is_run_time, version_in};
use crate::hands::{Hands, when_free};
use crate::host::{Host, Stage};
use crate::make::lock_if_allowed;
use crate::meter::Meter;
use crate::mixed;
use crate::ours::FOLDER;
use crate::pool;
use crate::reason::{Broken, Reason};
use crate::repair::make_way;
use crate::run::{End, Job};
use crate::settle::{self, main_dir, settle_held};
use crate::usage::Usage;

#[cfg(test)]
mod tests;

/// What a check has found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    /// [`End::Done`] says that every client was gone through, and nothing of what was found.
    pub end: End,
    /// Those that were gone through, and those that could not be.
    pub clients: Vec<ClientCheck>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientCheck {
    pub slot: Slot,
    pub version: Option<Version>,
    /// How many files are what they should be. Settings, and other files that change while
    /// the game is played, count as that wherever they are there.
    pub good: u32,
    /// In the order of their paths.
    pub damaged: Vec<Damage>,
    /// How many files there is nothing to hold against.
    pub unknown: u32,
    /// How many files could not be read, most often because another program holds them. They may
    /// be damaged or not.
    pub unread: u32,
    /// Why the client could not be checked.
    pub failed: Option<Reason>,
}

/// A file that is not what the server has for the client's version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Damage {
    pub path: GamePath,
    pub what: Differs,
    pub mend: Mend,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Differs {
    Missing,
    Size,
    Contents,
}

/// What it takes to mend a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mend {
    /// It is fetched by itself: so many bytes. None where another client has it.
    Alone { bytes: u64 },
    /// It is only in the full install, packed together with others: up to so many bytes have
    /// to be fetched to get at it. Files that have `block` in common are fetched together.
    Block { block: u32, bytes: u64 },
}

/// Holds the files of the clients against what the server has for their versions.
///
/// Every file of a client is read, but for those that the linked ones have from the main one.
/// Nothing is changed, with one exception: a folder that something else has changed after a
/// patch was cut off in it, and that turns out to be whole, is usable again after this.
pub fn check(job: &Job, targets: &[Slot], host: &dyn Host) -> Checked {
    let (hands, meter) = (Hands::new(host), Meter::new(host));
    let stop: Stop = &|| host.stop();
    let mut slots = targets.to_vec();
    slots.sort_unstable();
    slots.dedup();

    let mut seen: Vec<Seen> = Vec::new();
    let mut end = End::Done;
    let begun = begin(job, &hands, &meter).map(|(catalog, bases)| Checking {
        job,
        hands: &hands,
        meter: &meter,
        stop,
        catalog,
        bases,
    });
    match begun {
        Err(Reason::Stopped) => end = End::Paused,
        Err(reason) => end = End::Refused(reason),
        Ok(mut checking) => {
            for (done, slot) in slots.iter().enumerate() {
                let share = 1.0 / (slots.len() - done) as f64;
                match checking.go_through(*slot, share) {
                    Some(one) => seen.push(one),
                    None => {
                        end = End::Paused;
                        break;
                    }
                }
            }
        }
    }
    find_copies(&mut seen);
    let is_any_done = seen.iter().any(|one| one.check.failed.is_none());
    if end == End::Done {
        match seen.iter().find_map(|one| one.check.failed.clone()) {
            None => meter.end(),
            Some(reason) if is_any_done => end = End::Failed(reason),
            Some(reason) => end = End::Refused(reason),
        }
    }
    Checked { end, clients: seen.into_iter().map(|one| one.check).collect() }
}

/// Asks the server what it has.
fn begin<'a>(job: &Job<'a>, hands: &Hands, meter: &Meter) -> Result<(Catalog<'a>, Bases), Reason> {
    meter.stage(Stage::Plan, 0, 0, 0.02);
    let catalog = Catalog::open(job.server, hands.host, true)?;
    let bases = Bases::ask(job.server, &|| hands.host.stop())?;
    Ok((catalog, bases))
}

/// A client that was gone through.
struct Seen {
    check: ClientCheck,
    /// What its files should be. `None` where it was not gone through.
    basis: Option<Arc<Basis>>,
    /// The keys of the files that hold just that.
    right: HashSet<String>,
}

struct Checking<'a> {
    job: &'a Job<'a>,
    hands: &'a Hands<'a>,
    meter: &'a Meter<'a>,
    stop: Stop<'a>,
    catalog: Catalog<'a>,
    bases: Bases,
}

/// What reading a file has come to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Right,
    /// It is not what it should be, and nothing is wrong with that: an older launcher.
    Fine,
    Damaged(Differs),
    Unread,
}

impl Checking<'_> {
    /// Goes through a client. `None` where that was stopped.
    fn go_through(&mut self, slot: Slot, share: f64) -> Option<Seen> {
        let mut version = None;
        match self.look_at(slot, share, &mut version) {
            Ok(seen) => Some(seen),
            Err(Reason::Stopped) => None,
            Err(reason) => {
                let damaged = Vec::new();
                let check =
                    ClientCheck { slot, version, good: 0, damaged, unknown: 0, unread: 0, failed: Some(reason) };
                Some(Seen { check, basis: None, right: HashSet::new() })
            }
        }
    }

    fn look_at(&mut self, slot: Slot, share: f64, version: &mut Option<Version>) -> Result<Seen, Reason> {
        let (clients, hands) = (self.job.clients, self.hands);
        let client = settle::find(clients, slot)?;
        let lock = lock_if_allowed(client, hands)?;
        self.at_rest(slot)?;
        let is_mixed = match &lock {
            Some(_) => match settle_held(clients, client, self.job.records, hands) {
                Ok(_) => false,
                Err(Reason::ChangedOutside) => true,
                Err(reason) => return Err(reason),
            },
            None => false,
        };
        let main = main_dir(clients).filter(|_| slot != Slot::Main);
        let form = match folder::see(&client.dir, slot == Slot::Main, main.as_deref()) {
            Ok(Sight::Client(form)) => form,
            Ok(_) => {
                let missing = gmc_game::missing_in(&client.dir).unwrap_or(gmc_game::LAUNCHER);
                return Err(Reason::NotAClient { missing });
            }
            Err(e) => return Err(Reason::disk("reading the folder", &e)),
        };
        *version = form.version;
        if let Some(broken) = form.broken.filter(|broken| !can_be_checked(broken, is_mixed)) {
            return Err(Reason::Broken(broken));
        }
        let (now, latest) = (form.version.ok_or(Reason::VersionUnreadable)?, self.catalog.latest);
        if now > latest {
            return Err(Reason::NewerThanServer { version: now, latest });
        }
        let basis = self.bases.of(&mut self.catalog, now, self.stop)?;
        let (check, right) = self.hold_against(client, form.kind == Kind::Linked, now, &basis, share)?;

        // It takes minutes. Whatever was changed meanwhile would look like damage.
        self.at_rest(slot)?;
        if version_in(&client.dir)? != Some(now) {
            return Err(Reason::ChangedOutside);
        }
        if is_mixed && check.damaged.is_empty() && check.unread == 0 {
            let site = Site::new(&client.dir, hands).map_err(|e| Reason::disk("looking at the folder", &e))?;
            make_way(&site, None, &basis)?;
            mixed::unmark(&site.ours, hands)?;
        }
        Ok(Seen { check, basis: Some(basis), right })
    }

    fn at_rest(&self, slot: Slot) -> Result<(), Reason> {
        Usage::read(self.job.clients, self.hands.host).of(slot).map_or(Ok(()), |used| Err(Reason::InUse(used)))
    }

    /// Holds the files in the folder of a client against what they should be.
    fn hold_against(
        &self,
        client: &Client,
        is_linked: bool,
        version: Version,
        basis: &Basis,
        share: f64,
    ) -> Result<(ClientCheck, HashSet<String>), Reason> {
        let mut own = Own::of(&client.dir, self.stop)?;
        let (mut good, mut unread, mut count) = (0, 0, 0);
        let mut damaged: Vec<(&Due, Differs)> = Vec::new();
        let mut to_read: Vec<(&Due, GamePath, u64)> = Vec::new();
        for (key, due) in basis.files() {
            let found = match own.files.remove(key) {
                Some(found) => Some(found),
                // What the main client has is that one's to check.
                None if is_linked && own.is_behind_link(key) => continue,
                // Whoever made this client's folder has it keep a part of it elsewhere.
                None if own.is_behind_link(key) => match fs::metadata(due.file.path.under(&client.dir)) {
                    Ok(item) if item.is_file() => Some((due.file.path.clone(), item.len())),
                    Ok(_) => None,
                    Err(e) if disk::is_missing(&e) => None,
                    Err(_) => {
                        (count, unread) = (count + 1, unread + 1);
                        continue;
                    }
                },
                None => None,
            };
            if found.is_none() && due.can_lack {
                continue;
            }
            count += 1;
            match found {
                None => damaged.push((due, Differs::Missing)),
                Some(_) if !due.is_fixed() => good += 1,
                Some((_, len)) if basis.contents(due).all(|(size, _)| size != len) => {
                    damaged.push((due, Differs::Size));
                }
                Some((path, len)) => to_read.push((due, path, len)),
            }
        }
        let unknown = own.odd + own.files.len() as u32;

        // Files that are near each other on the disk were most often made one after the other.
        to_read.sort_unstable_by(|(_, a, _), (_, b, _)| a.cmp(b));
        let total = to_read.iter().map(|(_, _, len)| len).sum();
        self.meter.stage(Stage::Check(client.slot), total, count, share);
        self.meter.add(0, count - to_read.len() as u32);
        let read = pool::map(&to_read, pool::threads(), |(due, path, _)| {
            let verdict = match read_through(&path.under(&client.dir), self.stop, self.meter)? {
                Ok(found) if found == (due.file.size, due.file.crc) => Verdict::Right,
                Ok(found) if basis.contents(due).any(|known| known == found) => Verdict::Fine,
                Ok(_) => Verdict::Damaged(Differs::Contents),
                Err(e) if disk::is_missing(&e) => Verdict::Damaged(Differs::Missing),
                Err(e) if disk::is_in_use(&e) || disk::is_taken(&e) || e.raw_os_error() == Some(ACCESS_DENIED) => {
                    Verdict::Unread
                }
                // The disk cannot read it any more.
                Err(_) => Verdict::Damaged(Differs::Contents),
            };
            self.meter.add(0, 1);
            Ok::<_, Reason>(verdict)
        })?;
        let mut right = HashSet::new();
        for ((due, ..), verdict) in to_read.iter().zip(read) {
            match verdict {
                Verdict::Right => drop(right.insert(due.file.path.key())),
                Verdict::Fine => good += 1,
                Verdict::Damaged(what) => damaged.push((due, what)),
                Verdict::Unread => unread += 1,
            }
        }
        good += right.len() as u32;
        damaged.sort_unstable_by(|(a, _), (b, _)| a.file.path.cmp(&b.file.path));
        let install = self.bases.install.as_ref();
        let damaged = damaged.into_iter().map(|(due, what)| Damage {
            path: due.file.path.clone(),
            what,
            mend: mend_of(due, install),
        });
        let check = ClientCheck {
            slot: client.slot,
            version: Some(version),
            good,
            damaged: damaged.collect(),
            unknown,
            unread,
            failed: None,
        };
        Ok((check, right))
    }
}

/// Whether what is wrong with a folder can be found out by going through its files, or has
/// nothing to do with them.
pub fn can_be_checked(broken: &Broken, is_mixed: bool) -> bool {
    match broken {
        Broken::ChangedOutside | Broken::CutOff => is_mixed,
        Broken::Missing { .. } | Broken::LinkInside { .. } => true,
        _ => false,
    }
}

/// Whether a file that a cut off patch has moved aside is to be kept: it holds something of the
/// user's, or nobody can say what should be in its place.
pub fn can_only_be_kept(basis: &Basis, path: &GamePath) -> bool {
    basis.get(path).is_none_or(|due| !due.is_fixed()) && !is_nobodys(path)
}

fn mend_of(due: &Due, install: Option<&Install>) -> Mend {
    match due.block.and_then(|number| Some((number, install?.blocks.get(number as usize)?))) {
        Some((number, block)) => Mend::Block { block: number, bytes: block.packed },
        None => Mend::Alone { bytes: due.file.packed },
    }
}

/// Files that another client has as they should be need not be fetched.
fn find_copies(seen: &mut [Seen]) {
    let has = |other: &Seen, due: &Due| {
        let is_same = |known: &Due| (known.file.size, known.file.crc) == (due.file.size, due.file.crc);
        other.right.contains(&due.file.path.key())
            && other.basis.as_ref().and_then(|basis| basis.get(&due.file.path)).is_some_and(is_same)
    };
    for at in 0..seen.len() {
        let Some(basis) = seen[at].basis.clone() else { continue };
        let copied: Vec<usize> = seen[at]
            .check
            .damaged
            .iter()
            .enumerate()
            .filter(|(_, damage)| basis.get(&damage.path).is_some_and(|due| seen.iter().any(|other| has(other, due))))
            .map(|(number, _)| number)
            .collect();
        for number in copied {
            seen[at].check.damaged[number].mend = Mend::Alone { bytes: 0 };
        }
    }
}

/// The length and the CRC-32 of a file. Fails only where it is to stop; what is wrong with the
/// file is inside.
fn read_through(path: &Path, stop: Stop, meter: &Meter) -> Result<io::Result<(u64, u32)>, Reason> {
    let read = || -> io::Result<Option<(u64, u32)>> {
        let mut file = when_free(|| disk::open_shared(path))?;
        let len = file.metadata()?.len();
        let (mut size, mut hasher) = (0, crc32fast::Hasher::new());
        let mut buffer = vec![0; len.clamp(1, 256 << 10) as usize];
        loop {
            if stop() {
                return Ok(None);
            }
            let read = file.read(&mut buffer)?;
            if read == 0 {
                return Ok(Some((size, hasher.finalize())));
            }
            hasher.update(&buffer[..read]);
            size += read as u64;
            meter.add(read as u64, 0);
        }
    };
    read().transpose().ok_or(Reason::Stopped)
}

/// The files in a client's folder that are its own.
#[derive(Default)]
struct Own {
    /// By the keys of their paths: their paths as the folder has them, and their lengths.
    files: HashMap<String, (GamePath, u64)>,
    /// The keys of the links that were come by. What is behind them is not gone into.
    links: Vec<String>,
    /// How many things there are that are neither file, folder nor link.
    odd: u32,
}

impl Own {
    fn of(dir: &Path, stop: Stop) -> Result<Own, Reason> {
        let mut own = Own::default();
        own.go_in(dir, None, stop)?;
        Ok(own)
    }

    fn go_in(&mut self, dir: &Path, at: Option<&GamePath>, stop: Stop) -> Result<(), Reason> {
        if stop() {
            return Err(Reason::Stopped);
        }
        let folder = at.map_or_else(|| dir.to_path_buf(), |at| at.under(dir));
        for item in disk::list(&folder).map_err(|e| Reason::disk("listing the folder", &e))? {
            let name = item.name.to_string_lossy();
            if at.is_none() && (is_run_time(&name) || fold(&name) == fold(FOLDER)) {
                continue;
            }
            // What has a name that no path of the game can have is none of the game's.
            let Ok(path) = at.map_or_else(|| GamePath::new(&name), |at| at.join(&name)) else { continue };
            match item.thing {
                Thing::File if is_nobodys(&path) => {}
                Thing::File => drop(self.files.insert(path.key(), (path, item.len))),
                Thing::Folder => self.go_in(dir, Some(&path), stop)?,
                Thing::Junction | Thing::Symlink { .. } => self.links.push(path.key()),
                Thing::Other(_) => self.odd += 1,
            }
        }
        Ok(())
    }

    fn is_behind_link(&self, key: &str) -> bool {
        self.links
            .iter()
            .any(|link| key.strip_prefix(link.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with('/')))
    }
}
