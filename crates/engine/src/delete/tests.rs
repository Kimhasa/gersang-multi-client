use super::*;
use crate::client::{Kind, Way};
use crate::disk::make_junction;
use crate::host::Moment;
use crate::judge::{Found, judge};
use crate::look::{State, look};
use crate::make::make;
use crate::reason::InUse;
use crate::testing::{Caller, Clients, make_odd, make_symlink, stamps_of, tree_of};
use std::fs;
use std::sync::atomic::{AtomicU32, Ordering};

fn main_of(world: &Clients) -> &Path {
    world.root(Slot::Main)
}

/// Has the app make a client in the place of the one that is there.
fn made(world: &Clients, slot: Slot, way: Way) -> PathBuf {
    let dir = world.root(slot).to_path_buf();
    fs::remove_dir_all(&dir).unwrap();
    make(&world.clients, slot, &dir, way, &Caller::new()).unwrap().dir
}

/// R060, R443: whatever is deleted, the main client keeps every file as it was.
#[test]
fn main_client_stays_as_it_is() {
    let world = Clients::new(34_804);
    let before = stamps_of(main_of(&world));
    let gone = |dir: &Path| {
        let caller = Caller::new();
        assert_eq!(delete(&world.clients, dir, &caller), Ok(Deleted { left: Vec::new() }));
        assert!(!dir.exists());
        assert_eq!(stamps_of(main_of(&world)), before);
        let told = caller.progress();
        assert_eq!(told.last().map(|last| (last.overall, last.files)), Some((1.0, told.last().unwrap().of_files)));
    };
    // Those that were made by others.
    gone(world.root(Slot::Second));
    gone(world.root(Slot::Third));
    fs::create_dir(world.root(Slot::Second)).unwrap();
    fs::create_dir(world.root(Slot::Third)).unwrap();
    // Those of the app itself, with whatever has come into them since.
    for (slot, way) in [(Slot::Second, Way::Links), (Slot::Third, Way::Copy)] {
        let dir = made(&world, slot, way);
        for file in ["ScreenShots/a.jpg", "Own/deep/file", "a.dmp", "note.txt"] {
            fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
            fs::write(dir.join(file), "x").unwrap();
        }
        // Explorer marks folders like that too, those with a picture of their own.
        for path in ["note.txt", "Own/deep"] {
            let mut rights = fs::metadata(dir.join(path)).unwrap().permissions();
            rights.set_readonly(true);
            fs::set_permissions(dir.join(path), rights).unwrap();
        }
        gone(&dir);
    }
    assert_eq!(
        delete(&world.clients, world.root(Slot::Second), &Caller::new()),
        Err(Reason::NoFolder { drive: false })
    );
}

#[test]
fn delete_that_is_cut_off_is_gone_on_with() {
    for way in [Way::Links, Way::Copy] {
        let world = Clients::new(34_804);
        let before = stamps_of(main_of(&world));
        let counter = Caller::new();
        delete(&world.clients, &made_again(&world, way), &counter).unwrap();
        let every = if way == Way::Links { 1 } else { 5 };
        for step in (0..counter.steps()).step_by(every) {
            let dir = made_again(&world, way);
            let caller = Caller::dying_at(step);
            let outcome = delete(&world.clients, &dir, &caller);
            assert_eq!(stamps_of(main_of(&world)), before, "{step}");
            if !caller.has_died(step, counter.steps()) {
                break;
            }
            match judge(&dir, Slot::Second, &world.clients).found {
                // Nothing has gone yet, or what is left is as good as nothing.
                Found::Client { .. } => {
                    assert_eq!(look(&world.clients, Slot::Second, &world.records).state, State::Whole);
                    assert_eq!(
                        tree_of(&dir),
                        world.wanted(if way == Way::Links { Slot::Second } else { Slot::Third }, 34_804)
                    );
                }
                Found::Empty => assert!(tree_of(&dir).is_empty()),
                Found::Broken { why: Broken::HalfDeleted, .. } => {
                    assert_eq!(
                        delete(&world.clients, &dir, &Caller::new()),
                        Ok(Deleted { left: Vec::new() }),
                        "{step}"
                    );
                    assert!(!dir.exists());
                }
                Found::Nothing => assert!(outcome.is_ok()),
                other => panic!("{step}: {other:?}"),
            }
            let _ = fs::remove_dir_all(&dir);
        }
        assert_eq!(stamps_of(main_of(&world)), before);
    }
}

fn made_again(world: &Clients, way: Way) -> PathBuf {
    let dir = world.root(Slot::Second);
    if !dir.exists() {
        fs::create_dir(dir).unwrap();
    }
    made(world, Slot::Second, way)
}

/// D13: a link is taken away, and nothing behind it is touched, wherever it leads and
/// whoever has put it there.
#[test]
fn links_in_the_folder_are_never_followed() {
    let world = Clients::new(34_804);
    let own = made(&world, Slot::Second, Way::Copy);
    let photos = world.path("photos");
    fs::create_dir(&photos).unwrap();
    fs::write(photos.join("a.jpg"), "photo").unwrap();
    let before = [stamps_of(main_of(&world)), stamps_of(&photos)];
    // The last of these was made by hand, and only goes as far as the game does.
    for (dir, is_own) in [(&own, true), (&world.root(Slot::Third).to_path_buf(), false)] {
        make_junction(&dir.join("photos"), &photos).unwrap();
        make_junction(&dir.join("loop"), dir).unwrap();
        make_junction(&dir.join("Assets/Data/main"), main_of(&world)).unwrap();
        make_junction(&dir.join("Assets/Data/up"), &world.path("")).unwrap();
        make_junction(&dir.join("Assets/Data/Table/one"), &dir.join("Assets")).unwrap();
        make_junction(&dir.join("Assets/Config/gone"), &world.path("gone")).unwrap();
        make_junction(&dir.join("TempFiles"), &photos).unwrap();
        let mut left = vec!["loop", "photos"];
        // These can only be made with rights that not everybody has.
        if make_symlink(&dir.join("Assets/Data/folder"), main_of(&world)) {
            assert!(make_symlink(&dir.join("Online/file"), &main_of(&world).join("Gersang.exe")));
            assert!(make_symlink(&dir.join("d3d9.dll"), &main_of(&world).join("Gersang.exe")));
            left.insert(0, "d3d9.dll");
        }
        if is_own {
            left.clear();
        }
        assert_eq!(delete(&world.clients, dir, &Caller::new()).unwrap().left, left);
        assert_eq!([stamps_of(main_of(&world)), stamps_of(&photos)], before);
        assert_eq!(dir.exists(), !is_own);
    }
}

/// Whatever is no client's folder, or has anything to do with another one, is not deleted.
#[test]
fn only_the_folder_of_a_client_is_deleted() {
    let world = Clients::new(34_804);
    let main = main_of(&world);
    make_junction(&world.path("alias"), main).unwrap();
    make_junction(&world.path("door"), &world.path("")).unwrap();
    make_junction(&world.path("link"), world.root(Slot::Third)).unwrap();
    fs::create_dir_all(world.path("photos/holiday")).unwrap();
    fs::write(world.path("photos/holiday/a.jpg"), "photo").unwrap();
    fs::create_dir(world.path("empty")).unwrap();
    // A client that holds the folder of another one.
    let holder = [Client::new(Slot::Second, world.root(Slot::Third).join("Assets")), world.clients[0].clone()];
    // One that another takes its data from, which the app has not been told is the main one.
    let source = world.path("source");
    world.game.write(34_804, &source).unwrap();
    let leaning = world.path("leaning");
    world.game.write(34_804, &leaning).unwrap();
    fs::remove_dir_all(leaning.join("Online/Map")).unwrap();
    make_junction(&leaning.join("Online/Map"), &source.join("Online/Map")).unwrap();
    let leaning = [world.clients[0].clone(), Client::new(Slot::Third, &leaning)];

    let before = stamps_of(&world.path(""));
    let other = |slot, how| Reason::Refused(Refusal::OtherClient { slot, how });
    let user = PathBuf::from(std::env::var_os("USERPROFILE").unwrap());
    let windows = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
    let root = PathBuf::from(main.ancestors().last().unwrap());
    let name = main.file_name().unwrap();
    let table: Vec<(&[Client], PathBuf, Reason)> = vec![
        (&world.clients, main.to_path_buf(), other(Slot::Main, Overlap::Same)),
        (&world.clients, world.path("door").join(name), other(Slot::Main, Overlap::Same)),
        (&world.clients, main.join("Online"), other(Slot::Main, Overlap::Inside)),
        (&world.clients, world.path(""), other(Slot::Main, Overlap::Around)),
        (&world.clients, world.path("alias"), Reason::Refused(Refusal::Link)),
        (&world.clients, world.path("link"), Reason::Refused(Refusal::Link)),
        (&world.clients, world.path("alias/Online"), other(Slot::Main, Overlap::Inside)),
        (&world.clients, world.path("photos"), Reason::NotAClient { missing: "Run.exe" }),
        (&world.clients, world.path("empty"), Reason::NotAClient { missing: "Run.exe" }),
        (&world.clients, world.path("nothing"), Reason::NoFolder { drive: false }),
        (&world.clients, root.clone(), Reason::Refused(Refusal::DriveRoot)),
        (&[], root, Reason::Refused(Refusal::DriveRoot)),
        (&[], user.clone(), Reason::Refused(Refusal::NotAPath)),
        (&[], user.join("AppData"), Reason::Refused(Refusal::NotAPath)),
        (&[], windows, Reason::Refused(Refusal::NotAPath)),
        (&[], PathBuf::from("Gersang2"), Reason::Refused(Refusal::NotAPath)),
        (&[], PathBuf::from(r"\\server\share\Gersang2"), Reason::Refused(Refusal::Network)),
        (&holder, world.root(Slot::Third).to_path_buf(), other(Slot::Second, Overlap::Around)),
        (&leaning, source, other(Slot::Third, Overlap::Around)),
    ];
    for (clients, dir, reason) in table {
        assert_eq!(delete(clients, &dir, &Caller::new()), Err(reason), "{}", dir.display());
    }
    assert_eq!(stamps_of(&world.path("")), before);
}

/// D16: another may have put things of their own into a folder the app has not made.
#[test]
fn only_what_is_the_games_goes_from_a_folder_of_others() {
    for slot in [Slot::Second, Slot::Third] {
        let world = Clients::new(34_804);
        let dir = world.root(slot);
        for file in ["photos/a.jpg", "note.txt", "Gersang2.exe", "ScreenShots/a.jpg", "TempFiles/a", "a.dmp"] {
            fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
            fs::write(dir.join(file), "x").unwrap();
        }
        let left = delete(&world.clients, dir, &Caller::new()).unwrap().left;
        assert_eq!(left, ["Gersang2.exe", "note.txt", "photos"]);
        assert_eq!(tree_of(dir).into_keys().collect::<Vec<_>>(), ["Gersang2.exe", "note.txt", "photos/a.jpg"]);
        assert!(!dir.join(FOLDER).exists());
        // What is left is no client's any more, and cannot be deleted from the app again.
        assert_eq!(judge(dir, slot, &world.clients).found, Found::Other);
    }
}

/// Between looking and deleting others can change the folder.
#[test]
fn folders_cannot_be_exchanged_while_they_are_deleted() {
    let world = Clients::new(34_804);
    let before = stamps_of(main_of(&world));
    let dir = made(&world, Slot::Second, Way::Copy);
    let (sounds, main) = (dir.join("Assets/Sounds"), main_of(&world).join("Assets/Sounds"));
    let tried = std::sync::Arc::new(AtomicU32::new(0));
    let caller = Caller::watching({
        let (dir, tried) = (dir.clone(), tried.clone());
        move |moment| {
            // As long as there is a file in it that would be deleted behind the link.
            if matches!(moment, Moment::Remove(_)) && sounds.join("hit.wav").exists() {
                let moved = fs::rename(&sounds, dir.with_file_name("moved")).is_ok();
                assert!(!moved && fs::rename(&dir, dir.with_file_name("moved")).is_err());
                tried.fetch_add(1, Ordering::Relaxed);
            }
        }
    });
    delete(&world.clients, &dir, &caller).unwrap();
    assert!(tried.load(Ordering::Relaxed) > 0 && !dir.exists());

    // A link that comes into it later is not gone through.
    let dir = made_again(&world, Way::Links);
    let late = dir.join("Assets/Config/late");
    let caller = Caller::watching({
        let late = late.clone();
        move |_| {
            if !late.exists() && late.parent().unwrap().exists() {
                make_junction(&late, &main).unwrap();
            }
        }
    });
    let outcome = delete(&world.clients, &dir, &caller);
    assert!(matches!(outcome, Err(Reason::LinkInside { .. } | Reason::Disk { .. })), "{outcome:?}");
    assert_eq!(stamps_of(main_of(&world)), before);
    assert_eq!(delete(&world.clients, &dir, &Caller::new()), Ok(Deleted { left: Vec::new() }));
    assert_eq!(stamps_of(main_of(&world)), before);
}

#[test]
fn nothing_is_deleted_while_it_is_in_use() {
    let world = Clients::new(34_804);
    let dir = world.root(Slot::Second);
    let before = stamps_of(dir);
    let caller = Caller::new();
    caller.run(dir.join("Gersang.exe"));
    let used = InUse { clients: vec![Slot::Second], ..InUse::default() };
    assert_eq!(delete(&world.clients, dir, &caller), Err(Reason::InUse(used)));
    caller.stop_all();
    caller.hide("Gersang.exe");
    assert_eq!(delete(&world.clients, dir, &caller), Err(Reason::InUse(InUse { unknown: true, ..InUse::default() })));
    caller.stop_all();
    {
        // T-36: something else is being done to it.
        let hands = Hands::new(&caller);
        let _lock = Ours::of(dir).lock(Slot::Second, &hands).unwrap();
        assert_eq!(delete(&world.clients, dir, &caller), Err(Reason::Busy { slot: Slot::Second }));
    }
    // What nobody knows how to follow stops it before anything is gone.
    make_odd(&dir.join("Assets/Config/odd"));
    let odd = GamePath::new("Assets/Config/odd").unwrap();
    assert_eq!(delete(&world.clients, dir, &caller), Err(Reason::UnknownKind { path: odd, tag: 0xa000_001d }));
    fs::remove_dir(dir.join("Assets/Config/odd")).unwrap();
    let files = |stamps: Vec<(String, u64, u64)>| stamps.into_iter().filter(|(_, len, _)| *len > 0).collect::<Vec<_>>();
    assert_eq!(files(stamps_of(dir)), files(before));
    assert_eq!(look(&world.clients, Slot::Second, &world.records).state, State::Whole);

    // The others may be played.
    caller.run(main_of(&world).join("Gersang.exe"));
    delete(&world.clients, dir, &caller).unwrap();
}

#[test]
fn file_that_is_held_open_stops_it_and_is_named() {
    let world = Clients::new(34_804);
    let dir = made(&world, Slot::Third, Way::Copy);
    let held = std::os::windows::fs::OpenOptionsExt::share_mode(fs::OpenOptions::new().read(true), 1)
        .open(dir.join("Assets/Sounds/hit.wav"))
        .unwrap();
    let path = GamePath::new("Assets/Sounds/hit.wav").unwrap();
    assert_eq!(delete(&world.clients, &dir, &Caller::new()), Err(Reason::Held { path }));
    assert!(matches!(judge(&dir, Slot::Third, &world.clients).found, Found::Broken { why: Broken::HalfDeleted, .. }));
    drop(held);
    delete(&world.clients, &dir, &Caller::new()).unwrap();
    assert!(!dir.exists());
}

#[test]
fn stopping_leaves_the_folder_half_deleted() {
    let world = Clients::new(34_804);
    let dir = made(&world, Slot::Third, Way::Copy);
    let caller = Caller::new();
    // While it is only looked at, nothing has happened to it.
    caller.stop_at_step(0);
    assert_eq!(delete(&world.clients, &dir, &caller), Err(Reason::Stopped));
    assert_eq!(
        judge(&dir, Slot::Third, &world.clients[..1]).found,
        Found::Client { kind: Kind::Copied, version: crate::testing::v(34_804) }
    );
    caller.stop_at_step(20);
    assert_eq!(delete(&world.clients, &dir, &caller), Err(Reason::Stopped));
    assert!(matches!(judge(&dir, Slot::Third, &world.clients).found, Found::Broken { why: Broken::HalfDeleted, .. }));
    assert_eq!(delete(&world.clients, &dir, &Caller::new()), Ok(Deleted { left: Vec::new() }));
}

/// T-34: a folder only goes as a whole if the app can be sure that it has made it.
#[test]
fn what_is_written_of_another_folder_is_not_believed() {
    let world = Clients::new(34_804);
    let made = made(&world, Slot::Second, Way::Copy);
    // Someone copies the folder of a client with everything that is in it.
    let copy = |name: &str| {
        let dir = world.path(name);
        crate::testing::write_tree(&dir, &tree_of(&made));
        crate::testing::write_tree(&dir.join(FOLDER), &tree_of(&made.join(FOLDER)));
        fs::write(dir.join("note.txt"), "the user's").unwrap();
        dir
    };
    let copied = copy("copied");
    assert_eq!(delete(&world.clients, &copied, &Caller::new()).unwrap().left, ["note.txt"]);
    let damaged = copy("damaged");
    fs::write(Ours::of(&damaged).marker(), "gersang-multi-client marker\nwhatever").unwrap();
    assert_eq!(delete(&world.clients, &damaged, &Caller::new()).unwrap().left, ["note.txt"]);

    // By the link of a client that was made by others, the marker of the main client would be
    // read. The link is taken away, and what is behind it stays.
    let linked = world.path("linked");
    crate::testing::write_tree(&linked, &world.game.at(34_804));
    let behind = Ours::of(main_of(&world));
    fs::create_dir(&behind.dir).unwrap();
    fs::write(behind.dir.join("marker"), "the main client's").unwrap();
    make_junction(&linked.join(FOLDER), &behind.dir).unwrap();
    assert_eq!(delete(&world.clients, &linked, &Caller::new()), Ok(Deleted { left: Vec::new() }));
    assert_eq!(fs::read_to_string(behind.marker()).unwrap(), "the main client's");
}
