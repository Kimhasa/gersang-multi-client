use super::*;
use crate::disk::make_junction;
use crate::folder::SHARED;
use crate::host::Moment;
use crate::look::{State, look};
use crate::patch::patch;
use crate::reason::{InUse, Overlap, Refusal};
use crate::run::{Done, Until};
use crate::testing::{Caller, Clients, Tree, each_in, make_symlink, stamps_of, tree_of, v, write_tree};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

const LATEST: u32 = 34_804;

/// The main client, and the folder of a second one as another program has left it.
struct World {
    all: Clients,
    dir: PathBuf,
}

impl World {
    /// With the second one having these links into the main client, and the rest of its own.
    fn new(links: &[&str]) -> World {
        let all = Clients::new(LATEST);
        let world = World { dir: all.path("of another program"), all };
        world.write(links);
        world
    }

    fn write(&self, links: &[&str]) {
        let is_behind = |path: &str| links.iter().any(|link| path.starts_with(&format!("{link}/")));
        write_tree(&self.dir, &self.all.game.at(LATEST).into_iter().filter(|(path, _)| !is_behind(path)).collect());
        for link in links {
            fs::create_dir_all(self.main().join(link)).unwrap();
            fs::create_dir_all(self.dir.join(link).parent().unwrap()).unwrap();
            make_junction(&self.dir.join(link), &self.main().join(link)).unwrap();
        }
    }

    fn main(&self) -> &Path {
        self.all.root(Slot::Main)
    }

    fn adopt(&self, caller: &Caller) -> Result<Client, Reason> {
        adopt(&self.all.clients[..1], Slot::Second, &self.dir, &self.all.records, caller)
    }

    fn clients(&self) -> Vec<Client> {
        vec![self.all.clients[0].clone(), Client::new(Slot::Second, disk::final_path(&self.dir).unwrap())]
    }

    fn state(&self) -> State {
        look(&self.clients(), Slot::Second, &self.all.records).state
    }

    fn wanted(&self) -> Tree {
        self.all.wanted(Slot::Second, LATEST)
    }
}

/// The names of what is in a folder, for when a comparison fails.
fn names(tree: &Tree) -> Vec<&str> {
    tree.keys().map(String::as_str).collect()
}

/// T-28: every way in which clients with links have been made by others.
#[test]
fn clients_of_other_programs_are_taken_over() {
    let too = |more: &[&'static str]| SHARED.iter().chain(more).copied().collect::<Vec<_>>();
    for links in [
        too(&[]),
        // Whatever is at the top of the main client's folder is linked by some of them.
        too(&["TempFiles", "ScreenShots", "XIGNCODE", "Mystery"]),
        too(&["Assets/Config", "GersangDown"]),
        vec!["Online", "Assets", "DLL"],
        vec!["Online", "Assets", "DLL", "XIGNCODE", "TempFiles"],
    ] {
        let world = World::new(&links);
        let before = stamps_of(world.main());
        let client = world.adopt(&Caller::new()).unwrap_or_else(|reason| panic!("{links:?}: {reason:?}"));
        assert_eq!(client, world.clients()[1]);
        assert_eq!(world.state(), State::Whole, "{links:?}");
        assert_eq!(stamps_of(world.main()), before);

        let mut wanted = world.wanted();
        for link in links.iter().filter(|link| ["XIGNCODE", "Mystery", "Assets/Config"].contains(link)) {
            wanted.retain(|path, _| !path.starts_with(&format!("{link}/")));
            wanted.insert((*link).to_owned(), b"a link".to_vec());
        }
        let tree = tree_of(&world.dir);
        assert_eq!(names(&tree), names(&wanted), "{links:?}");
        assert!(tree == wanted);
        for link in tree.iter().filter(|(_, bytes)| **bytes == b"a link").map(|(path, _)| GamePath::new(path).unwrap())
        {
            assert!(folder::leads_to_same(&world.dir, world.main(), &link));
        }
        // A second time there is nothing to do.
        let caller = Caller::new();
        let stamps = stamps_of(&world.dir);
        world.adopt(&caller).unwrap();
        assert_eq!(stamps_of(&world.dir), stamps);
    }
}

/// The folder the official programs were told of last is where the app looks for the game.
/// Another program like this one may have left that of a linked client there.
#[test]
fn a_linked_client_leads_to_the_main_one() {
    let main = |world: &World| Some(disk::final_path(world.main()).unwrap());
    for links in [SHARED.to_vec(), vec!["TempFiles", "Online", "Assets", "DLL"], vec!["Online/Map"]] {
        let world = World::new(&links);
        assert_eq!(folder::main_of(&world.dir), main(&world), "{links:?}");
        assert_eq!(folder::main_of(world.main()).as_deref(), Some(world.main()));
        // One that was made from a linked one leads to the same.
        let third = world.all.path("third");
        write_tree(
            &third,
            &world.all.game.at(LATEST).into_iter().filter(|(path, _)| !path.starts_with("Online/")).collect(),
        );
        fs::create_dir_all(third.join("Online")).unwrap();
        make_junction(&third.join("Online/Map"), &world.dir.join("Online/Map")).unwrap();
        assert_eq!(folder::main_of(&third), main(&world));
    }
    // A copy is one of its own, and so is a client that was moved away in parts: nothing says
    // where the rest of it was.
    let world = World::new(&[]);
    assert_eq!(folder::main_of(&world.dir).as_deref(), Some(world.dir.as_path()));
    let away = world.all.path("maps");
    fs::rename(world.dir.join("Online/Map"), &away).unwrap();
    assert_eq!(folder::main_of(&world.dir), None);
    make_junction(&world.dir.join("Online/Map"), &away).unwrap();
    assert_eq!(folder::main_of(&world.dir), None);
    assert_eq!(folder::main_of(&world.all.path("nowhere")), None);
}

/// The other program may have made symbolic links, which take rights most people do not have.
#[test]
fn symbolic_links_become_junctions() {
    let world = World::new(&[]);
    for link in SHARED.iter().chain(&["TempFiles"]) {
        let _ = fs::remove_dir_all(world.dir.join(link));
        fs::create_dir_all(world.main().join(link)).unwrap();
        if !make_symlink(&world.dir.join(link), &world.main().join(link)) {
            return;
        }
    }
    let before = stamps_of(world.main());
    world.adopt(&Caller::new()).unwrap();
    assert_eq!((world.state(), stamps_of(world.main())), (State::Whole, before));
    for link in SHARED {
        assert_eq!(disk::look(&world.dir.join(link)).unwrap().unwrap().thing, Thing::Junction);
    }
    assert!(!world.dir.join("TempFiles").exists());
    // A link of a single file is of a time when the game was laid out in another way.
    assert!(make_symlink(&world.dir.join("system.gts.link"), &world.main().join("system.gts")));
    assert_eq!(world.adopt(&Caller::new()), Err(Reason::Broken(Broken::OldLayout)));
}

/// T-09, T-11: what the client has of its own stays, and only what belongs to a version is
/// taken from the main client.
#[test]
fn settings_and_pictures_of_the_client_stay() {
    let world = World::new(&SHARED);
    let own = [
        ("Assets/Config/Option.dat", "my own settings"),
        ("GerSangKR.ini", "[mine]"),
        ("Online/AKinteractive.cfg", "mine too"),
        ("ScreenShots/a.jpg", "a picture"),
        ("TempFiles/a", "of now"),
        ("note.txt", "a note"),
    ];
    for (path, text) in own {
        fs::create_dir_all(world.dir.join(path).parent().unwrap()).unwrap();
        fs::write(world.dir.join(path), text).unwrap();
    }
    fs::write(world.dir.join("Gersang.exe"), "an older one").unwrap();
    fs::write(world.dir.join("XIGNCODE/x3.xem"), "an older one").unwrap();
    fs::write(world.dir.join("Online/vsn.dat"), v(34_803).mark()).unwrap();
    fs::remove_file(world.dir.join("Online/PetSetting.dat")).unwrap();
    fs::remove_file(world.dir.join("run.ico")).unwrap();
    let link = |folder: &str| Id::of(&world.dir.join(folder)).unwrap();
    let made = |folder: &str| fs::symlink_metadata(world.dir.join(folder)).unwrap().created().unwrap();
    let links = SHARED.map(|folder| (link(folder), made(folder)));

    world.adopt(&Caller::new()).unwrap();
    let mut wanted = world.wanted();
    wanted.extend(own.map(|(path, text)| (path.to_owned(), text.as_bytes().to_vec())));
    let tree = tree_of(&world.dir);
    assert_eq!(names(&tree), names(&wanted));
    assert!(tree == wanted);
    assert_eq!(world.state(), State::Whole);
    // Links that were right were not made again.
    assert_eq!(SHARED.map(|folder| (link(folder), made(folder))), links);
}

/// T-31: the user has moved the main client. Nothing but the links has to be made again.
#[test]
fn links_are_set_anew_when_the_main_client_was_moved() {
    let world = World::new(&SHARED);
    world.adopt(&Caller::new()).unwrap();
    let moved = world.all.path("moved");
    fs::rename(world.main(), &moved).unwrap();
    assert_eq!(world.state(), State::Broken(Broken::MainGone));

    let main = [Client::new(Slot::Main, &moved)];
    let clients = [main[0].clone(), world.clients()[1].clone()];
    let state = || look(&clients, Slot::Second, &world.all.records).state;
    assert!(matches!(state(), State::Broken(Broken::LinkLost { .. })), "{:?}", state());
    let files = |dir: &Path| stamps_of(dir).into_iter().filter(|(_, len, _)| *len > 0).collect::<Vec<_>>();
    let before = [files(&moved), files(&world.dir)];
    adopt(&main, Slot::Second, &world.dir, &world.all.records, &Caller::new()).unwrap();
    assert_eq!(state(), State::Whole);
    assert_eq!([files(&moved), files(&world.dir)], before);

    // Two of the links were deleted by hand. One of them is the folder every client has.
    for link in ["Online/Map", "Assets/Sounds"] {
        fs::remove_dir(world.dir.join(link)).unwrap();
    }
    assert_eq!(state(), State::NeedsFit);
    adopt(&main, Slot::Second, &world.dir, &world.all.records, &Caller::new()).unwrap();
    assert_eq!((state(), files(&world.dir)), (State::Whole, before[1].clone()));
}

/// Whenever it is cut off, taking the folder over once more ends in the same, and until then
/// it does not pass for a client that can be started.
#[test]
fn taking_over_can_be_cut_off_at_every_step() {
    for links in [&["Online", "Assets", "DLL", "TempFiles"][..], &["Online/Map", "Online/GameSpr", "DLL"]] {
        let set_up = |world: &World| {
            let _ = fs::remove_dir_all(&world.dir);
            if links.len() == 4 {
                return world.write(links);
            }
            // This one lacks some of its links, and one of them leads elsewhere.
            world.write(&SHARED);
            SHARED.iter().for_each(|folder| fs::remove_dir(world.dir.join(folder)).unwrap());
            let other = world.all.root(Slot::Third).join("Online/Map");
            make_junction(&world.dir.join("Online/Map"), &other).unwrap();
            make_junction(&world.dir.join("DLL"), &world.main().join("DLL")).unwrap();
        };
        let counter = Caller::new();
        let world = World::new(&[]);
        set_up(&world);
        world.adopt(&counter).unwrap();
        let wanted = tree_of(&world.dir);
        assert_eq!(names(&wanted), names(&world.wanted()));
        let others = |world: &World| [Slot::Main, Slot::Third].map(|slot| stamps_of(world.all.root(slot)));
        let make = || {
            let world = World::new(&[]);
            set_up(&world);
            (others(&world), world)
        };
        let steps: Vec<u32> = (0..counter.steps()).collect();
        each_in(&steps, make, |(before, world), step| {
            set_up(world);
            let caller = Caller::dying_at(*step);
            let outcome = world.adopt(&caller);
            if !caller.has_died(*step, counter.steps()) {
                return;
            }
            // Where all of it is there, all of it is done.
            let state = world.state();
            assert!(state != State::Whole || tree_of(&world.dir) == wanted, "{step}: {outcome:?}");
            world.adopt(&Caller::new()).unwrap_or_else(|reason| panic!("{links:?} {step}: {reason:?} {state:?}"));
            assert_eq!(world.state(), State::Whole, "{step}");
            assert!(tree_of(&world.dir) == wanted, "{step}");
            assert_eq!(&others(world), before);
            let ours = tree_of(&world.dir.join(FOLDER)).into_keys().collect::<Vec<_>>();
            assert_eq!(ours, ["fitted", "marker"], "{step}");
        });
    }
}

/// Nothing can be put in the place of a link that stands for a whole half. It is there again
/// then, and whoever made the client can go on using it.
#[test]
fn link_that_cannot_be_replaced_comes_back() {
    let world = World::new(&["Online", "Assets", "DLL"]);
    let fails = |moment: &Moment| matches!(moment, Moment::Move(_, to) if to.ends_with("of another program/Online"));
    let failed = world.adopt(&Caller::failing_when(fails, disk::ACCESS_DENIED));
    assert_eq!(failed, Err(Reason::NotWritable { code: disk::ACCESS_DENIED }));
    assert!(folder::leads_to_same(&world.dir, world.main(), &GamePath::new("Online").unwrap()));
    world.adopt(&Caller::new()).unwrap();
    assert!(world.state() == State::Whole && tree_of(&world.dir) == world.wanted());
}

#[test]
fn copies_stay_as_they_are() {
    let world = World::new(&[]);
    fs::write(world.dir.join("Online/vsn.dat"), v(34_803).mark()).unwrap();
    make_junction(&world.dir.join("ScreenShots"), &world.main().join("Online")).unwrap();
    let before = [stamps_of(world.main()), stamps_of(&world.dir)];
    world.adopt(&Caller::new()).unwrap();
    // What running the game leaves is not to be shared, whoever has made it so.
    let without = |stamps: &[(String, u64, u64)]| {
        stamps.iter().filter(|(path, ..)| path != "ScreenShots").cloned().collect::<Vec<_>>()
    };
    assert_eq!([stamps_of(world.main()), stamps_of(&world.dir)], [before[0].clone(), without(&before[1])]);
    assert!(!world.dir.join(FOLDER).exists() && !world.dir.join("ScreenShots").exists());
    // It is patched like any other, from the version it is of.
    let clients = world.clients();
    let job = Job { server: &world.all.server, clients: &clients, records: &world.all.records };
    let run = patch(&job, &[Slot::Second], Until::Applied, &Caller::new());
    assert_eq!(run.client(Slot::Second).unwrap().result, Ok(Done::Patched(v(LATEST))));
}

#[test]
fn folders_that_cannot_be_put_right_are_refused() {
    let world = World::new(&SHARED);
    let refused = |reason: Reason| {
        let before = tree_of(&world.dir);
        assert_eq!(world.adopt(&Caller::new()), Err(reason));
        assert!(tree_of(&world.dir) == before && !world.dir.join(FOLDER).exists());
    };
    let path = |path: &str| GamePath::new(path).unwrap();
    // T-28, D37: a version from before the game was laid out anew.
    fs::write(world.dir.join("Online/vsn.dat"), v(34_099).mark()).unwrap();
    refused(Reason::Broken(Broken::OldLayout));
    fs::write(world.dir.join("Online/vsn.dat"), v(LATEST).mark()).unwrap();
    // Half of it is linked and half is not: which half is right cannot be told.
    fs::remove_dir(world.dir.join("Online/Map")).unwrap();
    fs::create_dir(world.dir.join("Online/Map")).unwrap();
    refused(Reason::Broken(Broken::Mixed { path: path("Online/Map") }));
    fs::remove_dir(world.dir.join("Online/Map")).unwrap();
    fs::remove_file(world.dir.join("Gersang.exe")).unwrap();
    refused(Reason::Broken(Broken::Missing { what: "Gersang.exe" }));

    let adopt = |slot, dir: &Path| adopt(&world.all.clients, slot, dir, &world.all.records, &Caller::new());
    let same = Refusal::OtherClient { slot: Slot::Main, how: Overlap::Same };
    assert_eq!(adopt(Slot::Second, world.main()), Err(Reason::Refused(same)));
    assert_eq!(adopt(Slot::Second, &world.all.path("nothing")), Err(Reason::NoFolder { drive: false }));
    fs::create_dir(world.all.path("empty")).unwrap();
    assert!(matches!(adopt(Slot::Second, &world.all.path("empty")), Err(Reason::NotAClient { .. })));
    // Without a main client there is nothing its links could lead to.
    fs::remove_file(world.main().join("Gersang.exe")).unwrap();
    let missing = Reason::Broken(Broken::Missing { what: "Gersang.exe" });
    assert_eq!(adopt(Slot::Second, world.all.root(Slot::Second)), Err(missing));
}

#[test]
fn nothing_is_taken_over_while_the_game_runs() {
    let world = World::new(&["Online", "Assets", "DLL"]);
    let caller = Caller::new();
    caller.run(world.main().join("Gersang.exe"));
    assert_eq!(world.adopt(&caller), Err(Reason::MainMustBeOff));
    caller.stop_all();
    caller.run(world.dir.join("Gersang.exe"));
    let used = InUse { clients: vec![Slot::Second], ..InUse::default() };
    assert_eq!(world.adopt(&caller), Err(Reason::InUse(used)));
    assert!(!world.dir.join(FOLDER).exists());
    caller.stop_all();

    // It is started in the middle.
    let game = world.main().join("Gersang.exe");
    caller.run_after_asked(4, game);
    let outcome = world.adopt(&caller);
    assert!(matches!(outcome, Err(Reason::MainMustBeOff | Reason::InUse(_))), "{outcome:?}");
    assert_ne!(world.state(), State::Whole);
    world.adopt(&Caller::new()).unwrap();
    assert_eq!(world.state(), State::Whole);
}

/// By a link in the place of the app's own folder, what is written of the main client would
/// be taken for what is written of this one, and be deleted with it.
#[test]
fn link_in_the_place_of_the_apps_folder_is_taken_away() {
    let world = World::new(&SHARED);
    let behind = world.main().join(FOLDER);
    fs::create_dir(&behind).unwrap();
    fs::write(behind.join("marker"), "the main client's").unwrap();
    make_junction(&world.dir.join(FOLDER), &behind).unwrap();
    world.adopt(&Caller::new()).unwrap();
    assert_eq!(world.state(), State::Whole);
    assert_eq!(fs::read_to_string(behind.join("marker")).unwrap(), "the main client's");
    assert_eq!(disk::look(&world.dir.join(FOLDER)).unwrap().unwrap().thing, Thing::Folder);
}

#[test]
fn main_client_is_taken_over_without_a_change() {
    let world = Clients::new(34_803);
    let take = |dir: &Path| adopt(&world.clients[1..], Slot::Main, dir, &world.records, &Caller::new());
    let before = stamps_of(world.root(Slot::Main));
    // A link by which the folder was moved to another place is followed.
    make_junction(&world.path("alias"), world.root(Slot::Main)).unwrap();
    let main = Client::new(Slot::Main, disk::final_path(world.root(Slot::Main)).unwrap());
    assert_eq!(take(world.root(Slot::Main)), Ok(main.clone()));
    assert_eq!(take(&world.path("alias")), Ok(main));
    assert_eq!(stamps_of(world.root(Slot::Main)), before);
    assert!(!world.root(Slot::Main).join(FOLDER).exists());

    // T-32: what takes its data from elsewhere is not taken for the game itself.
    let linked = world.root(Slot::Second).to_path_buf();
    let others = [world.clients[0].clone()];
    let as_main = |dir: &Path| adopt(&others[1..], Slot::Main, dir, &world.records, &Caller::new());
    assert!(matches!(as_main(&linked), Err(Reason::LinkInside { .. })));
    // A copy is a whole client. What is written of it as one of the others is taken away.
    let copy = world.root(Slot::Third);
    let ours = Ours::of(copy);
    let caller = Caller::new();
    let hands = Hands::new(&caller);
    ours.make(&hands).unwrap();
    let marker = Marker { own: true, ..Marker::new(Kind::Copied, Made::Whole, Id::of(copy).unwrap()) };
    marker.write(&ours, &hands).unwrap();
    as_main(copy).unwrap();
    assert!(!ours.dir.exists());
    fs::remove_file(copy.join("Run.exe")).unwrap();
    assert_eq!(as_main(copy), Err(Reason::Broken(Broken::Missing { what: "Run.exe" })));
}

/// The folder of the game is picked anew while a patch of the app is cut off in it.
#[test]
fn patch_that_was_cut_off_is_settled_first() {
    let world = Clients::new(34_803);
    let is_mark = |moment: &Moment| matches!(moment, Moment::Move(_, to) if to.ends_with("Online/vsn.dat"));
    patch(&world.job(), &[Slot::Main], Until::Applied, &Caller::dying_when(is_mark));
    let state = |slot| look(&world.clients, slot, &world.records).state;
    assert_eq!(state(Slot::Main), State::Broken(Broken::CutOff));
    adopt(&[], Slot::Main, world.root(Slot::Main), &world.records, &Caller::new()).unwrap();
    assert_eq!((state(Slot::Main), world.version(Slot::Main)), (State::Whole, Some(34_803)));

    patch(&world.job(), &[Slot::Third], Until::Applied, &Caller::dying_when(is_mark));
    assert_eq!(state(Slot::Third), State::Broken(Broken::CutOff));
    adopt(&world.clients[..2], Slot::Third, world.root(Slot::Third), &world.records, &Caller::new()).unwrap();
    assert_eq!((state(Slot::Third), world.version(Slot::Third)), (State::Whole, Some(34_803)));
}

/// What is taken over is patched together with the main client from then on.
#[test]
fn client_that_was_taken_over_is_patched() {
    let world = Clients::new(34_803);
    let asked = Arc::new(AtomicU32::new(0));
    adopt(&world.clients[..1], Slot::Second, world.root(Slot::Second), &world.records, &Caller::new()).unwrap();
    let caller = Caller::watching({
        let (asked, main) = (asked.clone(), world.root(Slot::Main).join("Assets"));
        // Nothing of the linked client's is written through a link.
        move |moment| {
            if matches!(moment, Moment::Create(path) if path.starts_with(&main)) {
                asked.fetch_add(1, Ordering::Relaxed);
            }
        }
    });
    assert_eq!(patch(&world.job(), &[Slot::Main], Until::Applied, &caller).end, End::Done);
    assert_eq!((world.versions(), asked.load(Ordering::Relaxed)), ([Some(LATEST), Some(LATEST), Some(34_803)], 0));
}
