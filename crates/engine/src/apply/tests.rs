//! The tests of putting in place and undoing: above all, that it makes no difference where
//! it is cut off.

use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use gmc_game::MARK;

use super::*;
use crate::host::Moment;
use crate::testing::{Caller, Tree, tree_of, write_tree};

const OLD: u32 = 34_800;
const NEW: u32 = 34_804;

fn v(number: u32) -> Version {
    Version::new(number).unwrap()
}

fn mark(number: u32) -> Vec<u8> {
    v(number).mark().to_vec()
}

/// A folder with something of every kind in it.
fn old_tree() -> Tree {
    let files = [
        "Run.exe",
        "Gersang.exe",
        "Korean.gts",
        "Online/Map/map.gcs",
        "Online/Map/other.gcs",
        "Assets/a.AGF",
        "Assets/Config/My.dat",
    ];
    let mut tree: Tree = files.iter().map(|path| (path.to_string(), format!("old {path}").into_bytes())).collect();
    tree.insert(MARK.to_owned(), mark(OLD));
    tree
}

/// What a patch brings: files that replace others, new ones, one in a folder that is new,
/// one that differs from the old in case only, and one that is as it was.
fn patch() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("Gersang.exe", b"new game".to_vec()),
        ("Run.exe", b"new launcher".to_vec()),
        ("Online/map/MAP.gcs", b"new map".to_vec()),
        ("Online/Map/added.gcs", b"added".to_vec()),
        ("Assets/New/Deep/b.AGF", b"b".to_vec()),
        ("Assets/New/c.AGF", Vec::new()),
        ("Korean.gts", b"old Korean.gts".to_vec()),
    ]
}

fn new_tree() -> Tree {
    let mut tree = old_tree();
    for (path, bytes) in patch() {
        let path = if path == "Online/map/MAP.gcs" { "Online/Map/map.gcs" } else { path };
        tree.insert(path.to_owned(), bytes);
    }
    tree.insert(MARK.to_owned(), mark(NEW));
    tree
}

fn plan_for(dir: &Path, purpose: Purpose, start: u32, target: u32) -> Plan {
    let files = patch()
        .into_iter()
        .map(|(path, bytes)| Planned {
            path: GamePath::new(path).unwrap(),
            size: bytes.len() as u64,
            crc: crc32fast::hash(&bytes),
            packed: 1,
            version: Some(v(target)),
        })
        .collect();
    Plan::new(purpose, Id::of(dir).unwrap(), Some(v(start)), v(target), files)
}

/// Lays the files of the patch ready in the folder `dir`, as a download would.
fn lay(dir: &Path, plan: &Plan) {
    let ours = Ours::of(dir);
    fs::create_dir_all(ours.fresh()).unwrap();
    fs::write(ours.plan(), plan.page()).unwrap();
    for file in &plan.files {
        let (_, bytes) = patch().into_iter().find(|(path, _)| *path == file.path.as_str()).unwrap();
        fs::write(ours.fresh().join(file.name()), bytes).unwrap();
    }
}

struct World {
    dir: tempfile::TempDir,
    plan: Plan,
}

impl World {
    fn new(purpose: Purpose) -> World {
        let dir = tempfile::Builder::new().prefix("gmc \u{ac70}\u{c0c1} ").tempdir().unwrap();
        write_tree(dir.path(), &old_tree());
        let target = if purpose == Purpose::Mend { OLD } else { NEW };
        let plan = plan_for(dir.path(), purpose, OLD, target);
        lay(dir.path(), &plan);
        World { dir, plan }
    }

    fn patch() -> World {
        World::new(Purpose::Patch)
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn ours(&self) -> Ours {
        Ours::of(self.root())
    }

    fn site<T>(&self, caller: &Caller, act: impl FnOnce(&Site) -> T) -> T {
        let hands = Hands::new(caller);
        act(&Site::new(self.root(), &hands).unwrap())
    }

    /// Applies the plan as a run would.
    fn apply(&self, caller: &Caller) -> Result<Vec<GamePath>, Failed> {
        self.site(caller, |site| {
            let lost = site.apply(&self.plan, &|| Ok(()))?;
            site.tidy(Some(&self.plan), &lost);
            Ok(lost)
        })
    }

    /// What the app does when it starts.
    fn settle(&self, caller: &Caller) -> Result<Outcome, Reason> {
        self.site(caller, |site| site.settle(&mut |_, _| {}))
    }

    fn restored(&self) -> Outcome {
        self.restored_without(&[])
    }

    /// Restored, but for these files.
    fn restored_without(&self, lost: &[&str]) -> Outcome {
        let lost = lost.iter().map(|path| GamePath::new(path).unwrap()).collect();
        Outcome::Restored { version: Some(v(OLD)), plan: self.plan.id(), lost }
    }

    /// Where a file of the plan waits.
    fn waiting(&self, path: &str) -> PathBuf {
        let file = self.plan.files.iter().find(|file| file.path.as_str() == path).unwrap();
        self.ours().fresh().join(file.name())
    }

    fn why_cut(&self) -> Option<Broken> {
        why_cut(self.root(), self.plan.root, &self.ours())
    }

    fn tree(&self) -> Tree {
        tree_of(self.root())
    }

    /// The tree with the app's own files.
    fn all(&self) -> (Tree, Tree) {
        (self.tree(), tree_of(&self.ours().dir))
    }

    fn is_clean(&self) -> bool {
        first_file(&self.ours().dir).is_none()
    }
}

#[test]
fn plan_is_put_in_place() {
    let world = World::patch();
    assert_eq!(world.apply(&Caller::new()), Ok(Vec::new()));
    assert_eq!(world.tree(), new_tree());
    assert!(world.is_clean());
}

/// The heart of it: the PC may go down before any single step, and once more while that is
/// put right. What is there afterwards is the old folder or the new one.
fn kill_everywhere(purpose: Purpose) {
    let mut after = new_tree();
    if purpose == Purpose::Mend {
        after.insert(MARK.to_owned(), mark(OLD));
    }
    // How many steps there are in a run in which nothing happens.
    let caller = Caller::new();
    World::new(purpose).apply(&caller).unwrap();
    let steps: Vec<u32> = (0..caller.steps()).collect();
    assert!(steps.len() > 30, "{}", steps.len());

    let one = |step: &u32| {
        for again in 0.. {
            let world = World::new(purpose);
            let dying = Caller::dying_at(*step);
            let _ = world.apply(&dying);
            if !dying.has_died(*step, steps.len() as u32) {
                break;
            }
            // Dies once more while it is settled, one step later each time round.
            let dying = Caller::dying_at(again);
            let mut settled = world.settle(&dying);
            if dying.is_dead() {
                settled = world.settle(&Caller::new());
            }
            let what = format!("ended at {step}, then at {again}: {settled:?}");
            assert!(settled.is_ok(), "{what}");
            let tree = world.tree();
            if tree == old_tree() {
                assert!(!matches!(settled, Ok(Outcome::Finished { .. })), "{what}");
                // What was fetched is still there, and is used by the next try.
                assert_eq!(world.apply(&Caller::new()), Ok(Vec::new()), "{what}");
                assert_eq!(world.tree(), after, "{what}");
            } else {
                assert_eq!(tree, after, "{what}");
            }
            assert!(purpose == Purpose::Mend || world.is_clean(), "{what}");
            if !dying.is_dead() {
                break;
            }
        }
        Ok::<_, ()>(())
    };
    pool::each(&steps, 8, one).unwrap();
}

#[test]
fn killed_at_every_step_a_patch_is_whole_or_undone() {
    kill_everywhere(Purpose::Patch);
}

#[test]
fn killed_at_every_step_a_mending_is_whole_or_undone() {
    kill_everywhere(Purpose::Mend);
}

/// A step that fails, for a disk that is full or a file that is held, undoes what was done
/// before it at once.
#[test]
fn failure_of_any_step_puts_everything_back() {
    let caller = Caller::new();
    World::patch().apply(&caller).unwrap();
    for step in 0..caller.steps() {
        let world = World::patch();
        let caller = Caller::failing_at(step, disk::DISK_FULL);
        match world.apply(&caller) {
            // Tidying is what fails then, and the next start does it.
            Ok(lost) => {
                assert_eq!((world.tree(), lost), (new_tree(), Vec::new()), "step {step}");
                let settled = world.settle(&Caller::new()).unwrap();
                assert!(
                    matches!(settled, Outcome::Nothing | Outcome::Finished { tidy: true, .. }),
                    "step {step}: {settled:?}"
                );
            }
            Err(failed) => {
                assert_eq!(world.tree(), old_tree(), "step {step}: {failed:?}");
                assert!(matches!(failed.state, FolderState::Unchanged | FolderState::Restored), "{failed:?}");
                assert_eq!(world.settle(&Caller::new()), Ok(Outcome::Nothing));
                assert_eq!(world.apply(&Caller::new()), Ok(Vec::new()), "step {step}");
            }
        }
        assert_eq!(world.tree(), new_tree(), "step {step}");
    }
}

/// Whether a step moves something to where `end` is.
fn moves_to(moment: &Moment, end: &str) -> bool {
    matches!(moment, Moment::Move(_, to) if to.ends_with(end))
}

/// Ends the app at a step that has moved some files and not all: the game and what goes into
/// `Assets` is in place, and nothing of `Online` and not the launcher.
fn cut_off() -> World {
    let world = World::patch();
    let others = ["Assets/New/c.AGF", "Assets/New/Deep/b.AGF"].map(|path| world.root().join(path));
    let _ = world.apply(&Caller::dying_when(move |moment| {
        let is_it = moves_to(moment, "Online/Map/added.gcs");
        // Other folders are filled at the same time.
        for _ in 0..if is_it { 5000 } else { 0 } {
            if others.iter().all(|path| path.exists()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        is_it
    }));
    assert!(world.tree() != old_tree() && world.tree() != new_tree());
    world
}

/// W01, F01: between a run that was cut off and the next start, the official launcher may
/// have patched the folder. What it did decides.
#[test]
fn w01_f01_official_launcher_went_on_to_the_same_version() {
    let world = cut_off();
    write_tree(world.root(), &new_tree());
    assert_eq!(world.why_cut(), Some(Broken::CutOff));
    let settled = world.settle(&Caller::new());
    assert_eq!(settled, Ok(Outcome::Finished { version: v(NEW), lost: Vec::new(), tidy: true }));
    assert_eq!(world.tree(), new_tree());
    assert!(world.is_clean());
}

#[test]
fn w01_f01_official_launcher_brought_another_version() {
    for number in [NEW + 1, OLD + 1] {
        let world = cut_off();
        let mut tree = new_tree();
        tree.insert(MARK.to_owned(), mark(number));
        tree.insert("Gersang.exe".to_owned(), b"newer game".to_vec());
        write_tree(world.root(), &tree);
        let before = world.all();
        assert_eq!(world.why_cut(), Some(Broken::ChangedOutside));
        assert_eq!(world.settle(&Caller::new()), Err(Reason::ChangedOutside));
        // Nothing was moved, neither there nor in what lies aside.
        assert_eq!(world.all(), before);
    }
}

/// The version is still the old one, but a file that was moved is neither the old nor the
/// new one. The old one is not put over it.
#[test]
fn w01_f01_file_that_is_nobodys_stops_the_undoing() {
    for place in ["Gersang.exe", "Assets/New/c.AGF"] {
        let world = cut_off();
        fs::write(world.root().join(place), "someone's own").unwrap();
        let before = world.all();
        assert_eq!(world.settle(&Caller::new()), Err(Reason::ChangedOutside), "{place}");
        assert_eq!(world.all(), before, "{place}");
    }
    // One whose turn had not come yet is no matter of the run that was cut off.
    let world = cut_off();
    fs::write(world.root().join("Online/Map/map.gcs"), "someone's own").unwrap();
    assert_eq!(world.settle(&Caller::new()), Ok(world.restored()));
    let mut tree = old_tree();
    tree.insert("Online/Map/map.gcs".to_owned(), b"someone's own".to_vec());
    assert_eq!(world.tree(), tree);
}

/// The new version is said and a file is not of it: something else is going on here.
#[test]
fn w01_f01_new_version_over_other_files_is_not_finished() {
    let world = cut_off();
    fs::write(world.root().join(MARK), mark(NEW)).unwrap();
    assert_eq!(world.settle(&Caller::new()), Err(Reason::ChangedOutside));
}

#[test]
fn journal_that_is_lost_or_damaged_is_done_without() {
    let torn = |text: Vec<u8>| [text, b"replace\tOnline/Map/x".to_vec()].concat();
    for (what, change) in
        [("lost", None), ("rubbish", Some((|_| b"rubbish".to_vec()) as fn(Vec<u8>) -> Vec<u8>)), ("torn", Some(torn))]
    {
        let world = cut_off();
        let path = world.ours().journal();
        match change {
            None => fs::remove_file(path).unwrap(),
            Some(change) => fs::write(&path, change(fs::read(&path).unwrap())).unwrap(),
        }
        assert_eq!(world.settle(&Caller::new()), Ok(world.restored()), "{what}");
        assert_eq!(world.tree(), old_tree(), "{what}");
        assert_eq!(world.apply(&Caller::new()), Ok(Vec::new()));
        assert_eq!(world.tree(), new_tree());
    }
}

/// Neither the journal nor the plan says what was moved: nothing is touched.
#[test]
fn without_journal_and_plan_nothing_is_moved() {
    let world = cut_off();
    fs::remove_file(world.ours().journal()).unwrap();
    fs::write(world.ours().plan(), "rubbish").unwrap();
    let before = world.all();
    assert_eq!(world.why_cut(), Some(Broken::ChangedOutside));
    assert_eq!(world.settle(&Caller::new()), Err(Reason::ChangedOutside));
    assert_eq!(world.all(), before);
}

/// F17: an older app that finds the work of a later one leaves all of it alone.
#[test]
fn f17_work_of_a_later_app_is_not_touched() {
    for file in ["journal", "committed", "plan"] {
        let world = cut_off();
        fs::write(world.ours().work().join(file), text::line(&["gmc", file, "2"])).unwrap();
        let before = world.all();
        assert_eq!(world.why_cut(), Some(Broken::NewerApp));
        assert_eq!(world.settle(&Caller::new()), Err(Reason::NewerApp), "{file}");
        assert_eq!(world.all(), before);
    }
}

/// F15: a file that could not be removed after a patch would be taken for the one the next
/// patch moves aside.
#[test]
fn f15_nothing_is_begun_over_what_is_left() {
    let world = World::patch();
    let aside = world.ours().aside().join("Gersang.exe");
    let held = |moment: &Moment| matches!(moment, Moment::Remove(path) if path.ends_with("aside/Gersang.exe"));
    assert_eq!(world.apply(&Caller::failing_when(held, disk::ACCESS_DENIED)), Ok(Vec::new()));
    assert_eq!(world.tree(), new_tree());
    assert!(aside.exists() && world.ours().committed().exists());
    // It is in the way of the next patch and of nothing else.
    assert_eq!(world.why_cut(), None);

    let again = Plan { start: Some(v(NEW)), target: v(NEW + 1), ..world.plan.clone() };
    lay(world.root(), &again);
    let failed = world.site(&Caller::new(), |site| site.apply(&again, &|| Ok(()))).unwrap_err();
    let reason = Reason::Leftover { path: aside };
    assert_eq!(failed, Failed { reason, state: FolderState::Unchanged, lost: Vec::new() });
    // What is committed is not that plan, so nothing is finished in its name either.
    assert_eq!(world.settle(&Caller::new()), Err(Reason::ChangedOutside));
    fs::write(world.ours().plan(), world.plan.page()).unwrap();
    assert!(matches!(world.settle(&Caller::new()), Ok(Outcome::Finished { tidy: true, .. })));
    assert!(world.is_clean());
}

/// F06: a scanner takes a new file away the moment it is in place. The folder must not say
/// that it is of the new version.
#[test]
fn f06_file_that_vanishes_before_the_end_puts_everything_back() {
    let world = World::patch();
    let victim = world.root().join("Assets/New/Deep/b.AGF");
    // The launcher is the last file before the mark.
    let caller = Caller::watching(move |moment| {
        if moves_to(moment, "aside/Run.exe") {
            fs::remove_file(&victim).unwrap();
        }
    });
    let failed = world.apply(&caller).unwrap_err();
    let reason = Reason::Taken { path: GamePath::new("Assets/New/Deep/b.AGF").unwrap() };
    assert_eq!(failed, Failed { reason, state: FolderState::Restored, lost: Vec::new() });
    assert_eq!(world.tree(), old_tree());
}

/// A file that was gone when its patch came is spelled the way the patch has it.
fn spelled_anyhow(tree: Tree) -> Tree {
    tree.into_iter().map(|(path, bytes)| (path.to_lowercase(), bytes)).collect()
}

/// The same before the turn of a file has come, whether it is the new one or the old one that
/// goes.
#[test]
fn f06_file_that_vanishes_before_its_turn_ends_the_patch() {
    let failed = |path: &str, state, lost: &[&str]| {
        let of = |path: &str| GamePath::new(path).unwrap();
        Failed { reason: Reason::Taken { path: of(path) }, state, lost: lost.iter().map(|path| of(path)).collect() }
    };
    let world = World::patch();
    fs::remove_file(world.waiting("Korean.gts")).unwrap();
    assert_eq!(world.apply(&Caller::new()), Err(failed("Korean.gts", FolderState::Unchanged, &[])));
    assert_eq!(world.tree(), old_tree());

    for (path, is_new) in [("Run.exe", true), ("Korean.gts", true), ("Online/Map/map.gcs", false), ("Run.exe", false)] {
        let world = World::patch();
        let victim = if is_new { world.waiting(path) } else { world.root().join(path) };
        // The first file that is moved. The launcher is held from before that, and cannot go.
        let caller = Caller::watching(move |moment| {
            if moves_to(moment, "aside/Gersang.exe") {
                let _ = fs::remove_file(&victim);
            }
        });
        let gone: &[&str] = if is_new { &[] } else { &[path] };
        let found = world.apply(&caller).unwrap_err();
        let mut tree = old_tree();
        tree.retain(|path, _| !gone.contains(&path.as_str()));
        assert_eq!((found, world.tree()), (failed(path, FolderState::Restored, gone), tree), "{path} {is_new}");
        lay(world.root(), &world.plan);
        assert_eq!(world.apply(&Caller::new()), Ok(Vec::new()), "{path} {is_new}");
        assert_eq!(spelled_anyhow(world.tree()), spelled_anyhow(new_tree()), "{path} {is_new}");
    }
}

/// What a scanner took while a patch was cut off does not keep the rest from going back, and
/// the files that were there before are told.
#[test]
fn f06_files_that_are_gone_do_not_stop_the_undoing() {
    let in_place = |world: &World, path: &str| world.root().join(path);
    let aside = |world: &World, path: &str| world.ours().aside().join(path);
    type Taken = fn(&World) -> Vec<PathBuf>;
    let cut_offs: [(&str, Taken, &[&str]); 7] = [
        ("new", |world| vec![world.root().join("Gersang.exe")], &[]),
        ("old", |world| vec![world.ours().aside().join("Gersang.exe")], &["Gersang.exe"]),
        (
            "both",
            |world| vec![world.root().join("Gersang.exe"), world.ours().aside().join("Gersang.exe")],
            &["Gersang.exe"],
        ),
        ("added", |world| vec![world.root().join("Assets/New/c.AGF")], &[]),
        ("still to come", |world| vec![world.waiting("Run.exe")], &[]),
        ("still in place", |world| vec![world.root().join("Online/Map/map.gcs")], &["Online/Map/map.gcs"]),
        ("neither left", |world| vec![world.root().join("Run.exe"), world.waiting("Run.exe")], &["Run.exe"]),
    ];
    for (what, taken, missed) in cut_offs {
        let world = cut_off();
        assert!(in_place(&world, "Gersang.exe").exists() && aside(&world, "Gersang.exe").exists());
        taken(&world).iter().for_each(|path| fs::remove_file(path).unwrap());
        assert_eq!(world.settle(&Caller::new()), Ok(world.restored_without(missed)), "{what}");
        let mut tree = old_tree();
        tree.retain(|path, _| !missed.contains(&path.as_str()));
        assert_eq!(world.tree(), tree, "{what}");
        // The patch brings what is missing.
        lay(world.root(), &world.plan);
        assert_eq!(world.apply(&Caller::new()), Ok(Vec::new()), "{what}");
        assert_eq!(spelled_anyhow(world.tree()), spelled_anyhow(new_tree()), "{what}");
        assert!(world.is_clean(), "{what}");
    }
}

/// After the end, it is told which one is missing, and the old one is kept.
#[test]
fn f06_file_that_vanishes_after_the_end_is_told_and_its_old_one_kept() {
    let world = World::patch();
    let victim = world.root().join("Gersang.exe");
    let caller = Caller::watching(move |moment| {
        if moves_to(moment, "work/committed") {
            fs::remove_file(&victim).unwrap();
        }
    });
    assert_eq!(world.apply(&caller), Ok(vec![GamePath::new("Gersang.exe").unwrap()]));
    assert_eq!(fs::read(world.ours().kept().join("Gersang.exe")).unwrap(), b"old Gersang.exe");
}

/// The power cut has cost a file its place after the end was written down. It is found where
/// it waited, or it is told that it is missing.
#[test]
fn file_that_a_power_cut_moved_back_is_put_in_place_again() {
    let world = World::patch();
    let after = |moment: &Moment| matches!(moment, Moment::Remove(path) if path.ends_with("work/journal"));
    let _ = world.apply(&Caller::dying_when(after));
    let file = world.plan.files.iter().find(|file| file.path.as_str() == "Korean.gts").unwrap();
    fs::rename(world.root().join("Korean.gts"), world.ours().fresh().join(file.name())).unwrap();
    let settled = world.settle(&Caller::new());
    assert_eq!(settled, Ok(Outcome::Finished { version: v(NEW), lost: Vec::new(), tidy: true }));
    assert_eq!(world.tree(), new_tree());
}

/// So can the file that says the version. All the others are in place, so it is known what it
/// said.
#[test]
fn version_that_is_gone_after_the_end_is_written_anew() {
    let after = |moment: &Moment| matches!(moment, Moment::Remove(path) if path.ends_with("work/journal"));
    for rubbish in [None, Some("\0\0\0\0")] {
        let world = World::patch();
        let _ = world.apply(&Caller::dying_when(after));
        let path = world.root().join(MARK);
        match rubbish {
            None => fs::remove_file(path).unwrap(),
            Some(rubbish) => fs::write(path, rubbish).unwrap(),
        }
        let settled = world.settle(&Caller::new());
        assert_eq!(settled, Ok(Outcome::Finished { version: v(NEW), lost: Vec::new(), tidy: true }));
        assert_eq!(world.tree(), new_tree());
    }
}

/// The official launcher has patched the folder further before all of the last patch was
/// tidied up. What it has replaced or removed is not missed.
#[test]
fn what_was_patched_since_is_not_missed() {
    let world = World::patch();
    let held = |moment: &Moment| matches!(moment, Moment::Remove(path) if path.ends_with("aside/Gersang.exe"));
    assert_eq!(world.apply(&Caller::failing_when(held, disk::ACCESS_DENIED)), Ok(Vec::new()));
    let mut tree = new_tree();
    tree.insert("Gersang.exe".to_owned(), b"an even newer game".to_vec());
    tree.insert(MARK.to_owned(), mark(NEW + 1));
    write_tree(world.root(), &tree);
    tree.remove("Assets/New/c.AGF");
    fs::remove_file(world.root().join("Assets/New/c.AGF")).unwrap();
    let mut told = false;
    let settled = world.site(&Caller::new(), |site| site.settle(&mut |_, _| told = true));
    assert_eq!(settled, Ok(Outcome::Finished { version: v(NEW + 1), lost: Vec::new(), tidy: true }));
    assert!(world.tree() == tree && world.is_clean() && !told);
}

/// A scanner looks into everything that was moved, and lets go of it in a moment.
#[test]
fn file_that_is_looked_into_for_a_moment_is_waited_for() {
    use std::os::windows::fs::OpenOptionsExt;
    let world = World::patch();
    let path = world.ours().aside().join("Gersang.exe");
    let caller = Caller::watching(move |moment| {
        if moves_to(moment, "work/committed") {
            let file = fs::OpenOptions::new().read(true).share_mode(1).open(&path).unwrap();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(300));
                drop(file);
            });
        }
    });
    assert_eq!((world.apply(&caller), world.tree()), (Ok(Vec::new()), new_tree()));
    assert!(world.is_clean());
}

/// What is to be kept is not thrown away where it cannot be.
#[test]
fn file_that_cannot_be_kept_stays_where_it_is() {
    let keeps = |moment: &Moment| matches!(moment, Moment::Move(_, to) if to.ends_with("kept/Gersang.exe"));
    let old = |folder: PathBuf| fs::read(folder.join("Gersang.exe")).ok();
    let world = World::new(Purpose::Mend);
    assert_eq!(world.apply(&Caller::failing_when(keeps, disk::DISK_FULL)), Ok(Vec::new()));
    assert_eq!((old(world.ours().aside()), world.why_cut()), (Some(b"old Gersang.exe".to_vec()), None));
    assert!(matches!(world.settle(&Caller::new()), Ok(Outcome::Finished { tidy: true, .. })));
    assert_eq!((old(world.ours().kept()), tree_of(&world.ours().kept()).len()), (Some(b"old Gersang.exe".to_vec()), 4));

    // The same where a patch that was cut off is given up.
    let world = cut_off();
    let give_up = |caller: &Caller| world.site(caller, |site| site.give_up(None, &|_| true));
    assert!(give_up(&Caller::failing_when(keeps, disk::DISK_FULL)).is_err());
    assert_eq!(old(world.ours().aside()), Some(b"old Gersang.exe".to_vec()));
    assert_eq!((give_up(&Caller::new()), old(world.ours().kept())), (Ok(()), Some(b"old Gersang.exe".to_vec())));
}

#[test]
fn mending_keeps_what_was_there() {
    let world = World::new(Purpose::Mend);
    world.apply(&Caller::new()).unwrap();
    let kept = tree_of(&world.ours().kept());
    assert_eq!(kept["Online/map/MAP.gcs"], b"old Online/Map/map.gcs");
    assert_eq!(kept.len(), 4);
    assert!(!world.ours().fresh().exists() && !world.ours().aside().exists());
}

/// W02: the launcher is held so that nobody starts it, and is replaced all the same. The game
/// is only asked about once it is held.
#[test]
fn w02_launcher_cannot_be_opened_while_files_are_moved() {
    let world = World::patch();
    let launcher = world.root().join("Run.exe");
    let (path, opened) = (launcher.clone(), Arc::new(AtomicU32::new(0)));
    let count = opened.clone();
    let caller = Caller::watching(move |moment| {
        if matches!(moment, Moment::Move(..)) && !moves_to(moment, "work/committed") && File::open(&path).is_ok() {
            count.fetch_add(1, Ordering::Relaxed);
        }
    });
    let clear = || if File::open(&launcher).is_ok() { Err(Reason::Stopped) } else { Ok(()) };
    assert_eq!(world.site(&caller, |site| site.apply(&world.plan, &clear)), Ok(Vec::new()));
    assert_eq!(opened.load(Ordering::Relaxed), 0);
    assert_eq!(fs::read(&launcher).unwrap(), b"new launcher");
}

#[test]
fn file_that_is_held_is_named_and_nothing_is_moved() {
    use std::os::windows::fs::OpenOptionsExt;
    let world = World::patch();
    let path = world.root().join("Online/Map/map.gcs");
    let held = fs::OpenOptions::new().read(true).share_mode(1).open(path).unwrap();
    let failed = world.apply(&Caller::new()).unwrap_err();
    let reason = Reason::Held { path: GamePath::new("Online/Map/map.gcs").unwrap() };
    assert_eq!(failed, Failed { reason, state: FolderState::Unchanged, lost: Vec::new() });
    assert_eq!(world.tree(), old_tree());
    drop(held);
    assert_eq!(world.apply(&Caller::new()), Ok(Vec::new()));
}

#[test]
fn read_only_files_are_replaced_and_go() {
    let world = World::patch();
    for path in ["Gersang.exe", "Online/Map/map.gcs", MARK] {
        let path = world.root().join(path);
        let mut rights = fs::metadata(&path).unwrap().permissions();
        rights.set_readonly(true);
        fs::set_permissions(&path, rights).unwrap();
    }
    assert_eq!(world.apply(&Caller::new()), Ok(Vec::new()));
    assert_eq!(world.tree(), new_tree());
    assert!(world.is_clean());
}

/// The folder was copied in Explorer while something was cut off in it. The journal that came
/// along is not about the copy.
#[test]
fn journal_of_another_folder_is_not_followed() {
    let (world, copy) = (cut_off(), tempfile::tempdir().unwrap());
    write_tree(copy.path(), &world.tree());
    write_tree(&Ours::of(copy.path()).dir, &tree_of(&world.ours().dir));
    let caller = Caller::new();
    let hands = Hands::new(&caller);
    let site = Site::new(copy.path(), &hands).unwrap();
    assert_eq!(why_cut(&site.root, site.id, &site.ours), Some(Broken::ChangedOutside));
    assert_eq!(site.settle(&mut |_, _| {}), Err(Reason::ChangedOutside));
    assert_eq!(tree_of(copy.path()), world.tree());
}

#[test]
fn folder_whose_paths_the_game_could_not_open_is_not_patched() {
    let world = World::patch();
    let room = LONGEST - world.root().as_os_str().encode_wide_len() - 1;
    let name = format!("Assets/{}", "n".repeat(room - "Assets/".len()));
    for (path, fits) in [(name.clone(), true), (format!("{name}n"), false)] {
        let mut plan = world.plan.clone();
        plan.files[0].path = GamePath::new(&path).unwrap();
        let found = world.site(&Caller::new(), |site| site.find_moves(&plan));
        assert_eq!(found.is_ok(), fits, "{found:?}");
    }
}
