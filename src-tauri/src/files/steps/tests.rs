use std::path::PathBuf;

use gmc_engine::{ClientCheck, Damage, Differs, FolderState, Need, Prepared};
use gmc_game::{GamePath, ServerError};

use super::*;
use crate::model::Pc;
use crate::work::Stage;

const OLD: u32 = 34800;
const NEW: u32 = 34804;

fn version(number: u32) -> Version {
    Version::new(number).unwrap()
}

fn slot(index: usize) -> engine::Slot {
    engine::Slot::from_index(index).unwrap()
}

fn folder(slot: Slot) -> String {
    format!(r"D:\Gersang{}", ["", "2", "3"][slot])
}

fn no_answer() -> Reason {
    Reason::Server(ServerError::NoAnswer("timed out".into()))
}

/// Three clients that are behind: 2클 uses the files of 본클, and 3클 has its own.
fn behind() -> Model {
    let mut model = Model { pc: Some(Pc::Home), ..Model::default() };
    for (slot, client) in model.clients.iter_mut().enumerate() {
        client.folder = Folder::There(folder(slot));
        (client.version, client.copy) = (Some(OLD), slot != 1);
    }
    model.latest.version = Some(NEW);
    let need = |index| Need {
        slot: slot(index),
        version: Some(version(OLD)),
        what: What::Patch { target: version(NEW), download: 100 },
    };
    let survey = Survey { latest: version(NEW), download: 100, files: 3, clients: (0..3).map(need).collect() };
    surveyed(&mut model, &survey, &[]);
    model
}

fn outcome(index: usize, result: Result<Done, Reason>) -> ClientOutcome {
    ClientOutcome { slot: slot(index), result, folder: FolderState::Unchanged, notes: Vec::new() }
}

fn run(end: End, clients: Vec<ClientOutcome>) -> Run {
    Run { end, target: Some(version(NEW)), clients }
}

fn updates(model: &Model) -> [Option<Update>; 3] {
    model.clients.each_ref().map(|client| client.update)
}

fn at(done: u64, overall: f64) -> Progress {
    Progress { done, total: 100, files: 0, of_files: 3, overall }
}

#[test]
fn a_patch_is_downloaded_applied_and_over() {
    let mut model = behind();
    assert_eq!((model.work.patch, updates(&model)), (Patch::New, [Some(Update::Needed); 3]));
    assert!(patch_begins(&mut model, Until::Ready));
    assert!(!patch_begins(&mut model, Until::Ready), "it goes on already");
    stage_begins(&mut model, engine::Stage::Download);
    went_on(&mut model, &at(40, 0.3));
    assert_eq!((model.work.patch, model.work.done, model.work.percent), (Patch::Downloads, 40, 30));
    let ready = (0..3).map(|index| outcome(index, Ok(Done::Ready(version(NEW))))).collect();
    assert_eq!(patched(&mut model, &run(End::Done, ready), Until::Ready), None);
    assert_eq!((model.work.patch, model.work.staged), (Patch::New, true));

    went_on(&mut model, &at(100, 1.0));
    assert!(patch_begins(&mut model, Until::Applied));
    assert_eq!((model.work.patch, model.work.percent), (Patch::Checks, 0));
    for index in 0..3 {
        stage_begins(&mut model, engine::Stage::Apply(slot(index)));
        assert_eq!((model.work.patch, updates(&model)[index]), (Patch::Applies(index), Some(Update::Applies)));
        settled(&mut model, &outcome(index, Ok(Done::Patched(version(NEW)))));
        assert_eq!((updates(&model)[index], model.clients[index].version), (Some(Update::Done), Some(NEW)));
    }
    let done = (0..3).map(|index| outcome(index, Ok(Done::Patched(version(NEW))))).collect();
    let said = patched(&mut model, &run(End::Done, done), Until::Applied);
    assert_eq!(said.unwrap().title, "게임 패치 완료");
    assert_eq!((model.work.patch, updates(&model)), (Patch::None, [None; 3]));
}

/// 2클 uses the files of 본클, and its own are changed once those are.
#[test]
fn clients_with_files_of_their_own_are_changed_at_the_same_time() {
    use Update::{Applies, Done as Over, Failed, Waits};
    let mut model = behind();
    patch_begins(&mut model, Until::Applied);
    for index in [0, 2] {
        stage_begins(&mut model, engine::Stage::Apply(slot(index)));
    }
    assert_eq!(updates(&model), [Some(Applies), Some(Waits), Some(Applies)]);
    assert_eq!(model.before_closing().unwrap(), "본클, 3클 패치 적용 후 앱 종료");
    settled(&mut model, &outcome(0, Ok(Done::Patched(version(NEW)))));
    assert_eq!(updates(&model), [Some(Over), Some(Waits), Some(Applies)]);
    settled(&mut model, &outcome(2, Err(Reason::Held { path: GamePath::new("Gersang.exe").unwrap() })));
    stage_begins(&mut model, engine::Stage::Apply(slot(1)));
    assert_eq!(updates(&model), [Some(Over), Some(Applies), Some(Failed)]);
    assert_eq!(model.before_closing().unwrap(), "2클 패치 적용 후 앱 종료");
    // Planned anew, nothing is changed for the moment.
    stage_begins(&mut model, engine::Stage::Plan);
    assert_eq!(updates(&model)[1], Some(Waits));
}

#[test]
fn a_server_that_fails_is_the_matter_of_no_client() {
    let mut model = behind();
    patch_begins(&mut model, Until::Applied);
    let failed: Vec<_> = (0..3).map(|index| outcome(index, Err(no_answer()))).collect();
    failed.iter().for_each(|outcome| settled(&mut model, outcome));
    assert_eq!(patched(&mut model, &run(End::Failed(no_answer()), failed), Until::Applied), None);
    assert_eq!((model.work.patch, updates(&model)), (Patch::Failed, [Some(Update::Needed); 3]));
    assert_eq!(model.work.download_error.as_ref().unwrap().short, "서버 응답 없음");
    assert!(model.clients.iter().all(|client| client.problem.is_none()));
    // It is tried again by itself, but not at once, and is left as it is until then.
    assert!(!downloads_by_itself(&model, false) && downloads_by_itself(&model, true));
    assert!(!asks_for_survey(&model, version(NEW), false));
    assert!(asks_for_survey(&model, version(NEW + 1), false) && asks_for_survey(&model, version(NEW), true));
}

#[test]
fn a_client_that_fails_says_why_and_the_others_are_done() {
    let mut model = behind();
    patch_begins(&mut model, Until::Applied);
    let held = Reason::Held { path: GamePath::new("Online/a.dll").unwrap() };
    let outcomes = vec![
        outcome(0, Err(held.clone())),
        outcome(1, Err(Reason::MainFirst)),
        outcome(2, Ok(Done::Patched(version(NEW)))),
    ];
    patched(&mut model, &run(End::Failed(held), outcomes), Until::Applied);
    assert_eq!(updates(&model), [Some(Update::Failed), Some(Update::Needed), None]);
    assert!(model.clients[0].problem.is_some() && model.clients[1].skipped && model.work.download_error.is_none());
    assert!(patch_begins(&mut model, Until::Applied), "and is tried again");
    assert!(model.clients[0].problem.is_none() && !model.clients[1].skipped);
}

#[test]
fn a_patch_that_is_paused_goes_on_where_it_was() {
    let mut model = behind();
    patch_begins(&mut model, Until::Applied);
    stage_begins(&mut model, engine::Stage::Download);
    went_on(&mut model, &at(60, 0.5));
    let stopped = || (0..3).map(|index| outcome(index, Err(Reason::Stopped))).collect::<Vec<_>>();
    patched(&mut model, &run(End::Paused, stopped()), Until::Applied);
    assert_eq!((model.work.patch, model.work.done, model.work.percent), (Patch::Paused, 60, 50));
    assert!(!downloads_by_itself(&model, true), "the user has stopped it");
    assert!(patch_begins(&mut model, Until::Applied));
    assert_eq!(model.work.patch, Patch::Checks);
    // Once all of it is there it only waits to be applied.
    stage_begins(&mut model, engine::Stage::Place);
    patched(&mut model, &run(End::Paused, stopped()), Until::Applied);
    assert_eq!((model.work.patch, model.work.staged), (Patch::New, true));
}

#[test]
fn what_an_earlier_run_has_downloaded_is_counted() {
    let mut model = behind();
    let prepared = Prepared { target: version(NEW), files: 1, of_files: 3, bytes: 90, fetched: 40, to_fetch: 100 };
    let look = Look {
        state: State::Whole,
        kind: Some(engine::Kind::Main),
        version: Some(version(OLD)),
        prepared: Some(prepared),
        unpatchable: None,
        hints: Vec::new(),
    };
    let need =
        Need { slot: slot(0), version: Some(version(OLD)), what: What::Patch { target: version(NEW), download: 60 } };
    let survey = Survey { latest: version(NEW), download: 60, files: 2, clients: vec![need] };
    model.settings.download = false;
    surveyed(&mut model, &survey, &[(0, look.clone())]);
    assert_eq!((model.work.patch, model.work.done, model.work.total), (Patch::Paused, 40, Some(100)));
    // It goes on by itself where patches are downloaded by themselves.
    model.settings.download = true;
    surveyed(&mut model, &survey, &[(0, look)]);
    assert_eq!((model.work.patch, model.work.percent), (Patch::New, 40));
    assert!(downloads_by_itself(&model, false));
}

#[test]
fn a_patch_nobody_is_left_for_is_let_go_of() {
    let mut model = behind();
    patch_begins(&mut model, Until::Applied);
    let full = Reason::NotEnoughSpace { drive: PathBuf::from(r"D:\"), needed: 2, free: 1 };
    patched(&mut model, &run(End::Refused(full.clone()), vec![outcome(2, Err(full))]), Until::Applied);
    for (slot, client) in model.clients.iter_mut().enumerate() {
        (client.version, client.update) = (Some(NEW), client.update.filter(|_| slot == 2));
    }
    without_targets(&mut model);
    assert_eq!(model.work.patch, Patch::Failed, "3클 is left");
    let gone = Look {
        state: State::Gone { drive: false },
        kind: None,
        version: None,
        prepared: None,
        unpatchable: None,
        hints: Vec::new(),
    };
    looked(&mut model, 2, &gone);
    without_targets(&mut model);
    assert_eq!(model.work.patch, Patch::None);
}

fn damage(path: &str, mend: Mend) -> Damage {
    Damage { path: GamePath::new(path).unwrap(), what: Differs::Contents, mend }
}

fn checked(end: End, damaged: [Vec<Damage>; 3]) -> Checked {
    let clients = damaged.into_iter().enumerate().map(|(index, damaged)| ClientCheck {
        slot: slot(index),
        version: Some(version(NEW)),
        good: 1000,
        damaged,
        unknown: 0,
        unread: 0,
        failed: None,
    });
    Checked { end, clients: clients.collect() }
}

#[test]
fn a_check_says_what_it_has_found() {
    let mut model = behind();
    assert!(!check_begins(&mut model, &[0, 1, 2]), "the patch comes first");
    model.clients.iter_mut().for_each(|client| client.update = None);
    forget_transfer(&mut model);
    assert!(check_begins(&mut model, &[0, 1, 2]) && !check_begins(&mut model, &[0, 1, 2]));
    let said = scanned(&mut model, &checked(End::Done, Default::default())).unwrap();
    assert_eq!((said.title.as_str(), said.note.as_str()), ("게임 파일 이상 없음", "3,000개 확인"));

    check_begins(&mut model, &[0, 1, 2]);
    let damaged = [
        vec![damage("Online/a.dll", Mend::Alone { bytes: 5 }), damage("Assets/b", Mend::Block { block: 7, bytes: 30 })],
        vec![damage("Assets/c", Mend::Block { block: 7, bytes: 30 })],
        vec![],
    ];
    assert_eq!(scanned(&mut model, &checked(End::Done, damaged)), None, "the cards say it");
    let paths: Vec<&str> = model.clients[0].damage.iter().map(|damage| damage.path.as_str()).collect();
    assert_eq!((paths, model.damaged()), (vec![r"Online\a.dll", r"Assets\b"], vec![0, 1]));
    assert_eq!(model.to_mend(), 35, "what comes in one piece is downloaded once");

    assert!(patch_begins(&mut model, Until::Applied) && model.work.repair);
    assert_eq!(model.work.total, Some(35));
    stage_begins(&mut model, engine::Stage::Apply(slot(0)));
    assert!(model.clients[0].repairs);
    let mended = vec![outcome(0, Ok(Done::Mended(2))), outcome(1, Ok(Done::Mended(1)))];
    let said = patched(&mut model, &run(End::Done, mended), Until::Applied).unwrap();
    assert_eq!((said.title.as_str(), model.damaged().len()), ("본클, 2클 파일 복구 완료", 0));

    check_begins(&mut model, &[0, 1, 2]);
    let said = scanned(&mut model, &checked(End::Failed(no_answer()), Default::default())).unwrap();
    assert!(said.failed && said.note == "서버 응답 없음");
}

#[test]
fn a_check_that_is_cut_short_leaves_what_was_known_before() {
    let mut model = behind();
    model.clients.iter_mut().for_each(|client| client.update = None);
    forget_transfer(&mut model);
    let bad = || vec![damage("Online/a.dll", Mend::Alone { bytes: 5 })];
    check_begins(&mut model, &[0, 1, 2]);
    scanned(&mut model, &checked(End::Done, [bad(), bad(), bad()]));
    // 본클 is right by now, and the others were not gone through.
    let mut found = checked(End::Paused, Default::default());
    found.clients.truncate(1);
    check_begins(&mut model, &[0, 1, 2]);
    assert_eq!(scanned(&mut model, &found), None);
    assert_eq!(model.damaged(), [1, 2]);
    // One that could not be gone through is named.
    let mut found = checked(End::Failed(no_answer()), Default::default());
    found.clients[2].failed = Some(no_answer());
    check_begins(&mut model, &[0, 1, 2]);
    assert_eq!(scanned(&mut model, &found).unwrap().title, "3클 파일 검사 실패");
    assert_eq!(model.damaged(), [2]);
}

#[test]
fn files_nobody_could_read_are_not_said_to_be_well() {
    let mut model = behind();
    model.clients.iter_mut().for_each(|client| client.update = None);
    forget_transfer(&mut model);
    model.clients[0].unsure = true;
    let mut found = checked(End::Done, Default::default());
    found.clients[0].unread = 2;
    check_begins(&mut model, &[0, 1, 2]);
    let said = scanned(&mut model, &found).unwrap();
    assert_eq!(
        (said.title.as_str(), said.note.as_str(), said.failed),
        ("게임 파일 2개 확인 실패", "다른 프로그램에서 파일 사용 중", true)
    );
    assert_eq!(model.unsure(), [0], "it is checked once more before it is used");
    found.clients[0].unread = 0;
    check_begins(&mut model, &[0, 1, 2]);
    assert!(!scanned(&mut model, &found).unwrap().failed && model.unsure().is_empty());
}

/// A folder that is wrong for something else has nothing to do with why a patch has failed.
#[test]
fn why_a_patch_failed_is_said_beside_a_broken_folder() {
    let mut model = behind();
    let broken = look(State::Broken(Broken::Missing { what: "Run.exe" }), Vec::new());
    looked(&mut model, 2, &broken);
    assert!(model.clients[2].problem.is_some() && patch_begins(&mut model, Until::Applied));
    let failed: Vec<_> = (0..2).map(|index| outcome(index, Err(no_answer()))).collect();
    patched(&mut model, &run(End::Failed(no_answer()), failed), Until::Applied);
    assert_eq!(model.work.download_error.as_ref().unwrap().short, "서버 응답 없음");
}

/// The screen that installs the game takes the place of one on which a client was not made.
#[test]
fn an_install_is_not_mistaken_for_what_was_left_of_a_client() {
    let mut model = behind();
    let failed = Stage::NotMade(Why::just("여유 공간 부족"));
    let left = Create { slot: 2, path: folder(2), stage: failed, away: true, ..Create::default() };
    model.create = Some(Create { stage: Stage::Makes(3), ..left.clone() });
    assert!(!install_opens(&mut model, r"C:\Game".into()), "what goes on is not lost");
    model.create = Some(left);
    looked(&mut model, 0, &look(State::Gone { drive: true }, Vec::new()));
    assert!(install_opens(&mut model, r"C:\Game".into()) && model.create.is_none());
}

fn look(state: State, hints: Vec<Hint>) -> Look {
    let (kind, version) = (Some(engine::Kind::Linked), Some(version(NEW)));
    Look { state, kind, version, prepared: None, unpatchable: None, hints }
}

#[test]
fn a_client_something_else_has_changed_is_checked_before_anything_is_patched() {
    let mut model = behind();
    looked(&mut model, 0, &look(State::Broken(Broken::ChangedOutside), Vec::new()));
    assert!(model.clients[0].unsure && model.clients[0].folder.usable().is_some());
    let need = |index, what| Need { slot: slot(index), version: Some(version(OLD)), what };
    let refused = || What::Refused(Reason::Broken(Broken::ChangedOutside));
    let patch = What::Patch { target: version(NEW), download: 100 };
    let clients = vec![need(0, refused()), need(1, What::Refused(Reason::MainFirst)), need(2, patch)];
    surveyed(&mut model, &Survey { latest: version(NEW), download: 100, files: 3, clients }, &[]);
    let needed = Some(Update::Needed);
    assert_eq!((model.work.patch, updates(&model)), (Patch::None, [None, needed, needed]));
    assert!(!patch_begins(&mut model, Until::Applied) && !downloads_by_itself(&model, true));
    assert_eq!(model.unsure(), [0]);

    assert!(check_begins(&mut model, &[0]));
    let mut found = checked(End::Done, [vec![damage("Online/a.dll", Mend::Alone { bytes: 5 })], vec![], vec![]]);
    found.clients.truncate(1);
    assert_eq!(scanned(&mut model, &found), None);
    assert!(model.clients[0].unsure && model.unsure().is_empty(), "what is damaged is known");
    assert!(patch_begins(&mut model, Until::Applied) && model.work.repair && model.targets() == [0]);
    patched(&mut model, &run(End::Done, vec![outcome(0, Ok(Done::Mended(1)))]), Until::Applied);
    looked(&mut model, 0, &look(State::Whole, Vec::new()));
    assert!(!model.clients[0].unsure && model.damaged().is_empty());
}

#[test]
fn what_something_has_taken_away_from_a_patch_is_repaired() {
    let mut model = behind();
    patch_begins(&mut model, Until::Applied);
    let incomplete = Reason::Incomplete { paths: vec![GamePath::new("Online/a.dll").unwrap()] };
    let outcomes = vec![
        outcome(0, Err(incomplete.clone())),
        outcome(1, Ok(Done::Patched(version(NEW)))),
        outcome(2, Ok(Done::Patched(version(NEW)))),
    ];
    assert_eq!(patched(&mut model, &run(End::Failed(incomplete), outcomes), Until::Applied), None);
    assert_eq!((model.work.patch, updates(&model), model.damaged()), (Patch::None, [None; 3], vec![0]));
    assert!(model.clients[0].problem.is_none() && model.to_mend() == 0);
    assert!(patch_begins(&mut model, Until::Applied) && model.work.repair);
    assert_eq!(model.work.total, None, "how much there is to download is not known yet");
    // It is looked for first, and the repair goes on with what is found.
    checks_first(&mut model, &[0]);
    assert!(model.work.scan.is_some() && !model.work.repair);
    let mut found = checked(End::Done, [vec![damage("Online/a.dll", Mend::Alone { bytes: 5 })], vec![], vec![]]);
    found.clients.truncate(1);
    scanned(&mut model, &found);
    assert!(patch_begins(&mut model, Until::Applied) && model.work.total == Some(5));
}

#[test]
fn a_client_that_is_behind_is_not_run_before_it_is_known_what_to_patch() {
    let mut model = behind();
    model.clients.iter_mut().for_each(|client| client.update = None);
    forget_transfer(&mut model);
    model.clients[2].version = Some(NEW);
    falls_behind(&mut model);
    assert_eq!(updates(&model), [Some(Update::Needed), Some(Update::Needed), None]);
    assert_eq!((model.work.patch, model.work.total, model.work.target), (Patch::New, None, Some(NEW)));
    assert!(patch_begins(&mut model, Until::Applied), "and can be patched");
    model.latest.version = Some(NEW + 1);
    let before = model.clone();
    falls_behind(&mut model);
    assert_eq!(model, before, "what goes on is not touched");
}

#[test]
fn a_client_that_is_behind_is_never_said_to_be_ready() {
    let status = |model: &Model, slot: Slot| crate::view::snapshot(model, 0).clients[slot].status.text.clone();
    let mut model = behind();
    // 본클 is of the new version already, and was mixed up on the way there.
    model.clients.iter_mut().for_each(|client| client.update = None);
    forget_transfer(&mut model);
    looked(&mut model, 0, &look(State::Broken(Broken::ChangedOutside), vec![]));
    model.clients[0].version = Some(NEW);
    falls_behind(&mut model);
    assert_eq!((model.work.patch, updates(&model)[1]), (Patch::None, Some(Update::Needed)));
    assert_eq!((status(&model, 0).as_str(), status(&model, 1).as_str()), ("파일 검사 필요", "패치 필요"));
    let mut found = checked(End::Done, [vec![damage("a", Mend::Alone { bytes: 5 })], vec![], vec![]]);
    found.clients.truncate(1);
    scanned(&mut model, &found);
    falls_behind(&mut model);
    assert!(patch_begins(&mut model, Until::Applied) && model.work.repair, "what is damaged comes first");
    let mended = vec![outcome(0, Ok(Done::Mended(1)))];
    assert_eq!(patched(&mut model, &run(End::Done, mended), Until::Applied).unwrap().title, "본클 파일 복구 완료");
    falls_behind(&mut model);
    assert_eq!((model.work.patch, updates(&model)), (Patch::New, [None, Some(Update::Needed), Some(Update::Needed)]));

    // One that was made a moment ago is not known yet, and does not wait for the server's
    // answer once it is.
    model.work.patch = Patch::Failed;
    give_folder(&mut model, 2, r"D:\Other".into());
    assert_eq!((status(&model, 2).as_str(), model.run_lock(2).as_deref()), ("상태 확인 중", Some("상태 확인 중")));
    model.clients[2].version = Some(OLD);
    falls_behind(&mut model);
    assert_eq!((status(&model, 2).as_str(), model.work.patch), ("패치 필요", Patch::Failed));
}

#[test]
fn a_linked_client_follows_what_was_changed_in_the_main_one() {
    let mut model = behind();
    let changed = || Hint::MainChanged { paths: vec![GamePath::new("Gersang.exe").unwrap()] };
    looked(&mut model, 1, &look(State::Whole, vec![changed()]));
    assert_eq!(fits_by_itself(&model), None, "the patch comes first");
    model.clients.iter_mut().for_each(|client| client.update = None);
    forget_transfer(&mut model);
    assert_eq!(fits_by_itself(&model), Some(1));
    model.clients[2].live = true;
    assert_eq!(fits_by_itself(&model), None, "nobody is disturbed");
    model.clients[2].live = false;
    assert!(fit_begins(&mut model, 1) && !fit_begins(&mut model, 1));
    assert_eq!((model.work.patch, model.run_lock(1).as_deref()), (Patch::Applies(1), Some("게임 패치 중")));
    let done = vec![outcome(1, Ok(Done::Patched(version(NEW))))];
    let said = patched(&mut model, &run(End::Done, done), Until::Applied).unwrap();
    assert_eq!((said.title.as_str(), updates(&model)), ("2클 패치 완료", [None; 3]));
    assert_eq!(fits_by_itself(&model), None);
}

#[test]
fn a_mistake_in_the_app_leaves_nothing_hanging() {
    let mut model = behind();
    patch_begins(&mut model, Until::Applied);
    stage_begins(&mut model, engine::Stage::Apply(slot(0)));
    broken_off(&mut model);
    assert_eq!((model.work.patch, updates(&model)), (Patch::Failed, [Some(Update::Needed); 3]));
    assert!(patch_begins(&mut model, Until::Applied));
    for (stage, failed) in
        [(Stage::Makes(4), "NotMade"), (Stage::Adopts(4), "NotAdopted"), (Stage::Deletes, "NotDeleted")]
    {
        let mut model = behind();
        model.create = Some(Create { slot: 1, stage, ..Create::default() });
        broken_off(&mut model);
        assert!(format!("{:?}", model.create.unwrap().stage).starts_with(failed));
    }
    let mut model = Model { pc: Some(Pc::Home), ..Model::default() };
    for (stage, failed) in [(InstallStage::Runs, "Failed"), (InstallStage::Deletes, "NotDeleted")] {
        model.install = None;
        install_opens(&mut model, "C:\\x".into());
        model.install.as_mut().unwrap().stage = stage;
        broken_off(&mut model);
        assert!(format!("{:?}", model.install.as_ref().unwrap().stage).starts_with(failed));
    }
    let mut model = behind();
    model.work.recovery = Some((0, Recovery::Runs));
    broken_off(&mut model);
    assert!(matches!(model.work.recovery, Some((0, Recovery::Failed(_)))));
}

#[test]
fn a_new_client_gets_the_next_account_that_no_client_has() {
    let mut model = Model { pc: Some(Pc::Home), ..Model::default() };
    let [first, second, _] = ["본캐", "부캐", "창고"].map(|name| model.add_account(name, "", [0; 16], None).unwrap());
    let accounts = |model: &Model| model.clients.each_ref().map(|client| client.account);
    assert_eq!(accounts(&model), [None; 3]);
    give_folder(&mut model, 0, folder(0));
    give_folder(&mut model, 1, folder(1));
    assert_eq!(accounts(&model), [Some(first), Some(second), None]);
    assert_eq!(model.presets[0].accounts, accounts(&model));

    // Where the user has taken it away, another folder brings none.
    model.assign(Some(1), None);
    give_folder(&mut model, 1, r"E:\Gersang2".into());
    assert_eq!(accounts(&model), [Some(first), None, None]);
    give_folder(&mut model, 2, folder(2));
    assert_eq!(accounts(&model), [Some(first), None, Some(second)]);
}

#[test]
fn a_client_whose_folder_is_deleted_keeps_its_account() {
    let mut model = behind();
    let id = model.add_account("부캐1", "", [0; 16], Some(1)).unwrap();
    create_opens(&mut model, 1, true, folder(1));
    ground_is_known(&mut model, folder(1), Ground { kind: Kind::Client { copy: false }, ..Ground::default() }, 0);
    model.clients[1].update = None;
    assert!(deletion_begins(&mut model) && !deletion_begins(&mut model));
    assert!(deleted(&mut model, Path::new(&folder(1).to_uppercase()), Ok(true)));
    assert_eq!((&model.clients[1].folder, model.clients[1].account), (&Folder::None, Some(id)));
    let create = model.create.as_ref().unwrap();
    assert!(!create.changing && create.stage == Stage::Looks);
    ground_is_known(&mut model, folder(1), Ground { usable: true, links: true, ..Ground::default() }, 0);
    assert_eq!(model.create.as_ref().unwrap().ground.kind, Kind::Removed);
}

#[test]
fn an_install_that_is_stopped_for_good_can_be_gone_on_with() {
    let mut model = Model { pc: Some(Pc::Home), ..Model::default() };
    assert!(install_opens(&mut model, r"C:\Game".into()));
    ground_is_known(&mut model, r"C:\Game".into(), Ground { usable: true, free: 100, ..Ground::default() }, 7);
    assert_eq!((model.install.as_ref().unwrap().done, model.install.as_ref().unwrap().asks), (7, true));
    size_is_known(&mut model, Some((50, 90)));
    let install = model.install.as_ref().unwrap();
    assert_eq!((install.total, install.room, install.asks), (50, 90, false));
    assert!(install_begins(&mut model) && !install_begins(&mut model));
    installs(&mut model, &at(20, 0.02));
    assert_eq!(model.install.as_ref().unwrap().done, 0, "nothing is counted before it is known what there is");
    install_goes_to(&mut model, engine::Stage::Unpack);
    installs(&mut model, &at(20, 0.2));
    installs(&mut model, &Progress { overall: 0.1, ..Progress::default() });
    let install = model.install.as_ref().unwrap();
    assert_eq!((install.done, install.percent, install.all_files), (20, 20, 3), "it does not go back");
    screen_closes(&mut model);
    assert!(model.install.is_some(), "it goes on");
    install_stops(&mut model);
    assert_eq!(model.install.as_ref().unwrap().stage, InstallStage::Stops);
    installed(&mut model, Path::new(r"C:\Game"), &End::Paused, false);
    assert_eq!((model.install.as_ref(), model.unfinished.as_deref()), (None, Some(r"C:\Game")));
    install_opens(&mut model, r"C:\Game".into());
    install_begins(&mut model);
    installed(&mut model, Path::new(r"C:\Game"), &End::Done, true);
    assert_eq!((model.unfinished.as_deref(), model.clients[0].folder.usable()), (None, Some(r"C:\Game")));
}

#[test]
fn a_file_that_was_taken_away_is_told_of_until_it_is_back() {
    let mut model = behind();
    let gone = |model: &Model| model.clients[0].damage.iter().map(|damage| damage.path.clone()).collect::<Vec<_>>();
    taken_away(&mut model, 0, vec![r"Online\a.dll".into(), "Run.exe".into()]);
    assert_eq!((gone(&model).len(), model.damaged()), (2, vec![0]));
    taken_away(&mut model, 0, vec!["Run.exe".into()]);
    assert_eq!(gone(&model), ["Run.exe"]);
    taken_away(&mut model, 0, Vec::new());
    assert!(model.damaged().is_empty());

    // What a check has found is there until it is repaired.
    scanned(&mut model, &checked(End::Done, [vec![damage("Assets/b", Mend::Alone { bytes: 5 })], vec![], vec![]]));
    taken_away(&mut model, 0, Vec::new());
    taken_away(&mut model, 0, vec!["Run.exe".into()]);
    assert_eq!(gone(&model), [r"Assets\b"]);
}

#[test]
fn an_install_goes_on_by_itself_once_the_server_is_there_again() {
    let mut model = Model { pc: Some(Pc::Home), ..Model::default() };
    let dir = Path::new(r"C:\Game");
    install_opens(&mut model, r"C:\Game".into());
    size_is_known(&mut model, Some((50, 90)));
    let away = || Reason::Server(ServerError::NoAnswer("status 503".into()));
    let disk = Reason::NotEnoughSpace { drive: r"C:\".into(), needed: 2, free: 1 };
    for (why, goes_on) in [(away(), true), (disk, false), (away(), true)] {
        assert!(install_begins(&mut model) && !installs_by_itself(&model));
        assert_eq!(model.install.as_ref().unwrap().total, 0, "it is not known yet what there is to do");
        installed(&mut model, dir, &End::Failed(why), false);
        assert_eq!(installs_by_itself(&model), goes_on);
    }
    model.clients[1].live = true;
    assert!(!installs_by_itself(&model), "nobody is kept from playing");
}

#[test]
fn an_install_that_is_stopped_at_its_last_patches_has_made_a_client() {
    for (stops, taken) in [(true, Some(r"C:\Game")), (false, None)] {
        let mut model = Model { pc: Some(Pc::Home), ..Model::default() };
        install_opens(&mut model, r"C:\Game".into());
        install_begins(&mut model);
        install_goes_to(&mut model, engine::Stage::Download);
        if stops {
            install_stops(&mut model);
        }
        installed(&mut model, Path::new(r"C:\Game"), &End::Paused, true);
        assert_eq!(model.clients[0].folder.usable(), taken);
        assert_eq!(model.install.is_some(), !stops, "one that is paused goes on as what it was");
    }
}

#[test]
fn what_is_downloaded_never_seems_to_be_less() {
    let mut model = behind();
    assert!(patch_begins(&mut model, Until::Applied));
    // The server has not said yet how much there is.
    went_on(&mut model, &Progress::default());
    assert_eq!((model.work.done, model.work.total), (0, Some(100)));
    stage_begins(&mut model, engine::Stage::Download);
    went_on(&mut model, &at(40, 0.3));
    patched(&mut model, &run(End::Paused, Vec::new()), Until::Applied);
    assert!(patch_begins(&mut model, Until::Applied));
    // It begins to count anew, and what it reads first is what it has.
    stage_begins(&mut model, engine::Stage::Resume);
    went_on(&mut model, &at(5, 0.01));
    assert_eq!((model.work.percent, model.work.done, model.work.total), (30, 40, Some(100)));
    stage_begins(&mut model, engine::Stage::Download);
    went_on(&mut model, &at(41, 0.35));
    assert_eq!((model.work.percent, model.work.done, model.work.total), (35, 41, Some(100)));
}
