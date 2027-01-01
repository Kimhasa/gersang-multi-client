use super::*;
use crate::disk::make_junction;
use crate::host::Moment;
use crate::look::{State, look};
use crate::reason::Refusal;
use crate::testing::{Caller, Clients, Tree, each_in, stamps_of, tree_of};
use std::fs;
use std::path::PathBuf;

/// Only the main client, and a place where others are to be made.
struct World {
    all: Clients,
    new: PathBuf,
}

impl World {
    fn new() -> World {
        let all = Clients::new(34_804);
        let new = all.path("새 폴더 2");
        World { all, new }
    }

    fn main(&self) -> &[Client] {
        &self.all.clients[..1]
    }

    fn make(&self, way: Way, caller: &Caller) -> Result<Client, Reason> {
        make(self.main(), Slot::Second, &self.new, way, caller)
    }

    fn wanted(&self, way: Way) -> Tree {
        let slot = if way == Way::Links { Slot::Second } else { Slot::Third };
        self.all.wanted(slot, 34_804)
    }

    /// Finds the new client as whole as one that was made in one go.
    #[track_caller]
    fn check(&self, client: &Client, way: Way) {
        assert_eq!(client.slot, Slot::Second);
        let differing = |tree: &Tree| tree.keys().cloned().collect::<Vec<_>>();
        let (found, wanted) = (tree_of(&client.dir), self.wanted(way));
        assert_eq!(differing(&found), differing(&wanted));
        assert!(found == wanted);
        let clients = [self.main()[0].clone(), client.clone()];
        let look = look(&clients, Slot::Second, &self.all.records);
        assert_eq!((look.state, look.kind), (State::Whole, Some(way.kind())));
        assert_eq!((look.hints, look.unpatchable), (Vec::new(), None));
    }
}

const WAYS: [Way; 2] = [Way::Links, Way::Copy];

/// Does `act` with every so many of the steps that making a client takes, in a new folder each
/// time, and makes sure that the main client is as it was. Several main clients are used at
/// once, for no two can be made from one at a time.
fn at_steps(way: Way, every: usize, act: impl Fn(&World, u32, u32) + Sync) {
    let counter = Caller::new();
    World::new().make(way, &counter).unwrap();
    let steps: Vec<u32> = (0..counter.steps()).step_by(every).collect();
    let make = || {
        let world = World::new();
        (stamps_of(world.all.root(Slot::Main)), world)
    };
    each_in(&steps, make, |(before, world), step| {
        act(world, *step, counter.steps());
        fs::remove_dir_all(&world.new).unwrap();
        assert_eq!(&stamps_of(world.all.root(Slot::Main)), before);
    });
}

#[test]
fn client_is_made_by_links_and_by_copy() {
    for way in WAYS {
        let world = World::new();
        let before = stamps_of(world.all.root(Slot::Main));
        let caller = Caller::new();
        let client = world.make(way, &caller).unwrap();
        world.check(&client, way);
        assert_eq!(stamps_of(world.all.root(Slot::Main)), before);
        // Nothing but the marker is left of the app, and the main client has nothing at all.
        let ours = tree_of(&Ours::of(&client.dir).dir).into_keys().collect::<Vec<_>>();
        assert_eq!(ours, if way == Way::Links { vec!["fitted", "marker"] } else { vec!["marker"] });
        let told = caller.progress();
        assert!(told.windows(2).all(|pair| pair[0].overall <= pair[1].overall));
        assert_eq!(told.last().map(|last| (last.overall, last.done)), Some((1.0, told.last().unwrap().total)));
        // Files keep their times: that is how the main client's own are told from later ones.
        let time = |root: &Path| disk::look(&root.join("Gersang.exe")).unwrap().unwrap().modified;
        assert_eq!(time(&client.dir), time(world.all.root(Slot::Main)));
        // Where one is, no other is made.
        assert!(matches!(world.make(way, &Caller::new()), Err(Reason::InTheWay { .. })));
    }
}

/// R057, R087, R445: what running the game leaves behind belongs to one client, and what is
/// not known is copied and never linked.
#[test]
fn neither_leavings_nor_unknown_folders_are_shared() {
    for way in WAYS {
        let world = World::new();
        let main = world.all.root(Slot::Main).to_path_buf();
        for file in [
            "TempFiles/a",
            "ScreenShots/a.jpg",
            "GersangDown/a",
            "PatchTemp/a",
            "a.dmp",
            "a.bmp",
            "A.TMP",
            "Mystery/deep/a",
            "Assets/Extra/b",
            "Assets/Config/mine.dat",
            "note.txt",
        ] {
            fs::create_dir_all(main.join(file).parent().unwrap()).unwrap();
            fs::write(main.join(file), "12345").unwrap();
        }
        fs::create_dir_all(main.join("Assets/Nothing")).unwrap();
        make_junction(&main.join("ScreenShots/link"), &main).unwrap();
        // Another program holds them open.
        let _open = fs::File::open(main.join("Gersang.exe")).unwrap();

        let room = room(&main, &Caller::new()).unwrap();
        let unknown: Vec<(&str, bool)> = room.unknown.iter().map(|(path, size)| (path.as_str(), *size > 0)).collect();
        assert_eq!(unknown, [("Assets/Extra", true), ("Assets/Nothing", false), ("Mystery", true)]);

        let client = world.make(way, &Caller::new()).unwrap();
        let mut wanted = world.wanted(way);
        for own in ["Mystery/deep/a", "Assets/Extra/b", "Assets/Config/mine.dat", "note.txt"] {
            wanted.insert(own.to_owned(), b"12345".to_vec());
        }
        assert!(tree_of(&client.dir) == wanted, "{way:?}");
        assert!(client.dir.join("Assets/Nothing").is_dir());
        assert_eq!(disk::look(&client.dir.join("Mystery")).unwrap().unwrap().thing, Thing::Folder);
    }
}

#[test]
fn room_that_is_told_is_what_is_taken() {
    let world = World::new();
    let main = world.all.root(Slot::Main);
    let room = room(main, &Caller::new()).unwrap();
    let volume = Volume::of(main).unwrap();
    let taken = |tree: Tree| tree.values().map(|bytes| volume.room_for(bytes.len() as u64)).sum::<u64>();
    let mark = volume.room_for(4);
    assert_eq!(room.copy, taken(world.wanted(Way::Copy)) - mark + MARGIN);
    assert!(room.links < room.copy && room.unknown.is_empty());

    for way in WAYS {
        let caller = Caller::new();
        caller.give_room(if way == Way::Links { room.links } else { room.copy } - 1);
        assert!(matches!(world.make(way, &caller), Err(Reason::NotEnoughSpace { .. })));
        assert!(!world.new.exists());
        caller.give_room(if way == Way::Links { room.links } else { room.copy });
        world.check(&world.make(way, &caller).unwrap(), way);
        fs::remove_dir_all(&world.new).unwrap();
    }
}

/// R031, R439: whenever the making of a client is cut off, the folder says that it is not
/// whole, and making it again ends in the same as if nothing had happened.
#[test]
fn make_that_is_cut_off_is_gone_on_with() {
    for way in WAYS {
        // Every step where there are links, and those of a copy are all alike.
        at_steps(way, if way == Way::Links { 1 } else { 7 }, |world, step, steps| {
            let caller = Caller::dying_at(step);
            let made = world.make(way, &caller);
            if !caller.has_died(step, steps) {
                return;
            }
            match (made, judge(&world.new, Slot::Second, world.main()).found) {
                // Only the locks were still to be deleted.
                (Ok(client), Found::Client { .. }) => world.check(&client, way),
                (Err(_), Found::Nothing | Found::Empty | Found::Broken { why: Broken::Unfinished, .. }) => {
                    world.check(&world.make(way, &Caller::new()).unwrap(), way);
                }
                other => panic!("{step}: {other:?}"),
            }
        });
    }
}

/// R033, R053, R446: what goes wrong comes back as what it is, and never as a client.
#[test]
fn make_that_fails_says_so_and_can_be_tried_again() {
    for way in WAYS {
        at_steps(way, if way == Way::Links { 1 } else { 11 }, |world, step, _| {
            let code = [disk::ACCESS_DENIED, disk::DISK_FULL][step as usize % 2];
            // Some of the steps are not needed for the client, such as the last ones, which
            // delete the locks.
            match world.make(way, &Caller::failing_at(step, code)) {
                Ok(client) => world.check(&client, way),
                Err(
                    Reason::NotWritable { .. } | Reason::NotEnoughSpace { .. } | Reason::Disk { code: 5 | 112, .. },
                ) => {
                    world.check(&world.make(way, &Caller::new()).unwrap(), way);
                }
                Err(reason) => panic!("{step}: {reason:?}"),
            }
        });
    }
}

#[test]
fn stopping_removes_what_was_made() {
    for way in WAYS {
        let world = World::new();
        let before = stamps_of(world.all.root(Slot::Main));
        for (step, was_there) in [(0, false), (1, false), (5, true), (12, false), (30, true), (45, false)] {
            if was_there {
                fs::create_dir(&world.new).unwrap();
            }
            let caller = Caller::new();
            caller.stop_at_step(step);
            assert_eq!(world.make(way, &caller), Err(Reason::Stopped), "{step}");
            assert_eq!(world.new.exists(), was_there, "{way:?} {step}");
            if was_there {
                assert!(disk::list(&world.new).unwrap().is_empty());
                fs::remove_dir(&world.new).unwrap();
            }
        }
        assert_eq!(stamps_of(world.all.root(Slot::Main)), before);
        world.check(&world.make(way, &Caller::new()).unwrap(), way);
    }
}

/// D28, F18: files are not taken from a client the game runs from, and it may be started at
/// any moment.
#[test]
fn main_client_has_to_be_off_all_the_time() {
    let world = World::new();
    let game = world.all.root(Slot::Main).join("Gersang.exe");
    let caller = Caller::new();
    caller.run(&game);
    assert_eq!(world.make(Way::Copy, &caller), Err(Reason::MainMustBeOff));
    assert!(!world.new.exists());
    caller.stop_all();
    caller.hide("Gersang.exe");
    let unknown = InUse { unknown: true, ..InUse::default() };
    assert_eq!(world.make(Way::Copy, &caller), Err(Reason::InUse(unknown)));

    for times in [1, 2] {
        let caller = Caller::new();
        caller.run_after_asked(times, game.clone());
        assert_eq!(world.make(Way::Copy, &caller), Err(Reason::MainMustBeOff), "{times}");
        let judged = judge(&world.new, Slot::Second, world.main());
        assert!(matches!(judged.found, Found::Broken { why: Broken::Unfinished, .. }), "{judged:?}");
    }
    // The other clients may be played meanwhile.
    let caller = Caller::new();
    caller.run(world.all.root(Slot::Third).join("Gersang.exe"));
    world.check(&world.make(Way::Copy, &caller).unwrap(), Way::Copy);
}

/// F06: a scanner takes a file away right after it was written.
#[test]
fn f06_client_that_lacks_a_file_is_not_taken_for_whole() {
    for way in WAYS {
        let world = World::new();
        let victim = world.new.join("Gersang.exe");
        // As long as it is written it cannot be taken. Another file waits until it is gone.
        let taken = move |_| {
            std::thread::sleep(std::time::Duration::from_millis(1));
            fs::remove_file(&victim).is_ok()
        };
        let caller = Caller::watching(move |moment| {
            if matches!(moment, Moment::Create(path) if path.ends_with("Korean.gts")) {
                assert!((0..10_000).any(&taken));
            }
        });
        let paths = vec![GamePath::new("Gersang.exe").unwrap()];
        assert_eq!(world.make(way, &caller), Err(Reason::Incomplete { paths }));
        world.check(&world.make(way, &Caller::new()).unwrap(), way);
    }
}

/// R061, R442: one client has nothing to do with the making of another.
#[test]
fn other_clients_are_left_alone() {
    let world = World::new();
    let clients = &world.all.clients[..2];
    let before = stamps_of(world.all.root(Slot::Second));
    let third = |caller: &Caller| make(clients, Slot::Third, &world.new, Way::Links, caller);
    assert!(third(&Caller::failing_at(20, disk::DISK_FULL)).is_err());
    assert_eq!(stamps_of(world.all.root(Slot::Second)), before);
    third(&Caller::new()).unwrap();
    assert_eq!(stamps_of(world.all.root(Slot::Second)), before);
    assert_eq!(look(clients, Slot::Second, &world.all.records).state, State::Whole);
}

#[test]
fn client_that_was_begun_one_way_can_be_made_the_other() {
    for (first, then) in [(Way::Links, Way::Copy), (Way::Copy, Way::Links)] {
        let world = World::new();
        let before = stamps_of(world.all.root(Slot::Main));
        assert!(world.make(first, &Caller::dying_at(40)).is_err());
        world.check(&world.make(then, &Caller::new()).unwrap(), then);
        assert_eq!(stamps_of(world.all.root(Slot::Main)), before);
    }
}

/// R253 and others: what others are made from has to be a whole client itself.
#[test]
fn clients_are_only_made_from_a_whole_main_client() {
    let world = World::new();
    let new = |dir: &Path| make(&[Client::new(Slot::Main, dir)], Slot::Second, &world.new, Way::Copy, &Caller::new());
    let linked = world.all.root(Slot::Second);
    assert!(matches!(new(linked), Err(Reason::LinkInside { .. })));
    assert_eq!(new(&world.all.path("not there")), Err(Reason::NoFolder { drive: false }));
    fs::create_dir(world.all.path("empty")).unwrap();
    assert!(matches!(new(&world.all.path("empty")), Err(Reason::NotAClient { .. })));
    fs::remove_file(world.all.root(Slot::Third).join("Gersang.exe")).unwrap();
    assert_eq!(new(world.all.root(Slot::Third)), Err(Reason::Broken(Broken::Missing { what: "Gersang.exe" })));
    // A link further down is only met when everything is gone through.
    let main = world.all.root(Slot::Main);
    make_junction(&main.join("Assets/Data/link"), linked).unwrap();
    assert!(matches!(new(main), Err(Reason::LinkInside { path }) if path.as_str() == "Assets/Data/link"));
    assert!(!world.new.exists());
}

#[test]
fn nothing_is_made_where_it_may_not_be() {
    let world = World::new();
    let make = |slot: Slot, dir: &Path| make(&world.all.clients, slot, dir, Way::Links, &Caller::new());
    let refused = |slot, dir: &Path| match make(slot, dir) {
        Err(Reason::Refused(refusal)) => refusal,
        other => panic!("{other:?}"),
    };
    assert_eq!(refused(Slot::Second, Path::new("Gersang2")), Refusal::NotAPath);
    assert!(matches!(refused(Slot::Second, &world.all.root(Slot::Main).join("new")), Refusal::OtherClient { .. }));
    assert!(matches!(refused(Slot::Third, world.all.root(Slot::Second)), Refusal::OtherClient { .. }));
    assert!(matches!(make(Slot::Main, &world.new), Err(Reason::Internal(_))));
    fs::create_dir(&world.new).unwrap();
    fs::write(world.new.join("photo.jpg"), "photo").unwrap();
    assert!(matches!(make(Slot::Second, &world.new), Err(Reason::InTheWay { .. })));
    assert_eq!(tree_of(&world.new).len(), 1);

    // T-35: where the user has no right to make anything.
    let closed = world.all.path("closed");
    fs::create_dir(&closed).unwrap();
    let rights = |what: &str, who: &str| {
        let done = std::process::Command::new("icacls").arg(&closed).args([what, who]).output().unwrap();
        assert!(done.status.success(), "{done:?}");
    };
    rights("/deny", "*S-1-1-0:(AD,WD)");
    let judged = judge(&closed.join("new"), Slot::Second, world.main());
    let made = make(Slot::Second, &closed.join("new"));
    rights("/remove:d", "*S-1-1-0");
    assert!(judged.drive.is_some_and(|drive| !drive.writable) && judged.refused.is_none());
    assert_eq!(made, Err(Reason::NotWritable { code: disk::ACCESS_DENIED }));
}

#[test]
fn install_that_was_cut_off_is_no_place_for_a_client() {
    let world = World::new();
    fs::create_dir(&world.new).unwrap();
    fs::write(world.new.join("Gersang.exe"), "half of it").unwrap();
    let marker = Marker { own: true, ..Marker::new(Kind::Main, Made::Making, Id::of(&world.new).unwrap()) };
    fs::create_dir(Ours::of(&world.new).dir).unwrap();
    marker.write(&Ours::of(&world.new), &Hands::new(&Caller::new())).unwrap();
    for way in WAYS {
        assert_eq!(world.make(way, &Caller::new()), Err(Reason::Broken(Broken::Unfinished)));
    }
    assert_eq!(tree_of(&world.new).len(), 1);
}

/// A file that was cut off by a power cut can have its length and its time, and nothing in it.
#[test]
fn files_from_before_a_power_cut_are_read_before_they_are_believed() {
    let world = World::new();
    let is_last = |moment: &Moment| matches!(moment, Moment::Create(path) if path.ends_with("Online/vsn.dat"));
    assert!(world.make(Way::Copy, &Caller::dying_when(is_last)).is_err());
    let path = world.new.join("Assets/Sounds/BGM/town.gbm");
    let was = disk::look(&path).unwrap().unwrap();
    let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    std::io::Write::write_all(&mut &file, &[0; 4096]).unwrap();
    file.set_modified(time_of(was.modified).unwrap()).unwrap();
    drop(file);
    let is = disk::look(&path).unwrap().unwrap();
    assert_eq!((is.len, is.modified), (was.len, was.modified));
    world.check(&world.make(Way::Copy, &Caller::new()).unwrap(), Way::Copy);
    assert_eq!(
        judge(&world.new, Slot::Second, world.main()).found,
        Found::Client { kind: Kind::Copied, version: crate::testing::v(34_804) }
    );
}
