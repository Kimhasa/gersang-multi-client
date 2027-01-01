//! Fetching files out of bundles.
//!
//! One connection fills the line, so one is used. What comes in is unpacked, checked and
//! written at once, and nothing of a bundle is kept but the files. A file only gets the name
//! it waits under once it is whole and is what the bundle's directory says it is.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use flate2::{Decompress, FlushDecompress, Status};
use gmc_game::{Bundle, Entry, GamePath, Method, Server, ServerError, Stop, Version};

use crate::hands::{Hands, NewFile, when_free};

/// Files that are not wanted and take up less than this are let come in with the rest. It
/// takes less time than another request does.
const PASSED_OVER: u64 = 1 << 20;
/// How often a file that comes damaged is fetched in all.
const TRIES: u32 = 3;
/// How many threads close, date and rename the files that are written, and how many files
/// may wait for them.
const FINISHERS: usize = 4;
const UNFINISHED: usize = 64;

/// A file that is to be fetched.
#[derive(Debug, Clone)]
pub struct Order<'a> {
    pub bundle: &'a Bundle,
    pub entry: &'a Entry,
    /// Where it is put once it is whole.
    pub to: PathBuf,
}

/// Something that was got done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Got {
    /// So many bytes of files that were ordered have come in.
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

/// Fetches files. Orders are carried out in the order they lie on the server.
pub fn fetch(
    server: &Server,
    orders: &[Order],
    hands: &Hands,
    stop: Stop,
    got: &(dyn Fn(Got) + Sync),
) -> Result<(), Failure> {
    let mut wanted: Vec<usize> = (0..orders.len()).collect();
    wanted.sort_by_key(|at| (orders[*at].bundle.version, orders[*at].entry.at));
    for bundle in wanted.chunk_by(|a, b| orders[*a].bundle.version == orders[*b].bundle.version) {
        let mut wanted = bundle.to_vec();
        for attempt in 1.. {
            // What comes in a second time was counted already.
            let counted = |what| {
                if attempt == 1 || matches!(what, Got::File(_)) {
                    got(what)
                }
            };
            wanted = fetch_from_one(server, orders, &wanted, hands, stop, &counted)?;
            let Some(damaged) = wanted.first().map(|at| &orders[*at]) else { break };
            if attempt == TRIES {
                return Err(Failure::Damaged(damaged.bundle.version, damaged.entry.path.clone()));
            }
        }
    }
    Ok(())
}

/// Fetches the files `wanted`, which are of one bundle and in the order they lie in it.
/// Returns those that came damaged.
fn fetch_from_one(
    server: &Server,
    orders: &[Order],
    wanted: &[usize],
    hands: &Hands,
    stop: Stop,
    got: &(dyn Fn(Got) + Sync),
) -> Result<Vec<usize>, Failure> {
    let bundle = orders[wanted[0]].bundle;
    let failed: Mutex<Option<(usize, io::Error)>> = Mutex::new(None);
    let (finish, to_finish) = sync_channel::<(usize, NewFile)>(UNFINISHED);
    let to_finish = Arc::new(Mutex::new(to_finish));

    let (fetched, damaged) = std::thread::scope(|scope| {
        // Each end of the channel is held by those only who are at that end. So neither side
        // waits for ever for the other, in whatever way that one ends.
        for _ in 0..FINISHERS.min(wanted.len()) {
            let (files, failed) = (Arc::clone(&to_finish), &failed);
            scope.spawn(move || finish_all(&files, orders, hands, failed, got));
        }
        drop(to_finish);
        let mut line = Line {
            orders,
            hands,
            got,
            finish,
            failed: &failed,
            damaged: Vec::new(),
            piece: None,
            buffer: vec![0; 256 << 10],
        };
        let mut reader = server.reader(&bundle.file);
        // The same file ordered twice is read twice.
        let gap = |a: &usize, b: &usize| orders[*b].entry.at.checked_sub(orders[*a].entry.end);
        let near = |a: &usize, b: &usize| gap(a, b).is_some_and(|gap| gap <= PASSED_OVER);
        let fetched = wanted.chunk_by(near).try_for_each(|run| {
            let (from, to) = (orders[run[0]].entry.at, orders[run[run.len() - 1]].entry.end);
            let (mut at, mut rest) = (from, run);
            reader.read(from, to, stop, &mut |bytes| line.take(bytes, &mut at, &mut rest))
        });
        if let Some(file) = line.piece.take().and_then(|piece| piece.file) {
            // What has come in of it is of no use to the next try.
            let part = file.path().to_path_buf();
            drop(file);
            let _ = hands.remove_file(&part);
        }
        (fetched, line.damaged)
    });
    if let Some((order, e)) = lock(&failed).take() {
        return Err(Failure::Disk(order, e));
    }
    match fetched {
        Ok(()) => Ok(damaged),
        Err(ServerError::Changed | ServerError::NotThere) => Err(Failure::Changed),
        Err(e) => Err(Failure::Server(e)),
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The name a file has while it is written.
pub fn part_of(to: &Path) -> PathBuf {
    to.with_extension("part")
}

/// Hands files that are written to the disk, and gives them the name they wait under.
fn finish_all(
    files: &Mutex<Receiver<(usize, NewFile)>>,
    orders: &[Order],
    hands: &Hands,
    failed: &Mutex<Option<(usize, io::Error)>>,
    got: &(dyn Fn(Got) + Sync),
) {
    loop {
        let next = lock(files).recv();
        let Ok((at, file)) = next else { return };
        let order = &orders[at];
        file.date(order.entry.time.since_1970().map(|seconds| UNIX_EPOCH + Duration::from_secs(seconds)));
        match finish(file, &order.to, hands) {
            Ok(()) => got(Got::File(at)),
            Err(e) => drop(lock(failed).get_or_insert((at, e))),
        }
    }
}

/// Closes a file that is written and known to be right, and gives it its name.
pub fn finish(file: NewFile, to: &Path, hands: &Hands) -> io::Result<()> {
    let part = file.path().to_path_buf();
    file.hand_over()?;
    drop(file);
    when_free(|| hands.rename(&part, to))
}

/// Takes in what comes over the line, and makes files of it.
struct Line<'a, 'b> {
    orders: &'a [Order<'a>],
    hands: &'a Hands<'a>,
    got: &'b (dyn Fn(Got) + Sync),
    finish: SyncSender<(usize, NewFile<'a>)>,
    failed: &'b Mutex<Option<(usize, io::Error)>>,
    damaged: Vec<usize>,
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
    /// `None` before the header is read, and once something about the file is wrong.
    file: Option<NewFile<'a>>,
    wrong: bool,
}

impl<'a> Line<'a, '_> {
    /// Takes the next bytes. `at` is where in the bundle they begin, and `rest` are the orders
    /// that are not carried out yet.
    fn take(&mut self, mut bytes: &[u8], at: &mut u64, rest: &mut &[usize]) -> Result<(), ServerError> {
        while let ([order, later @ ..], false) = (*rest, bytes.is_empty()) {
            let (order, entry) = (*order, self.orders[*order].entry);
            // Files between those that were ordered.
            let skipped = entry.at.saturating_sub(*at).min(bytes.len() as u64);
            bytes = &bytes[skipped as usize..];
            *at += skipped;
            if bytes.is_empty() {
                break;
            }
            let len = (entry.end - *at).min(bytes.len() as u64);
            let (mine, others) = bytes.split_at(len as usize);
            let mut piece = self.piece.take().unwrap_or_else(|| Piece::new(entry));
            let taken = self.write(&mut piece, order, mine);
            self.check(order, taken)?;
            (self.got)(Got::Bytes(len));
            *at += len;
            bytes = others;
            if *at < entry.end {
                self.piece = Some(piece);
                continue;
            }
            let ended = self.end(piece, order);
            self.check(order, ended)?;
            *rest = later;
        }
        Ok(())
    }

    /// Notes that the disk has failed, and has the reading stop. Also where one of the others
    /// has noted it.
    fn check(&self, order: usize, done: io::Result<()>) -> Result<(), ServerError> {
        let mut failed = lock(self.failed);
        if let Err(e) = done {
            failed.get_or_insert((order, e));
        }
        if failed.is_some() { Err(ServerError::Stopped) } else { Ok(()) }
    }

    fn write(&mut self, piece: &mut Piece<'a>, order: usize, bytes: &[u8]) -> io::Result<()> {
        if piece.wrong {
            return Ok(());
        }
        let begun;
        let mut bytes = bytes;
        if let Some(mut header) = piece.header.take() {
            header.extend_from_slice(bytes);
            match piece.entry.check_header(&header) {
                Ok(None) => {
                    piece.header = Some(header);
                    return Ok(());
                }
                Ok(Some(len)) => {
                    piece.file = Some(self.hands.create(&part_of(&self.orders[order].to))?);
                    begun = header.split_off(len);
                    bytes = &begun;
                }
                Err(_) => piece.wrong = true,
            }
        }
        // Behind the packed bytes there may be a word on what they were.
        let len = piece.left.min(bytes.len() as u64);
        piece.left -= len;
        piece.unpack(&bytes[..len as usize], &mut self.buffer)
    }

    fn end(&mut self, mut piece: Piece<'a>, order: usize) -> io::Result<()> {
        // Nothing of a file without contents has come in, and its stream may have an end all
        // the same.
        piece.unpack(&[], &mut self.buffer)?;
        let ended = piece.inflate.is_none() || piece.ended;
        let is_whole = !piece.wrong && piece.header.is_none() && piece.left == 0 && ended;
        let is_right = is_whole && piece.written == piece.entry.size && piece.hasher.finalize() == piece.entry.crc;
        match piece.file {
            // They only end before this does when they panic, and that is passed on.
            Some(file) if is_right => drop(self.finish.send((order, file))),
            file => {
                self.damaged.push(order);
                let part = file.as_ref().map(|file| file.path().to_path_buf());
                drop(file);
                part.map_or(Ok(()), |part| self.hands.remove_file(&part))?;
            }
        }
        Ok(())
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
            file: None,
            wrong: false,
        }
    }

    /// Unpacks what has come in, checks it as far as it goes, and writes it down.
    fn unpack(&mut self, mut bytes: &[u8], buffer: &mut [u8]) -> io::Result<()> {
        let Some(file) = self.file.as_mut().filter(|_| !self.wrong) else { return Ok(()) };
        let Some(inflate) = &mut self.inflate else {
            self.written += bytes.len() as u64;
            self.hasher.update(bytes);
            return if bytes.is_empty() { Ok(()) } else { file.write(bytes) };
        };
        loop {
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
            self.written += made as u64;
            if self.written > self.entry.size {
                // Whatever it is, it is not to fill the disk.
                self.wrong = true;
                return Ok(());
            }
            if made > 0 {
                self.hasher.update(&buffer[..made]);
                file.write(&buffer[..made])?;
            }
            if made < buffer.len() && bytes.is_empty() && !self.ended {
                return Ok(());
            }
            if (read, made) == (0, 0) && !self.ended {
                self.wrong = true;
                return Ok(());
            }
        }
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
    use gmc_stage::{Fault, Game, Stage as Made, bundle_path};
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    /// Fetches the files of a bundle whose paths `want` picks, and holds them against what the
    /// bundle was made of.
    struct Try {
        made: Made,
        game: Game,
        version: u32,
        dir: tempfile::TempDir,
        bytes: AtomicU64,
        files: AtomicUsize,
    }

    impl Try {
        fn new(version: u32) -> Try {
            let game = Game::new();
            let (bytes, files) = (AtomicU64::new(0), AtomicUsize::new(0));
            Try { made: Made::new(&game), game, version, dir: tempfile::tempdir().unwrap(), bytes, files }
        }

        fn fetch(&self, caller: &Caller, stop: Stop, want: impl Fn(&str) -> bool) -> Result<(), Failure> {
            let server = quick(&self.made);
            let bundle = server.bundle(v(self.version), &|| false).unwrap();
            let entries = bundle.directory.entries.iter().filter(|entry| want(entry.path.as_str()));
            let to = |entry: &Entry| {
                self.dir.path().join(format!("{:08x}", crc32fast::hash(entry.path.as_str().as_bytes())))
            };
            let mut orders: Vec<Order> = entries.map(|entry| Order { bundle: &bundle, entry, to: to(entry) }).collect();
            orders.reverse();
            fetch(&server, &orders, &Hands::new(caller), stop, &|got| match got {
                Got::Bytes(len) => drop(self.bytes.fetch_add(len, Ordering::Relaxed)),
                Got::File(_) => drop(self.files.fetch_add(1, Ordering::Relaxed)),
            })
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
            let run = Try::new(version);
            run.fetch(&Caller::new(), GO, |_| true).unwrap();
            assert_eq!(run.found(), run.wanted(|_| true), "{version}");
            assert_eq!(run.files.load(Ordering::Relaxed), run.found().len());
        }
        // Only some of them, with others between.
        let run = Try::new(34_804);
        let some = |path: &str| path.ends_with(".exe") || path.ends_with("02.AGF");
        run.fetch(&Caller::new(), GO, some).unwrap();
        assert_eq!(run.found(), run.wanted(some));
    }

    #[test]
    fn file_ordered_under_two_names_arrives_under_both() {
        let run = Try::new(34_804);
        let server = quick(&run.made);
        let bundle = server.bundle(v(34_804), &|| false).unwrap();
        let entries = bundle.directory.entries.iter().chain(&bundle.directory.entries[1..3]).enumerate();
        let orders: Vec<Order> = entries
            .map(|(at, entry)| Order { bundle: &bundle, entry, to: run.dir.path().join(at.to_string()) })
            .collect();
        fetch(&server, &orders, &Hands::new(&Caller::new()), GO, &|_| ()).unwrap();
        assert_eq!(run.found().len(), orders.len());
        for (at, order) in orders.iter().enumerate() {
            let wanted = &run.game.patches[&34_804];
            let wanted = wanted.iter().find(|(path, _)| *path == order.entry.path.as_str()).unwrap();
            assert_eq!(run.found()[&at.to_string()], *wanted.1, "{at}");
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
        let run = Try::new(34_804);
        run.made.limit(Some(400_000));
        let begun = std::time::Instant::now();
        let stop = || run.files.load(Ordering::Relaxed) > 0;
        let found = run.fetch(&Caller::new(), &stop, |_| true);
        assert!(matches!(found, Err(Failure::Server(ServerError::Stopped))), "{found:?}");
        assert!(begun.elapsed() < Duration::from_secs(2));
        // Nothing is left of the one that was coming in.
        let (found, wanted) = (run.found(), run.wanted(|_| true));
        assert!((1..wanted.len()).contains(&found.len()), "{}", found.len());
        assert!(found.iter().all(|(name, bytes)| wanted.get(name) == Some(bytes)));
    }
}
