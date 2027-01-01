//! The backend of the app: the commands the pages call, and what runs by itself while the
//! window is open. This file starts and ends it all; the modules do the work.

mod app;
mod browser;
mod code;
mod commands;
mod day;
mod files;
mod launch;
mod log;
mod login;
mod model;
mod news;
mod pick;
mod play;
mod site;
mod store;
mod update;
mod view;
mod window;
mod words;
mod work;

use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use gmc_desktop::given;
use tauri::{AppHandle, Manager, RunEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    IDOK, MB_ICONWARNING, MB_OK, MB_OKCANCEL, MESSAGEBOX_RESULT, MESSAGEBOX_STYLE, MessageBoxW,
};
use windows::core::HSTRING;

use crate::app::{App, Shared, safely, spawn};
use crate::model::{Model, Pc};
use crate::store::Store;

/// The app as the user sees it named: over the message boxes and next to the clock.
pub(crate) const NAME: &str = "Gersang Multi Client";
const LOG: &str = "log.txt";

/// What the app is started with when Windows starts it: it then stays next to the clock.
const QUIETLY: &str = "--tray";

/// How long the app goes on at its end for what can be cut off without harm.
const ENDS: Duration = Duration::from_secs(10);

/// How long the thread of the windows may take to answer before the app ends without it.
const ANSWERS: Duration = Duration::from_secs(5);

/// The user has started the app once more while it was about to end: it starts anew after that.
pub(crate) static AGAIN: AtomicBool = AtomicBool::new(false);

static HANDLE: OnceLock<AppHandle> = OnceLock::new();

/// Has `work` done on the thread of the windows, soon.
pub(crate) fn on_main_thread(work: impl FnOnce() + Send + 'static) {
    if let Some(handle) = HANDLE.get() {
        let _ = handle.run_on_main_thread(work);
    }
}

/// Whether the thread of the windows still does what is asked of it.
fn windows_answer() -> bool {
    let (tell, told) = channel();
    on_main_thread(move || _ = tell.send(()));
    told.recv_timeout(ANSWERS).is_ok()
}

pub fn run() {
    leave_browser_alone();
    std::panic::set_hook(Box::new(|panic| {
        let place = panic.location().map(|at| format!("{}:{}", at.file(), at.line())).unwrap_or_default();
        let words = panic.payload_as_str().unwrap_or("without a word");
        log::line(&format!("a mistake in the app at {place}: {words}"));
    }));
    if tauri::webview_version().is_err() {
        return ask_for_webview();
    }
    let quietly = std::env::args().any(|argument| argument == QUIETLY);
    let mut app = tauri::Builder::default();
    // Tests run side by side, each in a folder of its own.
    if given("GMC_FOLDER").is_none() || given("GMC_SINGLE").is_some() {
        app = app.plugin(tauri_plugin_single_instance::init(|handle, _, _| window::asked_for(handle)));
    }
    let done = app
        .invoke_handler(tauri::generate_handler![
            commands::snapshot,
            commands::drawn,
            commands::set_pc,
            commands::wipe_logins,
            commands::set_settings,
            commands::set_key,
            commands::choosing_key,
            commands::add_account,
            commands::rename_account,
            commands::set_user,
            commands::set_password,
            commands::remove_account,
            commands::assign,
            commands::login,
            commands::send_otp,
            commands::cancel_otp,
            commands::add_preset,
            commands::use_preset,
            commands::rename_preset,
            commands::remove_preset,
            commands::add_link,
            commands::change_link,
            commands::remove_link,
            commands::ask_version,
            commands::client,
            commands::foot,
            commands::check_files,
            commands::pick_game,
            commands::open_create,
            commands::pick_create,
            commands::set_method,
            commands::delete_create,
            commands::pick_install,
            commands::delete_install,
            commands::leave,
            commands::save_positions,
            commands::restore_positions,
            commands::export_code,
            commands::paste_code,
            commands::read_code,
            commands::apply_code,
            commands::drop_code,
            commands::update_app,
            commands::open_site,
            commands::site_view,
            commands::site_fit,
            commands::site_tab,
            commands::site_back,
            commands::site_reload,
            commands::site_visit,
            commands::site_visit_all,
            commands::site_external,
        ])
        .setup(move |tauri| Ok(start(tauri.handle(), quietly)?))
        .build(tauri::generate_context!());
    match done {
        Ok(app) => app.run(|_, event| match event {
            // The app is not over with its last window: that may only be made anew.
            RunEvent::ExitRequested { code: None, api, .. } => api.prevent_exit(),
            // Nothing of this one is in the way of another any more.
            RunEvent::Exit if AGAIN.load(Ordering::SeqCst) => {
                let _ = std::env::current_exe().and_then(|own| Command::new(own).spawn());
            }
            _ => {}
        }),
        Err(why) => {
            log::line(&format!("the app did not start: {why}"));
            message("앱을 실행할 수 없습니다.\nPC 재시작 후 다시 실행해 주십시오.", MB_OK);
        }
    }
}

/// WebView2 lets the environment say which browser it is and what it is started with. That is
/// for whoever tests an app: any program of the user can set it, and this one has the rights
/// of an administrator.
fn leave_browser_alone() {
    if cfg!(debug_assertions) {
        return;
    }
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().to_ascii_uppercase().starts_with("WEBVIEW2_") {
            // SAFETY: this is the first thing the app does: no other thread reads it now.
            unsafe { std::env::remove_var(&name) };
        }
    }
}

/// Without WebView2 there is no window to say anything in. Windows 11 has it, and Windows 10
/// gets it with its updates, but on a PC that is kept from them it may be missing.
fn ask_for_webview() {
    let words =
        "앱 실행에 필요한 Microsoft Edge WebView2 런타임이 설치되어 있지 않습니다.\n다운로드 페이지를 여시겠습니까?";
    if message(words, MB_OKCANCEL) == IDOK {
        let _ = gmc_desktop::shell::open("https://developer.microsoft.com/microsoft-edge/webview2/consumer/");
    }
}

/// Says something in a box of Windows, for when there is no window of the app.
fn message(words: &str, buttons: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    // SAFETY: the texts end with a zero and outlive the call.
    unsafe { MessageBoxW(None, &HSTRING::from(words), &HSTRING::from(NAME), buttons | MB_ICONWARNING) }
}

/// The folder the app keeps its things in, and its browsers theirs.
fn folder(handle: &AppHandle) -> tauri::Result<PathBuf> {
    match given("GMC_FOLDER") {
        Some(folder) => Ok(folder.into()),
        None => handle.path().app_local_data_dir(),
    }
}

fn start(handle: &AppHandle, quietly: bool) -> tauri::Result<()> {
    let _ = HANDLE.set(handle.clone());
    let mut store = Store::new(folder(handle)?);
    let (mut model, wrong) = match store.load() {
        Ok(read) => read,
        Err(why) => {
            // Going on would be to lose what is kept: nothing is written before it was read.
            let folder = store.folder().display();
            message(
                &format!(
                    "설정 파일을 읽을 수 없어 앱을 실행할 수 없습니다.\n다른 프로그램에서 파일을 사용 중인지 확인 후 다시 실행해 주십시오.\n\n{folder}\n{why}"
                ),
                MB_OK,
            );
            std::process::exit(1);
        }
    };
    if model.pc == Some(Pc::Home) {
        log::begin(store.folder().join(LOG));
    }
    wrong.iter().for_each(|line| log::line(line));
    model.work.starting = true;
    let app = App::new(handle.clone(), model, store);
    handle.manage(app.clone());
    window::make(&app, quietly);
    settle(&app);
    play::begin(&app);
    files::start(&app);
    news::start(&app);
    site::keep(&app);
    update::watch(&app);
    spawn("clean", move || {
        site::clean(&app);
        if app.store(|store| store.left_by_a_guest()) && !app.look(Model::cafe) {
            files::forget_records(&app);
            let _ = app.store(|store| store.guest_is_gone());
        }
    });
    Ok(())
}

/// Has everything outside of the window follow the settings.
pub(crate) fn settle(app: &Shared) {
    window::settle_tray(app);
    site::settle_theme(app);
    play::follow(app);
    let file = app.store(|store| store.folder().join(LOG));
    match app.look(|model| model.pc) {
        Some(Pc::Home) => log::begin(file),
        Some(Pc::Cafe) => log::forget(&file),
        None => {}
    }
    settle_startup(app);
}

/// Has Windows start the app when the user signs in, or not any more.
fn settle_startup(app: &Shared) {
    static KNOWN: std::sync::Mutex<Option<bool>> = std::sync::Mutex::new(None);
    // A test must not leave anything behind on the PC.
    if cfg!(debug_assertions) {
        return;
    }
    let wanted = app.look(|model| model.pc.map(|_| model.settings().start));
    let Some(wanted) = wanted else { return };
    if *app::held(&KNOWN) == Some(wanted) {
        return;
    }
    let app = app.clone();
    spawn("startup", move || {
        let mut known = app::held(&KNOWN);
        let done = if wanted {
            std::env::current_exe().and_then(|own| {
                let rights = gmc_desktop::rights::elevated();
                let beside = own.parent().ok_or(std::io::ErrorKind::NotFound)?;
                gmc_desktop::startup::on(NAME, &own, QUIETLY, rights, beside)
            })
        } else {
            gmc_desktop::startup::off(NAME)
        };
        match done {
            Ok(()) => *known = Some(wanted),
            Err(why) => {
                log::line(&format!("the start with Windows could not be set: {why}"));
                // The switch says what is so.
                app.change(|model| model.settings.start = !wanted);
                *known = Some(!wanted);
            }
        }
    });
}

/// Ends the app, once what cannot be interrupted is done.
pub(crate) fn end(app: &Shared) {
    if app.change(|model| std::mem::replace(&mut model.closing, true)) {
        return;
    }
    launch::cancel_all(app);
    if !app.look(Model::deletes) {
        files::stop(app);
    }
    let waits = |app: &App| app.look(|model| model.before_closing().is_some());
    window::leave(app);
    if waits(app) {
        window::bring_back(&app.handle);
    }
    let app = app.clone();
    spawn("end", move || {
        let begun = Instant::now();
        let soon = || begun.elapsed() < ENDS;
        // The client that was started last may still be about to read where it is. Where the app
        // starts anew, that one sees to it.
        while safely(|| launch::give_back(&app, true)) == Some(false) && soon() && !AGAIN.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(50));
        }
        while files::at_work(&app) && (waits(&app) || soon()) {
            std::thread::sleep(Duration::from_millis(50));
        }
        // It waits for good where Edge has not come. All that is left would wait for it then.
        if !windows_answer() {
            std::process::exit(1);
        }
        if app.look(Model::cafe) {
            safely(|| {
                site::wipe(&app);
                files::forget_records(&app);
                if let Err(why) = app.store(|store| store.guest_is_gone()) {
                    log::line(&format!("the mark of a guest was not taken away: {why}"));
                }
            });
        }
        // An installer starts the app itself once it is done.
        if update::finish(&app) {
            AGAIN.store(false, Ordering::SeqCst);
        }
        app.handle.exit(0);
    });
}
