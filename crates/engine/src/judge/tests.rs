use super::*;
use crate::disk::make_junction;
use crate::testing::{Clients, make_odd};
use std::fs;
use std::process::Command;

fn bad(part: &str) -> Refusal {
    Refusal::BadName { part: part.to_owned() }
}

#[test]
fn only_full_paths_of_folders_are_taken() {
    let table = [
        (r"C\AKInteractive\Gersang", Refusal::NotAPath),
        ("Gersang2", Refusal::NotAPath),
        (r"C:Gersang2", Refusal::NotAPath),
        (r"\Gersang2", Refusal::NotAPath),
        (r"1:\Gersang2", Refusal::NotAPath),
        (r"CD:\Gersang2", Refusal::NotAPath),
        (r"C:\Games\..\Gersang2", Refusal::NotAPath),
        (r"C:\Games\.\Gersang2", Refusal::NotAPath),
        (r"C:\Games\\Gersang2", Refusal::NotAPath),
        (r"\\?\C:\Gersang2", Refusal::NotAPath),
        (r"\\.\C:\Gersang2", Refusal::NotAPath),
        (r"\\server\share\Gersang2", Refusal::Network),
        (r"C:\Gersang2.", bad("Gersang2.")),
        ("C:\\Gersang2 ", bad("Gersang2 ")),
        (r"C:\Games.\Gersang2", bad("Games.")),
        (r"C:\CON", bad("CON")),
        (r"C:\NUL.txt\Gersang2", bad("NUL.txt")),
        ("C:\\COM\u{b9}", bad("COM\u{b9}")),
        (r"C:\Ger:sang2", bad("Ger:sang2")),
        (r"C:\Ger*sang2", bad("Ger*sang2")),
    ];
    for (path, refusal) in table {
        let judged = judge(Path::new(path), Slot::Second, &[]);
        assert_eq!((judged.refused, judged.found), (Some(refusal), Found::Nothing), "{path}");
        assert_eq!(judged.dir, Path::new(path));
    }
    let long = format!(r"C:\{}", "n".repeat(256));
    assert!(matches!(judge(Path::new(&long), Slot::Second, &[]).refused, Some(Refusal::BadName { .. })));

    // The strokes may be either, and one may be at the end.
    assert_eq!(taken_apart(Path::new("c:/Games/Gersang2/")).unwrap().1, ["Games", "Gersang2"]);
    assert_eq!(taken_apart(Path::new(r"c:\")).unwrap(), (PathBuf::from(r"C:\"), Vec::new()));
    // A folder may have a name that looks like a short one.
    assert!(taken_apart(Path::new(r"C:\Games~1\Gersang~")).is_ok());
}

#[test]
fn place_for_a_client_is_judged_before_anything_is_made() {
    let world = Clients::new(34_804);
    let new = world.path("new");
    let judged = judge(&new, Slot::Second, &world.clients[..1]);
    assert_eq!((judged.refused.clone(), &judged.found), (None, &Found::Nothing), "{judged:?}");
    let drive = judged.drive.clone().unwrap();
    assert!(drive.usable && drive.links && drive.writable && !drive.network && drive.free > 0, "{drive:?}");
    assert!(judged.dir.starts_with(&drive.root) && !new.exists());

    let refused = |path: &Path, slot: Slot| judge(path, slot, &world.clients[..1]).refused;
    assert_eq!(refused(&world.path("not/there"), Slot::Second), Some(Refusal::NoParent));
    // The game may go into a folder that is only made along with it.
    assert_eq!(refused(&world.path("not/there"), Slot::Main), None);
    assert_eq!(refused(&judged.drive.unwrap().root, Slot::Second), Some(Refusal::DriveRoot));
    let long = world.path(&"n".repeat(LONGEST - LONGEST_IN_GAME - len(&world.path("")) - 1));
    assert_eq!(refused(&long, Slot::Second), None);
    assert_eq!(
        refused(&long.with_file_name(format!("{}n", long.file_name().unwrap().display())), Slot::Second),
        Some(Refusal::TooLong)
    );
    let letter = ('D'..='Z').map(|letter| PathBuf::from(format!(r"{letter}:\"))).find(|drive| !drive.exists());
    let judged = judge(&letter.unwrap().join("Gersang2"), Slot::Second, &[]);
    assert_eq!((judged.refused, judged.drive), (Some(Refusal::NoDrive), None));

    // What the way there leads through is followed, and what it leads to is shown.
    make_junction(&world.path("door"), &world.path("")).unwrap();
    let through = judge(&world.path("door/new"), Slot::Second, &world.clients[..1]);
    assert_eq!((through.refused, through.dir), (None, judge(&new, Slot::Second, &[]).dir));
}

/// Every kind of folder a user can pick, and what the app may do with it hangs on.
#[test]
fn folders_are_told_apart_by_what_is_in_them() {
    let world = Clients::new(34_804);
    let main = world.root(Slot::Main).to_path_buf();
    let found = |name: &str| judge(&world.path(name), Slot::Third, &world.clients[..1]).found;
    let version = Version::new(34_804).unwrap();
    let client = |kind| Found::Client { kind, version };

    assert_eq!(found("nothing"), Found::Nothing);
    fs::create_dir(world.path("empty")).unwrap();
    assert_eq!(found("empty"), Found::Empty);
    assert_eq!(found("2 linked"), client(Kind::Linked));
    assert_eq!(found("3 copied"), client(Kind::Copied));
    fs::write(world.path("file"), "").unwrap();
    assert_eq!(found("file"), Found::Other);
    make_junction(&world.path("alias"), &world.path("2 linked")).unwrap();
    let alias = judge(&world.path("alias"), Slot::Third, &world.clients[..1]);
    assert_eq!((alias.refused, alias.found), (Some(Refusal::Link), Found::Other));

    // The kind is what the disk says, and whoever made the folder need not be known (T-22).
    let make = |name: &str, change: &dyn Fn(&Path)| {
        let dir = world.path(name);
        world.game.write(34_804, &dir).unwrap();
        change(&dir);
        found(name)
    };
    let swap = |dir: &Path, folder: &str, target: &Path| {
        fs::remove_dir_all(dir.join(folder)).unwrap();
        make_junction(&dir.join(folder), target).unwrap();
    };
    let broken = |why| Found::Broken { why, version: Some(version) };
    let path = |path: &str| gmc_game::GamePath::new(path).unwrap();
    assert_eq!(
        make("mixed", &|dir| swap(dir, "Online/Map", &main.join("Online/Map"))),
        broken(Broken::Mixed { path: path("Online/GameSpr") })
    );
    // Only settings are linked, and everything else is its own.
    assert!(matches!(
        make("half", &|dir| swap(dir, "Assets", &main.join("Assets"))),
        Found::Broken { why: Broken::Mixed { .. }, .. }
    ));
    let gone = |file: &'static str| move |dir: &Path| fs::remove_file(dir.join(file)).unwrap();
    assert_eq!(make("no game", &gone("Gersang.exe")), broken(Broken::Missing { what: "Gersang.exe" }));
    assert_eq!(make("no launcher", &gone("Run.exe")), broken(Broken::Missing { what: "Run.exe" }));
    let without = |why| Found::Broken { why, version: None };
    assert_eq!(make("no mark", &gone("Online/vsn.dat")), without(Broken::Missing { what: "Online/vsn.dat" }));
    let unread = |dir: &Path| fs::write(dir.join("Online/vsn.dat"), "??").unwrap();
    assert_eq!(make("bad mark", &unread), without(Broken::VersionUnreadable));
    let old = |dir: &Path| fs::write(dir.join("Online/vsn.dat"), Version::new(34_099).unwrap().mark()).unwrap();
    assert!(matches!(make("old", &old), Found::Broken { why: Broken::OldLayout, .. }));

    // Links that lead elsewhere, or nowhere, are set anew when the folder is taken over.
    let other = Clients::new(34_804);
    make_junction(&other.path("x"), other.root(Slot::Main)).unwrap();
    let strange = judge(other.root(Slot::Second), Slot::Second, &world.clients[..1]);
    assert_eq!((strange.refused, strange.found), (None, client(Kind::Linked)));
}

/// W10: a folder is only called a broken client, and so offered to be deleted, if there is
/// something in it that no other folder has.
#[test]
fn w10_folders_of_others_are_never_called_broken_clients() {
    let world = Clients::new(34_804);
    let found = |files: &[&str]| {
        let dir = world.path("other");
        let _ = fs::remove_dir_all(&dir);
        for file in files {
            fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
            fs::write(dir.join(file), "x").unwrap();
        }
        judge(&dir, Slot::Second, &world.clients[..1]).found
    };
    for files in [
        &["photo.jpg", "holiday/photo.jpg"][..],
        // Another game, or a tool: these names are in many places.
        &["Run.exe"],
        &["Run.exe", "Assets/Textures/a.png", "Assets/Sounds/a.wav"],
        &["Run.exe", "Online/readme.txt"],
        &["Assets/Data/a", "Assets/Config/a", "DLL/a.dll", "Online/a"],
        &["XIGNCODE/x3.xem", "Run.exe", "OtherGame.exe"],
        // The game's program alone, on a desktop for one.
        &["Gersang.exe", "notes.txt"],
        // A backup of a few files.
        &["Online/Map/a.gcs"],
    ] {
        assert_eq!(found(files), Found::Other, "{files:?}");
    }
    for files in [&["Gersang.exe", "Online/Map/a.gcs"][..], &["Gersang.exe", "Run.exe", "Online/a"]] {
        assert!(matches!(found(files), Found::Broken { .. }), "{files:?}");
    }
    let mark = world.path("other/Online/vsn.dat");
    found(&["Run.exe", "Online/vsn.dat"]);
    fs::write(&mark, Version::new(34_804).unwrap().mark()).unwrap();
    let judged = judge(&world.path("other"), Slot::Second, &world.clients[..1]);
    assert!(matches!(judged.found, Found::Broken { why: Broken::Missing { what: "Gersang.exe" }, .. }), "{judged:?}");
}

/// W07: whether two folders are one is told by what they are and not by what they are called.
#[test]
fn w07_folder_of_another_client_is_known_however_it_is_reached() {
    let world = Clients::new(34_804);
    make_junction(&world.path("door"), &world.path("")).unwrap();
    make_junction(&world.path("alias"), world.root(Slot::Main)).unwrap();
    let main = world.root(Slot::Main).file_name().unwrap().to_owned();
    let how = |path: &Path| match judge(path, Slot::Second, &world.clients) {
        Judged { refused: Some(Refusal::OtherClient { slot, how }), found, .. } => {
            assert_eq!(found, Found::Protected { slot, how });
            Some((slot, how))
        }
        _ => None,
    };
    let upper = PathBuf::from(world.root(Slot::Third).to_string_lossy().to_uppercase());
    assert_eq!(how(world.root(Slot::Main)), Some((Slot::Main, Overlap::Same)));
    assert_eq!(how(&upper), Some((Slot::Third, Overlap::Same)));
    assert_eq!(how(&world.path("door").join(&main)), Some((Slot::Main, Overlap::Same)));
    assert_eq!(how(&world.root(Slot::Main).join("new")), Some((Slot::Main, Overlap::Inside)));
    assert_eq!(how(&world.path("alias/Online/new")), Some((Slot::Main, Overlap::Inside)));
    assert_eq!(how(&world.path("")), Some((Slot::Main, Overlap::Around)));
    assert_eq!(how(&world.path("alias")), Some((Slot::Main, Overlap::Same)));
    // Its own folder is not in its way, and one beside with a like name is another.
    assert_eq!(how(world.root(Slot::Second)), None);
    assert_eq!(how(&world.path("3 copied too")), None);

    // The folder of a client whose drive is away is only known by its path.
    let gone = [Client::new(Slot::Third, world.path("gone"))];
    let how = |name: &str| judge(&world.path(name), Slot::Second, &gone).refused;
    let by = |how| Some(Refusal::OtherClient { slot: Slot::Third, how });
    assert_eq!((how("GONE"), how("gone/a")), (by(Overlap::Same), by(Overlap::Inside)));
    assert_eq!(how("gone too"), None);
}

/// The main client's folder may have been moved to another drive, with a link left behind.
#[test]
fn main_client_is_taken_where_it_really_is() {
    let world = Clients::new(34_804);
    make_junction(&world.path("alias"), world.root(Slot::Main)).unwrap();
    let judged = judge(&world.path("alias"), Slot::Main, &[]);
    assert_eq!(
        (judged.refused, judged.found),
        (None, Found::Client { kind: Kind::Main, version: Version::new(34_804).unwrap() })
    );
    assert_eq!(judged.dir, disk::final_path(world.root(Slot::Main)).unwrap());
    // One that takes its data from another is no folder of the game (R253).
    let judged = judge(world.root(Slot::Second), Slot::Main, &[]);
    assert!(matches!(judged.found, Found::Broken { why: Broken::LinkInside { .. }, .. }), "{judged:?}");
}

/// Files that a cloud service has taken away until they are asked for are no links, and new
/// clients are not made where one is at work.
#[test]
fn folders_of_a_cloud_are_refused_for_new_clients_only() {
    let world = Clients::new(34_804);
    let cloud = world.path("cloud");
    fs::create_dir(&cloud).unwrap();
    world.game.write(34_804, &cloud.join("old")).unwrap();
    // The wish to have it on this PC at all times, which only such a service gives.
    assert!(Command::new("attrib").arg("+P").arg(&cloud).status().unwrap().success());
    let refused = |name: &str, slot| judge(&cloud.join(name), slot, &world.clients[..1]).refused;
    assert_eq!(refused("new", Slot::Second), Some(Refusal::Synced));
    assert_eq!((refused("old", Slot::Second), refused("old", Slot::Main)), (None, None));

    let odd = world.root(Slot::Third).join("Assets/Odd");
    make_odd(&odd);
    assert!(matches!(disk::look(&odd).unwrap().unwrap().thing, disk::Thing::Other(0xa000_001d)));
    let judged = judge(world.root(Slot::Third), Slot::Third, &world.clients[..1]);
    assert!(matches!(judged.found, Found::Client { kind: Kind::Copied, .. }), "{judged:?}");
}

#[test]
fn folders_of_windows_are_no_place_for_a_client() {
    let windows = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
    assert_eq!(judge(&windows, Slot::Second, &[]).refused, Some(Refusal::NotAPath));
    assert_eq!(judge(&windows.join("Gersang2"), Slot::Second, &[]).refused, Some(Refusal::NotAPath));
}
