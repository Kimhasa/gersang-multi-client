//! All the app knows: what the user has put in, and how things stand at this moment. Nothing
//! here asks Windows, the homepage or the disk. What is asked of them is asked elsewhere and
//! put in here, so that every state can be made in a test and looked at in words.

use serde::{Deserialize, Serialize};

use crate::news::News;
use crate::work::{Create, Install, Work};

/// 0 is 본클, 1 is 2클, 2 is 3클.
pub type Slot = usize;

pub const CLIENTS: [&str; 3] = ["본클", "2클", "3클"];

/// How long a name can be, an ID, and an address.
const NAME: usize = 18;
const USER: usize = 40;
const ADDRESS: usize = 512;
const MOST_PRESETS: usize = 4;
const MOST_LINKS: usize = 4;

/// What kind of PC the app is used on. On one of a PC방 nothing of the user is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Pc {
    Home,
    Cafe,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Light,
    Dark,
    System,
}

/// What the user can switch on and off, and the hotkeys.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: Theme,
    /// Starts the app with Windows.
    pub start: bool,
    /// Closing the window leaves the app in the tray.
    pub tray: bool,
    /// Says when there is a newer app.
    pub notify: bool,
    /// Downloads the game's patches as soon as they are out.
    pub download: bool,
    /// Keeps the mouse inside the game's window.
    pub lock: bool,
    /// The clients the mouse is kept in.
    pub targets: [bool; 3],
    /// Puts the window of a client where it was saved when the client starts.
    #[serde(rename = "move")]
    pub place: bool,
    /// See [`key`].
    pub keys: [String; 6],
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: Theme::default(),
            start: false,
            tray: true,
            notify: true,
            download: true,
            lock: false,
            targets: [true; 3],
            place: false,
            keys: ["F11", "Alt", "Ctrl + 1", "Ctrl + 2", "Ctrl + 3", ""].map(String::from),
        }
    }
}

/// The hotkeys, by their places in [`Settings::keys`].
pub mod key {
    /// Switches the keeping of the mouse on and off.
    pub const LOCK: usize = 0;
    /// Lets the mouse out while it is held.
    pub const RELEASE: usize = 1;
    /// The first of the three that bring the window of a client to the front.
    pub const CLIENT: usize = 2;
    /// Goes from one client to the next.
    pub const NEXT: usize = 5;
}

/// Why a login did not work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginTrouble {
    /// The homepage says that the ID or the password is wrong.
    Wrong,
    /// The homepage lets nobody log in for now, as after too many wrong passwords.
    Barred,
    /// The homepage wants to know first who this is, by their phone.
    Proof,
    /// The homepage did not answer, or not in time.
    NoAnswer,
    /// The homepage said something the app does not know.
    Refused,
}

/// How the login of an account stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Login {
    #[default]
    Out,
    Failed(LoginTrouble),
    Pending,
    /// The homepage waits for an OTP. `wrong` once one was not taken.
    Otp {
        wrong: bool,
    },
    In,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Account {
    pub id: u32,
    pub name: String,
    /// The ID it logs in with. Empty where the user has given none.
    pub user: String,
    /// Its password, sealed by Windows: it is opened only for the moment it is typed in.
    pub password: Option<Vec<u8>>,
    /// The browser profile its login lives in.
    pub profile: [u8; 16],
    pub login: Login,
    /// What the homepage said of a login that has failed. Empty where it said nothing.
    pub said: String,
}

impl Account {
    /// Whether the app has what it takes to log it in.
    pub fn by_itself(&self) -> bool {
        !self.user.is_empty() && self.password.is_some()
    }

    /// Whether the app can log it in once it is told to. A password that was wrong will be
    /// wrong again, and what the homepage wants to know is only for the user to say.
    pub fn may_be_logged_in(&self) -> bool {
        self.by_itself() && !matches!(self.login, Login::Failed(LoginTrouble::Wrong | LoginTrouble::Proof))
    }

    /// Whether the app may log it in without being told to. After anything but silence it is
    /// for the user to say: the homepage counts how often a login has failed.
    pub fn logs_in_by_itself(&self) -> bool {
        self.by_itself() && !matches!(self.login, Login::Failed(why) if why != LoginTrouble::NoAnswer)
    }

    /// Whether a client can be started with it as it is.
    pub fn can_play(&self) -> bool {
        self.login == Login::In || self.may_be_logged_in()
    }

    pub fn logging_in(&self) -> bool {
        matches!(self.login, Login::Pending | Login::Otp { .. })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub id: u32,
    pub name: String,
    pub accounts: [Option<u32>; 3],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub id: u32,
    pub name: String,
    pub url: String,
}

/// Where the window of a client stands, in pixels of the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Position {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

/// The folder of a client.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Folder {
    #[default]
    None,
    There(String),
    /// It was there, and is not any more.
    Gone(String),
    /// It is there and cannot be used: what was begun with it was not finished.
    Broken(String),
}

impl Folder {
    /// The folder, where the client can be used from it.
    pub fn usable(&self) -> Option<&str> {
        if let Folder::There(path) = self { Some(path) } else { None }
    }

    /// The folder, whatever has become of it.
    pub fn path(&self) -> Option<&str> {
        match self {
            Folder::None => None,
            Folder::There(path) | Folder::Gone(path) | Folder::Broken(path) => Some(path),
        }
    }
}

/// How far the start of a client is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Start {
    #[default]
    None,
    /// Others are started before it.
    Queued,
    /// Its account is logged in first.
    LogsIn,
    /// The official starter has been asked for the game.
    Opens,
    Failed(Why),
    /// Its account could not be logged in. Why that is, the account says.
    NoLogin,
    /// The official starter is not on this PC.
    NoStarter,
}

/// Why something did not work: in a few words where there is little room, and in full.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Why {
    pub short: String,
    pub full: String,
}

impl Why {
    pub fn new(short: impl Into<String>, full: impl Into<String>) -> Why {
        Why { short: short.into(), full: full.into() }
    }

    /// One that is said in full where it is short.
    pub fn just(words: impl Into<String>) -> Why {
        Why { short: words.into(), full: String::new() }
    }
}

/// What a patch comes to for one client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Update {
    Needed,
    /// Its turn comes after what is downloaded or put in place now.
    Waits,
    Applies,
    Done,
    Failed,
}

/// A file of a client that is not what it should be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Damage {
    /// Where it is in the folder.
    pub path: String,
    /// How much is downloaded to have it anew. That is known once the files were checked: before
    /// that, all there is to say is that it is gone.
    pub load: Option<u64>,
    /// The number of what it comes in, where it cannot be had by itself: that is downloaded
    /// once for all the files in it.
    pub block: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Client {
    pub account: Option<u32>,
    pub folder: Folder,
    /// Whether it has all of the game to itself, instead of using the files of 본클.
    pub copy: bool,
    pub version: Option<u32>,
    pub update: Option<Update>,
    /// Why it could not be patched or repaired, or what is wrong with its folder.
    pub problem: Option<Why>,
    /// It waits for 본클 to be patched.
    pub skipped: bool,
    /// The server has other files for the version it has.
    pub renewed: bool,
    /// What an interrupted patch had left has been put away.
    pub cleaned: bool,
    pub damage: Vec<Damage>,
    /// Something else has changed it after a patch was cut off in it. Its files are checked
    /// before it is used.
    pub unsure: bool,
    /// It uses the files of 본클, where something else than the app has changed programs by now
    /// that it has for itself.
    pub lags: bool,
    pub repairs: bool,
    /// Whether its game is running.
    pub live: bool,
    pub start: Start,
    pub position: Option<Position>,
}

impl Client {
    /// Whether something goes on with it that its account and its folder are needed for.
    pub fn busy(&self) -> bool {
        self.live || self.starts()
    }

    pub fn starts(&self) -> bool {
        matches!(self.start, Start::Queued | Start::LogsIn | Start::Opens)
    }
}

/// The version of the game on the server.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Latest {
    pub version: Option<u32>,
    /// When it was asked, as in "12:31". Empty before the first time.
    pub at: String,
    pub asking: bool,
    /// The server had no answer the last time.
    pub failed: bool,
}

/// A newer version of the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppUpdate {
    pub version: String,
    pub state: AppUpdateState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppUpdateState {
    Offered,
    /// In percent.
    Downloads(u8),
    Ready,
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    /// `None` until the user has said it.
    pub pc: Option<Pc>,
    pub settings: Settings,
    pub accounts: Vec<Account>,
    pub presets: Vec<Preset>,
    /// The preset in use. It is always one of them.
    pub preset: u32,
    pub links: Vec<Link>,
    pub clients: [Client; 3],
    pub latest: Latest,
    pub work: Work,
    pub create: Option<Create>,
    pub install: Option<Install>,
    /// The folder an install of the game was begun in and not finished.
    pub unfinished: Option<String>,
    /// A folder the user picked for the game that cannot be it, and why.
    pub rejected: Option<(String, String)>,
    pub news: News,
    pub update: Option<AppUpdate>,
    /// The clients are started one after another, by one press of a button.
    pub in_turn: bool,
    /// The app has been told to close, and does so once what cannot be interrupted is done.
    pub closing: bool,
    /// The number the next account, preset or link gets. None is given twice.
    pub next: u32,
}

impl Default for Model {
    fn default() -> Self {
        let link = |id, name: &str, url: &str| Link { id, name: name.into(), url: url.into() };
        Model {
            pc: None,
            settings: Settings::default(),
            accounts: Vec::new(),
            presets: vec![Preset { id: 1, name: "1".into(), accounts: [None; 3] }],
            preset: 1,
            links: vec![
                link(2, "거상 홈페이지", "https://www.gersang.co.kr/main/index.gs"),
                link(3, "이벤트", "https://www.gersang.co.kr/news/event.gs"),
                link(4, "공지사항", "https://www.gersang.co.kr/news/notice.gs?GSbid=1001"),
            ],
            clients: Default::default(),
            latest: Latest::default(),
            work: Work::default(),
            create: None,
            install: None,
            unfinished: None,
            rejected: None,
            news: News::default(),
            update: None,
            in_turn: false,
            closing: false,
            next: 5,
        }
    }
}

/// `text` as a name: without spaces around it and no longer than a name can be.
fn named(text: &str) -> String {
    cut(text, NAME)
}

fn cut(text: &str, most: usize) -> String {
    text.trim().chars().filter(|letter| !letter.is_control()).take(most).collect()
}

/// Whether `url` is the address of a web page.
pub fn is_address(url: &str) -> bool {
    url.chars().count() <= ADDRESS
        && url::Url::parse(url.trim()).is_ok_and(|url| {
            matches!(url.scheme(), "http" | "https") && url.host_str().is_some_and(|host| !host.is_empty())
        })
}

/// An address the way it is kept.
pub fn address(url: &str) -> String {
    let url = url.trim();
    url::Url::parse(url).ok().and_then(|url| crate::browser::renewed(&url)).map_or(url.into(), String::from)
}

impl Model {
    pub fn cafe(&self) -> bool {
        self.pc == Some(Pc::Cafe)
    }

    /// The settings as they are followed: on a PC of a PC방 the app does nothing by itself and
    /// stays nowhere.
    pub fn settings(&self) -> Settings {
        let mut settings = self.settings.clone();
        if self.cafe() {
            settings.start = false;
            settings.tray = false;
            settings.download = false;
        }
        settings
    }

    pub fn account(&self, id: u32) -> Option<&Account> {
        self.accounts.iter().find(|account| account.id == id)
    }

    pub fn account_mut(&mut self, id: u32) -> Option<&mut Account> {
        self.accounts.iter_mut().find(|account| account.id == id)
    }

    /// The account a client is given.
    pub fn account_of(&self, slot: Slot) -> Option<&Account> {
        self.clients[slot].account.and_then(|id| self.account(id))
    }

    /// The client an account is given to.
    pub fn slot_of(&self, id: u32) -> Option<Slot> {
        self.clients.iter().position(|client| client.account == Some(id))
    }

    pub fn link(&self, id: u32) -> Option<&Link> {
        self.links.iter().find(|link| link.id == id)
    }

    /// Whether a client is in use: the accounts cannot be handed around then.
    pub fn any_busy(&self) -> bool {
        self.clients.iter().any(Client::busy)
    }

    fn number(&mut self) -> u32 {
        self.next += 1;
        self.next - 1
    }

    /// Adds an account, and gives it to `slot` or to the first client that has none. `None`
    /// where the name is not one an account can have.
    pub fn add_account(&mut self, name: &str, user: &str, profile: [u8; 16], slot: Option<Slot>) -> Option<u32> {
        let name = self.free_account_name(name, None)?;
        let id = self.number();
        self.accounts.push(Account { id, name, user: cut(user, USER), profile, ..Account::default() });
        let free = |slot: &Slot| self.clients[*slot].folder.usable().is_some() && !self.clients[*slot].busy();
        let slot = slot
            .filter(|slot| *slot < 3 && !self.clients[*slot].busy())
            .or_else(|| (0..3).filter(free).find(|slot| self.clients[*slot].account.is_none()));
        if let Some(slot) = slot {
            self.give(slot, Some(id));
        }
        Some(id)
    }

    fn free_account_name(&self, name: &str, own: Option<u32>) -> Option<String> {
        let name = named(name);
        let taken = self.accounts.iter().any(|account| Some(account.id) != own && account.name == name);
        (!name.is_empty() && !taken).then_some(name)
    }

    pub fn rename_account(&mut self, id: u32, name: &str) {
        if let Some(name) = self.free_account_name(name, Some(id))
            && let Some(account) = self.account_mut(id)
        {
            account.name = name;
        }
    }

    /// Sets the ID an account logs in with. Whether it was another one: the account is then
    /// logged out.
    pub fn set_user(&mut self, id: u32, user: &str) -> bool {
        let user = cut(user, USER);
        match self.account_mut(id) {
            Some(account) if account.user != user => {
                account.user = user;
                self.set_login(id, Login::Out);
                true
            }
            _ => false,
        }
    }

    pub fn set_password(&mut self, id: u32, password: Option<Vec<u8>>) {
        let Some(account) = self.account_mut(id) else { return };
        account.password = password;
        // What was wrong with the one before says nothing of this one.
        if matches!(account.login, Login::Failed(_)) {
            self.set_login(id, Login::Out);
        }
    }

    /// Puts in how the login of an account stands now.
    pub fn set_login(&mut self, id: u32, login: Login) {
        let Some(account) = self.account_mut(id) else { return };
        account.login = login;
        // A client that was not started for want of it can be started again.
        if !matches!(login, Login::Failed(_))
            && let Some(slot) = self.slot_of(id)
            && self.clients[slot].start == Start::NoLogin
        {
            self.clients[slot].start = Start::None;
        }
    }

    /// Takes an account out. Gives it back, for what belongs to it elsewhere to go as well.
    /// One that is in use stays.
    pub fn remove_account(&mut self, id: u32) -> Option<Account> {
        if self.slot_of(id).is_some_and(|slot| self.clients[slot].busy()) {
            return None;
        }
        let at = self.accounts.iter().position(|account| account.id == id)?;
        if let Some(slot) = self.slot_of(id) {
            self.give(slot, None);
        }
        for preset in &mut self.presets {
            for account in &mut preset.accounts {
                *account = account.filter(|account| *account != id);
            }
        }
        Some(self.accounts.remove(at))
    }

    /// Gives a client an account. `None` for the account takes the one it has away, and `None`
    /// for the client takes the account away from the client that has it. Where both have one,
    /// the two change places: no client is left without.
    pub fn assign(&mut self, slot: Option<Slot>, id: Option<u32>) {
        let from = id.and_then(|id| self.slot_of(id));
        let known = id.is_none_or(|id| self.account(id).is_some());
        let busy = |slot: Option<Slot>| slot.is_some_and(|slot| self.clients[slot].busy());
        if !known || slot.is_some_and(|slot| slot > 2) || busy(from) || busy(slot) || from == slot {
            return;
        }
        let other = slot.and_then(|slot| self.clients[slot].account);
        if let Some(from) = from {
            self.give(from, other);
        }
        if let Some(slot) = slot {
            self.give(slot, id);
        }
    }

    /// Gives a client that has no account the first one that no client has, so that it makes no
    /// difference whether accounts or clients come first.
    pub fn give_free_account(&mut self, slot: Slot) {
        let free = self.accounts.iter().map(|account| account.id).find(|id| self.slot_of(*id).is_none());
        if self.clients[slot].account.is_none() && free.is_some() {
            self.give(slot, free);
        }
    }

    fn give(&mut self, slot: Slot, id: Option<u32>) {
        let client = &mut self.clients[slot];
        client.account = id;
        client.start = Start::None;
        let accounts = self.clients.each_ref().map(|client| client.account);
        if let Some(preset) = self.presets.iter_mut().find(|preset| preset.id == self.preset) {
            // The preset in use is what is chosen now, whatever it was before.
            preset.accounts = accounts;
        }
    }

    /// Adds a preset with what is chosen now, and uses it.
    pub fn add_preset(&mut self) -> Option<u32> {
        if self.presets.len() >= MOST_PRESETS || self.any_busy() {
            return None;
        }
        let name = (1..).map(|n| n.to_string()).find(|name| self.presets.iter().all(|preset| preset.name != *name))?;
        let id = self.number();
        self.presets.push(Preset { id, name, accounts: self.clients.each_ref().map(|client| client.account) });
        self.preset = id;
        Some(id)
    }

    /// Adds a preset as it was somewhere else. One whose name is none, or is that of another,
    /// gets a number for a name.
    pub fn restore_preset(&mut self, name: &str, accounts: [Option<u32>; 3]) {
        if self.presets.len() >= MOST_PRESETS {
            return;
        }
        let taken = |name: &String| self.presets.iter().any(|preset| preset.name == *name);
        let name = Some(named(name)).filter(|name| !name.is_empty() && !taken(name));
        let Some(name) = name.or_else(|| (1..).map(|n| n.to_string()).find(|name| !taken(name))) else { return };
        let id = self.number();
        self.presets.push(Preset { id, name, accounts });
    }

    pub fn use_preset(&mut self, id: u32) {
        let Some(preset) = self.presets.iter().find(|preset| preset.id == id).cloned() else { return };
        if self.any_busy() {
            return;
        }
        self.preset = id;
        for (client, account) in self.clients.iter_mut().zip(preset.accounts) {
            client.account = account;
            client.start = Start::None;
        }
    }

    pub fn rename_preset(&mut self, id: u32, name: &str) {
        let name = named(name);
        if name.is_empty() || self.presets.iter().any(|preset| preset.id != id && preset.name == name) {
            return;
        }
        if let Some(preset) = self.presets.iter_mut().find(|preset| preset.id == id) {
            preset.name = name;
        }
    }

    pub fn remove_preset(&mut self, id: u32) {
        if self.presets.len() < 2 || self.any_busy() {
            return;
        }
        self.presets.retain(|preset| preset.id != id);
        if self.preset == id {
            self.use_preset(self.presets[0].id);
        }
    }

    pub fn add_link(&mut self, name: &str, url: &str) -> Option<u32> {
        let name = named(name);
        if self.links.len() >= MOST_LINKS || name.is_empty() || !is_address(url) {
            return None;
        }
        let id = self.number();
        self.links.push(Link { id, name, url: address(url) });
        Some(id)
    }

    pub fn change_link(&mut self, id: u32, name: Option<&str>, url: Option<&str>) {
        let Some(link) = self.links.iter_mut().find(|link| link.id == id) else { return };
        if let Some(name) = name.map(named).filter(|name| !name.is_empty()) {
            link.name = name;
        }
        if let Some(url) = url.filter(|url| is_address(url)) {
            link.url = address(url);
        }
    }

    pub fn remove_link(&mut self, id: u32) {
        self.links.retain(|link| link.id != id);
    }

    /// Whether anything of a login is kept.
    pub fn logins_kept(&self) -> bool {
        self.accounts
            .iter()
            .any(|account| account.password.is_some() || account.login == Login::In || account.logging_in())
    }

    /// Logs every account out and forgets the passwords. Clients that are running are left
    /// alone, and those that wait for a login are not started.
    pub fn forget_logins(&mut self) {
        for account in &mut self.accounts {
            account.password = None;
            account.login = Login::Out;
        }
        for client in &mut self.clients {
            if client.starts() || client.start == Start::NoLogin {
                client.start = Start::None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A model with three clients that can be used, and an account for each name.
    fn with(names: &[&str]) -> Model {
        let mut model = Model { pc: Some(Pc::Home), ..Model::default() };
        for (slot, client) in model.clients.iter_mut().enumerate() {
            client.folder = Folder::There(format!(r"D:\Gersang{}", ["", "2", "3"][slot]));
        }
        for name in names {
            model.add_account(name, "", [0; 16], None).unwrap();
        }
        model
    }

    fn chosen(model: &Model) -> [Option<u32>; 3] {
        model.clients.each_ref().map(|client| client.account)
    }

    #[test]
    fn a_new_account_goes_to_the_first_client_without_one() {
        let model = with(&["본캐", "부캐1", "창고", "부캐2"]);
        let ids: Vec<u32> = model.accounts.iter().map(|account| account.id).collect();
        assert_eq!(chosen(&model), [Some(ids[0]), Some(ids[1]), Some(ids[2])]);
        assert_eq!(model.slot_of(ids[3]), None);
    }

    #[test]
    fn a_new_account_goes_to_no_client_without_a_folder() {
        let mut model = with(&["본캐"]);
        model.clients[1].folder = Folder::None;
        let id = model.add_account("부캐1", "", [0; 16], None).unwrap();
        assert_eq!(model.slot_of(id), Some(2));
    }

    #[test]
    fn two_accounts_do_not_have_the_same_name() {
        let mut model = with(&["본캐", "부캐1"]);
        assert_eq!(model.add_account(" 본캐 ", "", [0; 16], None), None);
        assert_eq!(model.add_account("  ", "", [0; 16], None), None);
        let id = model.accounts[1].id;
        model.rename_account(id, "본캐");
        assert_eq!(model.accounts[1].name, "부캐1");
        model.rename_account(id, " 부캐9 ");
        assert_eq!(model.accounts[1].name, "부캐9");
    }

    #[test]
    fn a_name_is_as_long_as_the_field_for_it() {
        let mut model = with(&[&"가".repeat(30)]);
        assert_eq!(model.accounts[0].name.chars().count(), NAME);
        let id = model.accounts[0].id;
        model.rename_account(id, "두\u{0}줄\n이름");
        assert_eq!(model.accounts[0].name, "두줄이름");
    }

    #[test]
    fn an_account_is_with_one_client_at_a_time() {
        let mut model = with(&["본캐", "부캐1"]);
        let [first, second] = [model.accounts[0].id, model.accounts[1].id];
        // The other client has an account as well: it gets the one that is given up for it.
        model.assign(Some(1), Some(first));
        assert_eq!(chosen(&model), [Some(second), Some(first), None]);
        assert_eq!(model.presets[0].accounts, chosen(&model));
        model.assign(Some(0), Some(first));
        model.assign(Some(2), Some(first));
        assert_eq!(chosen(&model), [None, Some(second), Some(first)]);
        model.assign(None, Some(second));
        assert_eq!(chosen(&model), [None, None, Some(first)]);
        model.assign(Some(2), None);
        assert_eq!(chosen(&model), [None; 3]);
        model.assign(Some(0), Some(999));
        assert_eq!(chosen(&model), [None; 3]);
    }

    #[test]
    fn what_a_client_in_use_has_is_not_taken_away() {
        let mut model = with(&["본캐", "부캐1", "창고"]);
        let first = model.accounts[0].id;
        model.clients[0].live = true;
        let before = model.clone();
        model.assign(None, Some(first));
        model.assign(Some(0), None);
        assert!(model.remove_account(first).is_none());
        assert_eq!(model.add_preset(), None);
        model.remove_preset(model.preset);
        assert_eq!(model, before);
    }

    #[test]
    fn a_preset_is_what_is_chosen_while_it_is_in_use() {
        let mut model = with(&["본캐", "부캐1", "창고"]);
        let ids: Vec<u32> = model.accounts.iter().map(|account| account.id).collect();
        let first = model.preset;
        let second = model.add_preset().unwrap();
        assert_eq!(model.presets[1].name, "2");
        model.assign(Some(0), None);
        model.assign(Some(0), Some(ids[1]));
        assert_eq!(chosen(&model), [Some(ids[1]), None, Some(ids[2])]);
        model.use_preset(first);
        assert_eq!(chosen(&model), [Some(ids[0]), Some(ids[1]), Some(ids[2])]);
        model.use_preset(second);
        assert_eq!(chosen(&model), [Some(ids[1]), None, Some(ids[2])]);
        model.remove_preset(second);
        assert_eq!((model.preset, model.presets.len()), (first, 1));
        assert_eq!(chosen(&model), [Some(ids[0]), Some(ids[1]), Some(ids[2])]);
        model.remove_preset(first);
        assert_eq!(model.presets.len(), 1, "one is always left");
    }

    #[test]
    fn presets_have_names_of_their_own() {
        let mut model = with(&[]);
        let second = model.add_preset().unwrap();
        model.rename_preset(second, "1");
        assert_eq!(model.presets[1].name, "2");
        model.rename_preset(second, "생산");
        assert_eq!(model.presets[1].name, "생산");
        // The number that is free is taken, not the one after the last.
        model.add_preset().unwrap();
        assert_eq!(model.presets[2].name, "2");
        model.add_preset().unwrap();
        assert_eq!(model.add_preset(), None, "there are four at most");
    }

    #[test]
    fn an_account_that_goes_is_gone_from_every_preset() {
        let mut model = with(&["본캐", "부캐1"]);
        let [first, second] = [model.accounts[0].id, model.accounts[1].id];
        model.add_preset().unwrap();
        assert_eq!(model.remove_account(first).unwrap().name, "본캐");
        assert!(model.presets.iter().all(|preset| preset.accounts == [None, Some(second), None]));
        assert_eq!(chosen(&model), [None, Some(second), None]);
        assert_ne!(model.add_account("본캐", "", [0; 16], None), Some(first), "its number is not given again");
    }

    #[test]
    fn another_id_logs_the_account_out() {
        let mut model = with(&["본캐"]);
        let id = model.accounts[0].id;
        model.set_user(id, "main01");
        model.accounts[0].login = Login::In;
        assert!(!model.set_user(id, " main01 "));
        assert_eq!(model.accounts[0].login, Login::In);
        assert!(model.set_user(id, "main02"));
        assert_eq!(model.accounts[0].login, Login::Out);
    }

    #[test]
    fn a_login_that_works_again_lets_its_client_start() {
        let mut model = with(&["본캐", "부캐1"]);
        let id = model.accounts[0].id;
        let fails = |model: &mut Model| {
            model.set_login(id, Login::Failed(LoginTrouble::Wrong));
            model.clients[0].start = Start::NoLogin;
        };
        fails(&mut model);
        model.set_login(id, Login::Failed(LoginTrouble::Barred));
        assert_eq!(model.clients[0].start, Start::NoLogin);
        model.set_login(id, Login::In);
        assert_eq!(model.clients[0].start, Start::None);
        fails(&mut model);
        model.set_password(id, Some(vec![1]));
        assert_eq!((model.accounts[0].login, &model.clients[0].start), (Login::Out, &Start::None));
        fails(&mut model);
        model.set_user(id, "main01");
        assert_eq!((model.accounts[0].login, &model.clients[0].start), (Login::Out, &Start::None));
        // What else has gone wrong with it has nothing to do with the login.
        model.clients[0].start = Start::NoStarter;
        model.set_login(id, Login::In);
        assert_eq!(model.clients[0].start, Start::NoStarter);
        model.set_password(id, None);
        assert_eq!(model.accounts[0].login, Login::In, "a login that is there stays");
    }

    #[test]
    fn a_link_leads_to_a_web_page() {
        let mut model = with(&[]);
        model.links.clear();
        for url in ["", "gersang.co.kr", "javascript:alert(1)", "file:///C:/", "https://", "ftp://a.b/"] {
            assert_eq!(model.add_link("이름", url), None, "{url}");
        }
        assert_eq!(model.add_link(" ", "https://a.b/"), None);
        let old = model.add_link("이름", "http://www.gersang.co.kr/a?b=1").unwrap();
        assert_eq!(model.link(old).unwrap().url, "https://www.gersang.co.kr/a?b=1");
        model.remove_link(old);
        let id = model.add_link("이름", " https://www.gersang.co.kr/a?b=1&c=2 ").unwrap();
        assert_eq!(model.link(id).unwrap().url, "https://www.gersang.co.kr/a?b=1&c=2");
        model.change_link(id, Some("다른 이름"), Some("not one"));
        assert_eq!(model.link(id).unwrap().name, "다른 이름");
        assert_eq!(model.link(id).unwrap().url, "https://www.gersang.co.kr/a?b=1&c=2");
        for _ in 0..3 {
            model.add_link("이름", "https://a.b/").unwrap();
        }
        assert_eq!(model.add_link("이름", "https://a.b/"), None, "there are four at most");
        model.remove_link(id);
        assert_eq!(model.links.len(), 3);
    }

    #[test]
    fn on_a_pc_of_a_cafe_the_app_does_nothing_by_itself() {
        let mut model = with(&[]);
        model.settings.start = true;
        assert!(model.settings().start && model.settings().tray && model.settings().download);
        model.pc = Some(Pc::Cafe);
        assert!(!model.settings().start && !model.settings().tray && !model.settings().download);
    }
}
