//! The main window, and the icon next to the clock.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::window::Monitor;
use tauri::{AppHandle, LogicalSize, Manager, PhysicalPosition, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_PROCESS_FAILED_KIND, COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED, ICoreWebView2_11, ICoreWebView2Controller,
    ICoreWebView2Controller3,
};
use webview2_com::{
    ContextMenuRequestedEventHandler, ProcessFailedEventHandler, RasterizationScaleChangedEventHandler,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GUITHREADINFO, GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, MB_OK, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SetWindowPos,
};
use windows::core::{BOOL, Interface};

use crate::app::{App, Shared, held, safely, spawn};
use crate::site;

pub const MAIN: &str = "main";
/// The size the page is laid out for, in logical pixels.
const SIZE: (f64, f64) = (1400.0, 800.0);
/// What is left free on every side where the window is made smaller for its screen.
const MARGIN: f64 = 8.0;
/// How long the window waits for its page before it shows without it.
const SHOWN_AT_LATEST: Duration = Duration::from_millis(2500);
/// How long it has to have stood still before it is fitted to the screen it is on.
const AT_REST: Duration = Duration::from_millis(250);

/// How long Edge may take to be there in a new window.
const THERE_AT_LATEST: Duration = Duration::from_secs(60);

/// How often within `LATELY` a page may stop and be put right without the user being asked.
const MOST: usize = 5;
const LATELY: Duration = Duration::from_secs(60);
/// What the user is told where that does not help.
const SHOWS_NOTHING: &str = "앱 화면을 표시할 수 없어 앱을 종료합니다.\nPC 재시작 후 다시 실행해 주십시오.";

/// What the menu of a field for texts has in it. The rest of what Edge puts there is for browsing.
const OFFERS: [&str; 6] = ["undo", "redo", "cut", "copy", "paste", "selectAll"];

static SHOWN: AtomicBool = AtomicBool::new(false);
static DRAWN: AtomicBool = AtomicBool::new(false);
static MOVES: AtomicU64 = AtomicU64::new(0);
static FITTED: Mutex<(f64, f64)> = Mutex::new((1.0, 1.0));

/// How large the window is, and how large the page is drawn in it, on a screen with room for
/// `work` in logical pixels. `texts` is by how much Windows draws all there is in a window
/// larger for the user: the window grows with that as far as there is room for it. Where even
/// the size it is laid out for does not fit, it is made smaller as a whole.
fn fit(work: (f64, f64), texts: f64) -> (f64, f64) {
    let size = if work.0 >= SIZE.0 * texts && work.1 >= SIZE.1 * texts {
        texts
    } else {
        let room = |work: f64, size: f64| (work - 2.0 * MARGIN) / size;
        room(work.0, SIZE.0).min(room(work.1, SIZE.1)).clamp(0.5, texts)
    };
    (size, size / texts)
}

/// Makes the window, hidden. It shows when its page has something on it. `quietly` is for a
/// start with Windows: then it stays away until it is asked for.
pub fn make(app: &Shared, quietly: bool) {
    let in_time = in_time(app);
    let made = put_up(app, false);
    drop(in_time);
    let Some(window) = made else {
        crate::message(SHOWS_NOTHING, MB_OK);
        std::process::exit(1);
    };
    let _ = window.center();
    if quietly && app.look(|model| model.settings().tray) {
        SHOWN.store(true, Ordering::SeqCst);
    } else {
        let handle = app.handle.clone();
        spawn("show", move || {
            std::thread::sleep(SHOWN_AT_LATEST);
            drawn(&handle);
        });
    }
}

/// Makes the window in the place of the one there was. Edge may end while it is being made: then
/// it is tried again.
fn put_up(app: &Shared, at_once: bool) -> Option<WebviewWindow> {
    (0..3).find_map(|_| {
        take_down(app, MAIN);
        build(app, at_once)
            .inspect_err(|why| {
                crate::log::line(&format!("the window was not made: {why}"));
                std::thread::sleep(Duration::from_secs(1));
            })
            .ok()
    })
}

/// Has the app give up where Edge is not there in time, unless what this gives is dropped before
/// that. Something may keep it from starting. Then it never answers, and the thread of the
/// windows waits for good.
#[must_use]
pub fn in_time(app: &Shared) -> Sender<()> {
    let given = gmc_desktop::given("GMC_THERE").and_then(|given| given.parse().ok());
    let most = given.map_or(THERE_AT_LATEST, Duration::from_secs);
    let (done, over) = channel();
    let app = app.clone();
    spawn("in time", move || {
        if over.recv_timeout(most) == Err(RecvTimeoutError::Timeout) {
            crate::log::line("Edge is not there in time");
            give_up(&app);
        }
    });
    done
}

/// The window itself. It is not to be seen yet, unless `at_once`: then it is there without
/// anybody being taken away from what they are at.
fn build(app: &Shared, at_once: bool) -> tauri::Result<WebviewWindow> {
    let config = app.handle.config().app.windows.first().expect("the window is in tauri.conf.json").clone();
    let window = WebviewWindowBuilder::from_config(&app.handle, &config)?
        .data_directory(app.store(|store| store.folder().to_owned()))
        .additional_browser_args(crate::browser::STARTED_WITH)
        .browser_accelerator_keys(false)
        .visible(at_once)
        .focused(!at_once)
        .build()?;
    let (own, other) = (app.clone(), app.clone());
    look_after(app, &window, move || settle_at_rest(&own), move || revive(&other));
    *held(&FITTED) = (1.0, 1.0);
    fit_to_screen(&window);
    let own = app.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            closed(&own);
        }
        WindowEvent::Moved(_) | WindowEvent::ScaleFactorChanged { .. } => settle_at_rest(&own),
        _ => {}
    });
    Ok(window)
}

fn fit_to_screen(window: &WebviewWindow) {
    let Ok(Some(screen)) = window.current_monitor() else { return };
    let (scale, room) = (screen.scale_factor(), screen.work_area().size);
    let now = fit((f64::from(room.width) / scale, f64::from(room.height) / scale), texts(window, scale));
    let before = std::mem::replace(&mut *held(&FITTED), now);
    let differs = |one: f64, other: f64| (one - other).abs() >= 0.001;
    if differs(before.0, now.0) {
        let _ = window.set_size(LogicalSize::new(SIZE.0 * now.0, SIZE.1 * now.0));
        keep_on(&screen, window);
    }
    if differs(before.1, now.1) {
        let _ = window.set_zoom(now.1);
    }
}

/// Makes a window that was just made as much larger than `size` as Windows draws what is in it, as
/// far as there is room on the screen.
pub fn grow(window: &WebviewWindow, size: (f64, f64)) {
    let Ok(Some(screen)) = window.current_monitor() else { return };
    let (scale, room) = (screen.scale_factor(), screen.work_area().size);
    let most = |length: f64, room: u32| (f64::from(room) / scale - 6.0 * MARGIN).max(length);
    let texts = texts(window, scale);
    if texts > 1.0 {
        let grown = LogicalSize::new(
            (size.0 * texts).min(most(size.0, room.width)),
            (size.1 * texts).min(most(size.1, room.height)),
        );
        let _ = window.set_size(grown);
        let _ = window.center();
    }
}

/// Moves a window that has grown back to where all of it is on the screen.
fn keep_on(screen: &Monitor, window: &WebviewWindow) {
    let (Ok(place), Ok(size)) = (window.outer_position(), window.outer_size()) else { return };
    let area = screen.work_area();
    let inside = |at: i32, length: u32, from: i32, room: u32| at.min(from + room as i32 - length as i32).max(from);
    let wanted = PhysicalPosition::new(
        inside(place.x, size.width, area.position.x, area.size.width),
        inside(place.y, size.height, area.position.y, area.size.height),
    );
    if wanted != place {
        let _ = window.set_position(wanted);
    }
}

/// By how much Windows draws what is in the window larger than its screen alone would have it:
/// the size of texts is a setting of its own.
fn texts(window: &WebviewWindow, scale: f64) -> f64 {
    let (tell, told) = channel();
    let _ = window.with_webview(move |platform| {
        let mut drawn = 0.0;
        // SAFETY: this runs on the thread of the windows.
        let read = unsafe {
            platform.controller().cast::<ICoreWebView2Controller3>().and_then(|own| own.RasterizationScale(&mut drawn))
        };
        let _ = tell.send(read.map(|()| drawn));
    });
    match told.recv_timeout(Duration::from_secs(2)) {
        Ok(Ok(drawn)) if drawn > scale * 1.01 => drawn / scale,
        _ => 1.0,
    }
}

/// Sees to the page of a window of the app. One that has stopped is loaded again. `resized` is
/// called when Windows draws it larger or smaller than before, and `ended` when Edge itself has
/// stopped, and all that it showed with it.
pub fn look_after(
    app: &Shared,
    window: &WebviewWindow,
    resized: impl Fn() + Send + 'static,
    ended: impl Fn() + Send + 'static,
) {
    let app = app.clone();
    let scale = window.scale_factor().unwrap_or(1.0);
    let _ = window.with_webview(move |platform| {
        // SAFETY: this runs on the thread of the windows.
        if let Err(why) = unsafe { watch(&app, &platform.controller(), scale, resized, ended) } {
            crate::log::line(&format!("nobody looks after a window: {why}"));
        }
    });
}

unsafe fn watch(
    app: &Shared,
    controller: &ICoreWebView2Controller,
    scale: f64,
    resized: impl Fn() + 'static,
    ended: impl Fn() + 'static,
) -> windows::core::Result<()> {
    let (app, mut token) = (app.clone(), 0);
    unsafe {
        let failed = ProcessFailedEventHandler::create(Box::new(move |core, args| {
            let (Some(core), Some(args)) = (core, args) else { return Ok(()) };
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            args.ProcessFailedKind(&mut kind)?;
            match kind {
                COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED => ended(),
                COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED => {
                    crate::log::line("a page of the app has stopped");
                    if goes_on(&app) {
                        core.Reload()?;
                    }
                }
                // Edge starts its other parts again by itself.
                _ => {}
            }
            Ok(())
        }));
        let core = controller.CoreWebView2()?;
        core.add_ProcessFailed(&failed, &mut token)?;
        let menu = ContextMenuRequestedEventHandler::create(Box::new(|_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut field = BOOL::default();
            args.ContextMenuTarget()?.IsEditable(&mut field)?;
            if !field.as_bool() {
                return args.SetHandled(true);
            }
            let (items, mut count) = (args.MenuItems()?, 0);
            items.Count(&mut count)?;
            for at in (0..count).rev() {
                let item = items.GetValueAtIndex(at)?;
                if !OFFERS.contains(&crate::browser::text(|name| item.Name(name))?.as_str()) {
                    items.RemoveValueAtIndex(at)?;
                }
            }
            Ok(())
        }));
        core.cast::<ICoreWebView2_11>()?.add_ContextMenuRequested(&menu, &mut token)?;
        let controller = controller.cast::<ICoreWebView2Controller3>()?;
        if let Some(texts) = gmc_desktop::given("GMC_TEXT").and_then(|texts| texts.parse::<f64>().ok()) {
            controller.SetShouldDetectMonitorScaleChanges(false)?;
            controller.SetRasterizationScale(scale * texts)?;
        }
        let changed = RasterizationScaleChangedEventHandler::create(Box::new(move |_, _| {
            resized();
            Ok(())
        }));
        controller.add_RasterizationScaleChanged(&changed, &mut token)
    }
}

/// Whether a page that has stopped is to be put right by itself. One that does so again and
/// again never will be, and the app ends.
fn goes_on(app: &Shared) -> bool {
    static STOPS: Mutex<Vec<Instant>> = Mutex::new(Vec::new());
    let mut stops = held(&STOPS);
    stops.retain(|at| at.elapsed() < LATELY);
    stops.push(Instant::now());
    if stops.len() == MOST + 1 {
        give_up(app);
    }
    stops.len() <= MOST
}

fn give_up(app: &Shared) {
    static SAID: AtomicBool = AtomicBool::new(false);
    if app.look(|model| model.closing) || SAID.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    spawn("give up", move || {
        crate::message(SHOWS_NOTHING, MB_OK);
        crate::end(&app);
    });
}

/// Makes the window anew after Edge has ended under it: it shows nothing any more, and has no
/// buttons to close it with. What the app is at goes on meanwhile.
fn revive(app: &Shared) {
    static ENDED: AtomicU64 = AtomicU64::new(0);
    if app.look(|model| model.closing) {
        return;
    }
    crate::log::line("Edge has ended under the windows of the app");
    if ENDED.fetch_add(1, Ordering::SeqCst) > 0 {
        return;
    }
    let app = app.clone();
    spawn("revive", move || {
        loop {
            let ended = ENDED.load(Ordering::SeqCst);
            let gives_up = goes_on(&app) && safely(|| anew(&app)) != Some(true);
            if gives_up {
                give_up(&app);
            }
            // It may have ended once more under the window that was being made.
            if gives_up || ENDED.compare_exchange(ended, 0, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
                break;
            }
        }
    });
}

/// Whether the user is at this window. Tauri says that it is not as soon as what is typed goes to
/// the page in it, which is nearly always.
pub fn is_in_front(window: &WebviewWindow) -> bool {
    let Ok(own) = window.hwnd() else { return false };
    // SAFETY: Windows takes a window from any thread, and knows how much there is to be filled in.
    unsafe {
        let front = GetForegroundWindow();
        if !front.is_invalid() {
            return front == own;
        }
        // None is, as while the PC is locked. This is the one that will be after that.
        let mut thread = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        GetGUIThreadInfo(GetWindowThreadProcessId(own, None), &mut thread).is_ok() && thread.hwndActive == own
    }
}

/// Whether there is a window again, as the one before was.
fn anew(app: &Shared) -> bool {
    let _in_time = in_time(app);
    let Some(old) = app.handle.get_webview_window(MAIN) else { return false };
    let place = old.outer_position();
    let [seen, small] = [old.is_visible(), old.is_minimized()].map(|is| is.unwrap_or_default());
    let in_front = is_in_front(&old);
    let was_at = site::let_go(app);
    DRAWN.store(false, Ordering::SeqCst);
    let Some(window) = put_up(app, seen && !in_front) else { return false };
    if let Ok(place) = place {
        let _ = window.set_position(place);
    }
    if in_front {
        let until = Instant::now() + SHOWN_AT_LATEST;
        while !DRAWN.load(Ordering::SeqCst) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        bring_back(&app.handle);
    } else if seen {
        if small {
            let _ = window.minimize();
        }
        if let Ok(own) = window.hwnd() {
            let as_it_is = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
            // SAFETY: Windows takes these from any thread, and says so of a window that is gone.
            let _ = unsafe { SetWindowPos(own, Some(GetForegroundWindow()), 0, 0, 0, 0, as_it_is) };
        }
    }
    if let Some(id) = was_at {
        site::open_at(app, id);
    }
    true
}

/// Takes a window down and waits until it is gone: only then another can have its name.
pub fn take_down(app: &App, label: &str) {
    let Some(window) = app.handle.get_webview_window(label) else { return };
    let _ = window.destroy();
    let until = Instant::now() + Duration::from_secs(5);
    while app.handle.get_webview_window(label).is_some() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Puts every window out of sight: the app is about to end.
pub fn leave(app: &App) {
    for window in app.handle.webview_windows().values() {
        let _ = window.hide();
    }
}

/// Fits the window to its screen once it is left where it is: it may have come to another.
fn settle_at_rest(app: &Shared) {
    if MOVES.fetch_add(1, Ordering::SeqCst) > 0 {
        return;
    }
    let handle = app.handle.clone();
    spawn("fit", move || {
        let mut seen = 0;
        loop {
            std::thread::sleep(AT_REST);
            let moves = MOVES.load(Ordering::SeqCst);
            // Nothing has moved it since the last look, and nothing does in this very moment.
            if moves == seen && MOVES.compare_exchange(moves, 0, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
                break;
            }
            seen = moves;
        }
        if let Some(window) = handle.get_webview_window(MAIN) {
            fit_to_screen(&window);
        }
    });
}

/// The page has something on it: the window shows, if it has not yet.
pub fn drawn(handle: &AppHandle) {
    DRAWN.store(true, Ordering::SeqCst);
    if !SHOWN.load(Ordering::SeqCst) {
        bring_back(handle);
    }
}

/// The user wants to see the app: by its icon next to the clock, or by starting it once more. One
/// that is about to end does so, and starts anew.
pub fn asked_for(handle: &AppHandle) {
    let Some(app) = handle.try_state::<Shared>() else { return };
    let (closing, waits) = app.look(|model| (model.closing, model.before_closing().is_some()));
    if closing {
        crate::AGAIN.store(true, Ordering::SeqCst);
    }
    if !closing || waits {
        bring_back(handle);
    }
}

/// Shows the window, in front.
pub fn bring_back(handle: &AppHandle) {
    if let Some(window) = handle.get_webview_window(MAIN) {
        SHOWN.store(true, Ordering::SeqCst);
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// The window was told to close: it goes next to the clock, or the app ends.
fn closed(app: &Shared) {
    if app.look(|model| model.settings().tray) && app.handle.tray_by_id(MAIN).is_some() {
        if let Some(window) = app.handle.get_webview_window(MAIN) {
            let _ = window.hide();
        }
    } else {
        crate::end(app);
    }
}

/// Has the icon next to the clock while the app may stay there. It is made once: Tauri keeps
/// what a menu does for good, and one that is made again would do everything twice.
pub fn settle_tray(app: &Shared) {
    let wanted = app.look(|model| model.pc.is_some() && model.settings().tray);
    if let Some(tray) = app.handle.tray_by_id(MAIN) {
        let _ = tray.set_visible(wanted);
        return;
    }
    if !wanted {
        return;
    }
    if let Err(why) = make_tray(app) {
        crate::log::line(&format!("no icon next to the clock: {why}"));
    }
}

fn make_tray(app: &Shared) -> tauri::Result<()> {
    let handle = &app.handle;
    let open = MenuItem::with_id(handle, "open", "열기", true, None::<&str>)?;
    let quit = MenuItem::with_id(handle, "quit", "종료", true, None::<&str>)?;
    let own = app.clone();
    let mut tray = TrayIconBuilder::with_id(MAIN)
        .tooltip(crate::NAME)
        .menu(&Menu::with_items(handle, &[&open, &quit])?)
        .show_menu_on_left_click(false)
        .on_menu_event(move |handle, event| match event.id().as_ref() {
            "open" => asked_for(handle),
            "quit" => crate::end(&own),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                asked_for(tray.app_handle());
            }
        });
    if let Some(icon) = handle.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(handle)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_fits_its_screen_as_a_whole() {
        // 1920 × 1080 at 100 %, and at 150 % with its taskbar.
        assert_eq!(fit((1920.0, 1032.0), 1.0), (1.0, 1.0));
        let (size, zoom) = fit((1280.0, 672.0), 1.0);
        assert!((size - 656.0 / 800.0).abs() < 1e-9 && size == zoom);
        assert!(SIZE.0 * size <= 1280.0 - 2.0 * MARGIN);
        assert_eq!(fit((1366.0, 720.0), 1.0).0, 704.0 / 800.0);
        assert_eq!(fit((10.0, 10.0), 1.0), (0.5, 0.5));
    }

    #[test]
    fn the_window_grows_with_the_texts_of_windows() {
        // There is room for all of it on a large screen, and for some of it on another.
        assert_eq!(fit((2560.0, 1392.0), 1.5), (1.5, 1.0));
        let (size, zoom) = fit((1920.0, 1032.0), 2.25);
        assert_eq!(size, 1016.0 / 800.0);
        assert!(SIZE.0 * size <= 1920.0 - 2.0 * MARGIN);
        // The page has the room it is laid out for all the same.
        for (work, texts) in [((2560.0, 1392.0), 1.5), ((1920.0, 1032.0), 2.25), ((1280.0, 672.0), 1.5)] {
            let (size, zoom) = fit(work, texts);
            assert!((SIZE.0 * size / (texts * zoom) - SIZE.0).abs() < 1e-9);
        }
        assert!((zoom - size / 2.25).abs() < 1e-9);
    }
}
