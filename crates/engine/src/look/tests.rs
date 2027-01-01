//! What a look at a folder tells beyond its version.

use std::fs;
use std::process::Command;

use super::*;
use crate::patch::{Origin, fit, patch};
use crate::run::{End, Job, Until};
use crate::testing::{Caller, Clients, tree_of};

/// W03: the main client is changed from outside, and says nothing of it: its version is what
/// it was.
#[test]
fn w03_what_is_changed_in_the_main_client_is_told_of_the_linked_one() {
    let world = Clients::new(34_803);
    assert_eq!(patch(&world.job(), &[Slot::Main], Until::Applied, &Caller::new()).end, End::Done);
    let linked = || {
        let looked = look(&world.clients, Slot::Second, &world.records);
        (looked.state, looked.hints)
    };
    assert_eq!(linked(), (State::Whole, vec![]));

    let program = "zlib.dll";
    fs::write(world.root(Slot::Main).join(program), "another one").unwrap();
    let paths = vec![GamePath::new(program).unwrap()];
    assert_eq!(linked(), (State::Whole, vec![Hint::MainChanged { paths }]));
    assert_eq!(fit(&world.job(), Slot::Second, Origin::Main, &Caller::new()).end, End::Done);
    assert_eq!(fs::read(world.root(Slot::Second).join(program)).unwrap(), b"another one");
    assert_eq!(linked(), (State::Whole, vec![]));

    // Someone clears up in the folder of the linked client. The files were the main one's.
    fs::remove_dir_all(world.root(Slot::Second).join("Assets/Textures/UI")).unwrap();
    assert!(!world.root(Slot::Main).join("Assets/Textures/UI").exists());
    let folder = GamePath::new("Assets/Textures").unwrap();
    assert_eq!(linked(), (State::Whole, vec![Hint::SharedDataShrunk { folder }]));
}

/// W05, F08: it is the folder that is in the way, so every patch would fail like this. That is
/// known before there is one, and the official launcher is offered as the way out.
#[test]
fn w05_f08_folder_that_only_the_official_launcher_can_patch_says_so_before() {
    let world = Clients::new(34_803);
    let make = |name: &str| {
        let client = Client::new(Slot::Main, world.path(name));
        world.game.write(34_803, &client.dir).unwrap();
        client
    };
    let why = |client: &Client| {
        let before = tree_of(&client.dir);
        let clients = [client.clone()];
        let looked = look(&clients, Slot::Main, &world.records);
        assert_eq!(looked.state, State::Whole);
        let reason = looked.unpatchable.unwrap();
        let run = patch(&Job { clients: &clients, ..world.job() }, &[Slot::Main], Until::Applied, &Caller::new());
        assert_eq!(run.end, End::Refused(reason.clone()));
        assert!(reason.official_can() && tree_of(&client.dir) == before, "{reason:?}");
        reason
    };

    // The user has moved the largest folder to another drive.
    let moved = make("moved");
    let (from, to) = (moved.dir.join("Assets/Textures"), world.path("elsewhere"));
    fs::rename(&from, &to).unwrap();
    disk::make_junction(&from, &to).unwrap();
    assert_eq!(why(&moved), Reason::LinkInside { path: GamePath::new("Assets/Textures").unwrap() });

    // It takes an administrator to write there, to all of it or to a part.
    for folder in ["", "Online"] {
        let closed = make(&format!("closed{folder}"));
        let dir = closed.dir.join(folder);
        let rights = |args: [&str; 2]| {
            assert!(
                Command::new("icacls").arg(dir.components().as_path()).args(args).output().unwrap().status.success()
            );
        };
        rights(["/deny", "*S-1-1-0:(WD,AD)"]);
        assert_eq!(why(&closed), Reason::NotWritable { code: disk::ACCESS_DENIED });
        rights(["/remove:d", "*S-1-1-0"]);
    }

    let above = world.path("").as_os_str().to_string_lossy().encode_utf16().count();
    let long = make(&"a".repeat(185 - above));
    assert_eq!(why(&long), Reason::PathTooLong { path: long.dir.clone() });

    // Not every Windows lets this be set. It has to be set while the folder is empty.
    let folder = world.path("linux").join("Online");
    fs::create_dir_all(&folder).unwrap();
    let set = Command::new("fsutil").args(["file", "setCaseSensitiveInfo"]).arg(&folder).arg("enable").output();
    if set.is_ok_and(|set| set.status.success()) {
        assert_eq!(why(&make("linux")), Reason::CaseSensitive { folder });
    } else {
        println!("no folder could be made to tell capital letters from small ones");
    }
}
