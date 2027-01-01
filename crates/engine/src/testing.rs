//! What the tests of several modules use.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gmc_game::{GamePath, Patience, Server, Version};
use gmc_stage::{Game, Stage as Made};

use crate::client::{Client, Slot};
use crate::disk::{self, Thing};
use crate::folder::{SHARED, is_shared};
use crate::host::{Event, Fate, Host, Moment, Progress, Running};
use crate::ours::FOLDER;
use crate::run::Job;

/// An empty folder with a Korean name. Its path is the one Windows has for it in the end: the
/// folder for such things may be given by a short name, `RUNNER~1` for one, and the engine
/// never says that of a folder.
pub fn new_folder() -> tempfile::TempDir {
    let above = disk::final_path(&std::env::temp_dir()).unwrap();
    tempfile::Builder::new().prefix("gmc \u{ac70}\u{c0c1} ").tempdir_in(above).unwrap()
}

/// The files in a folder by their paths, without those of the app itself.
pub type Tree = BTreeMap<String, Vec<u8>>;

pub fn tree_of(root: &Path) -> Tree {
    fn add(dir: &Path, from: &str, tree: &mut Tree) {
        for item in disk::list(dir).unwrap() {
            let (path, name) = (dir.join(&item.name), format!("{from}{}", item.name.to_string_lossy()));
            match item.thing {
                Thing::Folder if from.is_empty() && name == FOLDER => {}
                Thing::Folder => add(&path, &format!("{name}/"), tree),
                Thing::File => drop(tree.insert(name, fs::read(&path).unwrap())),
                _ => drop(tree.insert(name, b"a link".to_vec())),
            }
        }
    }
    let mut tree = Tree::new();
    if root.exists() {
        add(root, "", &mut tree);
    }
    tree
}

pub fn write_tree(root: &Path, tree: &Tree) {
    for (path, bytes) in tree {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
}

/// Has a folder be as it is when `tree` is written into an empty one. Only what differs is
/// written, for that is what takes time where it is done over and over.
pub fn reset_tree(root: &Path, tree: &Tree) {
    let there = tree_of(root);
    let _ = fs::remove_dir_all(root.join(FOLDER));
    for path in there.keys().filter(|path| !tree.contains_key(*path)) {
        fs::remove_file(root.join(path)).unwrap();
    }
    let differs = |(path, bytes): &(&String, &Vec<u8>)| there.get(*path) != Some(*bytes);
    write_tree(root, &tree.iter().filter(differs).map(|(path, bytes)| (path.clone(), bytes.clone())).collect());
}

/// Does `act` with every item, in several places at once, each with a world of its own.
pub fn each_in<W, T: Sync>(items: &[T], make: impl Fn() -> W + Sync, act: impl Fn(&W, &T) + Sync) {
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..items.len().min(6) {
            scope.spawn(|| {
                let world = make();
                while let Some(item) = items.get(next.fetch_add(1, Ordering::Relaxed)) {
                    act(&world, item);
                }
            });
        }
    });
}

/// The paths, lengths and times of everything in a folder, but for that of the app itself.
/// Links are not gone into.
pub fn stamps_of(root: &Path) -> Vec<(String, u64, u64)> {
    fn add(dir: &Path, from: &str, stamps: &mut Vec<(String, u64, u64)>) {
        for item in disk::list(dir).unwrap() {
            let (path, name) = (dir.join(&item.name), format!("{from}{}", item.name.to_string_lossy()));
            if name == FOLDER {
                continue;
            }
            // What the folder above says of the time of a folder can be an old one.
            stamps.push((name.clone(), item.len, disk::look(&path).unwrap().unwrap().modified));
            if item.thing == Thing::Folder {
                add(&path, &format!("{name}/"), stamps);
            }
        }
    }
    let mut stamps = Vec::new();
    add(root, "", &mut stamps);
    stamps.sort();
    stamps
}

/// Has the empty folder `path` stand for something else in a way that is no link: the one
/// Windows has for the links of Linux.
pub fn make_odd(path: &Path) {
    fs::create_dir(path).unwrap();
    let mut data = 0xa000_001du32.to_le_bytes().to_vec();
    data.extend([8, 0, 0, 0, 2, 0, 0, 0]);
    data.extend(b"/tmp");
    disk::redirect(path, &data).unwrap();
}

/// Makes a symbolic link, which takes rights most people do not have. Says whether it did.
pub fn make_symlink(link: &Path, target: &Path) -> bool {
    use std::os::windows::fs::{symlink_dir, symlink_file};
    let made = if target.is_dir() { symlink_dir(target, link) } else { symlink_file(target, link) };
    /// "A required privilege is not held by the client."
    const NO_RIGHT: i32 = 1314;
    match made {
        Err(e) if e.raw_os_error() == Some(NO_RIGHT) => false,
        made => made.map(|()| true).unwrap(),
    }
}

type Watch = Box<dyn Fn(&Moment) -> Fate + Send + Sync>;

/// A caller that ends the app, or lets something fail, at a step of the test's choosing.
pub struct Caller {
    steps: AtomicU32,
    dead: AtomicBool,
    watch: Watch,
    running: Mutex<Running>,
    progress: Mutex<Vec<Progress>>,
    events: Mutex<Vec<Event>>,
    room: Mutex<Option<u64>>,
    /// How often it was asked which programs run, and what starts after so many times.
    asked: AtomicU32,
    starts: Mutex<Option<(u32, PathBuf)>>,
    /// At which step it begins to want to stop.
    enough: AtomicU32,
    /// How often it was asked whether to stop, and after how many times it wants to.
    stops: AtomicU32,
    patience: AtomicU32,
    /// Whether it wants to stop, whatever the numbers say.
    wants: Arc<AtomicBool>,
}

impl Caller {
    fn with(watch: Watch) -> Caller {
        Caller {
            steps: AtomicU32::new(0),
            dead: AtomicBool::new(false),
            watch,
            running: Mutex::new(Running::default()),
            progress: Mutex::new(Vec::new()),
            events: Mutex::new(Vec::new()),
            room: Mutex::new(None),
            asked: AtomicU32::new(0),
            starts: Mutex::new(None),
            enough: AtomicU32::new(u32::MAX),
            stops: AtomicU32::new(0),
            patience: AtomicU32::new(u32::MAX),
            wants: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn new() -> Caller {
        Caller::with(Box::new(|_| Fate::Go))
    }

    /// Ends the app before the change of the disk that is number `step`.
    pub fn dying_at(step: u32) -> Caller {
        Caller::at(step, Fate::Die)
    }

    pub fn failing_at(step: u32, code: i32) -> Caller {
        Caller::at(step, Fate::Fail(code))
    }

    fn at(step: u32, fate: Fate) -> Caller {
        let count = AtomicU32::new(0);
        Caller::with(Box::new(move |_| if count.fetch_add(1, Ordering::Relaxed) == step { fate } else { Fate::Go }))
    }

    pub fn dying_when(when: impl Fn(&Moment) -> bool + Send + Sync + 'static) -> Caller {
        Caller::with(Box::new(move |moment| if when(moment) { Fate::Die } else { Fate::Go }))
    }

    pub fn failing_when(when: impl Fn(&Moment) -> bool + Send + Sync + 'static, code: i32) -> Caller {
        Caller::with(Box::new(move |moment| if when(moment) { Fate::Fail(code) } else { Fate::Go }))
    }

    /// Wants to stop from such a change of the disk on.
    pub fn stopping_when(when: impl Fn(&Moment) -> bool + Send + Sync + 'static) -> Caller {
        let wants = Arc::new(AtomicBool::new(false));
        let wanted = wants.clone();
        let caller = Caller::watching(move |moment| {
            wanted.fetch_or(when(moment), Ordering::Relaxed);
        });
        Caller { wants, ..caller }
    }

    /// Does something of its own before every change of the disk.
    pub fn watching(watch: impl Fn(&Moment) + Send + Sync + 'static) -> Caller {
        Caller::with(Box::new(move |moment| {
            watch(moment);
            Fate::Go
        }))
    }

    /// Has the program at `path` run from now on.
    pub fn run(&self, path: impl Into<PathBuf>) {
        self.running.lock().unwrap().programs.push(path.into());
    }

    /// Has a program run of which Windows does not say from where.
    pub fn hide(&self, name: &str) {
        self.running.lock().unwrap().hidden.push(name.to_owned());
    }

    pub fn stop_all(&self) {
        *self.running.lock().unwrap() = Running::default();
    }

    /// Has the program at `path` run once it was asked so often which programs do.
    pub fn run_after_asked(&self, times: u32, path: PathBuf) {
        *self.starts.lock().unwrap() = Some((times, path));
    }

    /// Wants to stop once the disk was changed so often.
    pub fn stop_at_step(&self, step: u32) {
        self.enough.store(step, Ordering::Relaxed);
    }

    /// Wants to stop once it was asked so often.
    pub fn stop_after_asked(&self, times: u32) {
        self.patience.store(times, Ordering::Relaxed);
    }

    /// Has every drive have so much room from now on.
    pub fn give_room(&self, bytes: u64) {
        *self.room.lock().unwrap() = Some(bytes);
    }

    pub fn progress(&self) -> Vec<Progress> {
        self.progress.lock().unwrap().clone()
    }

    /// What was told, but for the progress.
    pub fn events(&self) -> Vec<Event> {
        self.events.lock().unwrap().clone()
    }

    pub fn steps(&self) -> u32 {
        self.steps.load(Ordering::Relaxed)
    }

    pub fn is_dead(&self) -> bool {
        self.dead.load(Ordering::Relaxed)
    }

    /// Whether the app was ended at `step` out of `steps`, which is how many another run took.
    /// This one can have done with a few less: a file that a virus scanner looks at right then
    /// is tried again, and every try is a step.
    #[track_caller]
    pub fn has_died(&self, step: u32, steps: u32) -> bool {
        assert!(self.is_dead() || step + 10 > steps, "{step} of {steps}");
        self.is_dead()
    }
}

impl Host for Caller {
    fn stop(&self) -> bool {
        self.stops.fetch_add(1, Ordering::Relaxed) >= self.patience.load(Ordering::Relaxed)
            || self.steps() >= self.enough.load(Ordering::Relaxed)
            || self.wants.load(Ordering::Relaxed)
    }

    fn running(&self) -> Running {
        let asked = self.asked.fetch_add(1, Ordering::Relaxed);
        if let Some((_, path)) = self.starts.lock().unwrap().take_if(|(times, _)| asked >= *times) {
            self.run(path);
        }
        self.running.lock().unwrap().clone()
    }

    fn event(&self, event: Event) {
        match event {
            Event::Progress(progress) => self.progress.lock().unwrap().push(progress),
            event => self.events.lock().unwrap().push(event),
        }
    }

    fn room(&self, _dir: &Path, free: u64) -> u64 {
        self.room.lock().unwrap().unwrap_or(free)
    }

    fn fate(&self, moment: Moment) -> Fate {
        self.steps.fetch_add(1, Ordering::Relaxed);
        let fate = (self.watch)(&moment);
        self.dead.fetch_or(fate == Fate::Die, Ordering::Relaxed);
        fate
    }
}

pub fn v(number: u32) -> Version {
    Version::new(number).unwrap()
}

/// A made-up server. It is asked again at once, and given the time to answer that a busy PC needs.
pub fn quick(made: &Made) -> Server {
    let patience = Patience { attempts: 4, first_wait: Duration::from_millis(1), silence: Duration::from_secs(20) };
    Server::at(&made.address()).unwrap().with_patience(patience)
}

/// The three clients of a made-up game, one of each kind, and a server with its patches.
pub struct Clients {
    dir: tempfile::TempDir,
    pub game: Game,
    pub made: Arc<Made>,
    pub server: Server,
    pub clients: Vec<Client>,
    pub records: PathBuf,
}

impl Clients {
    /// The clients as they are after all patches up to `version`.
    pub fn new(version: u32) -> Clients {
        Clients::of(Game::new(), version)
    }

    pub fn of(game: Game, version: u32) -> Clients {
        let made = Arc::new(Made::new(&game));
        Clients::with(game, made, version)
    }

    pub fn with(game: Game, made: Arc<Made>, version: u32) -> Clients {
        let dir = new_folder();
        let at = |name: &str| dir.path().join(name);
        let clients = vec![
            Client::new(Slot::Main, at("\u{bcf8}\u{d074}")),
            Client::new(Slot::Second, at("2 linked")),
            Client::new(Slot::Third, at("3 copied")),
        ];
        let records = at("records");
        let server = quick(&made);
        let world = Clients { dir, game, made, server, clients, records };
        world.write(Slot::Main, version);
        world.write(Slot::Second, version);
        world.write(Slot::Third, version);
        world
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    pub fn root(&self, slot: Slot) -> &Path {
        &self.clients[slot.index()].dir
    }

    pub fn job(&self) -> Job<'_> {
        Job { server: &self.server, clients: &self.clients, records: &self.records }
    }

    /// Writes a client as whoever made it would: the second with links, as other programs do.
    pub fn write(&self, slot: Slot, version: u32) {
        let root = self.root(slot);
        if slot != Slot::Second {
            return self.game.write(version, root).unwrap();
        }
        let own = self.game.at(version).into_iter().filter(|(path, _)| !is_shared(&GamePath::new(path).unwrap()));
        write_tree(root, &own.collect());
        for folder in SHARED {
            if !root.join(folder).exists() {
                disk::make_junction(&root.join(folder), &self.root(Slot::Main).join(folder)).unwrap();
            }
        }
    }

    /// Has all three be as they were made for `version`.
    pub fn reset(&self, version: u32) {
        for slot in Slot::ALL {
            let mut files = self.wanted(slot, version);
            files.retain(|_, bytes| bytes != b"a link");
            let links = SHARED.map(|folder| folder.to_owned()).into_iter().filter(|_| slot == Slot::Second);
            files.extend(links.map(|folder| (folder, b"a link".to_vec())));
            reset_tree(self.root(slot), &files);
        }
        let _ = fs::remove_dir_all(&self.records);
    }

    pub fn tree(&self, slot: Slot) -> Tree {
        tree_of(self.root(slot))
    }

    /// What a client is to look like when it is of this version.
    pub fn wanted(&self, slot: Slot, version: u32) -> Tree {
        let files = self.game.at(version);
        if slot != Slot::Second {
            return files;
        }
        let own = files.into_iter().filter(|(path, _)| !is_shared(&GamePath::new(path).unwrap()));
        own.chain(SHARED.map(|folder| (folder.to_owned(), b"a link".to_vec()))).collect()
    }

    /// Which version a client is of, going by everything that is in it.
    pub fn version(&self, slot: Slot) -> Option<u32> {
        let tree = self.tree(slot);
        let versions = [self.game.installed].into_iter().chain(self.game.patches.keys().copied());
        versions.into_iter().filter(|version| self.wanted(slot, *version) == tree).max()
    }

    pub fn versions(&self) -> [Option<u32>; 3] {
        Slot::ALL.map(|slot| self.version(slot))
    }

    /// Whether the app has left nothing in a folder but what it says of a linked client.
    pub fn is_clean(&self, slot: Slot) -> bool {
        let ours = tree_of(&self.root(slot).join(FOLDER));
        ours.keys().all(|name| slot == Slot::Second && ["marker", "fitted"].contains(&name.as_str()))
    }

    /// The parts of bundles that were asked for since this was last called, but for their ends,
    /// which say what is in them.
    pub fn bodies(&self) -> Vec<(String, u64, u64)> {
        let is_body = |asked: &gmc_stage::Asked| asked.status == 206 && asked.path.contains("_patchdata_");
        let asked = self.made.take_asked().into_iter().filter(is_body);
        asked
            .filter_map(|asked| {
                let range = asked.range?;
                let (from, to) = range.strip_prefix("bytes=")?.split_once('-')?;
                Some((asked.path, from.parse().ok()?, to.parse::<u64>().ok()? + 1))
            })
            .collect()
    }

    /// How many bytes the files of these patches take up on the way, one of each path.
    pub fn download(&self, versions: std::ops::RangeInclusive<u32>) -> u64 {
        let mut files = BTreeMap::new();
        for version in self.game.patches.range(versions).map(|(version, _)| *version) {
            let bundle = self.server.bundle(v(version), &|| false).unwrap();
            files.extend(bundle.directory.entries.iter().map(|entry| (entry.path.key(), entry.end - entry.at)));
        }
        files.values().sum()
    }
}
