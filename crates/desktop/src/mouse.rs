//! Keeping the mouse in the window of the game. The area is the one Windows lets any program
//! set. It is only ever set while the user is in one of the chosen windows, and given back
//! the moment they leave it.

use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::UI::WindowsAndMessaging::{ClipCursor, GetClipCursor};

use crate::hotkeys::Combo;
use crate::windows_of::{Area, in_front};

/// What the mouse is to be kept in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Keep {
    /// The programs whose window it is kept in. None: it is free.
    pub programs: Vec<u32>,
    /// The keys that let it out for as long as they are held.
    pub release: Option<Combo>,
}

/// How often it is looked at where the user is, while there is something to keep the mouse in.
const WHILE_INSIDE: Duration = Duration::from_millis(16);
/// The same while they are somewhere else.
const WHILE_ELSEWHERE: Duration = Duration::from_millis(100);

#[derive(Default)]
struct Shared {
    keep: Mutex<(Keep, bool)>,
    changed: Condvar,
}

/// Keeps the mouse where it is told to, on a thread of its own.
pub struct Mouse(Arc<Shared>);

impl Mouse {
    pub fn start() -> Mouse {
        let shared = Arc::new(Shared::default());
        let own = Arc::clone(&shared);
        std::thread::Builder::new().name("mouse".into()).spawn(move || watch(&own)).expect("a thread for the mouse");
        Mouse(shared)
    }

    /// Keeps the mouse in the windows of `keep` from now on.
    pub fn keep(&self, keep: Keep) {
        if let Ok(mut now) = self.0.keep.lock() {
            now.0 = keep;
        }
        self.0.changed.notify_all();
    }
}

impl Drop for Mouse {
    fn drop(&mut self) {
        if let Ok(mut now) = self.0.keep.lock() {
            now.1 = true;
        }
        self.0.changed.notify_all();
    }
}

/// The area this app has set: as it asked for it, and as Windows has it. Windows leaves out
/// what is outside of all screens.
struct Set {
    asked: Area,
    got: Area,
}

fn watch(shared: &Shared) {
    let mut set: Option<Set> = None;
    let Ok(mut now) = shared.keep.lock() else { return };
    loop {
        let (keep, over) = (now.0.clone(), now.1);
        drop(now);
        let wanted = if over { None } else { area_for(&keep) };
        apply(&mut set, wanted);
        if over {
            return;
        }
        let Ok(again) = shared.keep.lock() else { return };
        now = again;
        if now.1 || now.0 != keep {
            continue;
        }
        // With nothing to keep it in there is nothing to look at until something changes.
        let waited = if keep.programs.is_empty() {
            shared.changed.wait(now).ok()
        } else {
            let pause = if wanted.is_some() { WHILE_INSIDE } else { WHILE_ELSEWHERE };
            shared.changed.wait_timeout(now, pause).ok().map(|(now, _)| now)
        };
        let Some(after) = waited else { return };
        now = after;
    }
}

/// The area the mouse is to be kept in at this moment: none unless the user is in one of the
/// windows and holds none of the keys that let it out.
fn area_for(keep: &Keep) -> Option<Area> {
    if keep.programs.is_empty() || keep.release.is_some_and(Combo::held) {
        return None;
    }
    let (window, program) = in_front()?;
    keep.programs.contains(&program).then(|| window.inside()).flatten()
}

/// Sets `wanted`, or gives the mouse back where this app had it. The area is lost whenever
/// another window comes to the front or another program sets its own, so it is compared with
/// what is so and not with what was set last.
fn apply(set: &mut Option<Set>, wanted: Option<Area>) {
    let is_ours = |set: &Set| now() == Some(set.got);
    match wanted {
        Some(asked) => {
            if set.as_ref().is_none_or(|set| set.asked != asked || !is_ours(set)) {
                // SAFETY: the rectangle is only read.
                unsafe { ClipCursor(&asked.rect()) };
                *set = now().map(|got| Set { asked, got });
            }
        }
        None => {
            // One that is no longer ours is left alone.
            if set.take().is_some_and(|set| is_ours(&set)) {
                // SAFETY: with no rectangle the call lets the mouse go everywhere.
                unsafe { ClipCursor(std::ptr::null()) };
            }
        }
    }
}

fn now() -> Option<Area> {
    let mut rect = RECT::default();
    // SAFETY: Windows writes the one rectangle.
    let known = unsafe { GetClipCursor(&mut rect) } != 0;
    known.then_some(Area { left: rect.left, top: rect.top, right: rect.right, bottom: rect.bottom })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// There is one area for all of Windows, and one test at a time may look at it.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    #[test]
    fn a_window_that_goes_beyond_the_screen_lets_the_mouse_out_again() {
        let _own = ONE_AT_A_TIME.lock();
        let Some(all) = now() else { return };
        // One row of the screen is left out, for a moment.
        let beyond = Area { top: all.top + 1, bottom: all.bottom + 200, ..all };
        let mut set = None;
        apply(&mut set, Some(beyond));
        // Nobody may keep the mouse in while nobody is at the PC.
        if now() == Some(all) {
            return;
        }
        assert_eq!(now(), Some(Area { bottom: all.bottom, ..beyond }), "what is outside is left out");
        apply(&mut set, Some(beyond));
        apply(&mut set, None);
        assert_eq!(now(), Some(all));
    }

    #[test]
    fn nothing_is_kept_in_the_window_of_another_program() {
        let _own = ONE_AT_A_TIME.lock();
        let before = now();
        let mouse = Mouse::start();
        mouse.keep(Keep { programs: vec![u32::MAX], release: None });
        std::thread::sleep(Duration::from_millis(60));
        assert_eq!(now(), before);
        mouse.keep(Keep::default());
        drop(mouse);
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(now(), before);
    }
}
