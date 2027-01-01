//! Starting clients. The game is started as a user starts it on the homepage: the account
//! logs in there, the homepage hands the login over to the official starter, and the starter
//! starts the game from the folder it is told. The app does what the user would click, one
//! client after another, and never touches the game itself.

use std::path::Path;
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use gmc_desktop::game::{self, Port};
use gmc_desktop::programs;

use crate::app::{App, Shared, held, safely, spawn};
use crate::login::{End, Note};
use crate::model::{CLIENTS, Client, Login, Model, Slot, Start, Why};
use crate::site::Turn;
use crate::{browser, files, play, site, view};

/// How long the starter is given to listen for the homepage. It is told of the login after
/// that in any case: it may listen in a way that is not seen.
const LISTENS: Duration = Duration::from_secs(15);
/// How long it is given to take the login over and start the game.
const HANDS_OVER: Duration = Duration::from_secs(60);
/// How long that goes on once the homepage has said something in a box.
const SAID: Duration = Duration::from_secs(10);
/// How long the game is given to appear once the starter is done.
const APPEARS: Duration = Duration::from_secs(90);
const LOOK: Duration = Duration::from_millis(50);
/// How long after the last start the official programs are told of 본클 again. What was started
/// may still want to know where it is.
const SETTLES: Duration = Duration::from_secs(60);

/// Since when the official programs may have been told of another client than 본클. The app may
/// have been ended in the middle of a start the last time: it begins with the app itself.
/// Whoever tells them of a folder holds this meanwhile.
static TOLD: LazyLock<Mutex<Option<Instant>>> = LazyLock::new(|| Mutex::new(Some(Instant::now())));

/// Why a client was not started. `None`: the user did not want it any more.
type Not = Option<Why>;

/// Starts clients, one after another, and after those that are being started already.
pub fn run(app: &Shared, slots: &[Slot]) {
    let any = app.change(|model| {
        let slots: Vec<Slot> = slots.iter().copied().filter(|slot| model.can_run(*slot)).collect();
        for slot in &slots {
            model.clients[*slot].start = Start::Queued;
        }
        // One by itself says how it stands on its own.
        model.in_turn |= model.clients.iter().filter(|client| client.starts()).count() > 1;
        !slots.is_empty()
    });
    if !any {
        return;
    }
    static AT_WORK: AtomicBool = AtomicBool::new(false);
    let app = app.clone();
    spawn("start", move || {
        // Another one at work takes what was just queued along.
        while !AT_WORK.swap(true, Ordering::SeqCst) {
            while let Some(slot) = next(&app) {
                if safely(|| start(&app, slot)).is_none() {
                    leave_at(&app, slot, Start::Failed(Why::new("앱 오류", "앱 재시작 후 다시 시도")));
                }
            }
            AT_WORK.store(false, Ordering::SeqCst);
            if !app.look(|model| model.clients.iter().any(|client| client.start == Start::Queued)) {
                break;
            }
        }
        app.change(|model| model.in_turn = model.in_turn && model.starting());
    });
}

/// The user has pressed the homepage's own button for starting the game, in the tab of an
/// account: its client is started the way the app does it. The homepage by itself would have
/// whichever client started that the official programs were told of last.
pub fn from_page(app: &Shared, id: u32) {
    // What the button has begun goes on until the page is left.
    if !site::start_over(app, id) {
        return;
    }
    let Some(slot) = app.look(|model| model.slot_of(id)) else {
        return site::say(app, "클라에 배정되지 않은 계정입니다.\n클라 배정 후 다시 시도하십시오.");
    };
    let (live, starts, can, lock) = app.look(|model| {
        let client = &model.clients[slot];
        (client.live, client.starts(), model.can_run(slot), model.run_lock(slot))
    });
    if live {
        play::show(app, slot);
    } else if can {
        run(app, &[slot]);
    } else if !starts {
        let why = lock.map(|lock| format!("\n{lock}")).unwrap_or_default();
        site::say(app, &format!("{}을 실행할 수 없습니다.{why}", CLIENTS[slot]));
    }
}

fn next(app: &App) -> Option<Slot> {
    app.change(|model| {
        let slot = model.clients.iter().position(|client| client.start == Start::Queued)?;
        model.clients[slot].start = Start::LogsIn;
        Some(slot)
    })
}

/// Starts one client and says what has come of it.
fn start(app: &Shared, slot: Slot) {
    let result = attempt(app, slot);
    let start = match &result {
        Err(Some(why)) => Start::Failed(why.clone()),
        _ => Start::None,
    };
    leave_at(app, slot, start);
    if let Some(since) = &mut *held(&TOLD) {
        *since = Instant::now();
    }
    if let Err(Some(why)) = result {
        crate::log::line(&format!(
            "client {} was not started: {} {}",
            slot + 1,
            why.short,
            why.full.replace('\n', " ")
        ));
    }
}

/// Has the official programs go by the folder of 본클 again, once nothing is started any more:
/// the user may start the game without the app, and would find themself in whichever client the
/// app has started last. `false` while that has to wait.
pub fn give_back(app: &App, at_once: bool) -> bool {
    let mut told = held(&TOLD);
    let Some(since) = *told else { return true };
    if !at_once && since.elapsed() < SETTLES || app.look(Model::starting) {
        return false;
    }
    let (main, all) = app.look(|model| {
        let all: Vec<String> =
            model.clients.iter().filter_map(|client| client.folder.path().map(String::from)).collect();
        (model.clients[0].folder.usable().map(String::from), all)
    });
    let is_ours = |program: &programs::Program| all.iter().any(|folder| play::is_from(&program.path, folder));
    if programs::called(&[gmc_game::LAUNCHER]).iter().any(is_ours) {
        return false;
    }
    *told = None;
    let (Some(main), Some(now)) = (main, game::folder()) else { return true };
    let is_other = !play::is_same(&now, &main) && all.iter().any(|folder| play::is_same(&now, folder));
    if (is_other || !gmc_game::is_game_folder(&now))
        && let Err(why) = game::set_folder(Path::new(&main))
    {
        crate::log::line(&format!("the folder of the game was not given back: {why}"));
    }
    true
}

/// Leads the user to where the official starter is to be had.
pub fn get_starter() {
    if let Ok(page) = url::Url::parse(&format!("{}/dataroom/client.gs", browser::homepage())) {
        browser::outside(&page);
    }
}

/// Lets go of what was said of clients that lacked the starter, once it is there.
pub fn look_for_starter(app: &App) {
    let lacks = |client: &Client| client.start == Start::NoStarter;
    if app.look(|model| model.clients.iter().any(lacks)) && game::starter().is_some() {
        app.change(|model| {
            model.clients.iter_mut().filter(|client| lacks(client)).for_each(|client| client.start = Start::None);
        });
    }
}

/// Whether it is the client's turn. One that was taken back is so no more, whatever has become
/// of it: it may already wait for its next turn.
fn has_turn(client: &Client) -> bool {
    matches!(client.start, Start::LogsIn | Start::Opens)
}

/// Whether the user still wants the client that is being started.
fn wanted(app: &App, slot: Slot) -> Result<(), Not> {
    if app.look(|model| has_turn(&model.clients[slot])) { Ok(()) } else { Err(None) }
}

/// Ends the turn of a client, with what there is to say of it.
fn leave_at(app: &App, slot: Slot, start: Start) {
    app.change(|model| {
        let client = &mut model.clients[slot];
        if has_turn(client) {
            client.start = start;
        }
    });
}

fn failed<T>(short: &str, full: &str) -> Result<T, Not> {
    Err(Some(Why::new(short, full)))
}

fn attempt(app: &Shared, slot: Slot) -> Result<(), Not> {
    // A patch may have come out since it was last asked: the game would not let anyone in.
    files::ask_if_old(app);
    if let Some(lock) = app.look(|model| model.run_lock(slot)) {
        return failed(&lock, "");
    }
    let Some((id, folder)) = app.look(|model| {
        let client = &model.clients[slot];
        Some((client.account?, client.folder.usable()?.to_owned()))
    }) else {
        return Err(None);
    };
    let Some(starter) = game::starter() else {
        crate::log::line("the starter is not on this PC");
        leave_at(app, slot, Start::NoStarter);
        return Err(None);
    };
    let page = site::on_main_page(app, id, || wanted(app, slot).is_ok());
    wanted(app, slot)?;
    let page = match page {
        Ok(page) => page,
        Err(End::Failed(why)) => {
            crate::log::line(&format!("client {} was not started: its login has failed: {why:?}", slot + 1));
            // The account says it itself, unless that is not so any more.
            if app.look(|model| model.account(id).is_some_and(|account| account.login == Login::Failed(why))) {
                leave_at(app, slot, Start::NoLogin);
                return Err(None);
            }
            return failed(view::trouble(why), "");
        }
        // What the account says now is what there is to do.
        Err(_) => return Err(None),
    };
    app.change(|model| {
        if model.clients[slot].start == Start::LogsIn {
            model.clients[slot].start = Start::Opens;
        }
    });
    // The time a login takes is long enough for a patch to begin.
    if let Some(lock) = app.look(|model| model.run_lock(slot)) {
        return failed(&lock, "");
    }
    let handed = hand_over(app, slot, &page, Path::new(&folder), &starter);
    // The page asks for the starter until it is left, and would give this login to the one
    // that is started for the next client.
    drop(page);
    handed?;
    appears(app, slot, &folder)
}

/// Starts the starter and has the homepage tell it of the login.
fn hand_over(app: &Shared, slot: Slot, page: &Turn, folder: &Path, starter: &Path) -> Result<(), Not> {
    let mut own = Starter(match game::port() {
        Port::Free => None,
        // One that was started before and still waits does as well.
        Port::Taken(pid) if is(pid, starter) => Some(None),
        Port::Taken(pid) => {
            let name = name_of(pid).unwrap_or_else(|| "다른 프로그램".into());
            return failed(
                "1818 포트 사용 중",
                &format!("{name} 종료 후 다시 시도\n게임 실행에 필요한 1818 포트를 사용 중"),
            );
        }
        Port::PutAside => {
            return failed(
                "1818 포트 사용 불가",
                "PC 재시작 후 다시 시도\n게임 실행에 필요한 1818 포트를 윈도우에서 예약함\nHyper-V, WSL, Docker 사용 시 발생",
            );
        }
    });
    {
        let mut told = held(&TOLD);
        // Where the app is about to end, the folder was given back already.
        wanted(app, slot)?;
        *told = Some(Instant::now());
        if game::set_folder(folder).is_err() || game::folder().as_deref() != Some(folder) {
            return failed("게임 폴더 설정 실패", "게임 실행기에 클라 폴더를 전달할 수 없음");
        }
    }
    if own.0.is_none() {
        match game::start(starter) {
            Ok(child) => own.0 = Some(Some(child)),
            Err(why) => {
                const ERROR_ELEVATION_REQUIRED: i32 = 740;
                crate::log::line(&format!("the starter was not started: {why}"));
                return if why.raw_os_error() == Some(ERROR_ELEVATION_REQUIRED) {
                    failed("관리자 권한 필요", "앱을 관리자 권한으로 실행한 후 다시 시도")
                } else {
                    failed("게임 실행기 시작 실패", &why.to_string())
                };
            }
        }
        let begun = Instant::now();
        while game::listener().is_none() && begun.elapsed() < LISTENS {
            wanted(app, slot)?;
            if own.is_gone() {
                return failed("게임 실행기 응답 없음", "게임 실행기가 시작 직후 종료됨");
            }
            std::thread::sleep(LOOK);
        }
    }
    wanted(app, slot)?;
    match page.set_going(&start_script(browser::homepage())).as_deref() {
        Some("\"started\"") => {}
        Some("\"none\"") => return failed("홈페이지 게임 시작 불가", "홈페이지에서 게임 시작 기능을 찾을 수 없음"),
        _ => return failed("홈페이지 응답 없음", ""),
    }
    let mut until = Instant::now() + HANDS_OVER;
    let mut said = None;
    while !own.is_gone() {
        wanted(app, slot)?;
        if app.look(|model| model.clients[slot].live) {
            break;
        }
        // What the homepage says here is most often why it does not go on.
        if let Some(words) = page.said() {
            said = Some(words);
            until = until.min(Instant::now() + SAID);
        }
        if Instant::now() > until {
            return match said {
                Some(words) => failed("홈페이지 안내 확인 필요", &words),
                None => failed("게임 실행기 응답 없음", "홈페이지에서 게임 실행기로 로그인 정보 전달 실패"),
            };
        }
        std::thread::sleep(LOOK);
    }
    own.0 = None;
    Ok(())
}

/// Has the homepage hand the login over to the starter, the way its own button does.
fn start_script(origin: &str) -> String {
    format!(
        r#"(() => {{
  if (location.origin !== {}) return "elsewhere";
  if (typeof socketStart !== "function") return "none";
  startRetry = setTimeout("socketStart('main')", 0);
  return "started";
}})()"#,
        serde_json::to_string(origin).expect("a text can always be written")
    )
}

/// The starter while it is waited for. `None` before it was started, and `Some(None)` where it
/// was there already. One that is left because the client is not wanted any more is ended: it
/// would keep the next one from being reached.
struct Starter(Option<Option<Child>>);

impl Starter {
    fn is_gone(&mut self) -> bool {
        match &mut self.0 {
            Some(Some(child)) => child.try_wait().is_ok_and(|end| end.is_some()),
            _ => game::listener().is_none(),
        }
    }
}

impl Drop for Starter {
    fn drop(&mut self) {
        if let Some(Some(child)) = &mut self.0 {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn is(pid: u32, starter: &Path) -> bool {
    programs::all()
        .into_iter()
        .filter_map(|(_, program)| program)
        .any(|program| program.pid == pid && program.path.as_os_str().eq_ignore_ascii_case(starter.as_os_str()))
}

fn name_of(pid: u32) -> Option<String> {
    let program = programs::all().into_iter().filter_map(|(_, program)| program).find(|program| program.pid == pid)?;
    Some(program.path.file_name()?.to_string_lossy().into_owned())
}

/// Waits for the game itself. Its launcher comes first, and may have something to do of its
/// own: as long as that runs, it is waited for.
fn appears(app: &Shared, slot: Slot, folder: &str) -> Result<(), Not> {
    let mut since = Instant::now();
    loop {
        play::look(app);
        if app.look(|model| model.clients[slot].live) {
            return Ok(());
        }
        wanted(app, slot)?;
        let launchers = programs::called(&[gmc_game::LAUNCHER]);
        if launchers.iter().any(|program| play::is_from(&program.path, folder)) {
            since = Instant::now();
        }
        if since.elapsed() > APPEARS {
            return failed("게임 시작 확인 불가", "게임 실행기는 종료되었으나 게임이 시작되지 않음");
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Takes the start of a client back. What was begun for it is stopped by whoever is at it.
pub fn cancel(app: &App, slot: Slot) {
    stop(app, |at| at == slot);
}

pub fn cancel_all(app: &App) {
    stop(app, |_| true);
}

fn stop(app: &App, which: impl Fn(Slot) -> bool) {
    let logging_in: Vec<u32> = app.change(|model| {
        let mut ids = Vec::new();
        for slot in (0..3).filter(|slot| which(*slot)) {
            if model.clients[slot].starts() {
                model.clients[slot].start = Start::None;
                ids.extend(model.clients[slot].account);
            }
        }
        model.in_turn = model.in_turn && model.starting();
        ids
    });
    for id in logging_in {
        site::note(app, id, Note::Stop);
    }
}

/// All the clients that can be started now, for the button that starts them all.
pub fn all(model: &Model) -> Vec<Slot> {
    (0..3).filter(|slot| model.can_run(*slot)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_homepage_is_told_the_way_its_own_button_tells_it() {
        let script = start_script("https://www.gersang.co.kr");
        assert!(script.contains(r#"location.origin !== "https://www.gersang.co.kr""#));
        assert!(script.contains(r#"startRetry = setTimeout("socketStart('main')", 0)"#));
    }

    #[test]
    fn a_program_is_known_by_its_number() {
        let own = std::env::current_exe().unwrap();
        // This program is left out of the list: the app has no use for itself there.
        assert_eq!(name_of(std::process::id()), None);
        assert!(!is(std::process::id(), &own));
    }
}
