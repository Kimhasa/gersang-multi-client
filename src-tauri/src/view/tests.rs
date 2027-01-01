use super::*;
use crate::model::{Damage, LoginTrouble};
use crate::work::{Said, Scan};

/// A user at home whose three clients are up to date, each with an account that logs in by
/// itself.
fn ready() -> Model {
    let mut model = Model { pc: Some(Pc::Home), ..Model::default() };
    for (slot, client) in model.clients.iter_mut().enumerate() {
        client.folder = Folder::There(format!(r"D:\Gersang{}", ["", "2", "3"][slot]));
        (client.version, client.copy) = (Some(34804), slot == 0);
    }
    for name in ["본캐", "부캐1", "부캐2"] {
        let id = model.add_account(name, "login", [0; 16], None).unwrap();
        model.account_mut(id).unwrap().password = Some(vec![1]);
    }
    model.latest.version = Some(34804);
    model
}

/// The same with a patch for all three.
fn behind() -> Model {
    let mut model = ready();
    model.clients.iter_mut().for_each(|client| client.update = Some(Update::Needed));
    (model.work.patch, model.work.total) = (Patch::New, Some(300 * MEGABYTE));
    model
}

fn text(off: &Off) -> String {
    off.clone().unwrap_or_default()
}

/// What a card says: its state, what is said under its path, its button, and why that cannot
/// be pressed.
fn card_of(model: &Model, slot: Slot) -> [String; 4] {
    let view = client(model, slot);
    let reason = view.reason.map(|reason| reason.text).unwrap_or_default();
    [view.status.text, reason, view.action.label.into(), text(&view.action.off)]
}

/// The same of the band.
fn band_of(foot: &Foot) -> [String; 4] {
    [foot.title.clone(), foot.note.clone(), foot.action.label.into(), text(&foot.action.off)]
}

fn login(model: &mut Model, slot: Slot, login: Login) {
    let id = model.clients[slot].account.unwrap();
    model.account_mut(id).unwrap().login = login;
}

#[test]
fn a_new_user_is_led_to_the_folder_of_the_game() {
    let mut model = Model { pc: Some(Pc::Home), ..Model::default() };
    assert_eq!(card_of(&model, 0), ["게임 폴더 미지정", "", "폴더 선택", ""]);
    assert_eq!(card_of(&model, 1), ["생성 전", "", "생성", "게임 폴더 선택 필요"]);
    assert_eq!(band_of(&foot(&model)), ["게임 폴더 없음", "", "게임 설치", ""]);
    assert_eq!(mark(&model), "waiting");
    model.rejected = Some((r"D:\Photos".into(), "게임 폴더 아님".into()));
    assert_eq!(card_of(&model, 0), ["게임 폴더 미지정", "게임 폴더 아님", "폴더 선택", ""]);
    assert_eq!(
        (client(&model, 0).path_name, folder_row(&model, 0).error),
        ("선택한 폴더".into(), "게임 폴더 아님".into())
    );
    // With the game there, what is missing is an account.
    model.rejected = None;
    model.clients[0].folder = Folder::There(r"D:\Gersang".into());
    assert_eq!(card_of(&model, 0), ["상태 확인 중", "", "실행", "상태 확인 중"], "nobody has looked at it yet");
    model.clients[0].version = Some(34804);
    assert_eq!(card_of(&model, 0), ["준비 완료", "", "실행", "계정 선택 필요"]);
    assert_eq!(card_of(&model, 1), ["생성 전", "", "생성", ""]);
    assert_eq!(band_of(&foot(&model)), ["등록된 계정 없음", "", "계정 등록", ""]);
}

#[test]
fn clients_with_an_account_can_be_run() {
    let mut model = ready();
    assert_eq!(card_of(&model, 2), ["준비 완료", "", "실행", ""]);
    assert_eq!(band_of(&foot(&model)), ["0/3", "실행 중인 클라 수", "클라 전체 실행", ""]);
    assert_eq!(mark(&model), "");
    assert_eq!(client(&model, 0).login.unwrap().text, "실행 시 자동 로그인");
    // One without a password is logged in by hand first.
    let id = model.clients[1].account.unwrap();
    model.account_mut(id).unwrap().password = None;
    assert_eq!(card_of(&model, 1), ["준비 완료", "", "로그인", ""]);
    login(&mut model, 1, Login::In);
    assert_eq!(card_of(&model, 1), ["준비 완료", "", "실행", ""]);
    // With nothing to run there is nothing to press.
    model.accounts.iter_mut().for_each(|account| (account.password, account.login) = (None, Login::Out));
    assert_eq!(
        band_of(&foot(&model)),
        ["0/3", "계정 선택 또는 로그인 필요", "클라 전체 실행", "실행 가능한 클라 없음"]
    );
}

#[test]
fn a_start_is_told_step_by_step() {
    let mut model = ready();
    model.in_turn = true;
    model.clients.iter_mut().for_each(|client| client.start = Start::Queued);
    (model.clients[0].start, model.clients[0].live) = (Start::None, true);
    model.clients[1].start = Start::LogsIn;
    login(&mut model, 1, Login::Pending);
    assert_eq!(card_of(&model, 0), ["실행 중", "", "창 전환", ""]);
    assert_eq!(card_of(&model, 1), ["로그인 중", "", "취소", ""]);
    assert_eq!(card_of(&model, 2), ["실행 대기 중", "", "취소", ""]);
    assert_eq!(band_of(&foot(&model)), ["1/3", "클라 순차 실행 중", "취소", ""]);
    login(&mut model, 1, Login::Otp { wrong: true });
    let view = client(&model, 1);
    assert!(view.otp && view.status.text == "OTP 입력" && view.stripe == "waiting");
    assert_eq!(band_of(&foot(&model)), ["OTP 입력 대기", "2클", "취소", ""]);
    assert_eq!(account_view(&model, &model.accounts[1]).otp_error, "OTP 불일치");
    model.clients[1].start = Start::Opens;
    login(&mut model, 1, Login::In);
    assert_eq!(card_of(&model, 1), ["실행 준비 중", "", "취소", ""]);
    // What is in use is not handed around.
    assert_eq!(text(&client(&model, 1).account_off), "클라 사용 중");
    assert_eq!(text(&snapshot(&model, 0).presets_off), "클라 사용 중");
    assert_eq!(text(&folder_row(&model, 0).off), "클라 사용 중");
}

#[test]
fn others_can_be_told_to_start_after_the_one_that_does() {
    let mut model = ready();
    model.clients[1].start = Start::Opens;
    assert_eq!(card_of(&model, 0), ["준비 완료", "", "실행", ""]);
    assert_eq!(band_of(&foot(&model)), ["0/3", "실행 중인 클라 수", "클라 전체 실행", ""]);
    model.accounts[0].password = None;
    login(&mut model, 0, Login::Out);
    assert_eq!(card_of(&model, 0)[2..], ["로그인", ""]);
    // All that can be are on their way.
    model.clients[2].start = Start::Queued;
    assert_eq!(band_of(&foot(&model)), ["0/3", "실행 중인 클라 수", "클라 전체 실행", "클라 실행 중"]);
}

#[test]
fn why_a_start_failed_is_said_once() {
    let mut model = ready();
    model.clients[0].start = Start::Failed(Why::just("1818 포트 사용 중"));
    assert_eq!(card_of(&model, 0), ["클라 실행 실패", "1818 포트 사용 중", "다시 시도", ""]);
    assert_eq!(mark(&model), "failed");
    // The account says it already.
    model.clients[0].start = Start::NoLogin;
    login(&mut model, 0, Login::Failed(LoginTrouble::NoAnswer));
    assert_eq!(card_of(&model, 0), ["클라 실행 실패", "", "다시 시도", ""]);
    assert_eq!(client(&model, 0).login.unwrap().text, "홈페이지 응답 없음");
}

#[test]
fn a_login_that_failed_leads_to_what_puts_it_right() {
    let mut model = ready();
    let fail = |model: &mut Model, why, said: &str| {
        login(model, 0, Login::Failed(why));
        model.accounts[0].said = said.into();
        model.clients[0].start = Start::NoLogin;
        let view = client(model, 0);
        (card_of(model, 0), view.action.does, view.login.unwrap(), model.can_run(0))
    };
    // A wrong password is put right, and not tried again: not by the button for all either.
    let (card, does, word, runs) = fail(&mut model, LoginTrouble::Wrong, "아이디 또는 비밀번호 오류입니다.");
    assert_eq!(card, ["클라 실행 실패", "", "계정 정보 수정", ""]);
    assert_eq!((does, word.text.as_str(), runs), (ClientAct::Account, "아이디 또는 비밀번호 불일치", false));
    assert_eq!(word.tip, "아이디 또는 비밀번호 오류입니다.");
    // Only the user can say who they are.
    let (card, does, _, runs) = fail(&mut model, LoginTrouble::Proof, "");
    assert_eq!((card, does, runs), (["클라 실행 실패", "", "로그인", ""].map(String::from), ClientAct::Sign, false));
    // What the app does not know is said as the homepage has said it.
    let said = "운영정책 위반으로\n이용이 정지된 계정입니다.";
    let (card, does, word, runs) = fail(&mut model, LoginTrouble::Refused, said);
    assert_eq!(card, ["클라 실행 실패", "운영정책 위반으로 이용이 정지된 계정입니다.", "다시 시도", ""]);
    assert_eq!((does, word.text.as_str(), word.tip.as_str(), runs), (ClientAct::Run, "로그인 실패", said, true));
    let (card, ..) = fail(&mut model, LoginTrouble::Barred, "5회 연속 오류");
    assert_eq!(card[1..3], ["5회 연속 오류", "다시 시도"]);
    // The app goes no further by itself after any of them but silence.
    let alone = |login| Account { login, user: "a".into(), password: Some(vec![1]), ..Account::default() };
    for why in [LoginTrouble::Wrong, LoginTrouble::Barred, LoginTrouble::Proof, LoginTrouble::Refused] {
        assert!(!alone(Login::Failed(why)).logs_in_by_itself(), "{why:?}");
    }
    assert!(alone(Login::Failed(LoginTrouble::NoAnswer)).logs_in_by_itself() && alone(Login::Out).logs_in_by_itself());
}

#[test]
fn a_starter_that_is_missing_is_one_press_away() {
    let mut model = ready();
    model.clients[1].start = Start::NoStarter;
    assert_eq!(card_of(&model, 1), ["클라 실행 실패", "게임 실행기 미설치", "설치 페이지 열기", ""]);
    assert_eq!(client(&model, 1).action.does, ClientAct::Starter);
    assert_eq!(mark(&model), "failed");
    // Whoever has installed it meanwhile starts all of them as before.
    assert_eq!(band_of(&foot(&model)), ["0/3", "실행 중인 클라 수", "클라 전체 실행", ""]);
}

#[test]
fn a_patch_is_told_from_its_beginning_to_its_end() {
    let mut model = behind();
    assert_eq!(card_of(&model, 0), ["패치 필요", "", "실행", "게임 패치 필요"]);
    let band = foot(&model);
    assert_eq!(band_of(&band), ["게임 패치 필요", "", "패치 다운로드", ""]);
    assert_eq!(band.size, Some(Size { done: String::new(), total: "300 MB".into() }));

    model.clients.iter_mut().for_each(|client| client.update = Some(Update::Waits));
    (model.work.patch, model.work.percent, model.work.done) = (Patch::Downloads, 41, 123 * MEGABYTE);
    let band = foot(&model);
    assert_eq!(band_of(&band), ["41%", "패치 다운로드 중", "일시 정지", ""]);
    assert_eq!(band.size, Some(Size { done: "123 MB".into(), total: "300 MB".into() }));
    assert_eq!(card_of(&model, 1), ["패치 대기 중", "", "실행", "게임 패치 중"]);
    assert_eq!(text(&snapshot(&model, 0).check_off), "게임 패치 중");

    model.work.patch = Patch::Paused;
    assert_eq!(band_of(&foot(&model)), ["41%", "패치 다운로드 일시 정지", "다운로드 재개", ""]);
    assert_eq!(card_of(&model, 1), ["패치 대기 중", "", "실행", "게임 패치 필요"]);
    assert_eq!(folder_row(&model, 0).off, None, "its folder can be changed");

    (model.work.patch, model.work.staged) = (Patch::Checks, true);
    assert_eq!(band_of(&foot(&model)), ["41%", "다운로드한 파일 확인 중", "일시 정지", "다운로드한 파일 확인 중"]);

    model.work.patch = Patch::Applies(1);
    (model.clients[0].update, model.clients[1].update) = (Some(Update::Done), Some(Update::Applies));
    let cards = [0, 1, 2].map(|slot| client(&model, slot).status.text);
    assert_eq!(cards, ["패치 완료", "패치 적용 중", "패치 대기 중"]);
    assert_eq!(band_of(&foot(&model)), ["41%", "2클 패치 적용 중", "일시 정지", "2클 패치 적용 중"]);
    assert_eq!(model.before_closing().unwrap(), "2클 패치 적용 후 앱 종료");

    let mut model = ready();
    model.work.result = Some(Said { title: "게임 패치 완료".into(), ..Said::default() });
    let band = foot(&model);
    assert_eq!((band_of(&band), band.tone), (["게임 패치 완료", "", "클라 전체 실행", ""].map(String::from), "good"));
}

#[test]
fn a_patch_that_is_there_waits_for_the_clients_to_be_closed() {
    let mut model = behind();
    model.work.staged = true;
    assert_eq!(band_of(&foot(&model)), ["게임 패치 필요", "", "패치 적용", ""]);
    assert_eq!(foot(&model).size, None);
    // 2클 uses the files of 본클, and 3클 has its own.
    model.clients[2].copy = true;
    (model.clients[1].live, model.clients[1].update) = (true, None);
    assert_eq!(band_of(&foot(&model)), ["본클, 3클 패치 필요", "2클 종료 필요", "패치 적용", "2클 종료 필요"]);
    (model.clients[1].live, model.clients[2].live, model.clients[2].update) = (false, true, None);
    assert_eq!(band_of(&foot(&model)), ["본클 패치 필요", "", "패치 적용", ""]);
}

#[test]
fn what_failed_is_said_where_it_belongs() {
    let mut model = behind();
    (model.work.patch, model.work.download_error) = (Patch::Failed, Some(Why::new("서버 응답 없음", "인터넷")));
    let band = foot(&model);
    assert_eq!(band_of(&band), ["패치 다운로드 실패", "서버 응답 없음", "다시 시도", ""]);
    assert_eq!((band.tip.as_str(), band.tone, band.failed), ("인터넷", "bad", true));

    model.work.download_error = None;
    for slot in [1, 2] {
        (model.clients[slot].update, model.clients[slot].problem) =
            (Some(Update::Failed), Some(Why::just("파일 접근 거부")));
    }
    (model.clients[0].update, model.clients[0].version) = (None, Some(34900));
    assert_eq!(band_of(&foot(&model)), ["2클, 3클 패치 실패", "파일 접근 거부", "다시 시도", ""]);
    // Two that have failed for reasons of their own say so themselves.
    model.clients[2].problem = Some(Why::just("드라이브 오류"));
    assert_eq!(band_of(&foot(&model)), ["2클, 3클 패치 실패", "", "다시 시도", ""]);
    assert_eq!(card_of(&model, 2), ["패치 실패", "드라이브 오류", "실행", "게임 패치 필요"]);
    assert_eq!(card_of(&model, 0), ["준비 완료", "", "실행", ""]);
}

#[test]
fn damaged_files_are_named_and_mended() {
    let mut model = ready();
    let damage = |path: &str| Damage { path: path.into(), load: Some(3 << 20), block: None };
    model.clients[0].damage = vec![damage(r"Online\a.dll"), damage(r"Online\b.dll")];
    assert_eq!(foot(&model).size.unwrap().total, "6 MB");
    let view = client(&model, 0);
    assert_eq!(card_of(&model, 0), ["파일 손상", "손상 파일 2개", "실행", ""]);
    assert_eq!(view.reason.unwrap().tip, "Online\\a.dll\nOnline\\b.dll");
    assert_eq!(band_of(&foot(&model)), ["본클 파일 손상", "손상 파일 2개", "파일 복구", ""]);
    model.clients[1].live = true;
    assert_eq!(band_of(&foot(&model)), ["본클 파일 손상", "2클 종료 필요", "파일 복구", "2클 종료 필요"]);
    model.clients[1].live = false;
    (model.work.repair, model.work.patch, model.clients[0].repairs) = (true, Patch::Applies(0), true);
    assert_eq!(card_of(&model, 0), ["파일 복구 중", "", "실행", "파일 복구 중"]);
    assert_eq!(band_of(&foot(&model)), ["0%", "본클 파일 복구 중", "일시 정지", "본클 파일 복구 중"]);
    (model.work.patch, model.clients[0].repairs) = (Patch::Failed, false);
    model.clients[0].problem = Some(Why::just("파일 접근 거부"));
    assert_eq!(card_of(&model, 0), ["파일 복구 실패", "파일 접근 거부", "실행", ""]);
    assert_eq!(band_of(&foot(&model)), ["본클 파일 복구 실패", "파일 접근 거부", "다시 시도", ""]);
}

#[test]
fn a_client_that_has_to_be_checked_says_so_first() {
    let mut model = ready();
    (model.clients[0].unsure, model.clients[2].copy) = (true, true);
    assert_eq!(card_of(&model, 0), ["파일 검사 필요", "중단된 패치 이후 파일 변경", "실행", "본클 파일 검사 필요"]);
    assert_eq!(card_of(&model, 1)[3], "본클 파일 검사 필요", "it uses the files of 본클");
    assert_eq!(card_of(&model, 2)[3], "", "and this one does not");
    let band = ["본클 파일 검사 필요", "중단된 패치 이후 파일 변경", "파일 검사", ""];
    assert_eq!(band_of(&foot(&model)), band);
    assert_eq!((mark(&model), model.create_lock(1).as_deref()), ("waiting", Some("본클 파일 검사 필요")));
    model.clients[0].damage = vec![Damage { path: "a".into(), load: None, block: None }];
    assert_eq!(card_of(&model, 1)[3], "본클 파일 복구 필요");
    assert_eq!(band_of(&foot(&model)), ["본클 파일 손상", "파일 1개 없음", "파일 복구", ""]);
}

#[test]
fn a_check_is_told_and_can_be_cancelled() {
    let mut model = ready();
    model.work.scan = Some(Scan { slot: 1, percent: 62 });
    assert_eq!(band_of(&foot(&model)), ["62%", "2클 게임 파일 검사 중", "취소", ""]);
    assert_eq!(card_of(&model, 0), ["준비 완료", "", "실행", "게임 파일 검사 중"]);
}

#[test]
fn what_a_cut_off_patch_left_is_put_right_first() {
    let mut model = behind();
    model.work.recovery = Some((1, Recovery::Runs));
    assert_eq!(card_of(&model, 1), ["중단된 패치 정리 중", "", "실행", "2클 중단된 패치 정리 중"]);
    assert_eq!(band_of(&foot(&model))[0], "2클 중단된 패치 정리 중");
    model.clients[1].live = true;
    let waits = Recovery::Waits { clients: vec![1], why: Why::just("2클 종료 필요") };
    model.work.recovery = Some((1, waits.clone()));
    assert_eq!(card_of(&model, 1), ["중단된 패치 정리 대기 중", "2클 종료 필요", "창 전환", ""]);
    assert_eq!(band_of(&foot(&model)), ["2클 중단된 패치 정리 대기 중", "2클 종료 필요", "패치 적용", "2클 종료 필요"]);
    // The one that is in the way is named, not the one whose folder it is.
    model.work.recovery = Some((0, waits));
    assert_eq!(card_of(&model, 0)[..2], ["중단된 패치 정리 대기 중", "2클 종료 필요"]);
    model.work.recovery = Some((0, Recovery::Failed(Why::just("파일 접근 거부"))));
    assert_eq!(card_of(&model, 0), ["중단된 패치 정리 실패", "파일 접근 거부", "실행", "중단된 패치 정리 필요"]);
    assert_eq!(band_of(&foot(&model)), ["본클 중단된 패치 정리 실패", "파일 접근 거부", "다시 시도", ""]);
    // Whoever uses the files of 본클 waits with it. One with its own files does not.
    model.clients[2] = Client { copy: true, update: None, ..model.clients[2].clone() };
    assert_eq!(text(&client(&model, 2).action.off), "");
}

#[test]
fn a_folder_that_is_gone_or_broken_can_be_replaced() {
    let mut model = ready();
    model.clients[1].folder = Folder::Gone(r"D:\Gersang2".into());
    model.clients[2].folder = Folder::Broken(r"D:\Gersang3".into());
    model.clients[2].problem = Some(Why::just("본클 폴더 연결 끊김"));
    assert_eq!(card_of(&model, 1), ["클라 폴더 없음", "", "폴더 변경", ""]);
    assert_eq!(card_of(&model, 2), ["클라 폴더 손상", "본클 폴더 연결 끊김", "폴더 변경", ""]);
    assert_eq!(folder_row(&model, 2).error, "클라 폴더 손상");
    // Without 본클 nothing that uses its files runs.
    model.clients[0].folder = Folder::Gone(r"D:\Gersang".into());
    model.clients[1].folder = Folder::There(r"D:\Gersang2".into());
    assert_eq!(card_of(&model, 1), ["준비 완료", "", "실행", "게임 폴더 없음"]);
    assert_eq!(band_of(&foot(&model)), ["게임 폴더 없음", "", "클라 전체 실행", "게임 폴더 없음"]);
}

/// Whoever has picked a folder that is not the game's is told so, whatever was there before.
#[test]
fn a_folder_that_is_not_the_games_is_said_where_it_was_picked() {
    let mut model = ready();
    let row = |model: &Model| {
        let row = folder_row(model, 0);
        (row.path, row.error)
    };
    let own = || r"D:\Gersang".to_string();
    model.rejected = Some((r"D:\Photos".into(), "게임 폴더 아님".into()));
    // The game has a folder that is good: only the settings say what was picked.
    assert_eq!(card_of(&model, 0)[..2], ["준비 완료", ""]);
    assert_eq!((client(&model, 0).path, row(&model)), (own(), (own(), "선택한 폴더: 게임 폴더 아님".into())));
    for (folder, state) in [(Folder::Gone(own()), "게임 폴더 없음"), (Folder::Broken(own()), "클라 폴더 손상")]
    {
        model.clients[0].folder = folder;
        model.clients[0].problem = Some(Why::just("게임 파일 없음"));
        assert_eq!(card_of(&model, 0), [state, "게임 폴더 아님", "폴더 변경", ""]);
        let view = client(&model, 0);
        assert_eq!((view.path.as_str(), view.path_name.as_str()), (r"D:\Photos", "선택한 폴더"));
        assert_eq!(row(&model), (r"D:\Photos".into(), "게임 폴더 아님".into()));
    }
}

/// A screen for 3클 with what was found there.
fn screen(kind: Kind) -> Model {
    let mut model = ready();
    model.clients[2] = Client { account: model.clients[2].account, ..Client::default() };
    let ground = Ground {
        kind,
        usable: true,
        links: true,
        free: 100 * GIGABYTE,
        link: 2 * GIGABYTE,
        copy: 30 * GIGABYTE,
        ..Ground::default()
    };
    model.create =
        Some(Create { slot: 2, path: r"D:\Gersang3".into(), ground, stage: Stage::Ready, ..Create::default() });
    model
}

fn screen_of(model: &Model) -> CreateView {
    snapshot(model, 0).create.unwrap()
}

#[test]
fn the_screen_says_what_a_new_client_takes() {
    let mut model = screen(Kind::Nothing);
    let view = screen_of(&model);
    assert_eq!(band_of(&view.foot), ["준비 완료", "필요 공간 2.0 GB", "생성", ""]);
    assert_eq!((view.method, view.found.text.as_str(), view.space.text.as_str()), ("link", "없음", "100 GB"));
    model.create.as_mut().unwrap().copy = true;
    assert_eq!(band_of(&screen_of(&model).foot), ["준비 완료", "필요 공간 30.0 GB", "생성", ""]);
    // It is made from 본클, which has to be off and up to date for that.
    model.clients[0].live = true;
    assert_eq!(band_of(&screen_of(&model).foot), ["본클 종료 필요", "", "생성", "본클 종료 필요"]);
    (model.clients[0].live, model.clients[0].update) = (false, Some(Update::Needed));
    assert_eq!(band_of(&screen_of(&model).foot), ["본클 패치 필요", "", "생성", "본클 패치 필요"]);
}

#[test]
fn the_screen_says_what_is_to_be_changed() {
    let mut model = screen(Kind::Nothing);
    let ground = |model: &mut Model, change: fn(&mut Ground)| change(&mut model.create.as_mut().unwrap().ground);
    ground(&mut model, |ground| ground.free = 10 * GIGABYTE);
    assert_eq!(band_of(&screen_of(&model).foot)[0], "준비 완료");
    model.create.as_mut().unwrap().copy = true;
    let view = screen_of(&model);
    let wanted = "생성 방식 또는 클라 폴더 변경 필요";
    assert_eq!(band_of(&view.foot), ["검사 오류 1건", wanted, "생성", wanted]);
    assert_eq!(view.space, Check { text: "20.0 GB 부족".into(), bad: true });
    ground(&mut model, |ground| ground.free = GIGABYTE);
    assert_eq!(screen_of(&model).foot.note, "클라 폴더 변경 필요");
    // A drive that cannot hold links can hold a copy.
    let mut model = screen(Kind::Nothing);
    ground(&mut model, |ground| ground.links = false);
    let view = screen_of(&model);
    assert_eq!((view.drive.text.as_str(), view.foot.note.as_str()), ("용량 절약 사용 불가", wanted));
    let mut model = screen(Kind::Other);
    let view = screen_of(&model);
    assert_eq!(
        (view.found.text.as_str(), view.found.bad, view.found.removable),
        ("다른 파일이 있는 폴더", true, false)
    );
    assert_eq!(band_of(&view.foot), ["검사 오류 1건", "클라 폴더 변경 필요", "생성", "클라 폴더 변경 필요"]);
    ground(&mut model, |ground| ground.refused = Some("드라이브 최상위 폴더 사용 불가".into()));
    assert_eq!(screen_of(&model).foot.title, "검사 오류 2건");
}

#[test]
fn a_client_that_is_there_is_used_or_deleted() {
    let model = screen(Kind::Client { copy: true });
    let view = screen_of(&model);
    assert_eq!(band_of(&view.foot), ["준비 완료", "", "기존 폴더 사용", ""]);
    assert_eq!((view.method, text(&view.method_off).as_str()), ("copy", "기존 클라 폴더의 생성 방식 유지"));
    assert!(view.found.removable && !view.found.bad && view.found.text == "기존 클라 폴더");
    let view = screen_of(&screen(Kind::BrokenClient));
    assert_eq!(
        band_of(&view.foot),
        ["검사 오류 1건", "클라 폴더 변경 또는 삭제 필요", "생성", "클라 폴더 변경 또는 삭제 필요"]
    );
    assert!(view.found.removable && view.found.bad);
    assert_eq!(screen_of(&screen(Kind::Removed)).found.text, "삭제 완료");
    // One whose making was cut off is gone on with, or deleted.
    let view = screen_of(&screen(Kind::Begun));
    assert_eq!(band_of(&view.foot), ["준비 완료", "필요 공간 2.0 GB", "생성", ""]);
    assert!(view.found.removable && !view.found.bad && view.found.text == "생성 중단된 폴더");
}

#[test]
fn a_screen_that_is_left_goes_on_on_its_card() {
    let mut model = screen(Kind::Nothing);
    let stage = |model: &mut Model, stage| {
        let create = model.create.as_mut().unwrap();
        (create.stage, create.away) = (stage, true);
    };
    stage(&mut model, Stage::Makes(37));
    assert!(snapshot(&model, 0).create.is_none());
    assert_eq!(card_of(&model, 2), ["생성 중", "", "생성", "3클 생성 중"]);
    assert_eq!(client(&model, 2).path, r"D:\Gersang3");
    assert_eq!(band_of(&foot(&model)), ["37%", "3클 생성 중", "취소", ""]);
    stage(&mut model, Stage::NotMade(Why::just("드라이브 오류")));
    assert_eq!(card_of(&model, 2), ["클라 생성 실패", "드라이브 오류", "생성", ""]);
    assert_eq!(mark(&model), "failed");
    // Where the drive has become too full meanwhile it is for the user to change something.
    model.create.as_mut().unwrap().ground.free = 0;
    assert_eq!(card_of(&model, 2), ["검사 오류", "클라 폴더 변경 필요", "생성", ""]);
    assert_eq!(mark(&model), "waiting");
    stage(&mut model, Stage::Deletes);
    assert_eq!(model.before_closing().unwrap(), "3클 폴더 삭제 후 앱 종료");
}

fn installing(kind: Kind, stage: InstallStage) -> Model {
    let ground = Ground { kind, usable: true, links: true, free: 100 * GIGABYTE, ..Ground::default() };
    let install = Install {
        path: r"C:\AK Interactive\Gersang".into(),
        ground,
        stage,
        away: false,
        asks: false,
        room: 15 * GIGABYTE,
        files: 1200,
        all_files: 60000,
        done: GIGABYTE,
        total: 10 * GIGABYTE,
        step: InstallStep::Files,
        percent: 9,
        again: false,
    };
    Model { pc: Some(Pc::Home), install: Some(install), ..Model::default() }
}

#[test]
fn the_game_is_installed_step_by_step() {
    let view = snapshot(&installing(Kind::Nothing, InstallStage::Ready), 0).install.unwrap();
    assert_eq!(band_of(&view.foot), ["준비 완료", "다운로드 용량 10.0 GB, 필요 공간 15.0 GB", "설치", ""]);
    let view = snapshot(&installing(Kind::Begun, InstallStage::Ready), 0).install.unwrap();
    assert_eq!(band_of(&view.foot), ["준비 완료", "1.0 GB / 10.0 GB 다운로드 완료", "설치 재개", ""]);
    let mut model = installing(Kind::Nothing, InstallStage::Ready);
    let install = model.install.as_mut().unwrap();
    (install.total, install.room, install.asks) = (0, 0, true);
    let note = |model: &Model| snapshot(model, 0).install.unwrap().foot.note;
    assert_eq!(note(&model), "다운로드 용량 확인 중");
    model.install.as_mut().unwrap().asks = false;
    assert_eq!(note(&model), "다운로드 용량 확인 실패");
    let install = model.install.as_mut().unwrap();
    (install.total, install.room) = (10 * GIGABYTE, 120 * GIGABYTE);
    let view = snapshot(&model, 0).install.unwrap();
    assert_eq!((view.space.text.as_str(), view.foot.title.as_str()), ("20.0 GB 부족", "검사 오류 1건"));
    let view = snapshot(&installing(Kind::BrokenClient, InstallStage::Ready), 0).install.unwrap();
    let wanted = "게임 설치 폴더 변경 또는 삭제 필요";
    assert_eq!(band_of(&view.foot), ["검사 오류 1건", wanted, "설치", wanted]);
    assert!(view.found.removable && view.found.bad);
    let view = snapshot(&installing(Kind::Client { copy: true }, InstallStage::Ready), 0).install.unwrap();
    assert_eq!(band_of(&view.foot), ["준비 완료", "", "기존 폴더 사용", ""]);
    let view = snapshot(&installing(Kind::Other, InstallStage::Ready), 0).install.unwrap();
    assert_eq!(band_of(&view.foot)[..2], ["검사 오류 1건", "게임 설치 폴더 변경 필요"]);

    let model = installing(Kind::Nothing, InstallStage::Runs);
    assert!(snapshot(&model, 0).install.is_none(), "it goes on on the first card");
    assert_eq!(card_of(&model, 0), ["게임 설치 중", "", "설치 중단", ""]);
    let band = foot(&model);
    assert_eq!(band_of(&band), ["9%", "게임 설치 파일 1,200 / 60,000개", "일시 정지", ""]);
    assert_eq!(band.size, Some(Size { done: "1.0 GB".into(), total: "10.0 GB".into() }));
    let mut model = installing(Kind::Nothing, InstallStage::Paused);
    assert_eq!(band_of(&foot(&model))[1..], ["게임 설치 파일 1,200 / 60,000개", "다운로드 재개", ""]);
    model.install.as_mut().unwrap().step = InstallStep::Checks;
    assert_eq!(band_of(&foot(&model))[1..], ["게임 설치 일시 정지", "다운로드 재개", ""]);
    let mut model = installing(Kind::Nothing, InstallStage::Runs);
    for (step, note, off) in [
        (InstallStep::Begins, "게임 설치 준비 중", ""),
        (InstallStep::Downloads, "게임 패치 다운로드 중", ""),
        (InstallStep::Checks, "다운로드한 파일 확인 중", ""),
        (InstallStep::Applies, "게임 패치 적용 중", "게임 패치 적용 중"),
    ] {
        model.install.as_mut().unwrap().step = step;
        assert_eq!(band_of(&foot(&model)), ["9%", note, "일시 정지", off]);
        assert_eq!(foot(&model).size.is_some(), step == InstallStep::Downloads);
    }
    let model = installing(Kind::Nothing, InstallStage::Failed(Why::just("서버 응답 없음")));
    assert_eq!(band_of(&foot(&model)), ["게임 설치 실패", "서버 응답 없음", "다시 시도", ""]);
    assert_eq!((card_of(&model, 0)[0].as_str(), mark(&model)), ("게임 설치 실패", "failed"));
}

#[test]
fn a_guest_has_no_settings_that_last() {
    let mut model = ready();
    model.settings.start = true;
    model.pc = Some(Pc::Cafe);
    let settings = snapshot(&model, 0).settings;
    assert!(!settings.start && !settings.tray && !settings.download);
    model.pc = Some(Pc::Home);
    assert!(snapshot(&model, 0).settings.start, "what the user had chosen is still there");
}

#[test]
fn positions_are_kept_of_what_runs() {
    let mut model = ready();
    assert_eq!(text(&positions(&model).save), "실행 중인 클라 없음");
    model.clients[1].live = true;
    assert_eq!((positions(&model).save, text(&positions(&model).restore)), (None, "저장된 위치 없음".into()));
    model.clients[1].position = Some(Position { left: -8, top: 0, width: 1024, height: 768 });
    assert_eq!((positions(&model).restore, positions(&model).of[1].as_deref()), (None, Some("-8, 0  /  1024 × 768")));
}

#[test]
fn amounts_are_counted_as_the_explorer_does() {
    assert_eq!([0, 1, MEGABYTE, 1023 * MEGABYTE].map(amount), ["0 MB", "1 MB", "1 MB", "1023 MB"]);
    assert_eq!([GIGABYTE, 31 * GIGABYTE + GIGABYTE / 2].map(amount), ["1.0 GB", "31.5 GB"]);
    assert_eq!([1, 99 * GIGABYTE, 250 * GIGABYTE].map(gigabytes), ["0.1 GB", "99.0 GB", "250 GB"]);
    assert_eq!([7, 999, 1000, 62807, 1234567].map(thousands), ["7", "999", "1,000", "62,807", "1,234,567"]);
}

#[test]
fn what_is_called_off_says_so_until_it_is_over() {
    let mut model = screen(Kind::Nothing);
    let create = model.create.as_mut().unwrap();
    (create.stage, create.stops) = (Stage::Makes(37), true);
    assert_eq!(card_of(&model, 2), ["생성 취소 중", "", "생성", "3클 생성 취소 중"]);
    assert_eq!(band_of(&foot(&model)), ["37%", "3클 생성 취소 중", "취소", "3클 생성 취소 중"]);
    let model = installing(Kind::Nothing, InstallStage::Stops);
    assert_eq!(card_of(&model, 0), ["게임 설치 중단 중", "", "설치 중단", "게임 설치 중단 중"]);
    assert_eq!(band_of(&foot(&model)), ["9%", "게임 설치 중단 중", "일시 정지", "게임 설치 중단 중"]);
}

#[test]
fn nothing_can_be_done_while_the_folders_are_looked_at() {
    let mut model = ready();
    model.work.starting = true;
    assert_eq!(card_of(&model, 0), ["상태 확인 중", "", "실행", "상태 확인 중"]);
    assert_eq!(band_of(&foot(&model)), ["상태 확인 중", "", "클라 전체 실행", "상태 확인 중"]);
    (model.work.starting, model.work.taking) = (false, true);
    assert_eq!(card_of(&model, 0), ["게임 폴더 확인 중", "", "실행", "게임 폴더 확인 중"]);
    assert_eq!(text(&folder_row(&model, 1).off), "게임 폴더 확인 중");
}
