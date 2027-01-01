//! What the pages can ask for: one function for each command of `src/tauri.ts`, with the same
//! name. None of them runs on the thread of the windows, and what takes long goes to a thread
//! of its own: a page is told how things stand by the next snapshot, not by an answer.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use gmc_desktop::{clipboard, secret};
use gmc_engine::Until;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, command};
use zeroize::Zeroizing;

use crate::app::{App, Shared, held, of, spawn};
use crate::code::{Code, MOST_DAYS, Problem, Review};
use crate::day::Day;
use crate::login::Note;
use crate::model::{Account, Login, Model, Pc, Settings, Slot, Theme};
use crate::site::{At, SiteView};
use crate::view::{ClientAct, FootAct, Snapshot};
use crate::{files, launch, pick, play, site, store, update, window};

// --- The window and the settings ----------------------------------------------------------

#[command(async)]
pub fn snapshot(handle: AppHandle) -> Snapshot {
    of(&handle).snapshot()
}

#[command(async)]
pub fn drawn(handle: AppHandle) {
    window::drawn(&handle);
}

#[command(async)]
pub fn set_pc(handle: AppHandle, pc: Pc) {
    let app = of(&handle);
    let before = app.look(|model| model.pc);
    if before == Some(pc) {
        return;
    }
    if pc == Pc::Home
        && let Err(why) = app.store(|store| store.no_guest())
    {
        crate::log::line(&format!("the mark of a guest was not taken away: {why}"));
    }
    app.change(|model| model.pc = Some(pc));
    if before.is_some() {
        // The browsers of a guest write nothing, and those of the user do: they are made anew.
        forget_logins(&app, pc == Pc::Cafe);
    }
    crate::settle(&app);
}

#[command(async)]
pub fn wipe_logins(handle: AppHandle) {
    forget_logins(&of(&handle), true);
}

/// Logs every account out, and lets go of the passwords where `passwords` says so.
fn forget_logins(app: &Shared, passwords: bool) {
    launch::cancel_all(app);
    let gone: Vec<(u32, [u8; 16])> = app.change(|model| {
        if passwords {
            model.forget_logins();
        }
        let anew = |account: &mut Account| {
            account.login = Login::Out;
            (account.id, std::mem::replace(&mut account.profile, store::profile()))
        };
        model.accounts.iter_mut().map(anew).collect()
    });
    for (id, profile) in gone {
        site::forget(app, id, profile);
    }
}

/// What the page wants changed. What is left out stays.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Change {
    theme: Option<Theme>,
    start: Option<bool>,
    tray: Option<bool>,
    notify: Option<bool>,
    download: Option<bool>,
    lock: Option<bool>,
    targets: Option<[bool; 3]>,
    #[serde(rename = "move")]
    place: Option<bool>,
}

impl Change {
    fn put(self, settings: &mut Settings) {
        fn set<T>(own: &mut T, new: Option<T>) {
            if let Some(new) = new {
                *own = new;
            }
        }
        set(&mut settings.theme, self.theme);
        set(&mut settings.start, self.start);
        set(&mut settings.tray, self.tray);
        set(&mut settings.notify, self.notify);
        set(&mut settings.download, self.download);
        set(&mut settings.lock, self.lock);
        set(&mut settings.targets, self.targets);
        set(&mut settings.place, self.place);
    }
}

#[command(async)]
pub fn set_settings(handle: AppHandle, change: Change) {
    let app = of(&handle);
    app.change(|model| change.put(&mut model.settings));
    crate::settle(&app);
}

#[command(async)]
pub fn set_key(handle: AppHandle, index: usize, combo: String) -> Result<(), String> {
    let app = of(&handle);
    if index >= 6 {
        return Err("사용할 수 없는 키".into());
    }
    if let Some(why) = play::refused(&app, index, &combo) {
        return Err(why.into());
    }
    app.change(|model| model.settings.keys[index] = combo);
    play::follow(&app);
    Ok(())
}

#[command(async)]
pub fn choosing_key(handle: AppHandle, on: bool) {
    play::choosing(&of(&handle), on);
}

// --- Accounts, presets and links ------------------------------------------------------------

#[derive(Deserialize)]
pub struct NewAccount {
    name: String,
    user: String,
    password: Zeroizing<String>,
}

/// A password as it is kept: sealed by Windows for this user of this PC. `None` for none.
fn sealed(password: &str) -> Option<Vec<u8>> {
    if password.is_empty() {
        return None;
    }
    secret::seal(password.as_bytes())
        .inspect_err(|why| crate::log::line(&format!("a password could not be sealed: {why}")))
        .ok()
}

#[command(async)]
pub fn add_account(handle: AppHandle, account: NewAccount, slot: Option<Slot>) -> Result<u32, String> {
    let password = sealed(&account.password);
    of(&handle)
        .change(|model| {
            let id = model.add_account(&account.name, &account.user, store::profile(), slot)?;
            model.account_mut(id)?.password = password;
            Some(id)
        })
        .ok_or_else(|| "계정 등록 실패".into())
}

#[command(async)]
pub fn rename_account(handle: AppHandle, id: u32, name: String) {
    of(&handle).change(|model| model.rename_account(id, &name));
}

#[command(async)]
pub fn set_user(handle: AppHandle, id: u32, user: String) {
    let app = of(&handle);
    let gone = app.change(|model| {
        let account = model.set_user(id, &user).then(|| model.account_mut(id)).flatten()?;
        // The browser is logged in with the ID before.
        Some(std::mem::replace(&mut account.profile, store::profile()))
    });
    if let Some(profile) = gone {
        site::forget(&app, id, profile);
    }
}

#[command(async)]
pub fn set_password(handle: AppHandle, id: u32, password: Zeroizing<String>) {
    let password = sealed(&password);
    of(&handle).change(|model| model.set_password(id, password));
}

#[command(async)]
pub fn remove_account(handle: AppHandle, id: u32) {
    let app = of(&handle);
    if let Some(account) = app.change(|model| model.remove_account(id)) {
        site::forget(&app, id, account.profile);
    }
}

#[command(async)]
pub fn assign(handle: AppHandle, slot: Option<Slot>, id: Option<u32>) {
    of(&handle).change(|model| model.assign(slot, id));
}

#[command(async)]
pub fn login(handle: AppHandle, id: u32) {
    log_in(&of(&handle), id);
}

/// Logs an account in: with what is kept of it, or by the user in its browser.
fn log_in(app: &Shared, id: u32) {
    let Some(known) = app.look(|model| model.account(id).map(Account::may_be_logged_in)) else { return };
    let app = app.clone();
    spawn("login", move || {
        if known {
            site::log_in(&app, id);
        } else {
            site::open_login(&app, id);
        }
    });
}

#[command(async)]
pub fn send_otp(handle: AppHandle, id: u32, code: Zeroizing<String>) {
    site::note(&of(&handle), id, Note::Otp(code.to_string()));
}

#[command(async)]
pub fn cancel_otp(handle: AppHandle, id: u32) {
    let app = of(&handle);
    match app.look(|model| model.slot_of(id).filter(|slot| model.clients[*slot].starts())) {
        Some(slot) => launch::cancel(&app, slot),
        None => site::note(&app, id, Note::Stop),
    }
}

#[command(async)]
pub fn add_preset(handle: AppHandle) -> Result<u32, String> {
    of(&handle).change(Model::add_preset).ok_or_else(|| "프리셋 추가 실패".into())
}

#[command(async)]
pub fn use_preset(handle: AppHandle, id: u32) {
    of(&handle).change(|model| model.use_preset(id));
}

#[command(async)]
pub fn rename_preset(handle: AppHandle, id: u32, name: String) {
    of(&handle).change(|model| model.rename_preset(id, &name));
}

#[command(async)]
pub fn remove_preset(handle: AppHandle, id: u32) {
    of(&handle).change(|model| model.remove_preset(id));
}

#[command(async)]
pub fn add_link(handle: AppHandle, name: String, url: String) -> Result<u32, String> {
    of(&handle).change(|model| model.add_link(&name, &url)).ok_or_else(|| "링크 추가 실패".into())
}

#[derive(Deserialize)]
pub struct LinkChange {
    name: Option<String>,
    url: Option<String>,
}

#[command(async)]
pub fn change_link(handle: AppHandle, id: u32, change: LinkChange) {
    of(&handle).change(|model| model.change_link(id, change.name.as_deref(), change.url.as_deref()));
}

#[command(async)]
pub fn remove_link(handle: AppHandle, id: u32) {
    of(&handle).change(|model| model.remove_link(id));
}

// --- The clients ----------------------------------------------------------------------------

#[command(async)]
pub fn ask_version(handle: AppHandle) {
    let app = of(&handle);
    spawn("ask", move || files::ask(&app));
}

/// The button of a client. It is held against what it says at this moment: what the user has
/// pressed may have become something else on the way.
#[command(async)]
pub fn client(handle: AppHandle, slot: Slot, does: ClientAct) {
    let app = of(&handle);
    let snapshot = app.snapshot();
    let Some(offered) = snapshot.clients.get(slot).map(|client| &client.action) else { return };
    if offered.does != does || offered.off.is_some() {
        return;
    }
    match does {
        ClientAct::Run => launch::run(&app, &[slot]),
        ClientAct::CancelRun => launch::cancel(&app, slot),
        ClientAct::Show => play::show(&app, slot),
        ClientAct::Sign => {
            if let Some(id) = app.look(|model| model.clients[slot].account) {
                log_in(&app, id);
            }
        }
        ClientAct::Create => spawn("folder", move || files::open_create(&app, slot)),
        ClientAct::Folder => ask_for_folder(&app, "게임 폴더 선택", files::pick_game),
        ClientAct::InstallStop => files::stop_install(&app),
        ClientAct::Starter => launch::get_starter(),
        // Another page is opened for it, which is up to the page.
        ClientAct::Account => {}
    }
}

/// The button of the band under the clients, or under the screen that is open.
#[command(async)]
pub fn foot(handle: AppHandle, does: FootAct) {
    let app = of(&handle);
    let snapshot = app.snapshot();
    let screen = snapshot.create.as_ref().map(|create| &create.foot);
    let screen = screen.or(snapshot.install.as_ref().map(|install| &install.foot));
    let offered = |foot: &crate::view::Foot| foot.action.does == does && foot.action.off.is_none();
    // Another page may be open over the screen, with the band of the clients on it.
    if !screen.is_some_and(offered) && !offered(&snapshot.foot) {
        return;
    }
    match does {
        FootAct::RunAll => launch::run(&app, &app.look(launch::all)),
        FootAct::StopAll => launch::cancel_all(&app),
        FootAct::Patch => files::patch(&app, Until::Applied),
        FootAct::PatchPause | FootAct::ScanCancel => files::stop(&app),
        FootAct::CreateCancel => files::stop_making(&app),
        FootAct::Recover => files::recover(&app),
        FootAct::Check => files::check_unsure(&app),
        FootAct::InstallOpen => spawn("folder", move || files::open_install(&app)),
        FootAct::InstallPause => files::pause_install(&app),
        FootAct::Create => files::create(&app),
        FootAct::Install => files::install(&app),
        // Another page is opened for it, which is up to the page.
        FootAct::AddAccount | FootAct::None => {}
    }
}

#[command(async)]
pub fn check_files(handle: AppHandle) {
    files::check(&of(&handle));
}

/// There while a dialog for picking a folder is open.
struct Asking;

impl Asking {
    /// `None` where one is open already, as for the second of two quick clicks.
    fn begin() -> Option<Asking> {
        (!ASKING.swap(true, Ordering::SeqCst)).then_some(Asking)
    }
}

impl Drop for Asking {
    fn drop(&mut self) {
        ASKING.store(false, Ordering::SeqCst);
    }
}

static ASKING: AtomicBool = AtomicBool::new(false);

/// Lets the user pick a folder, and hands it on.
fn ask_for_folder(app: &Shared, title: &'static str, then: impl FnOnce(&Shared, &Path) + Send + 'static) {
    let Some(asking) = Asking::begin() else { return };
    let app = app.clone();
    spawn("pick", move || {
        let _asking = asking;
        let owner = app.handle.get_webview_window(window::MAIN).and_then(|window| window.hwnd().ok());
        if let Some(folder) = pick::folder(owner, title, start_folder(&app).as_deref()) {
            then(&app, &folder);
        }
    });
}

/// The folder a dialog begins in: the one around what is there now.
fn start_folder(app: &App) -> Option<PathBuf> {
    let path = app.look(|model| {
        let screen = model.create.as_ref().map(|create| create.path.clone());
        let screen = screen.or_else(|| model.install.as_ref().map(|install| install.path.clone()));
        screen.or_else(|| model.clients[0].folder.path().map(String::from))
    })?;
    Path::new(&path).ancestors().skip(1).find(|folder| folder.is_dir()).map(Path::to_path_buf)
}

#[command(async)]
pub fn pick_game(handle: AppHandle) {
    let app = of(&handle);
    if app.look(|model| model.game_lock().is_none()) {
        ask_for_folder(&app, "게임 폴더 선택", files::pick_game);
    }
}

#[command(async)]
pub fn open_create(handle: AppHandle, slot: Slot) {
    files::open_create(&of(&handle), slot);
}

#[command(async)]
pub fn pick_create(handle: AppHandle) {
    ask_for_folder(&of(&handle), "클라 폴더 선택", files::pick_create);
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Method {
    Link,
    Copy,
}

#[command(async)]
pub fn set_method(handle: AppHandle, method: Method) {
    files::set_method(&of(&handle), matches!(method, Method::Copy));
}

#[command(async)]
pub fn delete_create(handle: AppHandle) {
    files::delete(&of(&handle));
}

#[command(async)]
pub fn pick_install(handle: AppHandle) {
    ask_for_folder(&of(&handle), "게임 설치 폴더 선택", files::pick_install);
}

#[command(async)]
pub fn delete_install(handle: AppHandle) {
    files::delete(&of(&handle));
}

#[command(async)]
pub fn leave(handle: AppHandle) {
    files::leave(&of(&handle));
}

#[command(async)]
pub fn save_positions(handle: AppHandle) {
    play::save_positions(&of(&handle));
}

#[command(async)]
pub fn restore_positions(handle: AppHandle) {
    play::restore_positions(&of(&handle));
}

// --- The settings code ----------------------------------------------------------------------

#[command(async)]
pub fn export_code(handle: AppHandle, pass: Zeroizing<String>, days: Option<u32>) -> Result<(), String> {
    let app = of(&handle);
    let failed = || "설정 코드 생성 실패".to_string();
    // On a PC of a PC방 the settings are not the user's to take along.
    if app.look(Model::cafe) || pass.chars().count() < 8 || days.is_some_and(|days| !(1..=MOST_DAYS).contains(&days)) {
        return Err(failed());
    }
    let code = Code::of(&app.look(Model::clone), Day::today(), days);
    let line = Zeroizing::new(code.seal(&pass).ok_or_else(failed)?);
    clipboard::put_once(&line).map_err(|why| {
        crate::log::line(&format!("the settings code was not put on the clipboard: {why}"));
        "클립보드 복사 실패".to_string()
    })
}

#[command(async)]
pub fn paste_code() -> String {
    clipboard::text()
}

/// What is wrong with a settings code, and which field that is about.
#[derive(Serialize)]
pub struct CodeError {
    field: &'static str,
    text: &'static str,
}

#[command(async)]
pub fn read_code(handle: AppHandle, code: String, pass: Zeroizing<String>) -> Result<Review, CodeError> {
    let read = Code::open(&code, &pass, Day::today()).map_err(|problem| {
        let (field, text) = match problem {
            Problem::NoCode => ("code", "설정 코드 아님"),
            Problem::Newer => ("code", "지원하지 않는 코드 버전"),
            Problem::WrongWords => ("pass", "암호 불일치"),
            Problem::Over => ("code", "유효 기간 만료"),
        };
        CodeError { field, text }
    })?;
    let review = read.review();
    *held(&of(&handle).code) = Some(read);
    Ok(review)
}

#[command(async)]
pub fn apply_code(handle: AppHandle) {
    let app = of(&handle);
    let Some(code) = held(&app.code).take() else { return };
    launch::cancel_all(&app);
    let gone = app.change(|model| code.apply(model));
    for account in gone {
        site::forget(&app, account.id, account.profile);
    }
    play::follow(&app);
}

#[command(async)]
pub fn drop_code(handle: AppHandle) {
    *held(&of(&handle).code) = None;
}

#[command(async)]
pub fn update_app(handle: AppHandle) {
    update::press(&of(&handle));
}

// --- The window of the homepage -------------------------------------------------------------

#[command(async)]
pub fn open_site(handle: AppHandle, at: At) {
    let app = of(&handle);
    spawn("site", move || site::open(&app, at));
}

#[command(async)]
pub fn site_view(handle: AppHandle) -> SiteView {
    site::view(&of(&handle))
}

#[command(async)]
pub fn site_fit(handle: AppHandle, height: i32) {
    site::fit(&of(&handle), height);
}

#[command(async)]
pub fn site_tab(handle: AppHandle, id: u32) {
    let app = of(&handle);
    spawn("site", move || site::choose(&app, id));
}

#[command(async)]
pub fn site_back(handle: AppHandle) {
    site::back(&of(&handle));
}

#[command(async)]
pub fn site_reload(handle: AppHandle) {
    site::reload(&of(&handle));
}

#[command(async)]
pub fn site_visit(handle: AppHandle, link: u32) {
    let app = of(&handle);
    spawn("site", move || site::visit_link(&app, link));
}

#[command(async)]
pub fn site_visit_all(handle: AppHandle) {
    let app = of(&handle);
    spawn("site", move || site::visit_everywhere(&app));
}

#[command(async)]
pub fn site_external(handle: AppHandle) {
    site::external(&of(&handle));
}
