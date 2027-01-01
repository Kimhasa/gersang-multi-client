//! The server is asked by way of real connections to a server on this PC, which goes wrong in
//! the ways the real one and the lines to it do.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use gmc_game::{Patience, Server, ServerError, Version};
use gmc_stage::{Fault, Game, Stage, bundle, bundle_path, bundle_with, contents, list, list_path};

const GO: &(dyn Fn() -> bool + Sync) = &|| false;
const MARK: &str = "vsn.dat.gsz";

fn v(number: u32) -> Version {
    Version::new(number).unwrap()
}

/// Waits a hundredth of what a user would be made to wait.
fn quick() -> Patience {
    Patience { attempts: 4, first_wait: Duration::from_millis(5), silence: Duration::from_millis(300) }
}

fn server(stage: &Stage) -> Server {
    Server::at(&stage.address()).unwrap().with_patience(quick())
}

fn start() -> (Game, Stage, Server) {
    let game = Game::new();
    let stage = Stage::new(&game);
    let server = server(&stage);
    (game, stage, server)
}

/// Reads all of a bundle, and holds it against what is on the server.
fn read_all(server: &Server, stage: &Stage, version: u32) -> Result<bool, ServerError> {
    let found = server.bundle(v(version), GO)?;
    let mut bytes = Vec::new();
    let mut reader = server.reader(&found.file);
    reader.read(0, found.file.len, GO, &mut |part| {
        bytes.extend_from_slice(part);
        Ok(())
    })?;
    Ok(bytes == stage.get(&bundle_path(version)).unwrap())
}

#[test]
fn everything_the_server_has_is_read() {
    let (game, _stage, server) = start();
    let latest = server.latest(GO).unwrap();
    assert_eq!(latest.version, v(34_804));
    assert_eq!(server.newer(&latest, GO).unwrap(), None);
    assert_eq!(server.notes(GO).unwrap(), [34_804, 34_803, 34_801, 34_800, 34_799].map(v));

    for (version, files) in &game.patches {
        let list = server.manifest(v(*version), GO).unwrap();
        let bundle = server.bundle(v(*version), GO).unwrap();
        assert_eq!(bundle.directory.entries[0].crc, list.first_crc);
        let found: Vec<(&str, u64)> =
            bundle.directory.entries.iter().map(|entry| (entry.path.as_str(), entry.size)).collect();
        assert_eq!(found, files.iter().map(|(path, bytes)| (path.as_str(), bytes.len() as u64)).collect::<Vec<_>>());
    }
    assert_eq!(server.manifest(v(34_802), GO), Err(ServerError::NotThere));

    let install = server.install(GO).unwrap();
    assert_eq!(install.version(), Some(v(34_800)));
    assert_eq!(install.files.len(), game.install.len() + 1);
    assert!(install.blocks.len() > 3);
    for file in &install.files {
        let bytes = match file.path.as_str() {
            gmc_stage::MARK => &gmc_stage::mark(34_800)[..],
            path => &game.install[path],
        };
        assert_eq!((file.size, file.crc), (bytes.len() as u64, crc32fast::hash(bytes)), "{}", file.path);
    }
    assert!(install.folders.iter().any(|folder| folder.as_str() == "Assets/Textures/UI"));
}

#[test]
fn directory_longer_than_the_end_that_is_asked_for_first_is_read_whole() {
    let (mut game, stage, server) = start();
    let files: Vec<(String, usize)> =
        (0..1500).map(|at| (format!("Assets/Textures/Made/up/{at:04}-{}.AGF", "n".repeat(40)), 10)).collect();
    game.patch(34_805, &files.iter().map(|(path, len)| (path.as_str(), *len)).collect::<Vec<_>>());
    stage.put_patch(&game, 34_805);
    assert_eq!(server.bundle(v(34_805), GO).unwrap().directory.entries.len(), 1500);
}

/// A connection that breaks is taken up again where it broke, and every byte comes once.
#[test]
fn download_goes_on_where_the_connection_broke() {
    let (_, stage, server) = start();
    stage.fault_times(&bundle_path(34_803), 1, Fault::Cut(1000));
    stage.fault_times(&bundle_path(34_803), 5, Fault::Cut(70_000));
    assert_eq!(read_all(&server, &stage, 34_803), Ok(true));
}

#[test]
fn line_that_never_gets_on_is_given_up() {
    let (_, stage, server) = start();
    let found = server.bundle(v(34_803), GO).unwrap();
    for fault in
        [Fault::Cut(0), Fault::Status(503), Fault::Status(403), Fault::Status(429), Fault::Mute, Fault::OtherPart]
    {
        stage.heal();
        stage.take_asked();
        stage.fault(&bundle_path(34_803), fault.clone());
        let read = server.reader(&found.file).read(0, 5000, GO, &mut |_| Ok(()));
        assert!(matches!(read, Err(ServerError::NoAnswer(_))), "{fault:?}: {read:?}");
        assert_eq!(stage.take_asked().len(), 4, "{fault:?}");
    }
}

/// Only 404 says that a version does not exist. Taking anything else for that would leave out
/// a patch.
#[test]
fn only_one_answer_says_that_there_is_no_such_version() {
    let (_, stage, server) = start();
    let odd = [Fault::Page, Fault::Redirect("http://127.0.0.1:1/login".to_owned()), Fault::Status(401)];
    let passing = [Fault::Status(500), Fault::Status(403), Fault::Status(429), Fault::Mute, Fault::Cut(3)];
    for (fault, passes) in
        odd.into_iter().map(|fault| (fault, false)).chain(passing.into_iter().map(|fault| (fault, true)))
    {
        stage.heal();
        stage.fault("client_info_file", fault.clone());
        for version in [34_803, 34_802] {
            // What is not there cannot be cut off either.
            if version == 34_802 && fault == Fault::Cut(3) {
                continue;
            }
            match server.manifest(v(version), GO) {
                Err(ServerError::NoAnswer(_)) if passes => {}
                Err(ServerError::Odd(_) | ServerError::UnknownForm { .. }) if !passes => {}
                other => panic!("{fault:?}: {other:?}"),
            }
        }
    }
    stage.heal();
    stage.fault("client_info_file", Fault::Status(410));
    assert_eq!(server.manifest(v(34_803), GO), Err(ServerError::NotThere));
}

/// A server that has a bad moment is asked again until it has a better one.
#[test]
fn bad_moment_of_the_server_is_waited_for() {
    let (_, stage, server) = start();
    stage.fault_times(MARK, 3, Fault::Status(503));
    assert_eq!(server.latest(GO).unwrap().version, v(34_804));
    stage.fault_times(&list_path(34_803), 2, Fault::Mute);
    assert!(server.manifest(v(34_803), GO).is_ok());
}

#[test]
fn pause_is_heard_within_a_moment_whatever_the_server_does() {
    let (_, stage, server) = start();
    let server = server.with_patience(Patience { silence: Duration::from_secs(20), ..Patience::default() });
    let found = server.bundle(v(34_803), GO).unwrap();
    for fault in [Fault::Mute, Fault::Stall(100), Fault::Status(503)] {
        stage.heal();
        stage.fault(&bundle_path(34_803), fault.clone());
        let begun = Instant::now();
        let stop = || begun.elapsed() > Duration::from_millis(150);
        let read = server.reader(&found.file).read(0, found.file.len, &stop, &mut |_| Ok(()));
        assert_eq!(read, Err(ServerError::Stopped), "{fault:?}");
        assert!(begun.elapsed() < Duration::from_millis(400), "{fault:?} took {:?}", begun.elapsed());
    }
    stage.heal();
    stage.limit(Some(100_000));
    let (begun, asked) = (Instant::now(), AtomicBool::new(false));
    let stop = || asked.swap(begun.elapsed() > Duration::from_millis(100), Ordering::Relaxed);
    assert_eq!(server.reader(&found.file).read(0, found.file.len, &stop, &mut |_| Ok(())), Err(ServerError::Stopped));
}

/// The server does not say that a file was replaced, not even when asked to: whoever reads
/// has to notice by itself.
#[test]
fn file_that_is_replaced_while_it_is_read_is_noticed() {
    let (mut game, stage, server) = start();
    game.patch(34_803, &[("Gersang.exe", 100_000)]);
    let other = game.clone();
    let found = server.bundle(v(34_803), GO).unwrap();
    assert_eq!(server.is_same(&found.file, GO), Ok(true));
    // It breaks once, and has become another file by the time it is asked for again.
    stage.fault_times(&bundle_path(34_803), 1, Fault::Cut(5000));
    stage.at_request(&bundle_path(34_803), 2, move |stage| stage.put_patch(&other, 34_803));
    let read = server.reader(&found.file).read(0, found.file.len, GO, &mut |_| Ok(()));
    assert_eq!(read, Err(ServerError::Changed));
    assert_eq!(server.is_same(&found.file, GO), Ok(false));

    // One of the same length says so only by its tags.
    let same = stage.get(&bundle_path(34_804)).unwrap();
    let found = server.bundle(v(34_804), GO).unwrap();
    stage.put_bundle(34_804, same);
    assert_eq!(server.reader(&found.file).read(0, 100, GO, &mut |_| Ok(())), Err(ServerError::Changed));
    stage.remove_patch(34_804);
    assert_eq!(server.is_same(&found.file, GO), Ok(false));
}

/// F13: where something on the way sends files only whole, they are read from the beginning,
/// and a line that no longer gets further than before is given up.
#[test]
fn f13_file_that_comes_only_whole_is_read_and_given_up_where_it_never_gets_on() {
    let (mut game, stage, server) = start();
    game.patches.insert(34_805, vec![("big.gcs".to_owned(), contents("big.gcs", 1, 8 << 20))]);
    stage.put_patch(&game, 34_805);
    stage.fault("_patchdata_", Fault::Whole);
    assert_eq!(read_all(&server, &stage, 34_805), Ok(true));

    let found = server.bundle(v(34_805), GO).unwrap();
    let wanted = stage.get(&bundle_path(34_805)).unwrap();
    let mut reader = server.reader(&found.file);
    let mut read = |from: usize, to: usize| {
        let mut bytes = Vec::new();
        let outcome = reader.read(from as u64, to as u64, GO, &mut |part| {
            bytes.extend_from_slice(part);
            Ok(())
        });
        outcome.map(|()| bytes == wanted[from..to])
    };
    stage.take_asked();
    assert_eq!((read(1000, 2000), read(900_000, 900_001), read(4_000_000, 4_100_000)), (Ok(true), Ok(true), Ok(true)));
    // One answer was enough for all three: what lies between them was passed over.
    assert_eq!(stage.take_asked().len(), 2);

    // The line holds a little longer each time, and that is enough.
    for after in 1..=3u64 {
        stage.fault_times(&bundle_path(34_805), 1, Fault::Cut(after << 20));
    }
    assert_eq!(read_all(&server, &stage, 34_805), Ok(true));
    stage.fault(&bundle_path(34_805), Fault::Cut(1 << 20));
    let found = server.reader(&found.file).read(3 << 20, 4 << 20, GO, &mut |_| Ok(()));
    assert!(matches!(found, Err(ServerError::NoAnswer(_))), "{found:?}");
}

#[test]
fn answer_that_is_packed_on_the_way_is_not_used() {
    let (_, stage, server) = start();
    let found = server.bundle(v(34_803), GO).unwrap();
    stage.fault("_patchdata_", Fault::Packed);
    let read = server.reader(&found.file).read(0, 100, GO, &mut |_| Ok(()));
    assert!(matches!(read, Err(ServerError::Odd(_))), "{read:?}");
}

/// A cache on the way may give the list of another version. That one says itself whose it is.
#[test]
fn list_of_another_version_is_not_taken_for_the_one_asked_for() {
    let (_, stage, server) = start();
    stage.put(&list_path(34_803), stage.get(&list_path(34_801)).unwrap());
    assert!(matches!(server.manifest(v(34_803), GO), Err(ServerError::UnknownForm { version: Some(_), .. })));
}

#[test]
fn list_without_an_end_is_asked_for_again() {
    let (_, stage, server) = start();
    let whole = list(34_803, 5);
    stage.put(&list_path(34_803), whole[..whole.len() - 9].to_vec());
    let asked = AtomicU32::new(0);
    stage.at_request(&list_path(34_803), 2, move |stage| {
        asked.fetch_add(1, Ordering::Relaxed);
        stage.put(&list_path(34_803), whole);
    });
    assert_eq!(server.manifest(v(34_803), GO).unwrap().first_crc, 5);
    stage.put(&list_path(34_803), b";\tcut off".to_vec());
    assert!(matches!(server.manifest(v(34_803), GO), Err(ServerError::UnknownForm { .. })));
}

/// Whatever is not of the one kind the game has is refused whole. A part that was left out
/// because it was not understood could be the one that matters.
#[test]
fn bundle_of_any_other_kind_is_refused() {
    let (_, stage, server) = start();
    let files = [("Online/Map/a.gcs", &b"some contents, some contents"[..]), ("b.gcs", &b"more"[..])];
    let refused = |what: &str, bytes: Vec<u8>| {
        stage.put_bundle(34_803, bytes);
        let found = server.bundle(v(34_803), GO);
        assert!(matches!(found, Err(ServerError::UnknownForm { .. })), "{what}: {found:?}");
    };
    stage.put_bundle(34_803, bundle(files));
    assert_eq!(server.bundle(v(34_803), GO).unwrap().directory.entries.len(), 2);

    for (what, change) in [
        ("encrypted", (|raw| raw.flags = 1) as fn(&mut gmc_stage::Raw)),
        ("strongly encrypted", |raw| raw.flags = 1 << 6),
        ("another method", |raw| raw.method = 14),
        ("stored, and of another length", |raw| raw.method = 0),
        ("a size of ZIP64", |raw| raw.size = u32::MAX),
        ("grows more than anything can", |raw| raw.size = 1 << 30),
        ("a folder", |raw| raw.attributes = 0x10),
        ("a link of Unix", |raw| (raw.made_by, raw.attributes) = (3 << 8 | 20, 0xa1ff << 16)),
        ("Korean without saying in which letters", |raw| raw.name = b"\xb0\xc5\xbb\xf3.gcs".to_vec()),
        ("a name twice", |raw| raw.name = b"B.gcs".to_vec()),
        ("leads outside", |raw| raw.name = b"..\\..\\a.exe".to_vec()),
        ("leads to the root", |raw| raw.name = b"\\a.exe".to_vec()),
        ("another drive", |raw| raw.name = b"C:\\a.exe".to_vec()),
        ("another stream", |raw| raw.name = b"Gersang.exe:x".to_vec()),
        ("a device", |raw| raw.name = b"Online\\NUL.gcs".to_vec()),
        ("a short name", |raw| raw.name = b"ONLINE~1\\vsn.dat".to_vec()),
        ("ends in a dot", |raw| raw.name = b"Gersang.exe.".to_vec()),
    ] {
        refused(what, bundle_with(files, change));
    }

    let whole = bundle(files);
    let end = whole.len() - 22;
    let with = |at: usize, value: u8| {
        let mut bytes = whole.clone();
        bytes[at] = value;
        bytes
    };
    refused("nothing", Vec::new());
    refused("cut off", whole[..whole.len() - 1].to_vec());
    refused("no ZIP file", contents("x", 1, 5000));
    refused("another part", with(end + 4, 1));
    refused("one file fewer than said", with(end + 8, 1));
    refused("files fewer than said", {
        let mut bytes = with(end + 8, 3);
        bytes[end + 10] = 3;
        bytes
    });
    refused("a directory elsewhere", with(end + 16, whole[end + 16] ^ 1));
    refused("without files", bundle([]));
    // A comment behind the end changes nothing about what is in it.
    let mut commented = with(end + 20, 5);
    commented.extend(b"hello");
    stage.put_bundle(34_803, commented);
    assert!(server.bundle(v(34_803), GO).is_ok());
}

/// The header in front of a file has to say what the directory says of it.
#[test]
fn header_that_differs_from_the_directory_is_noticed() {
    let (_, stage, server) = start();
    let bytes = stage.get(&bundle_path(34_803)).unwrap();
    let entry = server.bundle(v(34_803), GO).unwrap().directory.entries.remove(0);
    let header = &bytes[..200];
    let len = 30 + entry.path.as_str().len();
    assert_eq!(entry.check_header(header), Ok(Some(len)));
    assert_eq!((entry.check_header(&header[..29]), entry.check_header(&header[..len - 1])), (Ok(None), Ok(None)));
    // The signature, the flags, the method, the CRC, both sizes, the lengths and the name.
    for at in [0, 6, 8, 14, 18, 22, 26, 28, 33] {
        let mut header = header.to_vec();
        header[at] ^= 0x55;
        assert!(entry.check_header(&header).is_err(), "byte {at}");
    }
}

/// F12: what is being put on the server this moment says how young it is.
#[test]
fn f12_age_of_a_file_is_told_by_the_clock_of_the_server() {
    let (_, stage, server) = start();
    stage.put_aged(&list_path(34_803), list(34_803, 1), Duration::from_secs(180));
    let (_, age) = server.manifest_with_age(v(34_803), GO).unwrap();
    assert!((180..190).contains(&age.unwrap().as_secs()), "{age:?}");
    let (_, age) = server.manifest_with_age(v(34_801), GO).unwrap();
    assert!(age.unwrap() > Duration::from_secs(20 * 3600), "{age:?}");
}

/// Neither the app nor who uses it is named to the server.
#[test]
fn requests_do_not_say_which_app_sends_them() {
    let (_game, stage, server) = start();
    server.latest(GO).unwrap();
    server.manifest(v(34_804), GO).unwrap();
    server.notes(GO).unwrap();
    assert_eq!(read_all(&server, &stage, 34_804), Ok(true));
    for asked in stage.take_asked() {
        let version = asked.agent.strip_prefix("ureq/").unwrap_or_else(|| panic!("{asked:?}"));
        assert!(version.chars().all(|letter| letter.is_ascii_digit() || letter == '.'), "{asked:?}");
    }
}

/// Asks the game's own server a few small questions, to see that it still speaks as this
/// app expects. Not part of the usual tests: `cargo test -p gmc-game -- --ignored`.
#[test]
#[ignore = "asks the game's own server"]
fn server_of_the_game_still_speaks_as_expected() {
    let server = Server::official();
    let latest = server.latest(GO).unwrap();
    let list = server.manifest(latest.version, GO).unwrap();
    let bundle = server.bundle(latest.version, GO).unwrap();
    assert_eq!(bundle.directory.entries[0].crc, list.first_crc);
    assert_eq!(server.newer(&latest, GO).unwrap(), None);
    assert!(server.is_same(&bundle.file, GO).unwrap());
    assert!(server.notes(GO).unwrap().contains(&latest.version));
    println!(
        "{} with {} files in {} bytes, tag {:?}",
        latest.version,
        bundle.directory.entries.len(),
        bundle.file.len,
        bundle.file.etag
    );
}
