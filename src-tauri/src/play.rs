//! What goes on while clients of the game run: which of them do, the hotkeys, the mouse and
//! the places of their windows. Without a client none of it does anything, and the keys are
//! left to whoever else has a use for them.

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use gmc_desktop::hotkeys::{Combo, Hotkeys};
use gmc_desktop::mouse::{Keep, Mouse};
use gmc_desktop::programs;
use gmc_desktop::windows_of::{Area, Window, in_front, main_windows};

use crate::app::{App, Shared, held, safely, spawn};
use crate::launch;
use crate::model::{Model, Position, Slot, Start, key};

/// How often it is looked which clients run, and how often while one is about to.
const LOOK: Duration = Duration::from_secs(2);
const LOOK_CLOSER: Duration = Duration::from_millis(500);

pub struct Play {
    hotkeys: Hotkeys,
    mouse: Mouse,
    /// The hotkeys Windows was asked to watch for last.
    had: Mutex<Vec<(i32, Combo)>>,
    kept: Mutex<Keep>,
    /// The program of each client that runs, by its number.
    live: Mutex<[Option<u32>; 3]>,
    /// The client that was brought to the front last.
    last: AtomicUsize,
    /// A hotkey is being chosen: none of them does anything until it is.
    choosing: AtomicBool,
}

/// Starts looking after the clients.
pub fn begin(app: &Shared) {
    let own = app.clone();
    let play = Play {
        hotkeys: Hotkeys::start(move |number| pressed(&own, number)),
        mouse: Mouse::start(),
        had: Mutex::default(),
        kept: Mutex::default(),
        live: Mutex::default(),
        last: AtomicUsize::new(0),
        choosing: AtomicBool::new(false),
    };
    if app.play.set(play).is_err() {
        return;
    }
    let app = app.clone();
    spawn("clients", move || {
        // The windows of those that run already are where the user has them.
        if let Some(found) = safely(|| running(&app)) {
            app.play.get().into_iter().for_each(|play| *held(&play.live) = found);
        }
        loop {
            safely(|| look(&app));
            safely(|| launch::look_for_starter(&app));
            safely(|| launch::give_back(&app, false));
            let soon = app.look(Model::starting);
            std::thread::sleep(if soon { LOOK_CLOSER } else { LOOK });
        }
    });
}

/// Whether `program` was started from `folder`.
pub fn is_from(program: &Path, folder: &str) -> bool {
    program.parent().is_some_and(|own| is_same(own, folder))
}

/// Whether `own` is what `folder` says.
pub fn is_same(own: &Path, folder: &str) -> bool {
    let same = |a: &Path, b: &Path| a.as_os_str().eq_ignore_ascii_case(b.as_os_str());
    if same(own, Path::new(folder.trim_end_matches(['\\', '/']))) {
        return true;
    }
    // The folder may be known by another name, as over a drive that stands for it.
    match (own.canonicalize(), Path::new(folder).canonicalize()) {
        (Ok(own), Ok(folder)) => same(&own, &folder),
        _ => false,
    }
}

/// The programs of the clients that run, by their numbers.
fn running(app: &App) -> [Option<u32>; 3] {
    let games = programs::called(&[gmc_game::GAME]);
    if games.is_empty() {
        return [None; 3];
    }
    let folders = app.look(|model| model.clients.each_ref().map(|client| client.folder.path().map(String::from)));
    folders.map(|folder| {
        let folder = folder?;
        games.iter().find(|game| is_from(&game.path, &folder)).map(|game| game.pid)
    })
}

/// Looks which clients run, and follows.
pub fn look(app: &Shared) {
    let Some(play) = app.play.get() else { return };
    let now = running(app);
    let before = std::mem::replace(&mut *held(&play.live), now);
    if now != before
        || app.look(|model| model.clients.each_ref().map(|client| client.live) != now.map(|pid| pid.is_some()))
    {
        app.change(|model| {
            for (client, pid) in model.clients.iter_mut().zip(now) {
                client.live = pid.is_some();
                // Whoever started it, there is nothing left to say of a start.
                if client.live && client.start != Start::None {
                    client.start = Start::None;
                }
            }
        });
        for slot in 0..3 {
            if let Some(pid) = now[slot].filter(|_| now[slot] != before[slot]) {
                put_back(app, slot, pid);
            }
        }
    }
    follow(app);
}

/// The hotkeys there is a use for: with the clients that run, and what is set.
fn wanted(model: &Model) -> Vec<(i32, Combo)> {
    let live = model.clients.each_ref().map(|client| client.live);
    if !live.contains(&true) {
        return Vec::new();
    }
    let useful = |index: usize| match index {
        // Held and not pressed: the mouse looks at it by itself.
        key::RELEASE => false,
        index if (key::CLIENT..key::CLIENT + 3).contains(&index) => live[index - key::CLIENT],
        _ => true,
    };
    let keys = model.settings.keys.iter().enumerate().filter(|(index, _)| useful(*index));
    keys.filter_map(|(index, text)| Some((index as i32, Combo::named(text)?))).collect()
}

/// Has the hotkeys and the mouse as they are to be now.
pub fn follow(app: &App) {
    let Some(play) = app.play.get() else { return };
    let choosing = play.choosing.load(Ordering::SeqCst);
    let pids = *held(&play.live);
    let (hotkeys, keep) = app.look(|model| {
        let programs = if model.settings.lock {
            (0..3).filter(|slot| model.settings.targets[*slot]).filter_map(|slot| pids[slot]).collect()
        } else {
            Vec::new()
        };
        let release = Combo::named(&model.settings.keys[key::RELEASE]);
        (if choosing { Vec::new() } else { wanted(model) }, Keep { programs, release })
    });
    let mut had = held(&play.had);
    if *had != hotkeys {
        let taken = play.hotkeys.set(hotkeys.clone());
        *had = hotkeys;
        if !taken.is_empty() {
            crate::log::line(&format!("another program has these hotkeys: {taken:?}"));
        }
    }
    let mut kept = held(&play.kept);
    if *kept != keep {
        play.mouse.keep(keep.clone());
        *kept = keep;
    }
}

/// This is on the thread of the hotkeys: nothing that waits for that thread can be done here.
fn pressed(app: &Shared, number: i32) {
    match number as usize {
        key::LOCK => {
            app.change(|model| model.settings.lock = !model.settings.lock);
            let app = app.clone();
            spawn("lock", move || follow(&app));
        }
        key::NEXT => {
            if let Some(slot) = next(app) {
                show(app, slot);
            }
        }
        index if (key::CLIENT..key::CLIENT + 3).contains(&index) => show(app, index - key::CLIENT),
        _ => {}
    }
}

/// The client after the one the user is in, or after the one that was shown last.
fn next(app: &App) -> Option<Slot> {
    let play = app.play.get()?;
    let live = *held(&play.live);
    let front = in_front().and_then(|(_, pid)| live.iter().position(|own| *own == Some(pid)));
    let from = front.unwrap_or_else(|| play.last.load(Ordering::SeqCst));
    // With nobody in a client, the first press goes to the one they were in last.
    let steps = if front.is_some() { 1..4 } else { 0..3 };
    steps.map(|step| (from + step) % 3).find(|slot| live[*slot].is_some())
}

/// Brings the window of a client to the front.
pub fn show(app: &App, slot: Slot) {
    let Some(play) = app.play.get() else { return };
    if let Some(window) = window_of(app, slot) {
        play.last.store(slot, Ordering::SeqCst);
        window.show();
    }
}

fn window_of(app: &App, slot: Slot) -> Option<Window> {
    let pid = (*held(&app.play.get()?.live))[slot]?;
    main_windows(&[pid]).pop().flatten()
}

fn place(area: Area) -> Position {
    Position { left: area.left, top: area.top, width: area.width(), height: area.height() }
}

/// The place of a window that is as large as `now`, where `at` was kept.
fn target(at: Position, now: Area) -> Area {
    Area { left: at.left, top: at.top, right: at.left + now.width(), bottom: at.top + now.height() }.seen()
}

/// Keeps where the windows of the clients that run are.
pub fn save_positions(app: &App) {
    let places: Vec<(Slot, Position)> =
        (0..3).filter_map(|slot| Some((slot, place(window_of(app, slot)?.area()?)))).collect();
    if !places.is_empty() {
        app.change(|model| places.into_iter().for_each(|(slot, at)| model.clients[slot].position = Some(at)));
    }
}

/// Puts the windows of the clients that run where they were kept.
pub fn restore_positions(app: &App) {
    for slot in 0..3 {
        let kept = app.look(|model| model.clients[slot].position);
        if let (Some(at), Some(window)) = (kept, window_of(app, slot)) {
            put(window, at);
        }
    }
}

fn put(window: Window, at: Position) -> Option<Area> {
    let now = window.area()?;
    let target = target(at, now);
    if (now.left, now.top) != (target.left, target.top) {
        window.place(target.left, target.top);
    }
    Some(target)
}

/// Puts the window of a client that was just started where it was kept, once it has one. The
/// game gives its window another size soon after it has come up, and puts it in the middle
/// of the screen again with that.
fn put_back(app: &Shared, slot: Slot, pid: u32) {
    let wanted = move |model: &Model| model.clients[slot].position.filter(|_| model.settings.place);
    if app.look(wanted).is_none() {
        return;
    }
    let app = app.clone();
    spawn("place", move || {
        let begun = Instant::now();
        let mut size = None;
        let mut settled = None;
        while begun.elapsed() < Duration::from_secs(120) {
            std::thread::sleep(Duration::from_millis(300));
            let still = app.play.get().is_some_and(|play| held(&play.live)[slot] == Some(pid));
            let (true, Some(at)) = (still, app.look(wanted)) else { return };
            let Some(window) = main_windows(&[pid]).pop().flatten() else { continue };
            let Some(area) = window.area() else { continue };
            // Only a new size is a reason to move it again: from then on it is the user's.
            if size != Some((area.width(), area.height())) {
                size = Some((area.width(), area.height()));
                settled = Some(Instant::now());
                put(window, at);
            }
            if settled.is_some_and(|since: Instant| since.elapsed() > Duration::from_secs(20)) {
                return;
            }
        }
    });
}

/// While a hotkey is being chosen, pressing the old one does nothing but name it.
pub fn choosing(app: &App, on: bool) {
    if let Some(play) = app.play.get() {
        play.choosing.store(on, Ordering::SeqCst);
        follow(app);
    }
}

/// Why `combo` cannot be the hotkey `index` beside the other `keys`, in words for its field. An
/// empty one takes the hotkey away.
pub fn unfit(keys: &[String], index: usize, combo: &str) -> Option<&'static str> {
    if combo.is_empty() {
        return None;
    }
    let Some(named) = Combo::named(combo) else { return Some("사용할 수 없는 키") };
    if keys.iter().enumerate().any(|(at, key)| at != index && key == combo) {
        return Some("단축키 중복");
    }
    (index != key::RELEASE && (named.alone() || named.writes())).then_some("다른 키와 조합 필요")
}

/// The same for one that the user has pressed: another program may have it.
pub fn refused(app: &App, index: usize, combo: &str) -> Option<&'static str> {
    if let Some(why) = app.look(|model| unfit(&model.settings.keys, index, combo)) {
        return Some(why);
    }
    let named = Combo::named(combo).filter(|_| index != key::RELEASE)?;
    // It is asked for and given back at once: whether another program has it shows by that.
    let taken = !Hotkeys::start(|_| {}).set(vec![(0, named)]).is_empty();
    taken.then_some("다른 프로그램에서 사용 중")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Folder;

    fn numbers(model: &Model) -> Vec<i32> {
        wanted(model).into_iter().map(|(number, _)| number).collect()
    }

    #[test]
    fn hotkeys_are_those_of_the_clients_that_run() {
        let mut model = Model::default();
        assert_eq!(numbers(&model), [0; 0], "without a client the keys are left alone");
        model.clients[1].live = true;
        assert_eq!(numbers(&model), [0, 3]);
        model.clients[0].live = true;
        model.settings.keys[key::NEXT] = "F10".into();
        assert_eq!(numbers(&model), [0, 2, 3, 5]);
        model.settings.keys[key::LOCK] = "".into();
        assert_eq!(numbers(&model), [2, 3, 5]);
    }

    #[test]
    fn a_hotkey_takes_nothing_from_whoever_writes() {
        let keys: Vec<String> = Model::default().settings.keys.to_vec();
        for (index, combo) in [(key::NEXT, ""), (key::NEXT, "Ctrl + 9"), (key::NEXT, "F8"), (key::RELEASE, "Alt")] {
            assert_eq!(unfit(&keys, index, combo), None, "{combo}");
        }
        for combo in ["A", "Space", "Shift + 1", "Alt", "no key"] {
            assert!(unfit(&keys, key::NEXT, combo).is_some(), "{combo}");
        }
        assert_eq!(unfit(&keys, key::NEXT, &keys[key::LOCK]), Some("단축키 중복"));
    }

    #[test]
    fn a_program_belongs_to_the_folder_it_is_in() {
        let game = Path::new(r"D:\AK\Gersang2\Gersang.exe");
        assert!(is_from(game, r"d:\ak\gersang2") && is_from(game, r"D:\AK\Gersang2\"));
        assert!(!is_from(game, r"D:\AK\Gersang") && !is_from(game, r"D:\AK") && !is_from(game, ""));
        let folder = std::env::temp_dir();
        let odd = folder.join("x").join("..");
        assert!(is_from(&folder.join("Gersang.exe"), &folder.to_string_lossy()));
        assert!(!is_from(&folder.join("Gersang.exe"), &odd.join("y").to_string_lossy()));
        assert_eq!(Folder::None.path(), None);
    }

    #[test]
    fn a_window_goes_where_it_was_with_the_size_it_has() {
        let at = Position { left: 10, top: 20, width: 800, height: 600 };
        let now = Area { left: 500, top: 500, right: 1524, bottom: 1268 };
        assert_eq!(target(at, now), Area { left: 10, top: 20, right: 1034, bottom: 788 });
    }
}
