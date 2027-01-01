//! The windows of the game: finding them, bringing one to the front, and where they are.

use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromRect,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GetClientRect, GetForegroundWindow, GetWindow, GetWindowRect, GetWindowThreadProcessId,
    IsIconic, IsWindow, IsWindowVisible, SW_RESTORE, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
    SetForegroundWindow, SetWindowPos, ShowWindowAsync,
};

/// A window on the screen, by the number Windows knows it by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Window(isize);

/// A place on the screens, in their own pixels: the edges, the right and the bottom one just
/// outside.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Area {
    pub fn width(self) -> i32 {
        self.right - self.left
    }

    pub fn height(self) -> i32 {
        self.bottom - self.top
    }

    fn of(rect: RECT) -> Area {
        Area { left: rect.left, top: rect.top, right: rect.right, bottom: rect.bottom }
    }

    pub(crate) fn rect(self) -> RECT {
        RECT { left: self.left, top: self.top, right: self.right, bottom: self.bottom }
    }

    /// Whether any screen shows a part of it.
    fn on_a_screen(self) -> bool {
        // SAFETY: the area is only read.
        !unsafe { MonitorFromRect(&self.rect(), MONITOR_DEFAULTTONULL) }.is_null()
    }

    /// The same place, or the nearest one that can be seen: a place may have been kept from a
    /// screen that has since been unplugged.
    pub fn seen(self) -> Area {
        if self.on_a_screen() {
            return self;
        }
        let mut about = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        // SAFETY: the area is only read, and Windows writes the one structure, which says how
        // large it is.
        let known = unsafe { GetMonitorInfoW(MonitorFromRect(&self.rect(), MONITOR_DEFAULTTONEAREST), &mut about) };
        if known == 0 {
            return self;
        }
        let room = Area::of(about.rcWork);
        let left = self.left.min(room.right - self.width()).max(room.left);
        let top = self.top.min(room.bottom - self.height()).max(room.top);
        Area { left, top, right: left + self.width(), bottom: top + self.height() }
    }
}

impl Window {
    fn handle(self) -> HWND {
        self.0 as HWND
    }

    /// Whether it is still there.
    pub fn exists(self) -> bool {
        // SAFETY: the call takes any number and says whether it is a window.
        unsafe { IsWindow(self.handle()) != 0 }
    }

    pub fn minimized(self) -> bool {
        // SAFETY: as above.
        unsafe { IsIconic(self.handle()) != 0 }
    }

    /// Brings it to the front, from the taskbar where it is there. Windows lets a program do
    /// that which the user has just clicked or whose hotkey was just pressed.
    pub fn show(self) -> bool {
        // SAFETY: both calls take any number, and do nothing for one that is no window. The
        // window is told and not waited for: a game that hangs does not hang the app.
        unsafe {
            if self.minimized() {
                ShowWindowAsync(self.handle(), SW_RESTORE);
            }
            SetForegroundWindow(self.handle()) != 0
        }
    }

    /// Where it is, with its frame. `None` for one that is gone or on the taskbar.
    pub fn area(self) -> Option<Area> {
        let mut rect = RECT::default();
        // SAFETY: Windows writes the one rectangle.
        let known = !self.minimized() && unsafe { GetWindowRect(self.handle(), &mut rect) } != 0;
        known.then(|| Area::of(rect))
    }

    /// Where the game itself is drawn: without the frame and the title.
    pub fn inside(self) -> Option<Area> {
        let mut rect = RECT::default();
        let mut corner = POINT::default();
        // SAFETY: Windows writes the one rectangle and the one point.
        let known = !self.minimized()
            && unsafe {
                GetClientRect(self.handle(), &mut rect) != 0 && ClientToScreen(self.handle(), &mut corner) != 0
            };
        (known && rect.right > 0 && rect.bottom > 0).then(|| Area {
            left: corner.x,
            top: corner.y,
            right: corner.x + rect.right,
            bottom: corner.y + rect.bottom,
        })
    }

    /// Moves it, and changes nothing else about it.
    pub fn place(self, left: i32, top: i32) -> bool {
        let how = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
        // SAFETY: the call takes any number, and does nothing for one that is no window.
        unsafe { SetWindowPos(self.handle(), std::ptr::null_mut(), left, top, 0, 0, how) != 0 }
    }
}

/// The window the user is in, and the number of the program it belongs to.
pub fn in_front() -> Option<(Window, u32)> {
    // SAFETY: the call takes nothing, and there may be no such window.
    let window = unsafe { GetForegroundWindow() };
    (!window.is_null()).then(|| (Window(window as isize), owner(window)))
}

fn owner(window: HWND) -> u32 {
    let mut pid = 0;
    // SAFETY: Windows writes the one number.
    unsafe { GetWindowThreadProcessId(window, &mut pid) };
    pid
}

/// The main window of each program in `pids`, in their order: of the windows that can be seen
/// and stand on their own, the largest one.
pub fn main_windows(pids: &[u32]) -> Vec<Option<Window>> {
    struct Search<'a> {
        pids: &'a [u32],
        best: Vec<Option<(Window, i64)>>,
    }
    unsafe extern "system" fn look(window: HWND, search: LPARAM) -> i32 {
        // SAFETY: the number is the address of the search below, which outlives the call that
        // gives it here, and nothing else uses it meanwhile.
        let search = unsafe { &mut *(search as *mut Search) };
        let Some(which) = search.pids.iter().position(|pid| *pid == owner(window)) else { return 1 };
        // SAFETY: the calls only ask about the window.
        let alone = unsafe { IsWindowVisible(window) != 0 && GetWindow(window, GW_OWNER).is_null() };
        if !alone || cloaked(window) {
            return 1;
        }
        let mut rect = RECT::default();
        // SAFETY: Windows writes the one rectangle.
        unsafe { GetWindowRect(window, &mut rect) };
        let size = i64::from(rect.right - rect.left) * i64::from(rect.bottom - rect.top);
        if search.best[which].is_none_or(|(_, best)| size > best) {
            search.best[which] = Some((Window(window as isize), size));
        }
        1
    }
    let mut search = Search { pids, best: vec![None; pids.len()] };
    if !pids.is_empty() {
        // SAFETY: the search lives until the call is over, which looks at every window before
        // it comes back.
        unsafe { EnumWindows(Some(look), &raw mut search as LPARAM) };
    }
    search.best.into_iter().map(|best| best.map(|(window, _)| window)).collect()
}

/// Whether Windows draws the window at all: one of another desktop, or one that a program
/// keeps hidden this way, counts as visible and is not seen.
fn cloaked(window: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: the buffer is the one number, and the call is told its size.
    let known = unsafe {
        DwmGetWindowAttribute(window, DWMWA_CLOAKED as u32, (&raw mut cloaked).cast(), size_of::<u32>() as u32)
    };
    /// Windows keeps it on another virtual desktop: it is there, and coming to it is fine.
    const ON_ANOTHER_DESKTOP: u32 = 2;
    known == 0 && cloaked != 0 && cloaked != ON_ANOTHER_DESKTOP
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_without_a_window_has_none() {
        assert_eq!(main_windows(&[std::process::id(), 0]), vec![None, None]);
        assert_eq!(main_windows(&[]), vec![]);
    }

    #[test]
    fn a_window_that_is_not_there_is_harmless() {
        let gone = Window(0x7FFF_FFF0);
        assert!(!gone.exists());
        assert!(gone.area().is_none() && gone.inside().is_none());
        assert!(!gone.place(0, 0));
    }

    #[test]
    fn a_place_on_no_screen_comes_back_to_one() {
        let far = Area { left: 900_000, top: 900_000, right: 900_800, bottom: 900_600 };
        assert!(!far.on_a_screen());
        let near = far.seen();
        assert!(near.on_a_screen());
        assert_eq!((near.width(), near.height()), (800, 600));
        assert_eq!(near.seen(), near, "what can be seen stays where it is");
    }
}
