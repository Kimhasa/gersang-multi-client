//! Fetching files out of bundles.
//!
//! Several lines to the server are open at once. One alone leaves a part of a fast connection
//! unused, and is held up by every packet that gets lost on a poor one. Each of them takes the
//! next files that no other has taken. What comes in is unpacked, checked and written at once,
//! and nothing of a bundle is kept but the files. One that is not what the bundle's directory
//! says it is does not stay. One that was being written when the app was ended is told by its
//! length, or by what is in it: everything that waits from an earlier run is read before it is
//! used.

use std::collections::VecDeque;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use flate2::{Decompress, FlushDecompress, Status};
use gmc_game::{Bundle, Entry, GamePath, Method, Reader, Server, ServerError, Stop, Version};

use crate::hands::{Hands, NewFile};

/// How many lines are open at once, and how many bytes of a bundle one of them takes on at a
/// time. With less than that a line would wait for answers more often, and with more the last
/// of them would be left at work alone for longer.
const LINES: usize = 4;
const SHARE: u64 = 4 << 20;
/// Files that are not wanted and take up less than this are let come in with the rest. It
/// takes less time than another request does.
const PASSED_OVER: u64 = 1 << 20;
/// How often a file that comes damaged is fetched in all.
const TRIES: u32 = 3;
/// How many threads date the files that are written and hand them to the disk, and how many
/// files may wait for them.
const FINISHERS: usize = 4;
const UNFINISHED: usize = 64;

/// A file that is to be fetched. One that is ordered for several places comes in once, and is
/// written to all of them on the way.
#[derive(Debug, Clone)]
pub struct Order<'a> {
    pub bundle: &'a Bundle,
    pub entry: &'a Entry,
    /// Where it is put. There is nothing yet.
    pub to: PathBuf,
}

impl Order<'_> {
    fn is_for_same(&self, other: &Order) -> bool {
        (self.bundle.version, self.entry.at) == (other.bundle.version, other.entry.at)
    }
}

/// Something that was got done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Got {
    /// So many bytes of files that were ordered have come in. They count once, for however many
    /// places they are.
    Bytes(u64),
    /// This order is carried out.
    File(usize),
}

/// Why not all orders were carried out. Those that were stay so.
#[derive(Debug)]
pub enum Failure {
    Server(ServerError),
    /// A bundle is not the one it was.
    Changed,
    /// This file of the bundle of this version comes damaged however often it is fetched.
    Damaged(Version, GamePath),
    /// The disk that this order goes to has failed or is full.
    Disk(usize, io::Error),
}

/// Fetches files, about in the order they lie on the server.
pub fn fetch(
    server: &Server,
    orders: &[Order],
    hands: &Hands,
    stop: Stop,
    got: &(dyn Fn(Got) + Sync),
) -> Result<(), Failure> {
    fetch_over(LINES, SHARE, &Work::new(orders, hands, stop, got), server)
}

fn fetch_over(lines: usize, share: u64, work: &Work, server: &Server) -> Result<(), Failure> {
    let orders = work.orders;
    let mut wanted: Vec<usize> = (0..orders.len()).collect();
    wanted.sort_by_key(|at| (orders[*at].bundle.version, orders[*at].entry.at));
    // Where no part of a file can be asked for, every line would fetch all of it.
    let lines = if orders.iter().all(|order| order.bundle.file.in_parts) { lines } else { 1 };
    for _ in 0..TRIES {
        work.fetch(server, &parts(orders, &wanted, share), lines)?;
        wanted.retain(|at| !work.is_done(*at));
        if wanted.is_empty() {
            return Ok(());
        }
        // The rest came damaged.
        work.again.store(true, Ordering::Relaxed);
    }
    let damaged = &orders[wanted[0]];
    Err(Failure::Damaged(damaged.bundle.version, damaged.entry.path.clone()))
}

/// Parts the orders `wanted`, which are in the order they lie on the server, among the lines.
/// The files of a part lie close together in one bundle.
fn parts<'w>(orders: &[Order], wanted: &'w [usize], share: u64) -> Vec<&'w [usize]> {
    let near = |a: &usize, b: &usize| {
        let (a, b) = (&orders[*a], &orders[*b]);
        let gap = b.entry.at.checked_sub(a.entry.end);
        a.is_for_same(b) || a.bundle.version == b.bundle.version && gap.is_some_and(|gap| gap <= PASSED_OVER)
    };
    let mut parts = Vec::new();
    for mut run in wanted.chunk_by(near) {
        while let Some(first) = run.first() {
            let first = orders[*first].entry;
            // One that is longer than that is a part of its own, with all the orders for it.
            let end = first.end.max(first.at + share);
            let count = run.iter().take_while(|at| orders[**at].entry.end <= end).count();
            let (part, rest) = run.split_at(count);
            parts.push(part);
            run = rest;
        }
    }
    parts
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// What the threads that fetch have in common.
struct Work<'a> {
    orders: &'a [Order<'a>],
    hands: &'a Hands<'a>,
    stop: Stop<'a>,
    got: &'a (dyn Fn(Got) + Sync),
    /// Which orders are carried out.
    done: Vec<AtomicBool>,
    /// Whether what comes in has come in before.
    again: AtomicBool,
    /// Why nothing more is fetched: what went wrong first.
    failure: Mutex<Option<Failure>>,
    is_over: AtomicBool,
}

/// Ends the work of the others where a thread of it panics.
struct Together<'w, 'a>(&'w Work<'a>);

impl Drop for Together<'_, '_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.is_over.store(true, Ordering::Relaxed);
        }
    }
}

impl<'a> Work<'a> {
    fn new(orders: &'a [Order<'a>], hands: &'a Hands<'a>, stop: Stop<'a>, got: &'a (dyn Fn(Got) + Sync)) -> Work<'a> {
        Work {
            orders,
            hands,
            stop,
            got,
            done: orders.iter().map(|_| AtomicBool::new(false)).collect(),
            again: AtomicBool::new(false),
            failure: Mutex::new(None),
            is_over: AtomicBool::new(false),
        }
    }

    /// How many bytes of its bundle a part takes up.
    fn len(&self, part: &[usize]) -> u64 {
        self.orders[part[part.len() - 1]].entry.end - self.orders[part[0]].entry.at
    }

    fn is_done(&self, order: usize) -> bool {
        self.done[order].load(Ordering::Relaxed)
    }

    /// Ends the work, with what is noted first.
    fn fail(&self, failure: Failure) {
        lock(&self.failure).get_or_insert(failure);
        self.is_over.store(true, Ordering::Relaxed);
    }

    /// Fetches the files of all `parts`, but for those that come damaged.
    fn fetch(&self, server: &Server, parts: &[&[usize]], lines: usize) -> Result<(), Failure> {
        let (finish, to_finish) = sync_channel::<(usize, NewFile)>(UNFINISHED);
        let to_finish = Arc::new(Mutex::new(to_finish));
        // Making a file takes its time, however small it is, and a large one fills the line. So
        // both kinds are fetched at the same time: every second line begins with the largest.
        let mut parts: VecDeque<&[usize]> = parts.iter().copied().collect();
        if lines > 1 {
            parts.make_contiguous().sort_by_cached_key(|part| self.len(part) / part.len() as u64);
        }
        let (lines, parts) = (lines.min(parts.len()), Mutex::new(parts));
        std::thread::scope(|scope| {
            // Each end of the channel is held by those only who are at that end. So neither side
            // waits for ever for the other, in whatever way that one ends.
            for _ in 0..FINISHERS {
                let files = Arc::clone(&to_finish);
                scope.spawn(move || self.finish_all(&files));
            }
            drop(to_finish);
            for number in 0..lines {
                let (finish, parts) = (finish.clone(), &parts);
                let next = move || if number % 2 == 0 { lock(parts).pop_front() } else { lock(parts).pop_back() };
                scope.spawn(move || {
                    let _together = Together(self);
                    Line { work: self, finish, piece: None, buffer: vec![0; 256 << 10] }.fetch_all(server, next);
                });
            }
            drop(finish);
        });
        lock(&self.failure).take().map_or(Ok(()), Err)
    }

    /// Hands files that are written and known to be right to the disk.
    fn finish_all(&self, files: &Mutex<Receiver<(usize, NewFile)>>) {
        let _together = Together(self);
        loop {
            let next = lock(files).recv();
            let Ok((at, file)) = next else { return };
            let order = &self.orders[at];
            file.date(order.entry.time.since_1970().map(|seconds| UNIX_EPOCH + Duration::from_secs(seconds)));
            let handed = file.hand_over();
            drop(file);
            match handed {
                Ok(()) => {
                    self.done[at].store(true, Ordering::Relaxed);
                    (self.got)(Got::File(at));
                }
                Err(e) => self.fail(Failure::Disk(at, e)),
            }
        }
    }
}

/// One of the lines. Takes in what comes over it, and makes files of it.
struct Line<'w, 'a> {
    work: &'w Work<'a>,
    finish: SyncSender<(usize, NewFile<'a>)>,
    piece: Option<Piece<'a>>,
    buffer: Vec<u8>,
}

/// The file that is coming in.
struct Piece<'a> {
    entry: &'a Entry,
    /// What has arrived of its header, and `None` once that is read.
    header: Option<Vec<u8>>,
    /// How many of its packed bytes are still to come.
    left: u64,
    inflate: Option<Decompress>,
    ended: bool,
    hasher: crc32fast::Hasher,
    written: u64,
    /// What is made of it: a file for every order, and none before the header is read.
    files: Vec<(usize, NewFile<'a>)>,
    wrong: bool,
}

/// The order that could not be carried out because of the disk it goes to, and what is wrong.
type Unwritten = (usize, io::Error);

impl<'a> Line<'_, 'a> {
    /// Fetches one part after the other until `next` has no more of them or the work is over.
    fn fetch_all<'p>(&mut self, server: &Server, mut next: impl FnMut() -> Option<&'p [usize]>) {
        let mut reader: Option<Reader> = None;
        while let Some(part) = next() {
            let file = &self.work.orders[part[0]].bundle.file;
            // The same one goes on where it can: one that gets files only whole is in the middle
            // of this one.
            let mut same = reader.take().filter(|reader| reader.file == *file).unwrap_or_else(|| server.reader(file));
            match self.fetch(&mut same, part) {
                Ok(()) => reader = Some(same),
                Err(ServerError::Changed | ServerError::NotThere) => return self.work.fail(Failure::Changed),
                Err(e) => return self.work.fail(Failure::Server(e)),
            }
        }
    }

    fn fetch(&mut self, reader: &mut Reader, part: &[usize]) -> Result<(), ServerError> {
        let work = self.work;
        let (from, to) = (work.orders[part[0]].entry.at, work.orders[part[part.len() - 1]].entry.end);
        let (mut at, mut rest) = (from, part);
        let stop = || work.is_over.load(Ordering::Relaxed) || (work.stop)();
        let read = reader.read(from, to, &stop, &mut |bytes| self.take(bytes, &mut at, &mut rest));
        // What has come in of a file is of no use to the next try.
        let _ = self.piece.take().map_or(Ok(()), |piece| piece.throw_away(work.hands));
        read
    }

    /// Takes the next bytes. `at` is where in the bundle they begin, and `rest` are the orders
    /// that are not carried out yet.
    fn take(&mut self, mut bytes: &[u8], at: &mut u64, rest: &mut &[usize]) -> Result<(), ServerError> {
        let work = self.work;
        // Notes that a disk has failed, and has the reading stop.
        let fail = |(order, e): Unwritten| {
            work.fail(Failure::Disk(order, e));
            ServerError::Stopped
        };
        while let (Some(first), false) = (rest.first(), bytes.is_empty()) {
            let first = &work.orders[*first];
            let entry = first.entry;
            // Files between those that were ordered.
            let skipped = entry.at.saturating_sub(*at).min(bytes.len() as u64);
            bytes = &bytes[skipped as usize..];
            *at += skipped;
            if bytes.is_empty() {
                break;
            }
            let count = rest.iter().take_while(|at| work.orders[**at].is_for_same(first)).count();
            let (orders, later) = rest.split_at(count);
            let len = (entry.end - *at).min(bytes.len() as u64);
            let (mine, others) = bytes.split_at(len as usize);
            let piece = self.piece.get_or_insert_with(|| Piece::new(entry));
            piece.take(mine, work, orders, &mut self.buffer).map_err(fail)?;
            if !work.again.load(Ordering::Relaxed) {
                (work.got)(Got::Bytes(len));
            }
            *at += len;
            bytes = others;
            if *at == entry.end {
                let is_right = piece.end(&mut self.buffer).map_err(fail)?;
                if let Some(piece) = self.piece.take() {
                    // A file that is damaged is thrown away, and not noted as carried out.
                    if is_right { self.hand_on(piece) } else { piece.throw_away(work.hands).map_err(fail)? }
                }
                *rest = later;
            }
        }
        Ok(())
    }

    fn hand_on(&self, piece: Piece<'a>) {
        for file in piece.files {
            // Those at the other end only end before this does when they panic, and that is passed
            // on.
            let _ = self.finish.send(file);
        }
    }
}

impl<'a> Piece<'a> {
    fn new(entry: &'a Entry) -> Piece<'a> {
        Piece {
            entry,
            header: Some(Vec::new()),
            left: entry.packed,
            inflate: (entry.method == Method::Deflated).then(|| Decompress::new(false)),
            ended: false,
            hasher: crc32fast::Hasher::new(),
            written: 0,
            files: Vec::new(),
            wrong: false,
        }
    }

    /// Takes the next bytes of what is packed, its header first.
    fn take(&mut self, bytes: &[u8], work: &Work<'a>, orders: &[usize], buffer: &mut [u8]) -> Result<(), Unwritten> {
        if self.wrong {
            return Ok(());
        }
        let begun;
        let mut bytes = bytes;
        if let Some(mut header) = self.header.take() {
            header.extend_from_slice(bytes);
            match self.entry.check_header(&header) {
                Ok(None) => {
                    self.header = Some(header);
                    return Ok(());
                }
                Ok(Some(len)) => {
                    for order in orders {
                        let file = work.hands.create(&work.orders[*order].to).map_err(|e| (*order, e))?;
                        self.files.push((*order, file));
                    }
                    begun = header.split_off(len);
                    bytes = &begun;
                }
                Err(_) => self.wrong = true,
            }
        }
        // Behind the packed bytes there may be a word on what they were.
        let len = self.left.min(bytes.len() as u64);
        self.left -= len;
        self.unpack(&bytes[..len as usize], buffer)
    }

    /// Nothing more of it comes. Answers whether it is whole and what it should be.
    fn end(&mut self, buffer: &mut [u8]) -> Result<bool, Unwritten> {
        // Nothing of a file without contents has come in, and its stream may have an end all
        // the same.
        self.unpack(&[], buffer)?;
        let ended = self.inflate.is_none() || self.ended;
        let is_whole = !self.wrong && self.header.is_none() && self.left == 0 && ended;
        Ok(is_whole && self.written == self.entry.size && self.hasher.clone().finalize() == self.entry.crc)
    }

    fn throw_away(self, hands: &Hands) -> Result<(), Unwritten> {
        let mut outcome = Ok(());
        for (order, file) in self.files {
            let path = file.path().to_path_buf();
            drop(file);
            outcome = outcome.and(hands.remove_file(&path).map_err(|e| (order, e)));
        }
        outcome
    }

    /// Unpacks what has come in, checks it as far as it goes, and writes it down.
    fn unpack(&mut self, mut bytes: &[u8], buffer: &mut [u8]) -> Result<(), Unwritten> {
        if self.wrong || self.files.is_empty() {
            return Ok(());
        }
        if self.inflate.is_none() {
            return self.write(bytes);
        }
        while let Some(inflate) = &mut self.inflate {
            if self.ended {
                // A stream that ends before its bytes do is not the one that was packed.
                self.wrong |= !bytes.is_empty();
                return Ok(());
            }
            let (read, made) = (inflate.total_in(), inflate.total_out());
            let Ok(status) = inflate.decompress(bytes, buffer, FlushDecompress::None) else {
                self.wrong = true;
                return Ok(());
            };
            let (read, made) = ((inflate.total_in() - read) as usize, (inflate.total_out() - made) as usize);
            bytes = &bytes[read..];
            self.ended = status == Status::StreamEnd;
            self.write(&buffer[..made])?;
            if self.wrong || made < buffer.len() && bytes.is_empty() && !self.ended {
                return Ok(());
            }
            if (read, made) == (0, 0) && !self.ended {
                self.wrong = true;
                return Ok(());
            }
        }
        Ok(())
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), Unwritten> {
        self.written += bytes.len() as u64;
        if self.written > self.entry.size {
            // Whatever it is, it is not to fill the disk.
            self.wrong = true;
            return Ok(());
        }
        if bytes.is_empty() {
            return Ok(());
        }
        self.hasher.update(bytes);
        self.files.iter_mut().try_for_each(|(order, file)| file.write(bytes).map_err(|e| (*order, e)))
    }
}

/// A time as the standard library has it, for whoever writes files of its own.
pub fn time_of(modified: u64) -> Option<SystemTime> {
    // Counted by Windows from 1601, in steps of 100 ns.
    let since_1970 = modified.checked_sub(116_444_736_000_000_000)?;
    UNIX_EPOCH.checked_add(Duration::from_nanos(since_1970.checked_mul(100)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk;
    use crate::testing::{Caller, Tree, quick, tree_of, v};
    use gmc_game::Patience;
    use gmc_stage::{Fault, Game, Stage as Made, bundle_path};
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    /// Fetches the files of a bundle whose paths `want` picks, and holds them against what the
    /// bundle was made of.
    struct Try {
        made: Made,
        game: Game,
        version: u32,
        /// How much a line takes on at a time. With very little, every file is fetched alone.
        share: u64,
        /// How long the server is given.
        patience: Patience,
        dir: tempfile::TempDir,
        bytes: AtomicU64,
        files: AtomicUsize,
    }

    impl Try {
        fn new(version: u32) -> Try {
            let game = Game::new();
            let (made, dir) = (Made::new(&game), tempfile::tempdir().unwrap());
            let (bytes, files) = (AtomicU64::new(0), AtomicUsize::new(0));
            let patience = quick(&made).patience();
            Try { made, game, version, share: SHARE, patience, dir, bytes, files }
        }

        fn one_by_one(version: u32) -> Try {
            Try { share: 1, ..Try::new(version) }
        }

        fn fetch(&self, caller: &Caller, stop: Stop, want: impl Fn(&str) -> bool) -> Result<(), Failure> {
            let server = quick(&self.made).with_patience(self.patience);
            let bundle = server.bundle(v(self.version), &|| false).unwrap();
            let entries = bundle.directory.entries.iter().filter(|entry| want(entry.path.as_str()));
            let to = |entry: &Entry| {
                self.dir.path().join(format!("{:08x}", crc32fast::hash(entry.path.as_str().as_bytes())))
            };
            let mut orders: Vec<Order> = entries.map(|entry| Order { bundle: &bundle, entry, to: to(entry) }).collect();
            orders.reverse();
            let (hands, got) = (Hands::new(caller), |got| match got {
                Got::Bytes(len) => drop(self.bytes.fetch_add(len, Ordering::Relaxed)),
                Got::File(_) => drop(self.files.fetch_add(1, Ordering::Relaxed)),
            });
            fetch_over(LINES, self.share, &Work::new(&orders, &hands, stop, &got), &server)
        }

        fn wanted(&self, want: impl Fn(&str) -> bool) -> Tree {
            let files = self.game.patches[&self.version].iter().filter(|(path, _)| want(path));
            files.map(|(path, bytes)| (format!("{:08x}", crc32fast::hash(path.as_bytes())), bytes.clone())).collect()
        }

        fn found(&self) -> Tree {
            tree_of(self.dir.path())
        }
    }

    const GO: Stop = &|| false;

    #[test]
    fn files_arrive_as_they_were_packed() {
        for version in [34_799, 34_800, 34_801, 34_803, 34_804] {
            for run in [Try::new(version), Try::one_by_one(version)] {
                run.fetch(&Caller::new(), GO, |_| true).unwrap();
                assert_eq!(run.found(), run.wanted(|_| true), "{version}");
                assert_eq!(run.files.load(Ordering::Relaxed), run.found().len());
                // One question for the directory, and one for every part.
                let asked = run.made.take_asked().iter().filter(|asked| asked.path == bundle_path(version)).count();
                assert_eq!(asked, 1 + if run.share == 1 { run.found().len() } else { 1 }, "{version}");
            }
        }
        // Only some of them, with others between.
        let run = Try::new(34_804);
        let some = |path: &str| path.ends_with(".exe") || path.ends_with("02.AGF");
        run.fetch(&Caller::new(), GO, some).unwrap();
        assert_eq!(run.found(), run.wanted(some));
    }

    /// Parts are no longer than they may be and hold what lies close together. None of the files
    /// is in two of them, and none is left out.
    #[test]
    fn files_are_parted_among_the_lines() {
        let mut game = Game::new();
        let sizes = [10, 20_000, 500, 90_000, 10, 10, 2_000_000, 30_000, 10];
        let names: Vec<String> = (0..sizes.len()).map(|at| format!("Assets/Data/{at}.dat")).collect();
        game.patch(34_805, &names.iter().map(String::as_str).zip(sizes).collect::<Vec<_>>());
        let made = Made::new(&game);
        let server = quick(&made);
        let bundle = server.bundle(v(34_805), &|| false).unwrap();
        let of = |entry| Order { bundle: &bundle, entry, to: PathBuf::new() };
        let orders: Vec<Order> = bundle.directory.entries.iter().map(of).collect();
        let all: Vec<usize> = (0..orders.len()).collect();
        for share in [1, 50_000, 200_000, u64::MAX / 2] {
            let parts = parts(&orders, &all, share);
            assert_eq!(parts.concat(), all, "{share}");
            for part in &parts {
                let len = orders[part[part.len() - 1]].entry.end - orders[part[0]].entry.at;
                assert!(len <= share || part.len() == 1, "{share}: {part:?}");
            }
        }
        assert_eq!(parts(&orders, &all, 1).len(), all.len());
        assert_eq!(parts(&orders, &all, u64::MAX / 2).len(), 1);
        // The large one between them is not wanted, and is not let come in with the rest.
        let some: Vec<usize> = all.iter().copied().filter(|at| sizes[*at] < 1_000_000).collect();
        assert_eq!(parts(&orders, &some, u64::MAX / 2), [&some[..6], &some[6..]]);
        // A file that is ordered twice comes once, however long it is.
        assert_eq!(parts(&orders, &[1, 1, 2], u64::MAX / 2), [&[1, 1, 2]]);
        assert_eq!(parts(&orders, &[1, 1, 2], 1), [&[1, 1][..], &[2]]);
    }

    /// Each line would fetch all of the bundle, and pass over what the others are at.
    #[test]
    fn bundle_that_comes_only_whole_is_fetched_over_one_line() {
        let run = Try::one_by_one(34_804);
        run.made.fault("_patchdata_", Fault::Whole);
        run.fetch(&Caller::new(), GO, |_| true).unwrap();
        assert_eq!(run.found(), run.wanted(|_| true));
        // For the directory, for the part that was asked for, and for all of it in place of that.
        assert_eq!(run.made.take_asked().iter().filter(|asked| asked.path == bundle_path(34_804)).count(), 3);
    }

    #[test]
    fn failure_of_one_line_ends_the_others() {
        let run = Try::one_by_one(34_804);
        let path = bundle_path(34_804);
        let after = path.clone();
        // The others get nothing for as long as this takes.
        run.made.at_request(&path, 2, move |made| {
            made.fault_times(&after, 1, Fault::Status(418));
            made.fault(&after, Fault::Stall(0));
        });
        let begun = std::time::Instant::now();
        let found = run.fetch(&Caller::new(), GO, |_| true);
        assert!(matches!(found, Err(Failure::Server(ServerError::Odd(_)))), "{found:?}");
        // They would have waited for an answer for as long as they are given.
        assert!(begun.elapsed() < Duration::from_secs(10), "{:?}", begun.elapsed());
        assert!(run.found().is_empty());
    }

    #[test]
    fn file_ordered_for_several_places_comes_once() {
        let run = Try::new(34_804);
        let server = quick(&run.made);
        let bundle = server.bundle(v(34_804), &|| false).unwrap();
        let entries = bundle.directory.entries.iter().chain(&bundle.directory.entries[1..3]).enumerate();
        let orders: Vec<Order> = entries
            .map(|(at, entry)| Order { bundle: &bundle, entry, to: run.dir.path().join(at.to_string()) })
            .collect();
        for share in [1, SHARE] {
            let (bytes, files) = (AtomicU64::new(0), AtomicUsize::new(0));
            let got = |got| match got {
                Got::Bytes(len) => drop(bytes.fetch_add(len, Ordering::Relaxed)),
                Got::File(_) => drop(files.fetch_add(1, Ordering::Relaxed)),
            };
            run.made.take_asked();
            let (caller, files_there) = (Caller::new(), || run.found());
            fetch_over(LINES, share, &Work::new(&orders, &Hands::new(&caller), GO, &got), &server).unwrap();
            let asked = if share == 1 { bundle.directory.entries.len() } else { 1 };
            assert_eq!(run.made.take_asked().len(), asked);
            let len: u64 = bundle.directory.entries.iter().map(|entry| entry.end - entry.at).sum();
            assert_eq!((bytes.into_inner(), files.into_inner()), (len, orders.len()));
            assert_eq!(files_there().len(), orders.len());
            for (at, order) in orders.iter().enumerate() {
                let wanted = &run.game.patches[&34_804];
                let wanted = wanted.iter().find(|(path, _)| *path == order.entry.path.as_str()).unwrap();
                assert_eq!(files_there()[&at.to_string()], *wanted.1, "{at}");
                std::fs::remove_file(&order.to).unwrap();
            }
        }
    }

    /// The others can then have it where they are, and nothing is in their way.
    #[test]
    fn disk_that_fails_is_named_and_leaves_nothing_behind() {
        let run = Try::new(34_804);
        let server = quick(&run.made);
        let bundle = server.bundle(v(34_804), &|| false).unwrap();
        let packed = &run.game.patches[&34_804];
        let places = ["good", "bad", "other"].map(|name| run.dir.path().join(name));
        places.iter().for_each(|place| std::fs::create_dir(place).unwrap());
        let orders: Vec<Order> = bundle
            .directory
            .entries
            .iter()
            .flat_map(|entry| places.iter().map(move |place| (entry, place)))
            .map(|(entry, place)| Order { bundle: &bundle, entry, to: place.join(entry.path.name()) })
            .collect();
        for when in ["create", "write", "flush"] {
            let bad = places[1].clone();
            let is_bad = move |moment: &crate::host::Moment| match moment {
                crate::host::Moment::Create(path) => when == "create" && path.starts_with(&bad),
                crate::host::Moment::Write(path) => when == "write" && path.starts_with(&bad),
                crate::host::Moment::Flush(path) => when == "flush" && path.starts_with(&bad),
                _ => false,
            };
            let caller = Caller::failing_when(is_bad, disk::DISK_FULL);
            let found = fetch(&server, &orders, &Hands::new(&caller), GO, &|_| ());
            assert!(
                matches!(&found, Err(Failure::Disk(at, e)) if at % 3 == 1 && disk::is_full(e)),
                "{when}: {found:?}"
            );
            for place in &places {
                for (name, bytes) in tree_of(place) {
                    let (_, whole) = packed.iter().find(|(path, _)| path.ends_with(&name)).unwrap();
                    assert!(bytes == *whole, "{when}: {name} in {place:?}");
                }
                std::fs::remove_dir_all(place).unwrap();
                std::fs::create_dir(place).unwrap();
            }
        }
    }

    /// Where one side ends in a way that nobody has thought of, the other is not to wait for
    /// it for ever: the app would neither go on nor say anything.
    #[test]
    fn inner_failure_on_either_side_comes_out() {
        for is_reader in [true, false] {
            let (tell, told) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let mut game = Game::new();
                let names: Vec<String> = (0..300).map(|at| format!("Assets/Data/{at}.dat")).collect();
                game.patch(34_805, &names.iter().map(|name| (name.as_str(), 500)).collect::<Vec<_>>());
                let (made, dir) = (Made::new(&game), tempfile::tempdir().unwrap());
                let server = quick(&made);
                let bundle = server.bundle(v(34_805), &|| false).unwrap();
                let to = |entry: &Entry| dir.path().join(entry.path.name());
                let orders: Vec<Order> = bundle
                    .directory
                    .entries
                    .iter()
                    .map(|entry| Order { bundle: &bundle, entry, to: to(entry) })
                    .collect();
                let fetched = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    fetch(&server, &orders, &Hands::new(&Caller::new()), GO, &|got| {
                        assert_eq!(matches!(got, Got::File(_)), is_reader, "this is the failure");
                    })
                }));
                let _ = tell.send(fetched.is_err());
            });
            assert_eq!(told.recv_timeout(Duration::from_secs(30)), Ok(true), "{is_reader}");
        }
    }

    #[test]
    fn line_that_breaks_anywhere_brings_the_same_files() {
        let run = Try::new(34_803);
        let len = run.made.get(&bundle_path(34_803)).unwrap().len() as u64;
        for cut in (0..len).step_by(17_011).chain([1, 29, 30, 31, 45, len - 1]) {
            let run = Try::new(34_803);
            // The first answer is the one with the directory.
            let path = bundle_path(34_803);
            let after = path.clone();
            run.made.at_request(&path, 2, move |made| made.fault_times(&after, 1, Fault::Cut(cut)));
            run.fetch(&Caller::new(), GO, |_| true).unwrap();
            assert_eq!(run.found(), run.wanted(|_| true), "{cut}");
        }
    }

    #[test]
    fn damaged_file_is_fetched_again_and_never_used() {
        // One byte in the header, in the packed bytes of the first file and near the end.
        for place in [3, 20, 60, 30_000, 200_000] {
            let run = Try::new(34_803);
            let path = bundle_path(34_803);
            let after = path.clone();
            run.made.at_request(&path, 2, move |made| made.fault_times(&after, 1, Fault::Flip(place)));
            run.fetch(&Caller::new(), GO, |_| true).unwrap();
            assert_eq!(run.found(), run.wanted(|_| true), "{place}");
        }
        // It comes like that every time.
        let run = Try::new(34_803);
        let path = bundle_path(34_803);
        let after = path.clone();
        run.made.at_request(&path, 2, move |made| made.fault(&after, Fault::Flip(60)));
        let found = run.fetch(&Caller::new(), GO, |_| true);
        assert!(
            matches!(&found, Err(Failure::Damaged(version, path)) if *version == v(34_803) && path.as_str() == "Assets/Data/Table/item.tbl"),
            "{found:?}"
        );
        // The others are there, and nothing is left of that one.
        assert_eq!(run.found(), run.wanted(|path| !path.ends_with("item.tbl")));
    }

    #[test]
    fn bundle_that_is_replaced_meanwhile_is_noticed() {
        let run = Try::new(34_803);
        let path = bundle_path(34_803);
        run.made.at_request(&path, 2, move |made| {
            let mut bytes = made.get(&bundle_path(34_803)).unwrap();
            bytes[100] ^= 1;
            made.put_bundle(34_803, bytes);
        });
        let found = run.fetch(&Caller::new(), GO, |_| true);
        assert!(matches!(found, Err(Failure::Changed)), "{found:?}");
        assert!(run.found().is_empty());
    }

    #[test]
    fn full_disk_ends_it_and_names_the_order() {
        let run = Try::new(34_804);
        let full = |moment: &crate::host::Moment| matches!(moment, crate::host::Moment::Write(_));
        let found = run.fetch(&Caller::failing_when(full, disk::DISK_FULL), GO, |_| true);
        // The orders were given backwards: the first file of the bundle is the last of them.
        assert!(matches!(&found, Err(Failure::Disk(4, e)) if disk::is_full(e)), "{found:?}");
    }

    #[test]
    fn pause_keeps_what_is_whole() {
        let mut run = Try::new(34_804);
        run.patience.first_wait = Duration::from_secs(60);
        let bundle = quick(&run.made).bundle(v(34_804), &|| false).unwrap();
        let mut entries: Vec<&Entry> = bundle.directory.entries.iter().collect();
        entries.sort_by_key(|entry| entry.at);
        // The first file comes, and the second only in part. Then the connection is lost.
        let comes = (entries[1].at + entries[1].end) / 2 - entries[0].at;
        let path = bundle_path(34_804);
        let after = path.clone();
        run.made.at_request(&path, 2, move |made| made.fault(&after, Fault::Cut(comes)));
        let stop = || run.files.load(Ordering::Relaxed) > 0;
        let found = run.fetch(&Caller::new(), &stop, |_| true);
        assert!(matches!(found, Err(Failure::Server(ServerError::Stopped))), "{found:?}");
        // Nothing is left of the one that was coming in.
        assert_eq!(run.found(), run.wanted(|path| path == entries[0].path.as_str()));
    }
}
