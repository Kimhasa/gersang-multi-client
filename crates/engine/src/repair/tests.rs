//! Clients with damaged files, and what mending makes of them.

use std::fs;
use std::path::PathBuf;

use gmc_stage::{Fault, Files, Game, install_path};

use super::*;
use crate::check::{Checked, check};
use crate::host::Moment;
use crate::look::{Hint, State, look};
use crate::patch::patch;
use crate::reason::{Broken, InUse};
use crate::run::{Done, End, FolderState};
use crate::settle::{Settled, forget_kept, settle};
use crate::testing::{Caller, Clients, each_in, tree_of, v, write_tree};

const LATEST: u32 = 34_804;
/// A file of every sort: brought by the last patch, brought by one before it, and only in the
/// install; a program, which each client has for itself; and a file with settings.
const LAST: &str = "Assets/Sounds/BGM/town.gbm";
const EARLIER: &str = "Online/Map/003.gcs";
const INSTALLED: &str = "Assets/Textures/UI/a.AGF";
const PROGRAM: &str = "Gersang.exe";
const SETTINGS: &str = "Assets/Config/Option.dat";

fn go(world: &Clients) -> Checked {
    check(&world.job(), &Slot::ALL, &Caller::new())
}

fn mend(world: &Clients, found: &Checked, caller: &Caller) -> Run {
    repair(&world.job(), &found.clients, Blocks::Fetch, caller)
}

fn damage(world: &Clients, slot: Slot, paths: &[&str]) {
    for path in paths {
        fs::write(world.root(slot).join(path), format!("no {path}")).unwrap();
    }
}

fn kept(world: &Clients, slot: Slot) -> Vec<String> {
    tree_of(&world.root(slot).join(".gersang-multi-client/work/kept")).into_keys().collect()
}

fn state(world: &Clients, slot: Slot) -> State {
    look(&world.clients, slot, &world.records).state
}

/// How many bytes were asked for of the blocks of the install since this was last asked, and
/// of the patches.
fn fetched(world: &Clients) -> (u64, u64) {
    let install = world.server.install(&|| false).unwrap();
    let end = install.blocks.iter().map(|block| block.at + block.packed).max().unwrap();
    let (mut blocks, mut patches) = (0, 0);
    for asked in world.made.take_asked().into_iter().filter(|asked| asked.status == 206) {
        let range = asked.range.unwrap();
        let Some((from, to)) = range.strip_prefix("bytes=").and_then(|range| range.split_once('-')) else { continue };
        let (Ok(from), Ok(to)) = (from.parse::<u64>(), to.parse::<u64>()) else { continue };
        if asked.path.contains("_patchdata_") {
            patches += to + 1 - from;
        } else if asked.path.contains(install_path()) && from >= 32 && from < end {
            blocks += to + 1 - from;
        }
    }
    (blocks, patches)
}

#[test]
fn damaged_files_are_put_in_place_anew() {
    let world = Clients::new(LATEST);
    damage(&world, Slot::Main, &[LAST, EARLIER, INSTALLED, PROGRAM]);
    fs::remove_file(world.root(Slot::Main).join(SETTINGS)).unwrap();
    damage(&world, Slot::Second, &[PROGRAM]);
    damage(&world, Slot::Third, &[LAST, EARLIER, INSTALLED, PROGRAM]);
    fs::remove_file(world.root(Slot::Third).join(SETTINGS)).unwrap();
    let found = go(&world);
    let counts: Vec<usize> = found.clients.iter().map(|client| client.damaged.len()).collect();
    assert_eq!(counts, [5, 1, 5]);

    fetched(&world);
    let caller = Caller::new();
    let done = mend(&world, &found, &caller);
    assert_eq!((&done.end, done.target), (&End::Done, None), "{done:?}");
    let results: Vec<_> = done.clients.iter().map(|client| (client.result.clone(), client.folder)).collect();
    assert_eq!(results, [5, 1, 5].map(|count| (Ok(Done::Mended(count)), FolderState::Changed)));
    for slot in Slot::ALL {
        assert_eq!(world.version(slot), Some(LATEST), "{slot:?}");
        let looked = look(&world.clients, slot, &world.records);
        assert_eq!(looked.state, State::Whole, "{slot:?}");
        // The dates of the main client's programs are others now, and that is no news.
        assert!(!looked.hints.iter().any(|hint| matches!(hint, Hint::MainChanged { .. })), "{looked:?}");
    }
    assert_eq!(kept(&world, Slot::Main), [INSTALLED, LAST, PROGRAM, EARLIER].map(String::from).as_slice().sorted());
    assert_eq!(caller.progress().last().unwrap().overall, 1.0);

    // Each file has come over the line once. The settings came from the linked client, which
    // has some of its own. The check does not go that far.
    let (blocks, patches) = fetched(&world);
    let from_server = found.clients[0].damaged.iter().filter(|damage| damage.path.as_str() != SETTINGS);
    let mut told: Vec<Mend> = from_server.map(|damage| damage.mend).collect();
    told.sort_by_key(|mend| format!("{mend:?}"));
    told.dedup();
    let sum = |alone: bool| -> u64 {
        let bytes = |mend: &Mend| match mend {
            Mend::Alone { bytes } if alone => *bytes,
            Mend::Block { bytes, .. } if !alone => *bytes,
            _ => 0,
        };
        told.iter().map(bytes).sum()
    };
    assert_eq!(blocks, sum(false));
    assert!((sum(true)..sum(true) + 400_000).contains(&patches), "{patches} for {}", sum(true));

    let again = go(&world);
    assert!(again.clients.iter().all(|client| client.failed.is_none() && client.damaged.is_empty()), "{again:?}");
    for slot in Slot::ALL {
        assert!(forget_kept(&world.clients, slot, &Caller::new()).unwrap() > 0);
        assert!(world.is_clean(slot), "{slot:?}");
    }
    // What was found is of no meaning any more, and does no harm either.
    let nothing = mend(&world, &found, &Caller::new());
    assert!(nothing.clients.iter().all(|client| client.result == Ok(Done::Mended(0))), "{nothing:?}");
    assert_eq!((nothing.end, world.versions()), (End::Done, [Some(LATEST); 3]));
}

trait Sorted {
    fn sorted(&self) -> Vec<String>;
}

impl Sorted for [String] {
    fn sorted(&self) -> Vec<String> {
        let mut all = self.to_vec();
        all.sort();
        all
    }
}

/// The copy has what the main client lacks: nothing but the lists is asked of the server.
#[test]
fn files_that_another_client_has_are_copied_from_it() {
    let world = Clients::new(LATEST);
    damage(&world, Slot::Main, &[LAST, INSTALLED]);
    let found = go(&world);
    assert!(found.clients[0].damaged.iter().all(|damage| damage.mend == Mend::Alone { bytes: 0 }), "{found:?}");
    fetched(&world);
    assert_eq!(mend(&world, &found, &Caller::new()).end, End::Done);
    assert_eq!((world.versions(), fetched(&world)), ([Some(LATEST); 3], (0, 0)));

    // A client that runs is not read, and what has to be fetched is fetched.
    damage(&world, Slot::Third, &[LAST, INSTALLED]);
    let found = go(&world);
    let caller = Caller::new();
    caller.run(world.root(Slot::Main).join("Gersang.exe"));
    assert_eq!(mend(&world, &found, &caller).end, End::Done);
    let (blocks, patches) = fetched(&world);
    assert!(world.versions() == [Some(LATEST); 3] && blocks > 0 && patches > 0);
}

/// F07: the makers of the game hand out a fix by other ways than a patch. The check only tells
/// that the file is another one, and mending keeps it.
#[test]
fn f07_file_that_only_differed_is_kept() {
    let world = Clients::new(LATEST);
    for text in ["a hot fix", "damaged later"] {
        fs::write(world.root(Slot::Main).join(PROGRAM), text).unwrap();
        let found = go(&world);
        assert_eq!(found.clients[0].damaged.len(), 1);
        assert_eq!(mend(&world, &found, &Caller::new()).end, End::Done);
        assert_eq!(world.version(Slot::Main), Some(LATEST));
        // The one that was kept first is nearer to what the user had.
        let path = world.root(Slot::Main).join(".gersang-multi-client/work/kept").join(PROGRAM);
        assert_eq!(fs::read(path).unwrap(), b"a hot fix");
    }
    let hints = look(&world.clients, Slot::Main, &world.records).hints;
    assert_eq!(hints, [Hint::Kept { bytes: 9 }]);
    // A patch goes on as ever, and leaves what is kept alone.
    let mut game = world.game.clone();
    game.patch(34_805, &[(PROGRAM, 184_000)]);
    world.made.publish(&game);
    assert_eq!(patch(&world.job(), &Slot::ALL, Until::Applied, &Caller::new()).end, End::Done);
    assert_eq!(kept(&world, Slot::Main), [PROGRAM]);
}

#[test]
fn files_that_take_a_block_can_be_left() {
    let world = Clients::new(LATEST);
    for slot in [Slot::Main, Slot::Third] {
        damage(&world, slot, &[LAST, INSTALLED]);
    }
    let found = go(&world);
    let done = repair(&world.job(), &found.clients, Blocks::Leave, &Caller::new());
    assert_eq!(done.end, End::Done);
    assert!(done.clients.iter().all(|client| client.result == Ok(Done::Mended(1))), "{done:?}");
    assert_eq!(fetched(&world).0, 0);
    let left = go(&world);
    let paths = |checked: &Checked| {
        let damaged = checked.clients.iter().flat_map(|client| &client.damaged);
        damaged.map(|damage| damage.path.to_string()).collect::<Vec<_>>()
    };
    assert_eq!(paths(&left), [INSTALLED, INSTALLED]);

    // One client was said to have it, and has it no more.
    fs::write(world.root(Slot::Third).join(INSTALLED), &world.game.install[INSTALLED]).unwrap();
    let found = go(&world);
    damage(&world, Slot::Third, &[INSTALLED]);
    let done = repair(&world.job(), &found.clients, Blocks::Leave, &Caller::new());
    let path = gmc_game::GamePath::new(INSTALLED).unwrap();
    assert_eq!(done.end, End::Failed(Reason::Incomplete { paths: vec![path] }), "{done:?}");
}

#[test]
fn mending_goes_on_after_a_pause() {
    let world = Clients::new(LATEST);
    let all = [LAST, EARLIER, INSTALLED, PROGRAM, "Assets/Textures/UI/g.AGF", "DLL/net.dll"];
    damage(&world, Slot::Main, &all);
    damage(&world, Slot::Third, &all);
    let found = go(&world);
    let mut pauses = 0;
    for times in (10..).step_by(12) {
        let caller = Caller::new();
        caller.stop_after_asked(times);
        let run = mend(&world, &found, &caller);
        if run.end == End::Done {
            break;
        }
        assert_eq!(run.end, End::Paused, "{run:?}");
        // A client is mended as a whole or not at all.
        for slot in [Slot::Main, Slot::Third] {
            let mended = world.version(slot) == Some(LATEST);
            assert!(
                mended || all.iter().all(|path| fs::read(world.root(slot).join(path)).unwrap().starts_with(b"no "))
            );
        }
        pauses += 1;
    }
    assert!(pauses > 4, "{pauses}");
    assert_eq!(world.versions(), [Some(LATEST); 3]);
}

/// The PC may go down at any moment of a mending. Each client then has all of its old files,
/// or all of the new ones, and the linked one is as whole as it was.
#[test]
fn killed_at_every_step_of_a_mending() {
    let game = Game::new();
    let made = std::sync::Arc::new(gmc_stage::Stage::new(&game));
    let make = || Clients::with(game.clone(), made.clone(), LATEST);
    let all = [LAST, INSTALLED, PROGRAM];
    let prepare = |world: &Clients| {
        damage(world, Slot::Main, &all);
        damage(world, Slot::Second, &[PROGRAM]);
        go(world)
    };
    let world = make();
    let caller = Caller::new();
    let found = prepare(&world);
    assert_eq!(mend(&world, &found, &caller).end, End::Done);
    let steps: Vec<u32> = (0..caller.steps()).collect();
    assert!(steps.len() > 40, "{}", steps.len());
    each_in(&steps, make, |world, step| {
        world.reset(LATEST);
        let found = prepare(world);
        let damaged = [Slot::Main, Slot::Second].map(|slot| world.tree(slot));
        let dying = Caller::dying_at(*step);
        mend(world, &found, &dying);
        if !dying.has_died(*step, steps.len() as u32) {
            return;
        }
        for slot in Slot::ALL {
            let settled = settle(&world.clients, slot, &world.records, &Caller::new());
            assert!(settled.is_ok(), "{step}: {settled:?}");
            assert_eq!(state(world, slot), State::Whole, "{step}: {slot:?}");
        }
        for (slot, damaged) in [Slot::Main, Slot::Second].into_iter().zip(&damaged) {
            assert!(world.version(slot) == Some(LATEST) || world.tree(slot) == *damaged, "{step}: {slot:?}");
        }
        assert_eq!(mend(world, &found, &Caller::new()).end, End::Done, "{step}");
        assert_eq!(world.versions(), [Some(LATEST); 3], "{step}");
    });
}

/// A client in which the official launcher went on after a patch of the app was cut off. It
/// says that it is of the newest version, and three files are of the one before.
fn mixed(world: &Clients) {
    let caller =
        Caller::dying_when(|moment| matches!(moment, Moment::Move(_, to) if to.ends_with("Online/Map/003.gcs")));
    patch(&world.job(), &[Slot::Main], Until::Applied, &caller);
    assert!(caller.is_dead());
    let mut tree = world.wanted(Slot::Main, LATEST);
    let old = world.wanted(Slot::Main, 34_800);
    for path in [LAST, PROGRAM, INSTALLED] {
        tree.insert(path.to_owned(), old[path].clone());
    }
    fs::write(world.root(Slot::Main).join(INSTALLED), "no texture").unwrap();
    tree.remove(INSTALLED);
    write_tree(world.root(Slot::Main), &tree);
}

#[test]
fn folder_that_was_changed_outside_is_mended() {
    let world = Clients::new(34_800);
    mixed(&world);
    let settled = settle(&world.clients, Slot::Main, &world.records, &Caller::new());
    assert_eq!(settled, Err(Reason::ChangedOutside));
    assert_eq!(state(&world, Slot::Main), State::Broken(Broken::ChangedOutside));
    let refused = patch(&world.job(), &[Slot::Main], Until::Applied, &Caller::new());
    assert_eq!(refused.client(Slot::Main).unwrap().result, Err(Reason::ChangedOutside));

    let found = check(&world.job(), &[Slot::Main], &Caller::new());
    let paths: Vec<&str> = found.clients[0].damaged.iter().map(|damage| damage.path.as_str()).collect();
    assert_eq!(paths, [LAST, INSTALLED, PROGRAM]);
    // Leaving one of them leaves the folder as unfit for use as it was.
    let partial = repair(&world.job(), &found.clients, Blocks::Leave, &Caller::new());
    assert!(partial.clients[0].result.is_ok(), "{partial:?}");
    let left = check(&world.job(), &[Slot::Main], &Caller::new()).clients[0].damaged.len();
    if left > 0 {
        assert_eq!(state(&world, Slot::Main), State::Broken(Broken::ChangedOutside));
    }
    assert_eq!(mend(&world, &found, &Caller::new()).end, End::Done);
    assert_eq!((state(&world, Slot::Main), world.version(Slot::Main)), (State::Whole, Some(LATEST)));
}

/// A file that could not be read may be of the other version. Mending the rest is no reason to
/// take the folder for a whole one.
#[test]
fn folder_with_a_file_nobody_could_read_is_not_whole_after_mending() {
    use std::os::windows::fs::OpenOptionsExt;
    let world = Clients::new(34_800);
    mixed(&world);
    // One that the patch that was cut off has nothing to do with, and that has the right length.
    let path = world.root(Slot::Main).join(INSTALLED);
    fs::write(&path, vec![b'x'; world.wanted(Slot::Main, LATEST)[INSTALLED].len()]).unwrap();
    let held = fs::OpenOptions::new().read(true).share_mode(0).open(path).unwrap();
    let found = check(&world.job(), &[Slot::Main], &Caller::new());
    drop(held);
    assert_eq!((found.clients[0].damaged.len(), found.clients[0].unread), (2, 1));
    assert_eq!(mend(&world, &found, &Caller::new()).end, End::Done);
    assert_eq!(state(&world, Slot::Main), State::Broken(Broken::ChangedOutside));
    let found = check(&world.job(), &[Slot::Main], &Caller::new());
    assert_eq!(found.clients[0].damaged.len(), 1);
    assert_eq!(mend(&world, &found, &Caller::new()).end, End::Done);
    assert_eq!((state(&world, Slot::Main), world.version(Slot::Main)), (State::Whole, Some(LATEST)));
}

/// However often it is cut off, such a folder does not look whole before it is.
#[test]
fn killed_at_every_step_of_mending_a_folder_that_was_changed_outside() {
    let game = Game::new();
    let made = std::sync::Arc::new(gmc_stage::Stage::new(&game));
    let make = || Clients::with(game.clone(), made.clone(), 34_800);
    let find = |world: &Clients| check(&world.job(), &[Slot::Main], &Caller::new());
    let world = make();
    mixed(&world);
    let (found, caller) = (find(&world), Caller::new());
    assert_eq!(mend(&world, &found, &caller).end, End::Done);
    let steps: Vec<u32> = (0..caller.steps()).collect();
    each_in(&steps, make, |world, step| {
        world.reset(34_800);
        mixed(world);
        let found = find(world);
        let dying = Caller::dying_at(*step);
        mend(world, &found, &dying);
        if !dying.has_died(*step, steps.len() as u32) {
            return;
        }
        let looks_whole = |world: &Clients| {
            let settled = settle(&world.clients, Slot::Main, &world.records, &Caller::new());
            let is_whole = state(world, Slot::Main) == State::Whole;
            assert_eq!(settled.is_ok(), is_whole, "{step}: {settled:?}");
            is_whole
        };
        assert!(!looks_whole(world) || world.version(Slot::Main) == Some(LATEST), "{step}");
        // What was found before may not be all there is to it by now.
        let found = find(world);
        assert_eq!(found.end, End::Done, "{step}: {found:?}");
        if !found.clients[0].damaged.is_empty() {
            assert_eq!(mend(world, &found, &Caller::new()).end, End::Done, "{step}");
        }
        assert!(looks_whole(world) && world.version(Slot::Main) == Some(LATEST), "{step}");
    });
}

/// The version is still the old one, but a file that was moved is neither the old nor the new
/// one. The old files are in the folder, moved aside, and need not be fetched.
#[test]
fn files_that_lie_aside_are_used_again() {
    let world = Clients::new(34_800);
    let caller = Caller::dying_when(|moment| matches!(moment, Moment::Move(_, to) if to.ends_with("Online/vsn.dat")));
    patch(&world.job(), &[Slot::Main], Until::Applied, &caller);
    fs::write(world.root(Slot::Main).join(PROGRAM), "someone's own").unwrap();
    // The other copy is no help here.
    fs::remove_dir_all(world.root(Slot::Third)).unwrap();
    let found = check(&world.job(), &[Slot::Main], &Caller::new());
    let client = &found.clients[0];
    assert_eq!((client.version, client.failed.clone()), (Some(v(34_800)), None));
    assert!(client.damaged.len() > 5, "{client:?}");
    fetched(&world);
    let done = repair(&world.job(), &found.clients, Blocks::Fetch, &Caller::new());
    assert_eq!((done.end, fetched(&world)), (End::Done, (0, 0)));
    assert_eq!(state(&world, Slot::Main), State::Whole);
    // What the patch had brought anew is nobody's now, and does no harm.
    let mut tree = world.tree(Slot::Main);
    tree.retain(|path, _| world.wanted(Slot::Main, 34_800).contains_key(path));
    assert_eq!(tree, world.wanted(Slot::Main, 34_800));
    assert_eq!(patch(&world.job(), &[Slot::Main], Until::Applied, &Caller::new()).end, End::Done);
    assert_eq!(world.version(Slot::Main), Some(LATEST));
}

/// F06: a virus scanner took files away right after they were put in place. The app is told by
/// the patch or by settling, and mending brings them back.
#[test]
fn f06_programs_that_were_taken_away_are_brought_back() {
    let world = Clients::new(LATEST);
    for slot in Slot::ALL {
        fs::remove_file(world.root(slot).join(PROGRAM)).unwrap();
        fs::remove_file(world.root(slot).join("Run.exe")).unwrap();
        assert!(matches!(state(&world, slot), State::Broken(Broken::Missing { .. })), "{slot:?}");
    }
    let found = go(&world);
    assert!(found.clients.iter().all(|client| client.failed.is_none() && client.damaged.len() == 2), "{found:?}");
    assert_eq!(mend(&world, &found, &Caller::new()).end, End::Done);
    assert_eq!(world.versions(), [Some(LATEST); 3]);
    assert!(Slot::ALL.iter().all(|slot| state(&world, *slot) == State::Whole));
}

/// The launcher is fetched from the patch that brings it under another name.
#[test]
fn launcher_is_mended_from_the_patch_that_brought_it() {
    let mut game = Game::new();
    game.patch(34_805, &[("run2.exe", 71_000), (PROGRAM, 184_000)]);
    let world = Clients::of(game, 34_805);
    for slot in Slot::ALL {
        damage(&world, slot, &["Run.exe"]);
    }
    let found = go(&world);
    fetched(&world);
    assert_eq!(mend(&world, &found, &Caller::new()).end, End::Done);
    assert_eq!(world.versions(), [Some(34_805); 3]);
    let (blocks, patches) = fetched(&world);
    assert!(blocks == 0 && (1..80_000).contains(&patches), "{blocks} {patches}");
}

#[test]
fn what_stands_in_the_way_is_told_and_nothing_is_changed() {
    let world = Clients::new(LATEST);
    let all = [LAST, INSTALLED, PROGRAM];
    for slot in [Slot::Main, Slot::Third] {
        damage(&world, slot, &all);
    }
    let found = go(&world);
    let before = Slot::ALL.map(|slot| world.tree(slot));
    let unchanged = || Slot::ALL.map(|slot| world.tree(slot)) == before;
    let result = |run: &Run, slot| run.client(slot).unwrap().result.clone();

    // No room.
    let caller = Caller::new();
    caller.give_room(1000);
    let run = mend(&world, &found, &caller);
    assert!(matches!(run.end, End::Failed(Reason::NotEnoughSpace { .. })) && unchanged(), "{run:?}");

    // The block is damaged on the server, whoever asks for it.
    let whole = world.made.get(install_path()).unwrap();
    let Some(Mend::Block { block, .. }) =
        found.clients[0].damaged.iter().map(|damage| damage.mend).find(|mend| matches!(mend, Mend::Block { .. }))
    else {
        panic!("{found:?}")
    };
    let mut broken = whole.clone();
    let at = world.server.install(&|| false).unwrap().blocks[block as usize].at as usize;
    broken[at + 40..at + 60].fill(0x55);
    world.made.put(install_path(), broken);
    let run = mend(&world, &found, &Caller::new());
    assert!(matches!(&run.end, End::Failed(Reason::DamagedPatch { path }) if path.as_str() == INSTALLED), "{run:?}");
    assert!(unchanged());

    // The line fails for good, or the install is replaced while a block of it comes in.
    world.made.put(install_path(), whole.clone());
    world.made.fault("_patchdata_", Fault::Status(503));
    let run = mend(&world, &found, &Caller::new());
    assert!(
        matches!(run.end, End::Refused(Reason::Server(_)) | End::Failed(Reason::Server(_))) && unchanged(),
        "{run:?}"
    );
    world.made.heal();

    // The linked client runs: the main one is left alone, and the copy is not.
    let caller = Caller::new();
    caller.run(world.root(Slot::Second).join(PROGRAM));
    let run = mend(&world, &found, &caller);
    let used = Reason::InUse(InUse { clients: vec![Slot::Second], ..InUse::default() });
    assert_eq!((result(&run, Slot::Main), result(&run, Slot::Third)), (Err(used), Ok(Done::Mended(3))));
    assert_eq!((world.version(Slot::Main), world.version(Slot::Third)), (None, Some(LATEST)));

    // The main client was patched since it was checked.
    let mut game = world.game.clone();
    game.patch(34_805, &[(PROGRAM, 184_000)]);
    world.made.publish(&game);
    game.write(34_805, world.root(Slot::Main)).unwrap();
    let run = mend(&world, &found, &Caller::new());
    assert_eq!(result(&run, Slot::Main), Err(Reason::ChangedOutside));
}

/// The install is replaced by a newer one while a block of it is fetched.
#[test]
fn install_that_is_replaced_meanwhile_is_read_anew() {
    let world = Clients::new(LATEST);
    for slot in [Slot::Main, Slot::Third] {
        damage(&world, slot, &[INSTALLED, "Assets/Textures/UI/g.AGF"]);
    }
    let found = go(&world);
    let mut newer = world.game.clone();
    let files: Files = world.game.at(LATEST).into_iter().filter(|(path, _)| path != gmc_stage::MARK).collect();
    (newer.installed, newer.install) = (LATEST, files);
    let other = gmc_stage::Stage::new(&newer).get(install_path()).unwrap();
    // The first three requests are for the list.
    world.made.at_request(install_path(), 4, move |made| made.put(install_path(), other));
    let run = mend(&world, &found, &Caller::new());
    assert_eq!((run.end, world.versions()), (End::Done, [Some(LATEST); 3]));
}

/// What a patch lays ready for later is not in the way of a mending, and the other way round.
#[test]
fn mending_and_a_patch_that_lies_ready_do_not_mix() {
    let world = Clients::new(34_803);
    damage(&world, Slot::Main, &[INSTALLED, "Assets/Textures/UI/g.AGF"]);
    let ready = patch(&world.job(), &Slot::ALL, Until::Ready, &Caller::new());
    assert_eq!(ready.end, End::Done);
    let found = go(&world);
    assert_eq!(found.clients[0].damaged.len(), 2);
    let dying = Caller::dying_when(|moment| matches!(moment, Moment::Create(path) if path.ends_with("journal")));
    mend(&world, &found, &dying);
    // What waits belongs to the mending now, and is no patch that could be applied.
    let settled = settle(&world.clients, Slot::Main, &world.records, &Caller::new());
    assert_eq!(settled, Ok(Settled::Clean));
    assert_eq!(look(&world.clients, Slot::Main, &world.records).prepared, None);
    let run = patch(&world.job(), &Slot::ALL, Until::Applied, &Caller::new());
    assert_eq!(run.end, End::Done);
    let found = go(&world);
    assert_eq!(found.clients[0].damaged.len(), 2);
    assert_eq!(mend(&world, &found, &Caller::new()).end, End::Done);
    assert_eq!(world.versions(), [Some(LATEST); 3]);
}

#[test]
fn link_in_the_main_client_is_not_written_through() {
    let world = Clients::new(LATEST);
    let (folder, elsewhere): (PathBuf, PathBuf) =
        (world.root(Slot::Main).join("Assets/Textures"), world.path("elsewhere"));
    fs::rename(&folder, &elsewhere).unwrap();
    crate::disk::make_junction(&folder, &elsewhere).unwrap();
    fs::write(elsewhere.join("UI/a.AGF"), "rubbish").unwrap();
    // It is found, for the game reads it.
    let found = check(&world.job(), &[Slot::Main], &Caller::new());
    assert_eq!(found.clients[0].damaged.len(), 1, "{found:?}");
    let run = mend(&world, &found, &Caller::new());
    let path = gmc_game::GamePath::new("Assets/Textures").unwrap();
    assert_eq!(run.clients[0].result, Err(Reason::LinkInside { path }));
    assert_eq!(fs::read(elsewhere.join("UI/a.AGF")).unwrap(), b"rubbish");
}
