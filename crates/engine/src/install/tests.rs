//! The game on its way into a folder that is not there yet.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU32;

use gmc_stage::{Fault, Game, Stage as Made, contents, install_path};

use super::*;
use crate::client::Way;
use crate::delete::delete;
use crate::folder::version_in;
use crate::host::{Event, Moment};
use crate::look::{State, look};
use crate::make::make;
use crate::ours::FOLDER;
use crate::reason::{Broken, Overlap, Refusal};
use crate::run::Done;
use crate::settle::settle;
use crate::testing::{Caller, Clients, each_in, quick, tree_of, v};

const LATEST: u32 = 34_804;
const INSTALLED: u32 = 34_800;

/// A PC without the game, and a server that has it.
struct World {
    dir: tempfile::TempDir,
    game: Game,
    made: Arc<Made>,
    server: Server,
}

impl World {
    fn new() -> World {
        let game = Game::new();
        let made = Arc::new(Made::new(&game));
        World::with(&game, &made)
    }

    fn with(game: &Game, made: &Arc<Made>) -> World {
        let dir = tempfile::Builder::new().prefix("gmc \u{ac70}\u{c0c1} ").tempdir().unwrap();
        World { dir, game: game.clone(), made: made.clone(), server: quick(made) }
    }

    /// Where the game goes. The folder around it is not there either.
    fn root(&self) -> PathBuf {
        self.dir.path().join("AK Interactive").join("\u{ac70}\u{c0c1}")
    }

    fn main(&self) -> [Client; 1] {
        [Client::new(Slot::Main, self.root())]
    }

    fn install(&self, caller: &Caller) -> Run {
        let records = self.dir.path().join("records");
        install(&Job { server: &self.server, clients: &[], records: &records }, &self.root(), caller)
    }

    fn state(&self) -> State {
        look(&self.main(), Slot::Main, &self.dir.path().join("records")).state
    }

    /// Which version the folder is of, going by everything that is in it.
    fn version(&self) -> Option<u32> {
        let tree = tree_of(&self.root());
        [INSTALLED, 34_801, 34_803, LATEST].into_iter().find(|version| self.game.at(*version) == tree)
    }

    /// What is left of the app's own files.
    fn left(&self) -> Vec<String> {
        let ours = self.root().join(FOLDER);
        let folder = ours.exists().then(|| "the folder".to_owned());
        folder.into_iter().chain(tree_of(&ours).into_keys()).collect()
    }

    fn is_clean(&self) -> bool {
        self.left().is_empty()
    }

    fn list(&self) -> Install {
        self.server.install(&|| false).unwrap()
    }

    /// The parts of blocks that were asked for since this was last called: which block, and
    /// from where in it.
    fn asked(&self, list: &Install) -> Vec<(usize, u64)> {
        let asked = self.made.take_asked().into_iter().filter(|asked| asked.path.contains(install_path()));
        let from =
            asked.filter_map(|asked| asked.range?.strip_prefix("bytes=")?.split_once('-')?.0.parse::<u64>().ok());
        let block = |from: u64| {
            let number = list.blocks.iter().position(|block| (block.at..block.at + block.packed).contains(&from))?;
            Some((number, from - list.blocks[number].at))
        };
        // The first bytes and the end say where the list is.
        from.filter(|from| *from >= 32).filter_map(block).collect()
    }

    /// How much of each block lies in the folder packed.
    fn parts(&self) -> HashMap<usize, u64> {
        let work = self.root().join(FOLDER).join("work");
        let items = disk::list(&work).unwrap_or_default().into_iter();
        items.filter_map(|item| Some((item.name.to_str()?.strip_prefix("block-")?.parse().ok()?, item.len))).collect()
    }

    fn done(&self) -> BTreeSet<usize> {
        let read = text::read_page(&Ours::of(&self.root()).install(), INSTALL);
        read.and_then(parse).whole().map(|written| written.done.into_keys().collect()).unwrap_or_default()
    }
}

fn failure(run: &Run) -> Option<&Reason> {
    match &run.end {
        End::Refused(reason) | End::Failed(reason) => Some(reason),
        End::Done | End::Paused => None,
    }
}

#[test]
fn game_is_installed_and_patched() {
    let world = World::new();
    let list = world.list();
    assert!(list.blocks.len() > 3, "{}", list.blocks.len());
    world.made.take_asked();
    let caller = Caller::new();
    let run = world.install(&caller);
    assert_eq!((&run.end, run.target), (&End::Done, Some(v(LATEST))), "{run:?}");
    let outcome = run.client(Slot::Main).unwrap();
    assert_eq!((&outcome.result, outcome.folder), (&Ok(Done::Patched(v(LATEST))), FolderState::Changed));
    assert_eq!((world.version(), world.state(), world.is_clean()), (Some(LATEST), State::Whole, true));

    // Every block has come once, one after the other.
    let blocks: Vec<(usize, u64)> = (0..list.blocks.len()).map(|number| (number, 0)).collect();
    assert_eq!(world.asked(&list), blocks);
    let told = caller.progress();
    assert!(told.windows(2).all(|pair| pair[0].overall <= pair[1].overall));
    assert_eq!(told.last().unwrap().overall, 1.0);
    let packed: u64 = list.blocks.iter().map(|block| block.packed).sum();
    let whole = told.iter().find(|now| now.total == packed && now.done == packed && now.files == now.of_files);
    assert!(whole.is_some_and(|now| now.of_files as usize == list.files.len() - 1));
    // The files are as old as the list says.
    let date = |path: &str| fs::metadata(world.root().join(path)).unwrap().modified().unwrap();
    assert_eq!(Some(date("zlib.dll")), list.files[0].modified.and_then(time_of));

    // Nothing is to be done any more.
    let run = world.install(&Caller::new());
    assert_eq!((run.end, &run.clients[0].result), (End::Done, &Ok(Done::UpToDate(v(LATEST)))));
}

#[test]
fn what_it_takes_is_known_before() {
    let world = World::new();
    let records = world.dir.path().join("records");
    let job = Job { server: &world.server, clients: &[], records: &records };
    let need = install_need(&job, &Caller::new()).unwrap();
    let list = world.list();
    let packed: u64 = list.blocks.iter().map(|block| block.packed).sum();
    let patches = Clients::with(world.game.clone(), world.made.clone(), INSTALLED).download(34_801..=LATEST);
    assert_eq!((need.version, need.download), (v(INSTALLED), packed + patches));
    let files: u64 = list.files.iter().map(|file| file.size).sum();
    assert!((files + MARGIN..files + MARGIN + 2_000_000).contains(&need.room), "{}", need.room);

    // The room it takes is just what is asked for.
    let caller = Caller::new();
    caller.give_room(need.room - 1);
    let run = world.install(&caller);
    assert!(matches!(run.end, End::Refused(Reason::NotEnoughSpace { needed, .. }) if needed == need.room), "{run:?}");
    assert!(!world.root().parent().unwrap().exists());
    let caller = Caller::new();
    caller.give_room(need.room);
    assert_eq!(world.install(&caller).end, End::Done);
    assert_eq!(world.version(), Some(LATEST));

    // Without the patches there is still the install.
    world.made.fault("Client_Patch_File", Fault::Status(503));
    assert_eq!(install_need(&job, &Caller::new()).unwrap().download, packed);
}

/// Whenever it is paused, nothing that is there is fetched again: a block goes on from the
/// byte it was at, and one that is in place is not asked for.
#[test]
fn install_goes_on_after_a_pause() {
    let world = World::new();
    let list = world.list();
    let (mut pauses, mut within) = (0, 0);
    for times in 0..100 {
        let (parts, done) = (world.parts(), world.done());
        world.asked(&list);
        // While a block is fetched at first, and then ever later while they are unpacked.
        let (is_fetched, count) = (times < 6, AtomicU32::new(0));
        if is_fetched {
            // The list takes three requests. Of the first block only so much comes at once.
            let cut = |made: &Made| made.fault_times(install_path(), 1, Fault::Cut(20_000));
            world.made.at_request(install_path(), 4, cut);
        }
        let caller = Caller::stopping_when(move |moment| {
            let Moment::Write(path) = moment else { return false };
            let is_block = path.file_name().is_some_and(|name| name.to_string_lossy().starts_with("block-"));
            let is_ours = path.components().any(|part| part.as_os_str() == FOLDER);
            if is_fetched { is_block } else { !is_ours && count.fetch_add(1, Ordering::Relaxed) == times }
        });
        let run = world.install(&caller);
        for (number, from) in world.asked(&list) {
            assert!(!done.contains(&number), "{number} was in place");
            assert_eq!(from, parts.get(&number).copied().unwrap_or(0), "{number}");
            within += usize::from(from > 0);
        }
        if run.end == End::Done {
            break;
        }
        assert_eq!(run.end, End::Paused, "{run:?}");
        let (parts, done) = (world.parts(), world.done());
        if world.root().join(FOLDER).join("marker").exists() {
            assert_eq!(run.clients[0].folder, FolderState::HalfChanged);
            assert_eq!(world.state(), State::Broken(Broken::Unfinished));
            assert_eq!(version_in(&world.root()), Ok(None));
            // How far it is can be told without the server, after a restart too.
            let blocks = || done.iter().map(|number| &list.blocks[*number]);
            let fetched = blocks().map(|block| block.packed).sum::<u64>() + parts.values().sum::<u64>();
            let files = blocks().map(|block| block.files.len() as u32).sum();
            assert_eq!(install_begun(&world.root()), Some(InstallBegun { fetched, files }));
        } else {
            // It was paused among the patches, with the install in place.
            assert_eq!((world.state(), install_begun(&world.root())), (State::Whole, None));
        }
        pauses += 1;
    }
    assert!(pauses > 6 && within > 4, "{pauses} {within}");
    assert_eq!(install_begun(&world.root()), None);
    assert_eq!((world.version(), world.is_clean()), (Some(LATEST), true));
}

/// A small game, for what is done over and over.
fn small() -> Game {
    let files = [
        ("Run.exe", 7_000),
        ("Gersang.exe", 150_000),
        ("run.ico", 0),
        ("GerSangKR.ini", 300),
        ("XIGNCODE/x3.xem", 2_500),
        ("Online/Map/map.gcs", 160_000),
        ("Assets/Config/Option.dat", 700),
        ("Assets/Textures/UI/a.AGF", 170_000),
        ("Assets/Textures/UI/b.AGF", 5_000),
        ("Assets/Textures/UI/c.AGF", 180_000),
    ];
    let files = files.iter().map(|(path, len)| (path.to_string(), contents(path, INSTALLED, *len))).collect();
    let mut game = Game { installed: INSTALLED, install: files, patches: Default::default() };
    game.patch(INSTALLED, &[("Gersang.exe", 150_000)]);
    game.patch(LATEST, &[("Gersang.exe", 150_100), ("Assets/Textures/UI/b.AGF", 5_000)]);
    game
}

/// The PC may go down at any moment. The folder is then not there, unfinished or whole, and
/// says so, and the install goes on from there.
#[test]
fn killed_at_every_step_of_an_install() {
    let game = small();
    let made = Arc::new(Made::new(&game));
    let make = || World::with(&game, &made);
    let world = make();
    let caller = Caller::new();
    assert_eq!(world.install(&caller).end, End::Done);
    assert_eq!(world.version(), Some(LATEST));
    let steps: Vec<u32> = (0..caller.steps()).collect();
    assert!(steps.len() > 80, "{}", steps.len());
    each_in(&steps, make, |world, step| {
        let _ = fs::remove_dir_all(world.root().parent().unwrap());
        let dying = Caller::dying_at(*step);
        world.install(&dying);
        if !dying.has_died(*step, steps.len() as u32) {
            return;
        }
        let there = fs::read_dir(world.root()).is_ok_and(|mut items| items.next().is_some());
        if there {
            let settled = settle(&world.main(), Slot::Main, Path::new("none"), &Caller::new());
            assert!(settled.is_ok(), "{step}: {settled:?}");
        }
        match world.state() {
            State::Whole => assert!(matches!(world.version(), Some(INSTALLED | LATEST)), "{step}"),
            State::Broken(Broken::Unfinished) | State::Gone { .. } => {}
            State::Broken(Broken::Missing { .. }) if !world.root().join("Run.exe").exists() => {}
            state => panic!("{step}: {state:?}"),
        }
        let run = world.install(&Caller::new());
        assert_eq!(run.end, End::Done, "{step}");
        assert_eq!((world.version(), world.left()), (Some(LATEST), Vec::new()), "{step}");
    });
}

#[test]
fn line_that_breaks_or_brings_wrong_bytes_does_no_harm() {
    let world = World::new();
    let list = world.list();
    let first = &list.blocks[1];
    // The list takes three requests.
    let path = install_path();
    world.made.at_request(path, 4, move |made| made.fault_times(install_path(), 3, Fault::Cut(20_000)));
    world.asked(&list);
    assert_eq!(world.install(&Caller::new()).end, End::Done);
    assert_eq!((world.version(), world.asked(&list).len()), (Some(LATEST), list.blocks.len() + 3));

    // A block that comes damaged is fetched once more, and the others are not.
    let world = World::new();
    let at = first.at + first.packed / 2;
    world.made.at_request(path, 5, move |made| made.fault_times(install_path(), 1, Fault::Flip(at)));
    world.asked(&list);
    assert_eq!(world.install(&Caller::new()).end, End::Done);
    let mut asked = world.asked(&list);
    asked.sort_unstable();
    assert_eq!(asked, [&[(0, 0), (1, 0)], &(1..list.blocks.len()).map(|n| (n, 0)).collect::<Vec<_>>()[..]].concat());
    assert_eq!(world.version(), Some(LATEST));

    // It is damaged on the server. The others are kept for when it is not any more.
    let world = World::new();
    world.made.fault(path, Fault::Flip(at));
    let run = world.install(&Caller::new());
    assert!(matches!(failure(&run), Some(Reason::DamagedPatch { .. })), "{run:?}");
    assert_eq!(world.state(), State::Broken(Broken::Unfinished));
    world.made.heal();
    let (done, parts) = (world.done(), world.parts());
    assert!(!done.contains(&1));
    world.asked(&list);
    assert_eq!(world.install(&Caller::new()).end, End::Done);
    let asked = world.asked(&list);
    assert!(asked.iter().all(|(number, from)| !done.contains(number) && *from == *parts.get(number).unwrap_or(&0)));
    assert_eq!(world.version(), Some(LATEST));
}

/// The makers put up a newer install while the one before it is on its way. What the two have
/// in common is not fetched again, and nothing of the two is mixed.
#[test]
fn install_that_is_replaced_meanwhile_is_gone_on_with_as_the_new_one() {
    let world = World::new();
    let old = world.list();
    let mut newer = world.game.clone();
    // It is in the last of the blocks.
    newer.install.insert("zlib.dll".to_owned(), contents("zlib.dll", 1, 9_100));
    let bytes = Made::new(&newer).get(install_path()).unwrap();
    let put = bytes.clone();
    let last = 3 + old.blocks.len() as u32;
    world.made.at_request(install_path(), last, move |made| made.put(install_path(), put));
    let run = world.install(&Caller::new());
    assert_eq!(run.end, End::Done, "{run:?}");
    assert!(tree_of(&world.root()) == newer.at(LATEST) && world.is_clean());

    // The same while it is paused, with the first of the blocks in place.
    let world = World::new();
    world.made.limit(Some(2_000_000));
    let times = AtomicU32::new(0);
    let caller = Caller::stopping_when(move |moment| {
        matches!(moment, Moment::Move(_, to) if to.ends_with("work/install"))
            && times.fetch_add(1, Ordering::Relaxed) == 1
    });
    assert_eq!(world.install(&caller).end, End::Paused);
    assert!(!world.done().is_empty());
    world.made.put(install_path(), bytes);
    let list = world.list();
    world.asked(&list);
    assert_eq!(world.install(&Caller::new()).end, End::Done);
    assert!(world.asked(&list).len() < list.blocks.len());
    assert!(tree_of(&world.root()) == newer.at(LATEST) && world.is_clean());
}

/// F06: a virus scanner takes a file away right after it was written.
#[test]
fn f06_file_that_is_taken_away_is_written_again() {
    let world = World::new();
    let root = world.root();
    let times = Arc::new(AtomicU32::new(0));
    let count = times.clone();
    // The last block is the last to be put in place, mostly.
    let caller = Caller::watching(move |moment| {
        let is_end = matches!(moment, Moment::Move(_, to) if to.ends_with("work/install"));
        if is_end && root.join("Run.exe").exists() && count.fetch_add(1, Ordering::Relaxed) == 0 {
            let _ = fs::remove_file(root.join("Run.exe"));
        }
    });
    assert_eq!(world.install(&caller).end, End::Done);
    assert_eq!(world.version(), Some(LATEST));
    assert!(times.load(Ordering::Relaxed) > 0);

    // It does so every time.
    let world = World::new();
    let root = world.root();
    let caller = Caller::watching(move |moment| {
        if matches!(moment, Moment::Move(_, to) if to.ends_with("work/install")) {
            let _ = fs::remove_file(root.join("Run.exe"));
        }
    });
    let run = world.install(&caller);
    assert!(matches!(failure(&run), Some(Reason::Incomplete { paths }) if paths[0].as_str() == "Run.exe"), "{run:?}");
    assert_eq!(world.state(), State::Broken(Broken::Unfinished));
}

#[test]
fn full_drive_ends_it_and_what_is_there_stays() {
    let world = World::new();
    let full = |moment: &Moment| matches!(moment, Moment::Write(path) if path.ends_with("town.gbm"));
    let run = world.install(&Caller::failing_when(full, disk::DISK_FULL));
    assert!(matches!(run.end, End::Failed(Reason::NotEnoughSpace { .. })), "{run:?}");
    assert_eq!(world.state(), State::Broken(Broken::Unfinished));
    assert_eq!(world.install(&Caller::new()).end, End::Done);
    assert_eq!(world.version(), Some(LATEST));
}

#[test]
fn unfinished_install_is_nothing_else_and_can_be_deleted() {
    let world = World::new();
    let caller = Caller::new();
    caller.stop_at_step(60);
    assert_eq!(world.install(&caller).end, End::Paused);
    assert_eq!(world.state(), State::Broken(Broken::Unfinished));

    // It is not gone on with as another client, and none is made from it.
    let clients = Clients::with(world.game.clone(), world.made.clone(), LATEST);
    let made = make(&clients.clients, Slot::Third, &world.root(), Way::Copy, &Caller::new());
    assert_eq!(made, Err(Reason::Broken(Broken::Unfinished)));
    let second = world.dir.path().join("2");
    let made = make(&world.main(), Slot::Second, &second, Way::Copy, &Caller::new());
    assert_eq!(made, Err(Reason::Broken(Broken::Unfinished)));

    let deleted = delete(&clients.clients, &world.root(), &Caller::new());
    assert!(deleted.is_ok_and(|deleted| deleted.left.is_empty()));
    assert!(!world.root().exists());
}

#[test]
fn folder_that_is_something_else_is_not_installed_to() {
    let clients = Clients::new(LATEST);
    let go = |dir: &Path, clients_known: &[Client]| {
        let job = Job { server: &clients.server, clients: clients_known, records: &clients.records };
        install(&job, dir, &Caller::new())
    };
    let other = clients.path("photos");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("one.jpg"), "a photo").unwrap();
    assert!(matches!(go(&other, &[]).end, End::Refused(Reason::InTheWay { .. })));
    // It is in the folder of another client.
    let inside = clients.root(Slot::Third).join("new");
    let refusal = Refusal::OtherClient { slot: Slot::Third, how: Overlap::Inside };
    assert_eq!(go(&inside, &clients.clients).end, End::Refused(Reason::Refused(refusal)));
    // A client that was begun there is not the game.
    let begun = clients.path("begun");
    let caller = Caller::dying_when(|moment| matches!(moment, Moment::Create(path) if path.ends_with("Run.exe")));
    assert!(make(&clients.clients[..1], Slot::Second, &begun, Way::Copy, &caller).is_err());
    assert_eq!(go(&begun, &[]).end, End::Refused(Reason::Broken(Broken::Unfinished)));
    // Paths of the game would get longer than it can open.
    let long = clients.path(&"a".repeat(190 - clients.path("").as_os_str().len()));
    let run = go(&long, &[]);
    assert!(matches!(run.end, End::Refused(Reason::Refused(Refusal::TooLong))), "{run:?}");
    assert!(!inside.exists() && !long.exists() && other.join("one.jpg").exists());

    // A client that is there is patched and nothing else.
    clients.write(Slot::Third, 34_801);
    clients.made.take_asked();
    assert_eq!(go(clients.root(Slot::Third), &[]).end, End::Done);
    assert_eq!(clients.version(Slot::Third), Some(LATEST));
    assert!(clients.made.take_asked().iter().all(|asked| !asked.path.contains(install_path())));
}

/// Someone has started the official launcher in the folder that is not whole yet.
#[test]
fn program_that_runs_from_the_folder_is_waited_for() {
    let world = World::new();
    let caller = Caller::new();
    caller.run_after_asked(1, world.root().join("Run.exe"));
    let run = world.install(&caller);
    let used = InUse { others: vec![world.root()], ..InUse::default() };
    assert_eq!(run.end, End::Failed(Reason::InUse(used)));
    assert_eq!(world.state(), State::Broken(Broken::Unfinished));
    let list = world.list();
    world.asked(&list);
    assert_eq!(world.install(&Caller::new()).end, End::Done);
    assert_eq!((world.version(), world.asked(&list)), (Some(LATEST), Vec::new()));
}

/// The game is there and its patches are not: a client like any other.
#[test]
fn patches_that_fail_leave_an_installed_game() {
    let world = World::new();
    world.made.fault("_patchdata_", Fault::Status(503));
    let run = world.install(&Caller::new());
    assert!(matches!(run.end, End::Failed(Reason::Server(_)) | End::Refused(Reason::Server(_))), "{run:?}");
    assert_eq!((world.version(), world.state()), (Some(INSTALLED), State::Whole));
    world.made.heal();
    assert_eq!(world.install(&Caller::new()).end, End::Done);
    assert_eq!(world.version(), Some(LATEST));
}

/// The clients that were linked to a folder that is gone lead to the new one once it is there.
#[test]
fn linked_client_of_a_folder_that_is_installed_anew_has_to_be_fitted() {
    let clients = Clients::new(34_803);
    fs::remove_dir_all(clients.root(Slot::Main)).unwrap();
    let run = install(&clients.job(), clients.root(Slot::Main), &Caller::new());
    assert_eq!((run.end, run.clients.len()), (End::Done, 1));
    let state = |slot| look(&clients.clients, slot, &clients.records).state;
    assert_eq!((state(Slot::Main), state(Slot::Second)), (State::Whole, State::NeedsFit));
    let run = crate::patch::patch(&clients.job(), &[Slot::Main, Slot::Second], Until::Applied, &Caller::new());
    assert_eq!(run.end, End::Done);
    assert_eq!([Slot::Main, Slot::Second].map(|slot| clients.version(slot)), [Some(LATEST); 2]);
}

#[test]
fn stages_follow_each_other() {
    let world = World::new();
    let caller = Caller::new();
    assert_eq!(world.install(&caller).end, End::Done);
    let stages: Vec<Stage> = caller
        .events()
        .into_iter()
        .filter_map(|event| if let Event::Stage(stage) = event { Some(stage) } else { None })
        .collect();
    assert_eq!(
        stages,
        [Stage::Plan, Stage::Unpack, Stage::Settle, Stage::Plan, Stage::Download, Stage::Apply(Slot::Main)]
    );
}
