//! Clients in which files were damaged, removed or changed, and what the check says of them.

use std::fs;

use gmc_stage::{Fault, Files, Game, contents, install_path};

use super::*;
use crate::look::{State, look};
use crate::patch::patch;
use crate::reason::InUse;
use crate::run::Until;
use crate::testing::{Caller, Clients, v, write_tree};

const LATEST: u32 = 34_804;
const A: &str = "Assets/Textures/UI/a.AGF";

fn go(world: &Clients, targets: &[Slot]) -> Checked {
    check(&world.job(), targets, &Caller::new())
}

/// What is said of one client, which has to have been gone through.
#[track_caller]
fn of(checked: &Checked, slot: Slot) -> &ClientCheck {
    let client = checked.clients.iter().find(|client| client.slot == slot).unwrap();
    assert_eq!(client.failed, None);
    client
}

fn damage(checked: &Checked, slot: Slot) -> Vec<(String, Differs)> {
    of(checked, slot).damaged.iter().map(|damage| (damage.path.to_string(), damage.what)).collect()
}

/// How many bytes a file takes up in the bundle of a patch.
fn packed(world: &Clients, version: u32, path: &str) -> u64 {
    let bundle = world.server.bundle(v(version), &|| false).unwrap();
    bundle.directory.entries.iter().find(|entry| entry.path.as_str() == path).map(|entry| entry.end - entry.at).unwrap()
}

#[test]
fn clients_that_are_whole_are_found_to_be() {
    // Of what was patched since, 34799 has files that are neither in the install nor in a
    // patch that is still there.
    for (version, unknown) in [(34_799, 2), (34_800, 0), (34_803, 0), (LATEST, 0)] {
        let world = Clients::new(version);
        let caller = Caller::new();
        let checked = check(&world.job(), &Slot::ALL, &caller);
        assert_eq!(checked.end, End::Done, "{version}: {checked:?}");
        for slot in Slot::ALL {
            let client = of(&checked, slot);
            assert_eq!((client.version, &client.damaged, client.unknown), (Some(v(version)), &vec![], unknown));
            // All but the mark, which is what all the others are held against.
            let files = world.wanted(slot, version).values().filter(|bytes| *bytes != b"a link").count() as u32;
            assert_eq!(client.good, files - 1 - unknown, "{version} {slot:?}");
            assert!(world.is_clean(slot) && world.version(slot) == Some(version));
        }
        let told = caller.progress();
        assert!(told.windows(2).all(|pair| pair[0].overall <= pair[1].overall));
        assert_eq!(told.last().unwrap().overall, 1.0);
    }
}

#[test]
fn damage_of_every_sort_is_found() {
    let world = Clients::new(LATEST);
    let at = |slot, path: &str| world.root(slot).join(path);
    let flip = |slot, path: &str| {
        let mut bytes = fs::read(at(slot, path)).unwrap();
        let middle = bytes.len() / 2;
        bytes[middle] ^= 1;
        fs::write(at(slot, path), bytes).unwrap();
    };
    // Brought by the last patch, by one before it, and by none.
    flip(Slot::Main, "Assets/Sounds/BGM/town.gbm");
    flip(Slot::Main, "Online/Map/map.gcs");
    flip(Slot::Main, A);
    fs::write(at(Slot::Main, "zlib.dll"), "short").unwrap();
    fs::remove_file(at(Slot::Main, "Assets/Config/Option.dat")).unwrap();
    fs::remove_file(at(Slot::Main, "Online/Interface/quest.gcs")).unwrap();
    // The third has the same trouble with one of them, and lacks a whole folder.
    flip(Slot::Third, A);
    fs::remove_dir_all(at(Slot::Third, "Assets/Sounds")).unwrap();
    // What changes while the game is played, or is none of the game's.
    let caller = Caller::new();
    for slot in [Slot::Main, Slot::Third] {
        let changes: Files = [
            ("GerSangKR.ini", "settings"),
            ("Online/PetSetting.dat", ""),
            ("XIGNCODE/x3.xem", "a newer guard"),
            ("ScreenShots/1.bmp", "a picture"),
            ("Assets/Textures/UI/Thumbs.db", "pictures"),
            ("notes.txt", "the user's"),
        ]
        .map(|(path, text)| (path.to_owned(), text.as_bytes().to_vec()))
        .into();
        write_tree(world.root(slot), &changes);
    }

    let checked = check(&world.job(), &Slot::ALL, &caller);
    assert_eq!(checked.end, End::Done, "what is found is no failure of the check");
    use Differs::{Contents, Missing, Size};
    let expected = [
        ("Assets/Config/Option.dat", Missing),
        ("Assets/Sounds/BGM/town.gbm", Contents),
        (A, Contents),
        ("Online/Interface/quest.gcs", Missing),
        ("Online/Map/map.gcs", Contents),
        ("zlib.dll", Size),
    ];
    assert_eq!(damage(&checked, Slot::Main), expected.map(|(path, what)| (path.to_owned(), what)));
    let sounds = ["BGM/field.gbm", "BGM/town.gbm", "hit.wav"].map(|name| (format!("Assets/Sounds/{name}"), Missing));
    assert_eq!(damage(&checked, Slot::Third), [&sounds[..], &[(A.to_owned(), Contents)]].concat());
    // The files behind its links are the main client's matter.
    assert_eq!(damage(&checked, Slot::Second), []);
    assert_eq!(of(&checked, Slot::Main).unknown, 1);

    let mend = |slot, wanted: &str| {
        of(&checked, slot).damaged.iter().find(|damage| damage.path.as_str() == wanted).unwrap().mend
    };
    // What the other one has as it should be need not be fetched.
    assert_eq!(mend(Slot::Main, "Online/Map/map.gcs"), Mend::Alone { bytes: 0 });
    assert_eq!(mend(Slot::Main, "zlib.dll"), Mend::Alone { bytes: 0 });
    assert_eq!(mend(Slot::Third, "Assets/Sounds/hit.wav"), Mend::Alone { bytes: 0 });
    let bytes = packed(&world, LATEST, "Assets/Sounds/BGM/town.gbm");
    assert_eq!(mend(Slot::Main, "Assets/Sounds/BGM/town.gbm"), Mend::Alone { bytes });
    let Mend::Block { block, bytes } = mend(Slot::Main, A) else { panic!("nobody has it") };
    assert_eq!(mend(Slot::Third, A), Mend::Block { block, bytes });
    let install = world.server.install(&|| false).unwrap();
    assert_eq!(bytes, install.blocks[block as usize].packed);
    // Asked for alone, the main client finds none who has the files.
    let alone = go(&world, &[Slot::Main]);
    let mend = |wanted: &str| {
        of(&alone, Slot::Main).damaged.iter().find(|damage| damage.path.as_str() == wanted).unwrap().mend
    };
    assert_eq!(mend("Online/Map/map.gcs"), Mend::Alone { bytes: packed(&world, 34_803, "Online/map/map.gcs") });
    assert!(matches!(mend("zlib.dll"), Mend::Block { .. }));
}

/// The game, with a patch from before the install that brought files the install does not
/// have, and one that brings a launcher.
fn with_odd_files() -> Game {
    let mut game = Game::new();
    let old = game.patches.get_mut(&34_800).unwrap();
    let launcher = game.install["Run.exe"].clone();
    old.extend([
        ("gersang.gcs".to_owned(), contents("gersang.gcs", 34_800, 9_000)),
        ("ServerProfile.ini".to_owned(), b"old".to_vec()),
        ("run2.exe".to_owned(), launcher),
    ]);
    game
}

/// F05: five files the patches have brought are in no game that was installed since. That
/// they are not there is no damage, and the launcher's other name is no file of its own.
#[test]
fn f05_files_the_game_does_without_are_not_missed() {
    let mut game = with_odd_files();
    game.patch(34_805, &[("run2.exe", 71_000), ("Gersang.exe", 184_000)]);
    // 34803 brings `gersang.gcs` once more.
    let world = Clients::of(game, 34_805);
    for slot in Slot::ALL {
        fs::remove_file(world.root(slot).join("gersang.gcs")).unwrap();
    }
    let whole = go(&world, &Slot::ALL);
    assert!(
        Slot::ALL.iter().all(|slot| damage(&whole, *slot).is_empty() && of(&whole, *slot).unknown == 0),
        "{whole:?}"
    );

    // One that is there has to be what was brought last. The launcher may be any there was.
    fs::write(world.root(Slot::Main).join("gersang.gcs"), "rubbish").unwrap();
    fs::write(world.root(Slot::Second).join("Run.exe"), &world.game.install["Run.exe"]).unwrap();
    fs::write(world.root(Slot::Third).join("Run.exe"), "rubbish").unwrap();
    let found = go(&world, &Slot::ALL);
    assert_eq!(damage(&found, Slot::Main), [("gersang.gcs".to_owned(), Differs::Size)]);
    assert_eq!(damage(&found, Slot::Second), []);
    assert_eq!(damage(&found, Slot::Third), [("Run.exe".to_owned(), Differs::Size)]);
    // Fetched from the patch that has it by its other name, or copied from the main one.
    assert_eq!(of(&found, Slot::Third).damaged[0].mend, Mend::Alone { bytes: 0 });
    let alone = go(&world, &[Slot::Third]);
    assert_eq!(of(&alone, Slot::Third).damaged[0].mend, Mend::Alone { bytes: packed(&world, 34_805, "run2.exe") });
}

/// The server puts up a newer install, and the client has not been patched to it yet.
#[test]
fn client_behind_the_install_is_held_against_older_patches() {
    let mut game = Game::new();
    game.patch(34_799, &[("Gersang.exe", 179_000), ("Assets/Textures/UI/b.AGF", 4_000)]);
    let world = Clients::of(game, 34_800);
    let root = world.root(Slot::Main);
    // As it was in 34799, but for `Korean.gts`, of which nothing is known.
    let old = &world.game.patches[&34_799];
    write_tree(root, &old.iter().filter(|(path, _)| path == "Gersang.exe").cloned().collect());
    fs::write(root.join(gmc_game::MARK), v(34_799).mark()).unwrap();
    let whole = go(&world, &[Slot::Main]);
    assert_eq!((damage(&whole, Slot::Main), of(&whole, Slot::Main).unknown), (vec![], 1), "{whole:?}");

    fs::write(root.join("Gersang.exe"), &world.game.install["Gersang.exe"]).unwrap();
    let found = go(&world, &[Slot::Main]);
    assert_eq!(damage(&found, Slot::Main), [("Gersang.exe".to_owned(), Differs::Size)]);
    assert_eq!(of(&found, Slot::Main).damaged[0].mend, Mend::Alone { bytes: packed(&world, 34_799, "Gersang.exe") });

    // The server has the client's own patch no more. What it brought nobody can say then, and
    // the one before that is no help: the file may have been in both.
    world.made.put_patch(&world.game, 34_799);
    let mut older = world.game.clone();
    older.patch(34_798, &[("Gersang.exe", 178_000)]);
    world.made.put_patch(&older, 34_798);
    world.made.put_notes([34_798, 34_799, 34_800, 34_801, 34_803, LATEST]);
    world.made.remove_patch(34_799);
    let found = go(&world, &[Slot::Main]);
    assert_eq!((damage(&found, Slot::Main), of(&found, Slot::Main).unknown), (vec![], 2));

    // One between the client and the install is missing.
    fs::write(root.join(gmc_game::MARK), v(34_798).mark()).unwrap();
    let found = go(&world, &[Slot::Main]);
    assert_eq!(found.end, End::Refused(Reason::MissingPatches { version: v(34_798) }));
}

#[test]
fn without_the_list_of_the_install_only_patched_files_are_known() {
    let world = Clients::new(LATEST);
    world.made.remove(install_path());
    let root = world.root(Slot::Main);
    fs::write(root.join(A), "rubbish").unwrap();
    fs::write(root.join("Online/Map/003.gcs"), "rubbish").unwrap();
    fs::remove_file(root.join("Gersang.exe")).unwrap();
    // The game may do without this one.
    fs::remove_file(root.join("gersang.gcs")).unwrap();
    let found = go(&world, &[Slot::Main]);
    assert_eq!(
        damage(&found, Slot::Main),
        [("Gersang.exe".to_owned(), Differs::Missing), ("Online/Map/003.gcs".to_owned(), Differs::Size)]
    );
    assert!(of(&found, Slot::Main).unknown > 30);
    // A server that has trouble is another matter than one that has no such file.
    world.made.publish(&world.game);
    world.made.fault(install_path(), Fault::Status(503));
    let found = go(&world, &[Slot::Main]);
    assert!(matches!(found.end, End::Refused(Reason::Server(_))) && found.clients.is_empty(), "{found:?}");
}

#[test]
fn check_is_paused_and_a_client_in_use_is_left_out() {
    let world = Clients::new(LATEST);
    let caller = Caller::new();
    caller.run(world.root(Slot::Second).join("Gersang.exe"));
    let found = check(&world.job(), &Slot::ALL, &caller);
    // The main client's files are the second's too.
    let used = |slots: &[Slot]| Reason::InUse(InUse { clients: slots.to_vec(), ..InUse::default() });
    assert_eq!(found.end, End::Failed(used(&[Slot::Second])));
    let failed = |slot: Slot| found.clients[slot.index()].failed.clone();
    for slot in [Slot::Main, Slot::Second] {
        assert_eq!(failed(slot), Some(used(&[Slot::Second])));
    }
    assert_eq!(damage(&found, Slot::Third), []);
    let found = check(&world.job(), &[Slot::Main, Slot::Second], &caller);
    assert_eq!(found.end, End::Refused(used(&[Slot::Second])));

    let mut paused = [0; 4];
    for times in (0..400).step_by(20) {
        let caller = Caller::new();
        caller.stop_after_asked(times);
        let found = check(&world.job(), &Slot::ALL, &caller);
        match found.end {
            End::Paused => paused[found.clients.len()] += 1,
            End::Done => paused[3] += 1,
            other => panic!("{other:?}"),
        }
    }
    assert!(paused.iter().all(|count| *count > 0), "{paused:?}");
}

/// Another program lets nobody read a file. Whether it is damaged is not known then, and that
/// is said. One that is only looked into for a moment is waited for.
#[test]
fn file_that_cannot_be_read_is_told() {
    use std::os::windows::fs::OpenOptionsExt;
    let world = Clients::new(LATEST);
    let hold =
        |path: &str| fs::OpenOptions::new().read(true).share_mode(0).open(world.root(Slot::Main).join(path)).unwrap();
    let (_held, looked_into) = (hold(A), hold("Online/Map/map.gcs"));
    let found = std::thread::scope(|scope| {
        scope.spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(500));
            drop(looked_into);
        });
        go(&world, &[Slot::Main])
    });
    let client = of(&found, Slot::Main);
    assert_eq!((&found.end, client.unread, client.unknown, &client.damaged), (&End::Done, 1, 0, &vec![]));
}

/// The official launcher went on with a patch that was cut off in the folder, and all of it
/// is in place. Nothing but reading every file can tell, and once that was done the folder is
/// as good as any.
#[test]
fn folder_that_was_changed_outside_and_is_whole_is_used_again() {
    let mut game = Game::new();
    game.patch(34_805, &[("GerSangKR.ini", 301), ("Gersang.exe", 184_000)]);
    let world = Clients::of(game, LATEST);
    fs::write(world.root(Slot::Main).join("GerSangKR.ini"), "the user's own").unwrap();
    // The settings were moved aside, and the game was not.
    let caller = Caller::dying_when(
        |moment| matches!(moment, crate::host::Moment::Move(_, to) if to.ends_with("Run.exe") || to.ends_with("vsn.dat")),
    );
    let _ = patch(&world.job(), &[Slot::Main], Until::Applied, &caller);
    assert!(caller.is_dead());
    // It has brought the next version too.
    let mut game = world.game.clone();
    game.patch(34_806, &[("Gersang.exe", 185_000)]);
    world.made.publish(&game);
    game.write(34_806, world.root(Slot::Main)).unwrap();
    let state = || look(&world.clients, Slot::Main, &world.records).state;
    assert_eq!(state(), State::Broken(Broken::ChangedOutside));

    let damaged = world.root(Slot::Main).join("Online/Map/003.gcs");
    let right = fs::read(&damaged).unwrap();
    fs::write(&damaged, "rubbish").unwrap();
    let found = go(&world, &[Slot::Main]);
    assert_eq!(damage(&found, Slot::Main), [("Online/Map/003.gcs".to_owned(), Differs::Size)]);
    assert_eq!(state(), State::Broken(Broken::ChangedOutside));

    fs::write(&damaged, right).unwrap();
    // As long as one of them cannot be read, it is not known to be whole.
    {
        use std::os::windows::fs::OpenOptionsExt;
        let _held = fs::OpenOptions::new().read(true).share_mode(0).open(&damaged).unwrap();
        let found = go(&world, &[Slot::Main]);
        assert_eq!((damage(&found, Slot::Main), of(&found, Slot::Main).unread), (vec![], 1));
        assert_eq!(state(), State::Broken(Broken::ChangedOutside));
    }
    let found = go(&world, &[Slot::Main]);
    assert_eq!((found.end.clone(), damage(&found, Slot::Main)), (End::Done, vec![]), "{found:?}");
    assert_eq!(state(), State::Whole);
    let kept = world.root(Slot::Main).join(".gersang-multi-client/work/kept/GerSangKR.ini");
    assert_eq!(fs::read(kept).unwrap(), b"the user's own");
}
