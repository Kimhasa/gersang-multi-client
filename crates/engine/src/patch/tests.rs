//! Whole runs: three clients, a server on this PC, and everything that can go wrong between
//! them.

use std::fs;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use gmc_stage::{Fault, Game, bundle_path, contents};

use super::*;
use crate::host::Moment;
use crate::look::{Hint, State, look};
use crate::reason::Broken;
use crate::testing::{Caller, Clients, each_in, v};

const ALL: [Slot; 3] = Slot::ALL;
const LATEST: u32 = 34_804;

fn run(world: &Clients, targets: &[Slot], caller: &Caller) -> Run {
    patch(&world.job(), targets, Until::Applied, caller)
}

fn result(run: &Run, slot: Slot) -> &Result<Done, Reason> {
    &run.client(slot).unwrap().result
}

fn whats(world: &Clients) -> Vec<What> {
    survey(&world.job(), &Caller::new()).unwrap().clients.into_iter().map(|need| need.what).collect()
}

#[test]
fn all_kinds_of_clients_are_patched_in_one_go() {
    let world = Clients::new(34_800);
    let download = world.download(34_801..=LATEST);
    let found = survey(&world.job(), &Caller::new()).unwrap();
    assert_eq!((found.latest, found.download, found.files), (v(LATEST), download, 10));
    assert!(found.clients.iter().all(|need| matches!(need.what, What::Patch { target, .. } if target == v(LATEST))));

    let caller = Caller::new();
    world.bodies();
    let done = run(&world, &ALL, &caller);
    assert_eq!((&done.end, done.target), (&End::Done, Some(v(LATEST))), "{done:?}");
    for slot in ALL {
        let client = done.client(slot).unwrap();
        assert_eq!((&client.result, client.folder), (&Ok(Done::Patched(v(LATEST))), FolderState::Changed));
        assert_eq!(world.tree(slot), world.wanted(slot, LATEST), "{slot:?}");
        assert!(world.is_clean(slot), "{slot:?}");
        assert_eq!(look(&world.clients, slot, &world.records).state, State::Whole);
    }
    // Every file has come over the line once. What lies between them is let come in too.
    let bodies = world.bodies();
    let sent: u64 = bodies.iter().map(|(_, from, to)| to - from).sum();
    let all = world.made.get(&bundle_path(34_801)).unwrap().len() as u64;
    assert_eq!(bodies.len(), 3, "{bodies:?}");
    assert!((download..download + all).contains(&sent), "{sent} for {download}");
    let last = *caller.progress().last().unwrap();
    assert_eq!(last.overall, 1.0);

    assert_eq!(whats(&world), [What::Nothing, What::Nothing, What::Nothing]);
    let again = run(&world, &ALL, &Caller::new());
    assert_eq!(again.end, End::Done);
    assert!(again.clients.iter().all(|client| client.result == Ok(Done::UpToDate(v(LATEST)))));
}

#[test]
fn each_client_gets_what_its_own_version_lacks() {
    let world = Clients::new(34_803);
    fs::remove_dir_all(world.root(Slot::Third)).unwrap();
    world.write(Slot::Third, 34_800);
    let needs = whats(&world);
    let download = |what: &What| if let What::Patch { download, .. } = what { *download } else { panic!("{what:?}") };
    assert!(download(&needs[0]) < download(&needs[2]) && download(&needs[1]) < download(&needs[0]), "{needs:?}");
    // The main client takes the linked one along, and nobody else.
    let done = run(&world, &[Slot::Main], &Caller::new());
    assert_eq!((done.end, done.clients.len()), (End::Done, 2));
    assert_eq!(world.versions(), [Some(LATEST), Some(LATEST), Some(34_800)]);
    // The copy finds everything it needs with the main client.
    world.bodies();
    assert_eq!(run(&world, &[Slot::Third], &Caller::new()).end, End::Done);
    assert_eq!((world.versions(), world.bodies()), ([Some(LATEST); 3], vec![]));
}

/// Everything is fetched while the game runs, and put in place later without the server.
#[test]
fn files_are_laid_ready_while_the_game_runs() {
    let world = Clients::new(34_800);
    let caller = Caller::new();
    caller.run(world.root(Slot::Main).join("Gersang.exe"));
    let ready = patch(&world.job(), &ALL, Until::Ready, &caller);
    assert_eq!(ready.end, End::Done, "{ready:?}");
    assert!(ready.clients.iter().all(|client| client.result == Ok(Done::Ready(v(LATEST)))));
    assert_eq!(world.versions(), [Some(34_800); 3]);
    let prepared = look(&world.clients, Slot::Main, &world.records).prepared.unwrap();
    assert_eq!((prepared.files, prepared.target, prepared.fetched), (prepared.of_files, v(LATEST), prepared.to_fetch));

    // The game still runs: only the copy, which nobody uses, is patched.
    let found = run(&world, &ALL, &caller);
    assert!(
        matches!(result(&found, Slot::Main), Err(Reason::InUse(used)) if used.clients == [Slot::Main]),
        "{found:?}"
    );
    assert_eq!(result(&found, Slot::Second), &Err(Reason::MainFirst));
    assert_eq!(world.versions(), [Some(34_800), Some(34_800), Some(LATEST)]);

    caller.stop_all();
    world.bodies();
    assert_eq!(run(&world, &ALL, &caller).end, End::Done);
    assert_eq!((world.versions(), world.bodies()), ([Some(LATEST); 3], vec![]));
}

/// Paused again and again, a few files at a time. What was fetched is not asked for again.
#[test]
fn pause_costs_nothing_that_was_fetched() {
    let world = Clients::new(34_800);
    world.made.limit(Some(1_000_000));
    let (mut runs, mut ready) = (0, 0);
    let done = loop {
        // The first file that is there is the last it waits for.
        let is_file = |path: &Path| path.parent().is_some_and(|dir| dir.ends_with("new"));
        let caller = Caller::stopping_when(move |moment| matches!(moment, Moment::Flush(path) if is_file(path)));
        let found = run(&world, &ALL, &caller);
        runs += 1;
        if found.end != End::Paused {
            break found;
        }
        assert!(found.clients.iter().any(|client| client.result == Err(Reason::Stopped)), "{found:?}");
        let files = |slot| look(&world.clients, slot, &world.records).prepared.map_or(0, |prepared| prepared.files);
        let now: u32 = ALL.map(files).iter().sum();
        assert!(now > ready || world.version(Slot::Main) == Some(LATEST), "{now} after {ready} in run {runs}");
        ready = now;
    };
    assert_eq!((done.end, world.versions()), (End::Done, [Some(LATEST); 3]));
    assert!(runs > 3, "{runs}");
}

/// The PC may go down at any moment of a run over all three clients. Settled at the next
/// start, each of them is of the old version or of the new one, the linked one never ahead of
/// the main one, and the same run once more brings all of them to the new one.
#[test]
fn killed_at_every_step_of_a_whole_run() {
    let mut game = Game::new();
    // A short patch, with one of everything.
    game.patches.retain(|version, _| *version <= 34_801);
    let made = std::sync::Arc::new(gmc_stage::Stage::new(&game));
    let make = || Clients::with(game.clone(), made.clone(), 34_800);
    let caller = Caller::new();
    assert_eq!(run(&make(), &ALL, &caller).end, End::Done);
    let steps: Vec<u32> = (0..caller.steps()).collect();
    assert!(steps.len() > 80, "{}", steps.len());
    each_in(&steps, make, |world, step| {
        world.reset(34_800);
        let dying = Caller::dying_at(*step);
        run(world, &ALL, &dying);
        if !dying.has_died(*step, steps.len() as u32) {
            return;
        }
        for slot in ALL {
            let settled = settle::settle(&world.clients, slot, &world.records, &Caller::new());
            assert!(settled.is_ok(), "{step}: {settled:?}");
        }
        let versions = world.versions();
        let [Some(main), linked, Some(_)] = versions else { panic!("{step}: {versions:?}") };
        let looked = look(&world.clients, Slot::Second, &world.records).state;
        match linked {
            Some(linked) if linked == main => assert_ne!(looked, State::Broken(Broken::CutOff), "{step}"),
            // It must not be started like this.
            _ => assert_eq!((main, &looked), (34_801, &State::NeedsFit), "{step}: {versions:?}"),
        }
        let done = run(world, &ALL, &Caller::new());
        assert_eq!((&done.end, world.versions()), (&End::Done, [Some(34_801); 3]), "{step}: {done:?}");
        for slot in ALL {
            assert!(world.is_clean(slot), "{step}: {slot:?}");
            assert_eq!(look(&world.clients, slot, &world.records).state, State::Whole, "{step}: {slot:?}");
        }
    });
}

/// A file of the main client is held by a program that is no part of the game.
#[test]
fn linked_client_never_goes_past_the_main_one() {
    let world = Clients::new(34_800);
    let held = fs::File::open(world.root(Slot::Main).join("Assets/Sounds/BGM/town.gbm")).unwrap();
    let found = run(&world, &ALL, &Caller::new());
    // Opened like this it can be moved. One that is mapped or opened for itself cannot.
    assert_eq!(found.end, End::Done, "{found:?}");
    drop(held);

    use std::os::windows::fs::OpenOptionsExt;
    let world = Clients::new(34_800);
    let path = world.root(Slot::Main).join("Assets/Sounds/BGM/town.gbm");
    let held = fs::OpenOptions::new().read(true).share_mode(1).open(path).unwrap();
    let found = run(&world, &ALL, &Caller::new());
    let reason = Reason::Held { path: gmc_game::GamePath::new("Assets/Sounds/BGM/town.gbm").unwrap() };
    assert_eq!((&found.end, result(&found, Slot::Main)), (&End::Failed(reason.clone()), &Err(reason)));
    assert_eq!(result(&found, Slot::Second), &Err(Reason::MainFirst));
    assert_eq!(result(&found, Slot::Third), &Ok(Done::Patched(v(LATEST))));
    assert_eq!(world.versions(), [Some(34_800), Some(34_800), Some(LATEST)]);
    // Nothing keeps the linked client from being started: the main one is as it was.
    assert_eq!(look(&world.clients, Slot::Second, &world.records).state, State::Whole);
    drop(held);
    world.bodies();
    assert_eq!(run(&world, &ALL, &Caller::new()).end, End::Done);
    assert_eq!((world.versions(), world.bodies()), ([Some(LATEST); 3], vec![]));
}

/// W04, F16: a linked client that runs reads the files of the main one, whether the app knows
/// of it or not.
#[test]
fn w04_f16_running_linked_folders_keep_the_main_client_as_it_is() {
    let world = Clients::new(34_800);
    let stray = world.path("4 stray");
    fs::create_dir_all(stray.join("Online")).unwrap();
    crate::disk::make_junction(&stray.join("Online/Map"), &world.root(Slot::Main).join("Online/Map")).unwrap();
    for (program, clients, others) in [
        (world.root(Slot::Second).join("Gersang.exe"), vec![Slot::Second], vec![]),
        (stray.join("Gersang.exe"), vec![], vec![stray.clone()]),
    ] {
        let caller = Caller::new();
        caller.run(program);
        let found = run(&world, &ALL[..2], &caller);
        let used = InUse { clients, others, unknown: false };
        assert_eq!(found.end, End::Refused(Reason::InUse(used)));
        assert_eq!(world.versions(), [Some(34_800); 3]);
    }
}

/// The game is started right after it was asked whether it runs.
#[test]
fn game_that_is_started_at_the_last_moment_is_noticed() {
    let world = std::sync::Arc::new(Clients::new(34_800));
    for slot in [Slot::Main, Slot::Third] {
        let program = world.root(slot).join("Gersang.exe");
        let caller = Caller::new();
        caller.run_after_asked(2, program);
        let found = run(&world, &[slot], &caller);
        assert!(matches!(result(&found, slot), Err(Reason::InUse(_))), "{found:?}");
    }
    assert_eq!(world.versions(), [Some(34_800); 3]);
    assert_eq!(look(&world.clients, Slot::Second, &world.records).state, State::Whole);
}

/// Only the main client was patched by the official launcher.
#[test]
fn linked_client_is_fitted_after_the_main_one_was_patched_elsewhere() {
    let world = Clients::new(34_800);
    world.write(Slot::Main, 34_803);
    assert_eq!(look(&world.clients, Slot::Second, &world.records).state, State::NeedsFit);
    // While there is a patch for the main client, that comes first.
    assert_eq!(run(&world, &[Slot::Second], &Caller::new()).end, End::Done);
    assert_eq!(world.versions(), [Some(34_803), Some(34_803), Some(34_800)]);
    let found = run(&world, &[Slot::Second], &Caller::new());
    assert_eq!(found.end, End::Refused(Reason::MainFirst));

    world.write(Slot::Main, LATEST);
    assert!(matches!(whats(&world)[1], What::Fit { target, download } if target == v(LATEST) && download > 0));
    let caller = Caller::new();
    // The main client may run meanwhile, but not one of the programs that patch it.
    caller.run(world.root(Slot::Main).join("Run.exe"));
    let found = fit(&world.job(), Slot::Second, Origin::Server, &caller);
    assert!(matches!(&found.end, End::Failed(Reason::InUse(used)) if used.clients == [Slot::Main]), "{found:?}");
    caller.stop_all();
    caller.run(world.root(Slot::Main).join("Gersang.exe"));
    let settings = world.root(Slot::Second).join("Assets/Config/Option.dat");
    fs::write(&settings, "my own").unwrap();
    assert_eq!(fit(&world.job(), Slot::Second, Origin::Server, &caller).end, End::Done);
    assert_eq!(fs::read(&settings).unwrap(), b"my own");
    fs::write(&settings, &world.game.install["Assets/Config/Option.dat"]).unwrap();
    assert_eq!(world.versions(), [Some(LATEST), Some(LATEST), Some(34_800)]);
}

/// F02: a patch brings the launcher under the name `run2.exe`.
#[test]
fn f02_new_launcher_takes_the_place_of_the_old_one() {
    let mut game = Game::new();
    game.patch(34_805, &[("Gersang.exe", 184_000), ("run2.exe", 71_000)]);
    game.patch(34_806, &[("Korean.gts", 32_000)]);
    let world = Clients::of(game, LATEST);
    // One the official launcher left in one of the folders.
    fs::write(world.root(Slot::Third).join("run2.exe"), "an old one").unwrap();
    assert_eq!(run(&world, &ALL, &Caller::new()).end, End::Done);
    let new = contents("run2.exe", 34_805, 71_000);
    let left = world.root(Slot::Third).join("run2.exe");
    assert_eq!(fs::read(&left).unwrap(), new, "whoever puts it in place brings back no old one");

    // Once that is done there is nothing to be told of.
    fs::remove_file(left).unwrap();
    assert_eq!(world.versions(), [Some(34_806); 3]);
    assert_eq!(fs::read(world.root(Slot::Second).join("Run.exe")).unwrap(), new);
    let looked = look(&world.clients, Slot::Third, &world.records);
    assert!(!looked.hints.iter().any(|hint| matches!(hint, Hint::DeliveredDiffer { .. })), "{looked:?}");
    assert_eq!(whats(&world), [What::Nothing, What::Nothing, What::Nothing]);
}

/// The same where the official launcher has done it, and a linked client follows.
#[test]
fn f02_linked_client_follows_with_the_launcher() {
    let mut game = Game::new();
    game.patch(34_805, &[("Gersang.exe", 184_000), ("run2.exe", 71_000)]);
    let world = Clients::of(game, LATEST);
    world.write(Slot::Main, 34_805);
    // It is had from the server, so the main client may run.
    let caller = Caller::new();
    caller.run(world.root(Slot::Main).join("Gersang.exe"));
    assert_eq!(run(&world, &[Slot::Second], &caller).end, End::Done);
    let new = contents("run2.exe", 34_805, 71_000);
    assert_eq!(fs::read(world.root(Slot::Second).join("Run.exe")).unwrap(), new);
    assert_eq!(world.version(Slot::Second), Some(34_805));
}

/// F04, F07: the server has taken down the patches a linked client would need.
#[test]
fn f04_linked_client_takes_from_the_main_one_what_the_server_does_not_have() {
    let world = Clients::new(34_800);
    world.write(Slot::Main, LATEST);
    for version in [34_799, 34_800, 34_801] {
        world.made.remove_patch(version);
    }
    world.made.put_notes([LATEST, 34_803]);
    // The copy has no main client to fall back on.
    let missing = Reason::MissingPatches { version: v(34_800) };
    assert_eq!(whats(&world)[2], What::Refused(missing.clone()));
    assert!(missing.official_can());

    let caller = Caller::new();
    caller.run(world.root(Slot::Main).join("Gersang.exe"));
    let found = run(&world, &[Slot::Second], &caller);
    assert_eq!(result(&found, Slot::Second), &Err(Reason::MainMustBeOff));
    caller.stop_all();
    let found = run(&world, &[Slot::Second], &caller);
    assert_eq!(found.end, End::Done, "{found:?}");
    assert_eq!(world.version(Slot::Second), Some(LATEST));
    // Everything it took came with the last patches, and is what the server has.
    assert_eq!(found.clients[0].notes, []);
}

/// The same without any server, and for a client that has lost its version.
#[test]
fn f04_linked_client_is_fitted_without_a_server() {
    let world = Clients::new(34_800);
    world.write(Slot::Main, LATEST);
    fs::write(world.root(Slot::Second).join("Online/vsn.dat"), "rubbish").unwrap();
    world.made.fault("", Fault::Status(503));
    let found = run(&world, &[Slot::Second], &Caller::new());
    assert!(matches!(found.end, End::Failed(Reason::Broken(_)) | End::Refused(Reason::Server(_))), "{found:?}");
    let found = fit(&world.job(), Slot::Second, Origin::Server, &Caller::new());
    assert_eq!(found.end, End::Done, "{found:?}");
    assert_eq!(found.clients[0].notes, [Note::NotCompared]);
    assert_eq!(world.version(Slot::Second), Some(LATEST));
}

/// F12: the bundle is replaced in the middle of the download.
#[test]
fn f12_patch_that_is_replaced_during_the_download_is_planned_anew() {
    let world = Clients::new(34_803);
    let mut game = Game::new();
    game.patch(LATEST, &[("Gersang.exe", 200_000), ("Korean.gts", 31_000), ("Assets/Sounds/new.wav", 5_000)]);
    let after = game.clone();
    // The directory is read once with the plan. The first piece of the download comes next.
    world.made.at_request(&bundle_path(LATEST), 2, move |made| made.put_patch(&after, LATEST));
    let found = run(&world, &ALL, &Caller::new());
    assert_eq!(found.end, End::Done, "{found:?}");
    for slot in [Slot::Main, Slot::Third] {
        assert_eq!(world.tree(slot), game.at(LATEST), "{slot:?}");
        assert!(world.is_clean(slot));
    }
}

/// The server puts the newest patch up a second time after it was applied.
#[test]
fn patch_that_is_put_up_again_is_told_of_and_brings_only_what_differs() {
    let world = Clients::new(34_803);
    assert_eq!(run(&world, &ALL, &Caller::new()).end, End::Done);
    let mut game = Game::new();
    let (path, bytes) = ("Gersang.exe".to_owned(), b"another game".to_vec());
    let changed = game.patches.get_mut(&LATEST).unwrap();
    changed.iter_mut().find(|(known, _)| *known == path).unwrap().1 = bytes.clone();
    world.made.put_patch(&game, LATEST);

    let needs = whats(&world);
    assert!(needs.iter().all(|what| matches!(what, What::Renewed { download, .. } if *download < 200)), "{needs:?}");
    // The main client changes without another version, and the linked one follows.
    let found = run(&world, &ALL, &Caller::new());
    assert_eq!(found.end, End::Done, "{found:?}");
    for slot in ALL {
        assert_eq!(fs::read(world.root(slot).join(&path)).unwrap(), bytes, "{slot:?}");
        assert!(world.is_clean(slot) && look(&world.clients, slot, &world.records).state == State::Whole);
    }
    assert_eq!(whats(&world), [What::Nothing, What::Nothing, What::Nothing]);

    // Packed anew with the same files in it, it is no news to anyone.
    world.made.put_patch(&game, LATEST);
    assert_eq!(whats(&world), [What::Nothing, What::Nothing, What::Nothing]);
}

/// Puts the newest patch up again with something else in the file `path`.
fn put_up_again(world: &Clients, path: &str) -> Vec<u8> {
    let mut game = world.game.clone();
    let bytes = b"something else".to_vec();
    let files = game.patches.get_mut(&LATEST).unwrap();
    files.iter_mut().find(|(known, _)| *known == path).unwrap().1 = bytes.clone();
    world.made.put_patch(&game, LATEST);
    bytes
}

/// All of what is new in it is a file that the linked client has from the main one. That one
/// has nothing to follow with, and can be started right away.
#[test]
fn linked_client_is_done_with_the_main_one_where_only_shared_files_were_put_up_again() {
    let path = "Assets/Sounds/BGM/town.gbm";
    for dies in [false, true] {
        let world = Clients::new(34_803);
        assert_eq!(run(&world, &ALL, &Caller::new()).end, End::Done);
        let bytes = put_up_again(&world, path);
        // The app is ended after the last file of the main client, or is not.
        let main = world.root(Slot::Main).to_path_buf();
        let ends = move |path: &Path| path.starts_with(&main) && path.ends_with("work/journal");
        run(
            &world,
            &ALL,
            &Caller::dying_when(move |moment| dies && matches!(moment, Moment::Remove(path) if ends(path))),
        );
        for slot in ALL {
            settle::settle(&world.clients, slot, &world.records, &Caller::new()).unwrap();
        }
        for slot in &ALL[..2] {
            assert_eq!(fs::read(world.root(*slot).join(path)).unwrap(), bytes);
            assert_eq!(look(&world.clients, *slot, &world.records).state, State::Whole, "{slot:?}");
        }
    }
}

/// A client that was made after the patch does not know what the patch was like before. Where
/// a program is new in it, it is said to have to follow.
#[test]
fn linked_client_without_a_record_follows_what_was_put_up_again() {
    let world = Clients::new(34_803);
    assert_eq!(run(&world, &ALL, &Caller::new()).end, End::Done);
    let root = crate::disk::Id::of(world.root(Slot::Second)).unwrap();
    fs::remove_file(world.records.join(format!("applied-{root}"))).unwrap();
    let bytes = put_up_again(&world, "Gersang.exe");
    run(&world, &ALL, &Caller::new());
    assert_eq!(fs::read(world.root(Slot::Main).join("Gersang.exe")).unwrap(), bytes);
    assert_eq!(look(&world.clients, Slot::Second, &world.records).state, State::NeedsFit);
    assert_eq!(run(&world, &ALL, &Caller::new()).end, End::Done);
    assert_eq!(fs::read(world.root(Slot::Second).join("Gersang.exe")).unwrap(), bytes);
    assert_eq!(look(&world.clients, Slot::Second, &world.records).state, State::Whole);
}

/// Whoever starts the linked client by its own launcher would have it read files that are
/// changed right then.
#[test]
fn linked_client_cannot_be_started_while_the_main_one_is_changed() {
    let world = Clients::new(34_800);
    let (main, launcher) = (world.root(Slot::Main).to_path_buf(), world.root(Slot::Second).join("Run.exe"));
    let counts = Arc::new([AtomicU32::new(0), AtomicU32::new(0)]);
    let seen = counts.clone();
    let caller = Caller::watching(move |moment| {
        let Moment::Move(_, to) = moment else { return };
        if to.starts_with(&main) && !to.starts_with(Ours::of(&main).dir) {
            seen[0].fetch_add(1, Ordering::Relaxed);
            seen[1].fetch_add(u32::from(File::open(&launcher).is_ok()), Ordering::Relaxed);
        }
    });
    assert_eq!(run(&world, &ALL, &caller).end, End::Done);
    let [moved, opened] = [&counts[0], &counts[1]].map(|count| count.load(Ordering::Relaxed));
    assert!(moved > 5 && opened == 0, "{moved} {opened}");
    assert_eq!(world.versions(), [Some(LATEST); 3]);
}

/// F06: a scanner takes away what lies ready for one client whenever something is written for
/// another, be it that both get it from the server or that it is copied from the first.
#[test]
fn f06_files_that_never_stay_are_named() {
    for is_copied in [false, true] {
        let mut game = Game::new();
        let names: Vec<String> = (0..300).map(|at| format!("Assets/Data/{at}.dat")).collect();
        game.patch(34_805, &names.iter().map(|name| (name.as_str(), 500)).collect::<Vec<_>>());
        let world = Clients::of(game, LATEST);
        if is_copied {
            assert_eq!(patch(&world.job(), &[Slot::Main], Until::Ready, &Caller::new()).end, End::Done);
        }
        let [from, to] = [Slot::Main, Slot::Third].map(|slot| Ours::of(world.root(slot)).fresh());
        let caller = Caller::watching(move |moment| {
            if matches!(moment, Moment::Create(path) if path.starts_with(&to)) {
                for item in fs::read_dir(&from).unwrap() {
                    let _ = fs::remove_file(item.unwrap().path());
                }
            }
        });
        let found = run(&world, &ALL, &caller);
        let main = result(&found, Slot::Main);
        assert!(matches!(main, Err(Reason::Taken { path }) if path.is_in("Assets/Data")), "{is_copied}: {found:?}");
        // It says so of the one that lacks them, and the other has all of them.
        assert_eq!(result(&found, Slot::Second), &Err(Reason::MainFirst));
        assert_eq!(world.versions(), [Some(LATEST), Some(LATEST), Some(34_805)]);
        assert_eq!(run(&world, &ALL, &Caller::new()).end, End::Done);
        assert_eq!(world.versions(), [Some(34_805); 3]);
        assert!(ALL.iter().all(|slot| world.is_clean(*slot)));
    }
}

#[test]
fn client_without_room_fails_alone_and_fetches_nothing_the_next_time() {
    let world = Clients::new(34_800);
    let caller = Caller::new();
    // Enough for the first two: the second needs little.
    caller.give_room(space::MARGIN + 850_000);
    let found = run(&world, &ALL, &caller);
    assert!(matches!(result(&found, Slot::Third), Err(Reason::NotEnoughSpace { .. })), "{found:?}");
    assert_eq!(world.versions(), [Some(LATEST), Some(LATEST), Some(34_800)]);
    world.bodies();
    assert_eq!(run(&world, &ALL, &Caller::new()).end, End::Done);
    assert_eq!((world.versions(), world.bodies()), ([Some(LATEST); 3], vec![]));
}

/// The drive of one client fails in the middle of the work, before and after its files
/// were to be used by the others.
#[test]
fn drive_that_fails_costs_only_its_own_client() {
    for (slot, wanted) in [
        (Slot::Main, [Some(34_800), Some(34_800), Some(LATEST)]),
        (Slot::Third, [Some(LATEST), Some(LATEST), Some(34_800)]),
    ] {
        let world = Clients::new(34_800);
        let new = Ours::of(world.root(slot)).fresh();
        let count = std::sync::atomic::AtomicU32::new(0);
        let fails = move |moment: &crate::host::Moment| {
            let crate::host::Moment::Write(path) = moment else { return false };
            path.starts_with(&new) && count.fetch_add(1, std::sync::atomic::Ordering::Relaxed) > 3
        };
        let found = run(&world, &ALL, &Caller::failing_when(fails, crate::disk::DISK_FULL));
        assert!(matches!(result(&found, slot), Err(Reason::NotEnoughSpace { .. })), "{found:?}");
        assert_eq!(world.versions(), wanted, "{slot:?}");
        assert_eq!(run(&world, &ALL, &Caller::new()).end, End::Done);
        assert_eq!(world.versions(), [Some(LATEST); 3]);
    }
}

#[test]
fn patch_that_is_damaged_on_the_server_changes_nothing() {
    let world = Clients::new(34_803);
    let list = world.made.get(&gmc_stage::list_path(LATEST)).unwrap();
    // One byte in the middle of the last file: the directory and the list are right.
    let mut bytes = world.made.get(&bundle_path(LATEST)).unwrap();
    let bundle = world.server.bundle(v(LATEST), &|| false).unwrap();
    let entry = &bundle.directory.entries[1];
    bytes[entry.at as usize + 500] ^= 1;
    world.made.put_bundle(LATEST, bytes);
    world.made.put(&gmc_stage::list_path(LATEST), list);
    let found = run(&world, &ALL, &Caller::new());
    assert_eq!(found.end, End::Failed(Reason::DamagedPatch { path: entry.path.clone() }));
    assert_eq!(world.versions(), [Some(34_803); 3]);
    // The others lie ready, for the day it is put right.
    assert_eq!(look(&world.clients, Slot::Main, &world.records).prepared.unwrap().files, 4);
}

/// A link of the linked client leads somewhere else than it should.
#[test]
fn w06_w08_client_with_a_lost_link_is_not_touched() {
    let world = Clients::new(34_800);
    let link = world.root(Slot::Second).join("Online/Map");
    fs::remove_dir(&link).unwrap();
    crate::disk::make_junction(&link, &world.root(Slot::Third).join("Online/Map")).unwrap();
    let path = gmc_game::GamePath::new("Online/Map").unwrap();
    let broken = Broken::LinkLost { path };
    assert_eq!(look(&world.clients, Slot::Second, &world.records).state, State::Broken(broken.clone()));
    let before = world.tree(Slot::Second);
    let found = run(&world, &ALL, &Caller::new());
    // It does not keep the main client from being patched.
    assert_eq!(result(&found, Slot::Second), &Err(Reason::Broken(broken)));
    assert_eq!((world.version(Slot::Main), world.version(Slot::Third)), (Some(LATEST), Some(LATEST)));
    assert_eq!(world.tree(Slot::Second), before);
}

#[test]
fn settings_a_patch_replaces_are_kept() {
    let mut game = Game::new();
    game.patch(34_805, &[("Gersang.exe", 184_000), ("Assets/Config/Option.dat", 800), ("GerSangKR.ini", 310)]);
    let world = Clients::of(game, LATEST);
    for slot in ALL {
        fs::write(world.root(slot).join("Assets/Config/Option.dat"), "my own").unwrap();
    }
    let found = run(&world, &ALL, &Caller::new());
    assert_eq!(found.end, End::Done);
    for client in &found.clients {
        let kept: Vec<String> = client.notes.iter().map(|note| format!("{note:?}")).collect();
        assert_eq!(client.notes.len(), 2, "{kept:?}");
        let ours = Ours::of(world.root(client.slot));
        assert_eq!(fs::read(ours.kept().join("Assets/Config/Option.dat")).unwrap(), b"my own");
        assert_eq!(settle::forget_kept(&world.clients, client.slot, &Caller::new()), Ok(6 + 300));
        assert!(world.is_clean(client.slot));
    }
}

#[test]
fn folder_of_a_later_version_is_left_alone() {
    let mut game = Game::new();
    game.patch(34_805, &[("Gersang.exe", 184_000)]);
    let world = Clients::of(game, 34_805);
    world.made.put_newest(LATEST);
    let newer = Reason::NewerThanServer { version: v(34_805), latest: v(LATEST) };
    assert_eq!(whats(&world)[0], What::Refused(newer.clone()));
    let found = run(&world, &ALL, &Caller::new());
    assert_eq!(found.end, End::Refused(newer));
    assert_eq!(world.versions(), [Some(34_805); 3]);
}

/// While the files were fetched, the official launcher has patched the copy.
#[test]
fn folder_that_someone_else_patched_meanwhile_is_planned_anew() {
    let world = std::sync::Arc::new(Clients::new(34_803));
    let other = world.clone();
    world.made.at_request(&bundle_path(LATEST), 2, move |_| other.write(Slot::Third, LATEST));
    let found = run(&world, &ALL, &Caller::new());
    assert_eq!(found.end, End::Done, "{found:?}");
    assert_eq!(result(&found, Slot::Third), &Ok(Done::UpToDate(v(LATEST))));
    assert_eq!(world.versions(), [Some(LATEST); 3]);
    assert!(world.is_clean(Slot::Main));
}

/// Two copies of the app, or two pieces of work in one.
#[test]
fn client_that_is_worked_on_is_not_worked_on_twice() {
    let world = Clients::new(34_803);
    let caller = Caller::new();
    let hands = Hands::new(&caller);
    let lock = Ours::of(world.root(Slot::Main)).lock(Slot::Main, &hands).unwrap();
    let found = run(&world, &ALL, &Caller::new());
    assert_eq!(result(&found, Slot::Main), &Err(Reason::Busy { slot: Slot::Main }));
    assert_eq!(result(&found, Slot::Second), &Err(Reason::MainFirst));
    assert_eq!(world.versions(), [Some(34_803), Some(34_803), Some(LATEST)]);
    drop(lock);
    assert_eq!(run(&world, &ALL, &Caller::new()).end, End::Done);
}

/// F18: the main client is started while files are taken from it. None of them is opened after
/// that, and the client they are for is as it was.
#[test]
fn f18_main_client_that_is_started_is_not_read_any_further() {
    // With such a pause it is asked again before the next file which programs run.
    const LONG: Duration = Duration::from_millis(260);
    fn slowly(new: PathBuf, pause: Duration, each: impl Fn() + Send + Sync + 'static) -> Caller {
        Caller::watching(move |moment| {
            if matches!(moment, Moment::Create(path) if path.starts_with(&new)) {
                each();
                std::thread::sleep(pause);
            }
        })
    }
    let world = Clients::new(34_800);
    world.write(Slot::Main, LATEST);
    let before = world.tree(Slot::Second);
    let mut times = 0;
    loop {
        let caller = slowly(Ours::of(world.root(Slot::Second)).fresh(), LONG, || {});
        caller.run_after_asked(times, world.root(Slot::Main).join("Gersang.exe"));
        let found = fit(&world.job(), Slot::Second, Origin::Main, &caller);
        if found.end == End::Done {
            break;
        }
        assert_eq!(result(&found, Slot::Second), &Err(Reason::MainMustBeOff), "{times}");
        assert!(world.tree(Slot::Second) == before, "{times}");
        times += 1;
    }
    // It is asked three times before the first file, so this was between two of them once.
    assert!(times > 3, "{times}");
    assert_eq!(world.version(Slot::Second), Some(LATEST));

    // A copy takes what it still can, and the rest from the server. The main client is locked
    // as long as that, so the app does not start it.
    let world = Clients::new(34_800);
    assert_eq!(run(&world, &[Slot::Main], &Caller::new()).end, End::Done);
    let was_locked = Arc::new(AtomicBool::new(false));
    for (times, pause) in [(1, Duration::ZERO), (2, LONG)] {
        let (lock, seen) = (Ours::of(world.root(Slot::Main)).dir.join("lock"), was_locked.clone());
        let caller = slowly(Ours::of(world.root(Slot::Third)).fresh(), pause, move || {
            seen.fetch_or(lock.exists(), Ordering::Relaxed);
        });
        caller.run_after_asked(times, world.root(Slot::Main).join("Gersang.exe"));
        world.bodies();
        assert_eq!(run(&world, &[Slot::Third], &caller).end, End::Done, "{times}");
        assert_eq!(world.version(Slot::Third), Some(LATEST), "{times}");
        assert!(times > 1 || !world.bodies().is_empty());
        fs::remove_dir_all(world.root(Slot::Third)).unwrap();
        world.write(Slot::Third, 34_800);
    }
    assert!(was_locked.load(Ordering::Relaxed));
}
