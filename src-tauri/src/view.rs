//! What the main window shows, worked out from what the app knows. The pages draw it and
//! decide nothing: every word, every button and every reason why one cannot be pressed is
//! made here. The types are those of `src/types.ts`.

use serde::Serialize;

use crate::model::{
    Account, AppUpdateState, CLIENTS, Client, Damage, Folder, Link, Login, LoginTrouble, Model, Pc, Position, Preset,
    Settings, Slot, Start, Update, Why,
};
use crate::news::News;
use crate::words::{self, list};
use crate::work::{
    Create, Ground, Install, InstallStage, InstallStep, Kind, Patch, Recovery, Stage, Work, making_what, making_words,
    turn,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Tone {
    Muted,
    Ready,
    Good,
    Warn,
    Bad,
}

/// A state in words, with the icon and the tone it is drawn in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Word {
    pub text: String,
    pub icon: &'static str,
    pub tone: Tone,
    /// What there is to say of it in full.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tip: String,
}

fn word(text: impl Into<String>, icon: &'static str, tone: Tone) -> Word {
    Word { text: text.into(), icon, tone, tip: String::new() }
}

fn goes_on(text: impl Into<String>) -> Word {
    word(text, "loader", Tone::Muted)
}

fn waits(text: impl Into<String>) -> Word {
    word(text, "triangle-alert", Tone::Warn)
}

/// Why something cannot be done now. `None` where it can be.
type Off = Option<String>;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub revision: u64,
    pub pc: Option<Pc>,
    pub app: AppView,
    pub closing: String,
    pub settings: Settings,
    pub accounts: Vec<AccountView>,
    pub presets: Vec<Preset>,
    pub preset: u32,
    pub presets_off: Off,
    pub links: Vec<Link>,
    pub versions: Versions,
    pub news: News,
    pub clients: [ClientView; 3],
    pub foot: Foot,
    pub mark: &'static str,
    pub create: Option<CreateView>,
    pub install: Option<InstallView>,
    pub folders: [FolderRow; 3],
    pub check_off: Off,
    pub positions: Positions,
    pub logins_kept: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AppView {
    pub version: &'static str,
    pub update: Option<AppUpdateView>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AppUpdateView {
    pub version: String,
    pub state: &'static str,
    pub percent: u8,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountView {
    pub id: u32,
    pub name: String,
    pub user: String,
    pub saved: bool,
    pub login: &'static str,
    pub word: Word,
    pub otp_error: &'static str,
    pub slot: Option<Slot>,
    pub busy: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Versions {
    pub main: Option<String>,
    pub latest: Option<String>,
    pub at: String,
    pub asking: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientView {
    pub name: &'static str,
    pub made: bool,
    pub live: bool,
    pub account: Option<u32>,
    pub login: Option<Word>,
    pub otp: bool,
    pub account_off: Off,
    pub path: String,
    pub path_name: String,
    pub status: Word,
    pub stripe: &'static str,
    pub reason: Option<Reason>,
    pub action: Action<ClientAct>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Reason {
    pub text: String,
    pub tone: Tone,
    pub tip: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Action<Act> {
    pub does: Act,
    pub label: &'static str,
    pub off: Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ClientAct {
    Run,
    CancelRun,
    Show,
    Sign,
    Create,
    Folder,
    InstallStop,
    Starter,
    Account,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FootAct {
    RunAll,
    StopAll,
    AddAccount,
    Patch,
    PatchPause,
    Recover,
    Check,
    ScanCancel,
    InstallOpen,
    InstallPause,
    CreateCancel,
    Create,
    Install,
    None,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Foot {
    pub title: String,
    pub look: &'static str,
    pub tone: &'static str,
    pub note: String,
    pub tip: String,
    pub percent: u8,
    pub failed: bool,
    pub size: Option<Size>,
    pub action: Action<FootAct>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Size {
    pub done: String,
    pub total: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Check {
    pub text: String,
    pub bad: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Found {
    pub text: String,
    pub bad: bool,
    pub removable: bool,
    pub deleting: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateView {
    pub slot: Slot,
    pub changing: bool,
    pub path: String,
    pub path_error: String,
    pub method: &'static str,
    pub method_off: Off,
    pub drive: Check,
    pub space: Check,
    pub found: Found,
    pub off: Off,
    pub foot: Foot,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallView {
    pub path: String,
    pub path_error: String,
    pub drive: Check,
    pub space: Check,
    pub found: Found,
    pub off: Off,
    pub foot: Foot,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FolderRow {
    pub path: String,
    pub error: String,
    pub makes: bool,
    pub off: Off,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Positions {
    pub save: Off,
    pub restore: Off,
    pub of: [Option<String>; 3],
}

/// As the Explorer counts them: what the app says of a drive is what the user sees there.
const MEGABYTE: u64 = 1 << 20;
const GIGABYTE: u64 = 1 << 30;

/// An amount of bytes, with as many digits as say something.
pub fn amount(bytes: u64) -> String {
    if bytes >= GIGABYTE {
        format!("{}.{} GB", bytes / GIGABYTE, bytes % GIGABYTE * 10 / GIGABYTE)
    } else {
        format!("{} MB", bytes.div_ceil(MEGABYTE))
    }
}

/// The same in gigabytes only, for what is compared with the space on a drive.
fn gigabytes(bytes: u64) -> String {
    let tenths = (bytes * 10).div_ceil(GIGABYTE);
    if tenths >= 1000 { format!("{} GB", tenths / 10) } else { format!("{}.{} GB", tenths / 10, tenths % 10) }
}

/// `number` with a comma between the thousands.
pub fn thousands(number: u32) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

pub fn snapshot(model: &Model, revision: u64) -> Snapshot {
    Snapshot {
        revision,
        pc: model.pc,
        app: app(model),
        closing: if model.closing { model.before_closing().unwrap_or_default() } else { String::new() },
        settings: model.settings(),
        accounts: model.accounts.iter().map(|account| account_view(model, account)).collect(),
        presets: model.presets.clone(),
        preset: model.preset,
        presets_off: model.any_busy().then(|| "클라 사용 중".into()),
        links: model.links.clone(),
        versions: Versions {
            main: model.clients[0].folder.usable().and(model.clients[0].version).map(|version| version.to_string()),
            latest: model.latest.version.map(|version| version.to_string()),
            at: model.latest.at.clone(),
            // It is asked as soon as the app knows where it runs.
            asking: model.latest.asking || model.latest.version.is_none() && !model.latest.failed,
        },
        news: model.news.clone(),
        clients: std::array::from_fn(|slot| client(model, slot)),
        foot: foot(model),
        mark: mark(model),
        create: model.create.as_ref().filter(|create| !create.away).map(|create| create_view(model, create)),
        install: model
            .install
            .as_ref()
            .filter(|install| !install.stage.begun() && !install.away)
            .map(|install| install_view(model, install)),
        folders: std::array::from_fn(|slot| folder_row(model, slot)),
        check_off: model.check_lock(),
        positions: positions(model),
        logins_kept: model.logins_kept(),
    }
}

fn app(model: &Model) -> AppView {
    AppView {
        version: env!("CARGO_PKG_VERSION"),
        update: model.update.as_ref().map(|update| {
            let (state, percent) = match update.state {
                AppUpdateState::Offered => ("offered", 0),
                AppUpdateState::Downloads(percent) => ("downloading", percent),
                AppUpdateState::Ready => ("ready", 100),
                AppUpdateState::Failed => ("failed", 0),
            };
            AppUpdateView { version: update.version.clone(), state, percent }
        }),
    }
}

pub fn trouble(why: LoginTrouble) -> &'static str {
    match why {
        LoginTrouble::Wrong => "아이디 또는 비밀번호 불일치",
        LoginTrouble::Barred => "홈페이지 로그인 제한",
        LoginTrouble::Proof => "휴대폰 본인 인증 필요",
        LoginTrouble::NoAnswer => "홈페이지 응답 없음",
        LoginTrouble::Refused => "로그인 실패",
    }
}

/// Why a client was not started whose account could not be logged in. What the app has no
/// words of its own for is said in those of the homepage.
fn refusal(why: LoginTrouble, said: &str) -> Why {
    match why {
        LoginTrouble::Barred | LoginTrouble::Refused if !said.is_empty() => {
            Why::new(said.split_whitespace().collect::<Vec<_>>().join(" "), said)
        }
        _ => Why::just(trouble(why)),
    }
}

fn login_word(account: &Account) -> Word {
    match account.login {
        // One that logs in by itself has nothing for the user to do.
        Login::Out if account.by_itself() => word("실행 시 자동 로그인", "log-in", Tone::Muted),
        Login::Out => waits("로그인 필요"),
        Login::Failed(LoginTrouble::Proof) => waits(trouble(LoginTrouble::Proof)),
        Login::Failed(why) => Word { tip: account.said.clone(), ..word(trouble(why), "circle-x", Tone::Bad) },
        Login::Pending => goes_on("로그인 중"),
        Login::Otp { .. } => waits("OTP 입력"),
        Login::In => word("로그인 완료", "check", Tone::Good),
    }
}

fn account_view(model: &Model, account: &Account) -> AccountView {
    let slot = model.slot_of(account.id);
    AccountView {
        id: account.id,
        name: account.name.clone(),
        user: account.user.clone(),
        saved: account.password.is_some(),
        login: match account.login {
            Login::Out | Login::Failed(_) => "out",
            Login::Pending => "pending",
            Login::Otp { .. } => "otp",
            Login::In => "in",
        },
        word: login_word(account),
        otp_error: if account.login == (Login::Otp { wrong: true }) { "OTP 불일치" } else { "" },
        slot,
        busy: slot.is_some_and(|slot| model.clients[slot].busy()),
    }
}

/// The folder the user has picked for the game that is none, and why. As long as the game has
/// one, that is the one to speak of.
fn rejected(model: &Model, slot: Slot) -> Option<&(String, String)> {
    model.rejected.as_ref().filter(|_| slot == 0 && model.clients[0].folder.usable().is_none())
}

/// The state of a client, the line along the upper edge of its card and the word under its
/// path. They are made together, so that all three speak of the same thing.
fn card(model: &Model, slot: Slot) -> (Word, &'static str, Option<Reason>) {
    let (work, client) = (&model.work, &model.clients[slot]);
    let plain = |state: Word| (state, "", None);
    let active = |text: &str| (goes_on(text), "opening", None);
    let warn = |text: &str, note: String, tone: Tone| {
        (waits(text), "waiting", (!note.is_empty()).then_some(Reason { text: note, tone, tip: String::new() }))
    };
    let fail = |text: &str, why: &Why| {
        let reason = Reason { text: why.short.clone(), tone: Tone::Bad, tip: why.full.clone() };
        (word(text, "circle-x", Tone::Bad), "failed", (!why.short.is_empty()).then_some(reason))
    };

    if work.starting {
        return active("상태 확인 중");
    }
    let recovery = work.recovery.as_ref().filter(|(owner, _)| *owner == slot).map(|(_, recovery)| recovery);
    if recovery == Some(&Recovery::Runs) {
        return active("중단된 패치 정리 중");
    }
    if client.update == Some(Update::Applies) {
        return active("패치 적용 중");
    }
    if client.repairs {
        return active("파일 복구 중");
    }
    if let Some(create) = model.making_of(slot) {
        return active(making_what(create));
    }
    if work.taking && slot == 0 {
        return active("게임 폴더 확인 중");
    }
    if model.clearing() && slot == 0 {
        return active("설치 폴더 삭제 중");
    }
    if let Some(install) = model.installing().filter(|_| slot == 0) {
        return match &install.stage {
            InstallStage::Failed(_) => fail("게임 설치 실패", &Why::default()),
            InstallStage::Paused => plain(word("게임 설치 일시 정지", "pause", Tone::Muted)),
            InstallStage::Stops => active("게임 설치 중단 중"),
            _ => active("게임 설치 중"),
        };
    }
    let picked = rejected(model, slot).map(|(_, why)| why.clone());
    match &client.folder {
        Folder::Gone(_) => {
            let text = if slot == 0 { "게임 폴더 없음" } else { "클라 폴더 없음" };
            return warn(text, picked.unwrap_or_default(), Tone::Bad);
        }
        Folder::None if slot == 0 => {
            let reason = picked.map(|text| Reason { text, tone: Tone::Bad, tip: String::new() });
            return (word("게임 폴더 미지정", "minus", Tone::Muted), "", reason);
        }
        Folder::Broken(_) => {
            let why = picked.map(Why::just).or(client.problem.clone());
            return fail("클라 폴더 손상", &why.unwrap_or_default());
        }
        _ => {}
    }
    match recovery {
        Some(Recovery::Waits { why, .. }) => {
            let (state, stripe, reason) = warn("중단된 패치 정리 대기 중", why.short.clone(), Tone::Warn);
            return (state, stripe, reason.map(|reason| Reason { tip: why.full.clone(), ..reason }));
        }
        Some(Recovery::Failed(why)) => return fail("중단된 패치 정리 실패", why),
        _ => {}
    }
    if client.unsure && client.damage.is_empty() {
        return warn("파일 검사 필요", "중단된 패치 이후 파일 변경".into(), Tone::Warn);
    }
    match client.update {
        Some(Update::Failed) => return fail("패치 실패", &client.problem.clone().unwrap_or_default()),
        Some(Update::Needed) => {
            let (note, tone) = if client.skipped {
                ("본클 패치 후 진행".into(), Tone::Warn)
            } else if client.cleaned {
                ("중단된 패치 정리 완료".into(), Tone::Muted)
            } else if client.renewed {
                ("패치 파일 갱신".into(), Tone::Warn)
            } else {
                // Which version it has is said where it is not the one shown above for 본클.
                let own = client.version.filter(|_| slot != 0 && client.version != model.clients[0].version);
                (own.map(|version| format!("게임 버전 {version}")).unwrap_or_default(), Tone::Muted)
            };
            return warn("패치 필요", note, tone);
        }
        Some(Update::Waits) => return plain(word("패치 대기 중", "minus", Tone::Muted)),
        Some(Update::Done) => return plain(word("패치 완료", "check", Tone::Good)),
        _ => {}
    }
    match &client.start {
        Start::LogsIn => {
            let otp = model.account_of(slot).is_some_and(|account| matches!(account.login, Login::Otp { .. }));
            return if otp { warn("OTP 입력", String::new(), Tone::Warn) } else { active("로그인 중") };
        }
        Start::Queued => return plain(word("실행 대기 중", "minus", Tone::Muted)),
        Start::Opens => return active("실행 준비 중"),
        _ => {}
    }
    if client.live {
        return (word("실행 중", "circle-play", Tone::Good), "live", None);
    }
    match &client.start {
        Start::Failed(why) => return fail("클라 실행 실패", why),
        Start::NoLogin => {
            let why = model.account_of(slot).and_then(|account| match account.login {
                Login::Failed(why) => Some(refusal(why, &account.said)),
                _ => None,
            });
            return fail("클라 실행 실패", &why.unwrap_or_default());
        }
        Start::NoStarter => {
            let full = "거상 홈페이지 자료실에서 게임 실행기(GersangGameStarter) 설치 필요";
            return fail("클라 실행 실패", &Why::new("게임 실행기 미설치", full));
        }
        _ => {}
    }
    if !client.damage.is_empty() {
        let files = damage_list(&[client]);
        return match &client.problem {
            None => fail("파일 손상", &Why::new(damage_words(&[client]), files)),
            Some(why) => fail("파일 복구 실패", &Why::new(why.short.as_str(), format!("{}\n{files}", why.full).trim())),
        };
    }
    if client.folder.usable().is_some() && client.version.is_none() {
        return active("상태 확인 중");
    }
    // What was tried with its folder and did not work is said once nothing else is.
    let left = model.create.as_ref().filter(|create| create.slot == slot && create.away && create.stage.failed());
    if client.folder.usable().is_some() {
        let reason = left.map(|_| Reason { text: "폴더 변경 실패".into(), tone: Tone::Bad, tip: String::new() });
        return (word("준비 완료", "check", Tone::Ready), "", reason);
    }
    let Some(left) = left else { return plain(word("생성 전", "minus", Tone::Muted)) };
    if left.only_unfit() {
        return warn("검사 오류", left.to_change().unwrap_or_default().into(), Tone::Warn);
    }
    match &left.stage {
        Stage::NotAdopted(why) => fail("클라 폴더 검사 실패", why),
        Stage::NotDeleted(why) => fail("폴더 삭제 실패", why),
        Stage::NotMade(why) => fail("클라 생성 실패", why),
        _ => plain(word("생성 전", "minus", Tone::Muted)),
    }
}

/// All that is damaged in some clients, and whether it is only that files are gone.
fn damage_of<'a>(clients: &[&'a Client]) -> (Vec<&'a Damage>, bool) {
    let damage: Vec<&Damage> = clients.iter().flat_map(|client| &client.damage).collect();
    let gone = damage.iter().all(|damage| damage.load.is_none());
    (damage, gone)
}

fn damage_words(clients: &[&Client]) -> String {
    let (damage, gone) = damage_of(clients);
    if gone { words::gone(damage.len()) } else { format!("손상 파일 {}개", damage.len()) }
}

fn damage_list(clients: &[&Client]) -> String {
    let (damage, gone) = damage_of(clients);
    let paths = damage.iter().map(|damage| damage.path.as_str());
    if gone { words::gone_list(paths) } else { list(paths) }
}

fn client(model: &Model, slot: Slot) -> ClientView {
    let client = &model.clients[slot];
    let account = model.account_of(slot);
    let login = account.map(login_word);
    let (status, stripe, reason) = card(model, slot);
    // What its account says already is not said twice.
    let reason = reason.filter(|reason| login.as_ref().is_none_or(|login| login.text != reason.text));
    let away = model.create.as_ref().filter(|create| create.slot == slot && create.away);
    let path = model
        .making_of(slot)
        .map(|create| create.path.as_str())
        .or_else(|| model.installing().filter(|_| slot == 0).map(|install| install.path.as_str()))
        .or_else(|| rejected(model, slot).map(|(path, _)| path.as_str()))
        .or_else(|| client.folder.path())
        .or_else(|| away.map(|create| create.path.as_str()))
        .unwrap_or_default();
    ClientView {
        name: CLIENTS[slot],
        made: client.folder.usable().is_some(),
        live: client.live,
        account: client.account,
        login,
        otp: client.start == Start::LogsIn && account.is_some_and(|account| matches!(account.login, Login::Otp { .. })),
        account_off: if model.work.starting {
            Some("상태 확인 중".into())
        } else if client.busy() {
            Some("클라 사용 중".into())
        } else {
            model.clients[0].folder.usable().is_none().then(|| "게임 폴더 선택 필요".into())
        },
        path: path.into(),
        path_name: if rejected(model, slot).is_some() {
            "선택한 폴더".into()
        } else {
            format!("{} 폴더", CLIENTS[slot])
        },
        status,
        stripe,
        reason,
        action: client_action(model, slot),
    }
}

fn client_action(model: &Model, slot: Slot) -> Action<ClientAct> {
    let client = &model.clients[slot];
    let on = |does, label| Action { does, label, off: None };
    if let Some(create) = model.making_of(slot) {
        let label = match create.stage {
            Stage::Deletes => "폴더 삭제",
            Stage::Adopts(_) => "기존 폴더 사용",
            _ => "생성",
        };
        return Action { does: ClientAct::Create, label, off: Some(making_words(create)) };
    }
    if let Some(install) = model.installing().filter(|_| slot == 0) {
        let stops = install.stage == InstallStage::Stops;
        return Action {
            does: ClientAct::InstallStop,
            label: "설치 중단",
            off: stops.then(|| "게임 설치 중단 중".into()),
        };
    }
    let (does, lock) =
        if slot == 0 { (ClientAct::Folder, model.game_lock()) } else { (ClientAct::Create, model.create_lock(slot)) };
    match client.folder {
        Folder::Gone(_) | Folder::Broken(_) => return Action { does, label: "폴더 변경", off: lock },
        Folder::None => return Action { does, label: if slot == 0 { "폴더 선택" } else { "생성" }, off: lock },
        Folder::There(_) => {}
    }
    if client.starts() {
        return on(ClientAct::CancelRun, "취소");
    }
    if client.live {
        return on(ClientAct::Show, "창 전환");
    }
    if client.start == Start::NoStarter {
        return on(ClientAct::Starter, "설치 페이지 열기");
    }
    let lock = model.run_lock(slot);
    let account = model.account_of(slot);
    let known = account.is_some_and(Account::can_play);
    if lock.is_none()
        && let Some(account) = account.filter(|_| !known)
    {
        // To try it again as it is would only bring it closer to being shut out.
        return if account.by_itself() && account.login == Login::Failed(LoginTrouble::Wrong) {
            on(ClientAct::Account, "계정 정보 수정")
        } else {
            on(ClientAct::Sign, "로그인")
        };
    }
    let off = lock
        .or_else(|| account.is_none().then(|| "계정 선택 필요".into()))
        .or_else(|| (!known).then(|| "로그인 필요".into()));
    let label = if matches!(client.start, Start::Failed(_) | Start::NoLogin) { "다시 시도" } else { "실행" };
    Action { does: ClientAct::Run, label, off }
}

/// A band under the clients, or under an open screen, with nothing drawn over it yet.
fn band(title: impl Into<String>, note: impl Into<String>, does: FootAct, label: &'static str) -> Foot {
    Foot {
        title: title.into(),
        look: "word",
        tone: "",
        note: note.into(),
        tip: String::new(),
        percent: 0,
        failed: false,
        size: None,
        action: Action { does, label, off: None },
    }
}

impl Foot {
    fn tone(self, tone: &'static str) -> Foot {
        Foot { tone, ..self }
    }

    fn off(mut self, off: Off) -> Foot {
        self.action.off = off;
        self
    }

    fn at(self, percent: u8) -> Foot {
        Foot { percent, ..self }
    }

    /// A band that says how far something is, in large figures.
    fn rate(self, percent: u8) -> Foot {
        Foot { title: format!("{percent}%"), look: "rate", percent, ..self }
    }

    fn failed(self) -> Foot {
        Foot { failed: true, tone: "bad", ..self }
    }

    fn size(self, done: Option<u64>, total: Option<u64>) -> Foot {
        let size = total.map(|total| Size { done: done.map(amount).unwrap_or_default(), total: amount(total) });
        Foot { size, ..self }
    }
}

fn run_all(title: impl Into<String>, note: impl Into<String>, off: Off) -> Foot {
    band(title, note, FootAct::RunAll, "클라 전체 실행").off(off)
}

fn foot(model: &Model) -> Foot {
    let work = &model.work;
    if let Some(create) = model.making() {
        return making_foot(create);
    }
    if let Some(install) = model.installing() {
        return install_foot(install);
    }
    if work.starting || work.taking || model.clearing() {
        let words = model.at_work().unwrap_or_default();
        return run_all(words.clone(), "", Some(words));
    }
    match &model.clients[0].folder {
        Folder::Gone(_) => return run_all("게임 폴더 없음", "", Some("게임 폴더 없음".into())).tone("warn"),
        Folder::There(_) => {}
        _ => return band("게임 폴더 없음", "", FootAct::InstallOpen, "게임 설치"),
    }
    if let Some((slot, recovery)) = &work.recovery {
        let title = |rest: &str| format!("{} 중단된 패치 정리{rest}", CLIENTS[*slot]);
        return match recovery {
            Recovery::Runs => {
                let title = title(" 중");
                band(title.clone(), "", FootAct::Recover, "패치 적용").off(Some(title))
            }
            Recovery::Waits { why, .. } => {
                let wanted = why.short.clone();
                let foot = band(title(" 대기 중"), wanted.clone(), FootAct::Recover, "패치 적용");
                Foot { tip: why.full.clone(), ..foot }.tone("warn").off(Some(wanted))
            }
            Recovery::Failed(why) => {
                let foot = band(title(" 실패"), why.short.as_str(), FootAct::Recover, "다시 시도").tone("bad");
                Foot { tip: why.full.clone(), ..foot }
            }
        };
    }
    if model.in_turn {
        return starting_foot(model);
    }
    if let Some(scan) = work.scan {
        let note = format!("{} 게임 파일 검사 중", CLIENTS[scan.slot]);
        return band("", note, FootAct::ScanCancel, "취소").rate(scan.percent);
    }
    // Nothing is patched before it is known what there is.
    let unsure = model.unsure();
    if !unsure.is_empty() {
        let (title, busy) = (format!("{} 파일 검사 필요", model.called(&unsure)), model.check_lock());
        let note = busy.clone().unwrap_or_else(|| "중단된 패치 이후 파일 변경".into());
        return band(title, note, FootAct::Check, "파일 검사").tone("warn").off(busy);
    }
    if work.patch != Patch::None || !model.damaged().is_empty() {
        return patch_foot(model, work);
    }
    let able = (0..3).any(|slot| model.can_run(slot));
    let none = model.accounts.is_empty();
    let why = if model.starting() { "클라 실행 중" } else { "실행 가능한 클라 없음" };
    let off = (!able).then(|| why.to_string());
    if let Some(said) = &work.result {
        let (title, note) = (said.title.as_str(), said.note.as_str());
        let foot =
            if none { band(title, note, FootAct::AddAccount, "계정 등록") } else { run_all(title, note, off) };
        return if said.failed { foot.tone("bad") } else { foot.tone("good").at(100) };
    }
    if none {
        return band("등록된 계정 없음", "", FootAct::AddAccount, "계정 등록");
    }
    let live = live(model);
    let note = if live == 0 && !able && !model.starting() {
        "계정 선택 또는 로그인 필요"
    } else {
        "실행 중인 클라 수"
    };
    Foot { look: "count", ..run_all(format!("{live}/3"), note, off) }
}

fn live(model: &Model) -> usize {
    model.clients.iter().filter(|client| client.live).count()
}

fn starting_foot(model: &Model) -> Foot {
    let stop = |title: String, note: &str| band(title, note, FootAct::StopAll, "취소");
    let otp = turn(model)
        .filter(|slot| model.account_of(*slot).is_some_and(|account| matches!(account.login, Login::Otp { .. })));
    match otp {
        Some(slot) => stop("OTP 입력 대기".into(), CLIENTS[slot]).tone("warn"),
        None => Foot { look: "count", ..stop(format!("{}/3", live(model)), "클라 순차 실행 중") },
    }
}

/// The band for what is to be patched or repaired, or is just then.
fn patch_foot(model: &Model, work: &Work) -> Foot {
    let list = if work.repair || work.patch != Patch::None { model.targets() } else { model.damaged() };
    let clients: Vec<&Client> = list.iter().map(|slot| &model.clients[*slot]).collect();
    let (busy, name) = (model.in_the_way(&list), model.called(&list));
    let subject = if work.repair { "복구 파일" } else { "패치" };
    let done = Some(work.done);
    match work.patch {
        Patch::None => {
            let foot = band(
                format!("{name} 파일 손상"),
                busy.clone().unwrap_or_else(|| damage_words(&clients)),
                FootAct::Patch,
                "파일 복구",
            );
            let tip = if busy.is_some() { String::new() } else { damage_list(&clients) };
            let load = Some(model.to_mend()).filter(|load| *load > 0);
            Foot { tip, ..foot }.tone("bad").off(busy).size(None, load)
        }
        Patch::New => {
            let (state, tone, label) = if work.repair {
                (" 파일 손상", "bad", "파일 복구")
            } else {
                (" 패치 필요", "warn", if work.staged { "패치 적용" } else { "패치 다운로드" })
            };
            let foot = band(name + state, busy.clone().unwrap_or_default(), FootAct::Patch, label).tone(tone).off(busy);
            foot.size(None, work.total.filter(|_| !work.staged))
        }
        Patch::Failed => {
            if let Some(why) = &work.download_error {
                let note = busy.clone().unwrap_or_else(|| why.short.clone());
                let foot = band(format!("{subject} 다운로드 실패"), note, FootAct::Patch, "다시 시도");
                let foot = Foot { tip: if busy.is_some() { String::new() } else { why.full.clone() }, ..foot };
                return foot.off(busy).at(work.percent).failed().size(done, work.total);
            }
            let failed: Vec<Slot> =
                list.iter().copied().filter(|slot| model.clients[*slot].problem.is_some()).collect();
            let mut whys: Vec<&Why> = failed.iter().filter_map(|slot| model.clients[*slot].problem.as_ref()).collect();
            whys.dedup();
            // Several reasons are said on the cards, each where it belongs.
            let why = if let [why] = whys[..] { why.clone() } else { Why::default() };
            let why = busy.clone().map_or(why, Why::just);
            let title = model.called(&failed) + if work.repair { " 파일 복구 실패" } else { " 패치 실패" };
            let foot = band(title, why.short, FootAct::Patch, "다시 시도");
            Foot { tip: why.full, ..foot }.off(busy).at(work.percent).failed()
        }
        Patch::Applies(slot) => {
            let what = if work.repair { "파일 복구" } else { "패치 적용" };
            let note = format!("{} {what} 중", model.at_it(slot));
            band("", note.clone(), FootAct::PatchPause, "일시 정지").rate(work.percent).off(Some(note))
        }
        Patch::Checks => {
            let note = "다운로드한 파일 확인 중";
            let foot = band("", note, FootAct::PatchPause, "일시 정지").rate(work.percent);
            // Once all of it is there, the check is a part of what is not interrupted.
            if work.staged { foot.off(Some(note.into())) } else { foot.size(done, work.total) }
        }
        Patch::Downloads => band("", format!("{subject} 다운로드 중"), FootAct::PatchPause, "일시 정지")
            .rate(work.percent)
            .size(done, work.total),
        Patch::Paused => {
            let note = busy.clone().unwrap_or_else(|| format!("{subject} 다운로드 일시 정지"));
            band("", note, FootAct::Patch, "다운로드 재개").rate(work.percent).size(done, work.total).off(busy)
        }
    }
}

fn making_foot(create: &Create) -> Foot {
    let words = making_words(create);
    match create.stage {
        Stage::Adopts(percent) | Stage::Makes(percent) => {
            let off = create.stops.then(|| words.clone());
            band("", words, FootAct::CreateCancel, "취소").rate(percent).off(off)
        }
        _ => band(words.clone(), "", FootAct::Create, "폴더 삭제").off(Some(words)),
    }
}

fn install_foot(install: &Install) -> Foot {
    let downloads = matches!(install.step, InstallStep::Files | InstallStep::Downloads) && install.total > 0;
    let sized = |foot: Foot| if downloads { foot.size(Some(install.done), Some(install.total)) } else { foot };
    if let InstallStage::Failed(why) = &install.stage {
        let foot = band("게임 설치 실패", why.short.as_str(), FootAct::InstallPause, "다시 시도");
        return sized(Foot { tip: why.full.clone(), ..foot }.at(install.percent).failed());
    }
    let (stops, pauses) = (install.stage == InstallStage::Stops, install.stage == InstallStage::Paused);
    let note = match install.step {
        _ if stops => "게임 설치 중단 중".into(),
        InstallStep::Files if install.all_files > 0 => {
            format!("게임 설치 파일 {} / {}개", thousands(install.files), thousands(install.all_files))
        }
        _ if pauses => "게임 설치 일시 정지".into(),
        InstallStep::Begins | InstallStep::Files => "게임 설치 준비 중".into(),
        InstallStep::Downloads => "게임 패치 다운로드 중".into(),
        InstallStep::Checks => "다운로드한 파일 확인 중".into(),
        InstallStep::Applies => "게임 패치 적용 중".into(),
    };
    let off = (stops || install.step == InstallStep::Applies && !pauses).then(|| note.clone());
    let label = if pauses { "다운로드 재개" } else { "일시 정지" };
    sized(band("", note, FootAct::InstallPause, label).rate(install.percent)).off(off)
}

/// What is said of a folder until it has been looked at.
const LOOKS: &str = "확인 중";

fn check(text: impl Into<String>, bad: bool) -> Check {
    Check { text: text.into(), bad }
}

fn drive(ground: &Ground, bad: bool, looks: bool) -> Check {
    match bad {
        _ if looks => check(LOOKS, false),
        true if !ground.usable => check("NTFS 드라이브 필요", true),
        true => check("용량 절약 사용 불가", true),
        false => check("사용 가능", false),
    }
}

fn space(ground: &Ground, needed: u64, asked: bool, looks: bool) -> Check {
    if looks {
        check(LOOKS, false)
    } else if asked && ground.short_of(needed) {
        check(format!("{} 부족", gigabytes(needed - ground.free)), true)
    } else {
        check(gigabytes(ground.free), false)
    }
}

fn create_view(model: &Model, create: &Create) -> CreateView {
    let (fit, ground) = (create.fit(), &create.ground);
    let looks = create.stage == Stage::Looks;
    let off = model.at_work();
    let own = model.clients[create.slot].folder.path().is_some_and(|path| path.eq_ignore_ascii_case(&create.path));
    let text = match ground.kind {
        _ if looks => LOOKS.into(),
        _ if matches!(create.stage, Stage::NotAdopted(_)) => "폴더 확인 불가".into(),
        Kind::Client { .. } if own => format!("현재 {} 폴더", CLIENTS[create.slot]),
        Kind::Client { .. } => "기존 클라 폴더".into(),
        Kind::Begun => "생성 중단된 폴더".into(),
        Kind::BrokenClient => "손상된 클라 폴더".into(),
        kind => kind_words(kind),
    };
    let method = match ground.kind {
        Kind::Client { copy } => copy,
        _ => create.copy,
    };
    let removable = ground.removable() && !matches!(create.stage, Stage::NotAdopted(_));
    CreateView {
        slot: create.slot,
        changing: create.changing,
        path: create.path.clone(),
        path_error: ground.refused.clone().unwrap_or_default(),
        method: if method { "copy" } else { "link" },
        method_off: off.clone().or_else(|| fit.adopt.then(|| "기존 클라 폴더의 생성 방식 유지".into())),
        drive: drive(ground, fit.format, looks),
        space: space(ground, create.needed(), !fit.adopt && !fit.invalid, looks),
        found: Found {
            text,
            bad: fit.invalid && !looks,
            removable: removable && !looks,
            deleting: create.stage == Stage::Deletes,
        },
        off,
        foot: create_foot(model, create),
    }
}

fn kind_words(kind: Kind) -> String {
    match kind {
        Kind::Nothing => "없음".into(),
        Kind::Empty => "빈 폴더".into(),
        Kind::Removed => "삭제 완료".into(),
        Kind::Other => "다른 파일이 있는 폴더".into(),
        Kind::Unreadable => "폴더 확인 불가".into(),
        Kind::Taken(slot) => format!("{} 폴더", CLIENTS[slot]),
        Kind::Inside(slot) => format!("{} 폴더 내부", CLIENTS[slot]),
        Kind::Around(slot) => format!("{} 폴더 포함", CLIENTS[slot]),
        Kind::Client { .. } => "기존 게임 폴더".into(),
        Kind::Begun => "설치 중단된 폴더".into(),
        Kind::BrokenClient => "손상된 게임 폴더".into(),
    }
}

/// What 본클 has to be for a client to be made from it.
fn main_first(model: &Model, create: &Create) -> Option<&'static str> {
    let fit = create.fit();
    if fit.adopt || fit.invalid {
        return None;
    }
    let main = &model.clients[0];
    if main.busy() {
        Some("본클 종료 필요")
    } else if main.update.is_some() {
        Some("본클 패치 필요")
    } else {
        None
    }
}

fn create_foot(model: &Model, create: &Create) -> Foot {
    if create.stage.runs() {
        return making_foot(create);
    }
    let looks = "폴더 확인 중";
    if create.stage == Stage::Looks {
        return band(looks, "", FootAct::Create, "생성").off(Some(looks.into()));
    }
    let failed = |title: &str, why: &Why, label| {
        let foot = band(title, why.short.as_str(), FootAct::Create, label);
        Foot { tip: why.full.clone(), ..foot }.failed()
    };
    let (problems, first) = (create.problems(), main_first(model, create));
    let busy = model.at_work().or_else(|| model.starting().then(|| "클라 실행 중".into()));
    match &create.stage {
        Stage::NotDeleted(why) => {
            return failed("폴더 삭제 실패", why, "생성").off(Some("폴더 삭제 필요".into()));
        }
        Stage::NotAdopted(why) => return failed("클라 폴더 검사 실패", why, "다시 시도").off(busy),
        Stage::NotMade(why) if problems == 0 => {
            return failed("클라 생성 실패", why, "다시 시도").off(busy.or_else(|| first.map(Into::into)));
        }
        _ => {}
    }
    let adopt = create.fit().adopt;
    let title =
        if problems > 0 { format!("검사 오류 {problems}건") } else { first.unwrap_or("준비 완료").into() };
    let note = match create.to_change() {
        Some(note) => note.into(),
        None if first.is_some() || adopt => String::new(),
        None => format!("필요 공간 {}", gigabytes(create.needed())),
    };
    let off = if problems > 0 { create.to_change().map(Into::into) } else { first.map(Into::into).or(busy) };
    let foot = band(title, note, FootAct::Create, if adopt { "기존 폴더 사용" } else { "생성" }).off(off);
    if problems > 0 || first.is_some() { foot.tone("warn") } else { foot }
}

fn install_view(model: &Model, install: &Install) -> InstallView {
    let ground = &install.ground;
    let looks = install.stage == InstallStage::Looks;
    let adopt = matches!(ground.kind, Kind::Client { .. });
    let resume = ground.kind == Kind::Begun;
    let broken = ground.kind == Kind::BrokenClient;
    let other = !adopt && !ground.fresh();
    // What an install that was begun still takes is worked out when it goes on.
    let low = !adopt && !other && !resume && ground.short_of(install.room);
    let format = !adopt && !other && !ground.usable;
    let problems = [other, low, ground.refused.is_some(), format].into_iter().filter(|wrong| *wrong).count();
    let text = if looks { LOOKS.into() } else { kind_words(ground.kind) };
    let deletes = install.stage == InstallStage::Deletes;
    let foot = match &install.stage {
        InstallStage::Looks => band("폴더 확인 중", "", FootAct::Install, "설치").off(Some("폴더 확인 중".into())),
        InstallStage::Deletes => {
            let words = "설치 폴더 삭제 중";
            band(words, "", FootAct::Install, "폴더 삭제").off(Some(words.into()))
        }
        InstallStage::NotDeleted(why) => {
            let label = if resume { "설치 재개" } else { "설치" };
            let foot = band("폴더 삭제 실패", why.short.as_str(), FootAct::Install, label);
            Foot { tip: why.full.clone(), ..foot }.failed().off(broken.then(|| "폴더 삭제 필요".into()))
        }
        _ if problems > 0 => {
            let wanted = if broken {
                "게임 설치 폴더 변경 또는 삭제 필요"
            } else {
                "게임 설치 폴더 변경 필요"
            };
            band(format!("검사 오류 {problems}건"), wanted, FootAct::Install, "설치")
                .tone("warn")
                .off(Some(wanted.into()))
        }
        _ if adopt => band("준비 완료", "", FootAct::Install, "기존 폴더 사용"),
        _ if resume => {
            let of = if install.total > 0 { format!(" / {}", amount(install.total)) } else { String::new() };
            let done = (install.done > 0).then(|| format!("{}{of} 다운로드 완료", amount(install.done)));
            band("준비 완료", done.unwrap_or_default(), FootAct::Install, "설치 재개")
        }
        _ => {
            let note = match install.total {
                0 if install.asks => "다운로드 용량 확인 중".into(),
                0 => "다운로드 용량 확인 실패".into(),
                total => format!("다운로드 용량 {}, 필요 공간 {}", gigabytes(total), gigabytes(install.room)),
            };
            band("준비 완료", note, FootAct::Install, "설치")
        }
    };
    let off = foot.action.off.clone().or_else(|| model.at_work());
    let foot = foot.off(off);
    InstallView {
        path: install.path.clone(),
        path_error: ground.refused.clone().unwrap_or_default(),
        drive: drive(ground, format, looks),
        space: space(ground, install.room, !adopt && !other && !resume, looks),
        found: Found { text, bad: other && !looks, removable: (resume || broken) && !looks, deleting: deletes },
        off: (looks || deletes).then(|| foot.title.clone()).or_else(|| model.at_work()),
        foot,
    }
}

fn folder_row(model: &Model, slot: Slot) -> FolderRow {
    let client = &model.clients[slot];
    let making = model.making_of(slot);
    let path = making.map(|create| create.path.as_str()).or(client.folder.path()).unwrap_or_default();
    // A folder that was picked for the game and is none is said where it was picked.
    let (path, error) = match (model.rejected.as_ref().filter(|_| slot == 0), &client.folder) {
        _ if making.is_some() => (path, String::new()),
        // The folder in use is another one, and is as good as it was.
        (Some((_, why)), Folder::There(_)) => (path, format!("선택한 폴더: {why}")),
        (Some((picked, why)), _) => (picked.as_str(), why.clone()),
        (None, Folder::Gone(_)) => (path, if slot == 0 { "게임 폴더 없음" } else { "클라 폴더 없음" }.into()),
        (None, Folder::Broken(_)) => (path, "클라 폴더 손상".into()),
        _ => (path, String::new()),
    };
    FolderRow {
        path: path.into(),
        error,
        makes: slot != 0 && path.is_empty(),
        off: if slot == 0 { model.game_lock() } else { model.create_lock(slot) },
    }
}

fn positions(model: &Model) -> Positions {
    let none = || Some("실행 중인 클라 없음".to_string());
    let live = |client: &&Client| client.live;
    Positions {
        save: if model.clients.iter().any(|client| live(&client)) { None } else { none() },
        restore: if model.clients.iter().filter(live).any(|client| client.position.is_some()) {
            None
        } else if model.clients.iter().any(|client| live(&client)) {
            Some("저장된 위치 없음".into())
        } else {
            none()
        },
        of: model.clients.each_ref().map(|client| client.position.map(place)),
    }
}

fn place(at: Position) -> String {
    format!("{}, {}  /  {} × {}", at.left, at.top, at.width, at.height)
}

/// The mark on 클라 in the menu.
fn mark(model: &Model) -> &'static str {
    let work = &model.work;
    let left = model.create.as_ref().filter(|create| create.stage.failed());
    let failed = matches!(model.installing(), Some(Install { stage: InstallStage::Failed(_), .. }))
        || left.is_some_and(|create| !create.only_unfit())
        || work.patch == Patch::Failed
        || matches!(work.recovery, Some((_, Recovery::Failed(_))))
        || !model.damaged().is_empty()
        || model.clients.iter().any(|client| {
            client.problem.is_some()
                || matches!(client.start, Start::Failed(_) | Start::NoLogin | Start::NoStarter)
                || matches!(client.folder, Folder::Broken(_))
        });
    let waiting = work.recovery.is_some()
        || work.patch != Patch::None
        || model.clients[0].folder.usable().is_none()
        || !model.unsure().is_empty()
        || model.clients.iter().any(|client| matches!(client.folder, Folder::Gone(_)))
        || left.is_some()
        || model.create.as_ref().is_some_and(|create| create.stage == Stage::Ready && create.problems() > 0);
    if failed {
        "failed"
    } else if waiting {
        "waiting"
    } else {
        ""
    }
}

#[cfg(test)]
mod tests;
