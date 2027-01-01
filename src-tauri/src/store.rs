//! What is kept between two runs of the app, in its folder under the user's local data. The
//! IDs and the passwords are in a file of their own, sealed by Windows for this user of this
//! PC. On a PC of a PC방 nothing is written but a mark that something may have to be wiped.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gmc_desktop::secret;
use serde::{Deserialize, Serialize};

use crate::model::{Account, Folder, Link, Model, Pc, Position, Preset, Settings};

const SETTINGS: &str = "settings.json";
const LOGINS: &str = "logins.json";
/// What the notifications of the app are headed with.
pub const ICON: &str = "icon.png";
/// There while the app runs for a guest: what a run that was cut off has left is wiped then.
const GUEST: &str = "guest";
/// What a file ends with that is not in its place yet, and one that could not be read.
const FRESH: &str = "new";
const DAMAGED: &str = "damaged";
/// How long a file is waited for that something else has open, a scanner for one.
const BUSY: Duration = if cfg!(test) { Duration::from_millis(400) } else { Duration::from_secs(5) };

/// What is kept of an account in the open.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct KeptAccount {
    id: u32,
    name: String,
    /// The name of its browser profile, in hexadecimal digits.
    profile: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct KeptClient {
    folder: Option<String>,
    position: Option<Position>,
}

/// All that is kept in the open.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    pc: Option<Pc>,
    settings: Settings,
    accounts: Vec<KeptAccount>,
    presets: Vec<Preset>,
    preset: u32,
    links: Vec<Link>,
    clients: [KeptClient; 3],
    unfinished: Option<String>,
    next: u32,
}

/// What is kept of a login, both sealed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct KeptLogin {
    user: Vec<u8>,
    password: Option<Vec<u8>>,
}

type KeptLogins = BTreeMap<u32, KeptLogin>;

pub struct Store {
    folder: PathBuf,
    settings: Option<Kept>,
    /// The IDs as they are in the file: sealing one again gives other bytes, so what is there
    /// is compared before it is sealed.
    users: BTreeMap<u32, (String, KeptLogin)>,
    guest: bool,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Option<[u8; 16]> {
    let mut bytes = [0; 16];
    if text.len() != 32 || !text.is_ascii() {
        return None;
    }
    for (byte, at) in bytes.iter_mut().zip((0..32).step_by(2)) {
        *byte = u8::from_str_radix(&text[at..at + 2], 16).ok()?;
    }
    Some(bytes)
}

/// Writes a file so that it is either the old one or the new one, whenever the PC goes down.
fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let fresh = path.with_extension(FRESH);
    let mut file = File::create(&fresh)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&fresh, path)
}

/// Why what a file holds is not to be had.
#[derive(Debug)]
enum Trouble {
    /// It is no good, and was put aside.
    Damaged(String),
    /// It may be good, and cannot be read as things are.
    Kept(io::Error),
}

fn read<T: for<'a> Deserialize<'a>>(path: &Path) -> Result<Option<T>, Trouble> {
    let begun = Instant::now();
    let read = loop {
        match fs::read(path) {
            Err(why) if why.kind() != io::ErrorKind::NotFound && begun.elapsed() < BUSY => {
                std::thread::sleep(Duration::from_millis(50));
            }
            read => break read,
        }
    };
    let why = match read {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(kept) => return Ok(Some(kept)),
            Err(why) => why.to_string(),
        },
        Err(why) if why.kind() == io::ErrorKind::NotFound => return Ok(None),
        // Access denied, a sharing or a lock violation.
        Err(why) if matches!(why.raw_os_error(), Some(5 | 32 | 33)) => return Err(Trouble::Kept(why)),
        Err(why) => why.to_string(),
    };
    // It is put aside instead of written over: there may be a way to save it.
    let _ = fs::rename(path, path.with_extension(DAMAGED));
    Err(Trouble::Damaged(why))
}

impl Store {
    pub fn new(folder: PathBuf) -> Store {
        Store { folder, settings: None, users: BTreeMap::new(), guest: false }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Whether the last run was for a guest and did not come to its end.
    pub fn left_by_a_guest(&self) -> bool {
        self.folder.join(GUEST).exists()
    }

    pub fn guest_is_gone(&self) -> io::Result<()> {
        match fs::remove_file(self.folder.join(GUEST)) {
            Err(why) if why.kind() != io::ErrorKind::NotFound => Err(why),
            _ => Ok(()),
        }
    }

    /// Puts what is kept into a new model. What is damaged is left out, and why is given back
    /// for the log: the app starts with what there is. `Err` where something is kept and cannot
    /// be read now: to go on without it would be to write over it.
    pub fn load(&mut self) -> io::Result<(Model, Vec<String>)> {
        let mut model = Model::default();
        let mut wrong = Vec::new();
        let kept: Kept = match read(&self.folder.join(SETTINGS)) {
            Ok(Some(kept)) => kept,
            Ok(None) => return Ok((model, wrong)),
            Err(Trouble::Damaged(why)) => {
                wrong.push(format!("the settings could not be read: {why}"));
                return Ok((model, wrong));
            }
            Err(Trouble::Kept(why)) => return Err(why),
        };
        let logins: KeptLogins = match read(&self.folder.join(LOGINS)) {
            Ok(logins) => logins.unwrap_or_default(),
            Err(Trouble::Damaged(why)) => {
                wrong.push(format!("the logins could not be read: {why}"));
                KeptLogins::new()
            }
            Err(Trouble::Kept(why)) => return Err(why),
        };

        model.pc = kept.pc;
        model.settings = kept.settings.clone();
        model.accounts = kept
            .accounts
            .iter()
            .map(|account| {
                let login = logins.get(&account.id).cloned().unwrap_or_default();
                let user = if login.user.is_empty() {
                    String::new()
                } else {
                    match secret::open(&login.user) {
                        Ok(user) => String::from_utf8_lossy(&user).into_owned(),
                        Err(why) => {
                            // As after the folder was brought here from another PC.
                            wrong.push(format!("a login could not be opened: {why}"));
                            String::new()
                        }
                    }
                };
                let password = login.password.clone().filter(|sealed| secret::open(sealed).is_ok());
                self.users.insert(account.id, (user.clone(), login));
                Account {
                    id: account.id,
                    name: account.name.clone(),
                    user,
                    password,
                    profile: unhex(&account.profile).unwrap_or_else(profile),
                    ..Account::default()
                }
            })
            .collect();
        if !kept.presets.is_empty() {
            model.presets = kept.presets.clone();
        }
        model.links = kept.links.clone();
        for (client, was) in model.clients.iter_mut().zip(&kept.clients) {
            client.folder = was.folder.clone().map_or(Folder::None, Folder::There);
            client.position = was.position;
        }
        model.unfinished = kept.unfinished.clone();
        let used = model.accounts.iter().map(|account| account.id);
        let used =
            used.chain(model.presets.iter().map(|preset| preset.id)).chain(model.links.iter().map(|link| link.id));
        model.next = used.max().unwrap_or_default().max(kept.next.saturating_sub(1)) + 1;
        if !model.presets.iter().any(|preset| preset.id == kept.preset) {
            model.preset = model.presets[0].id;
        } else {
            model.preset = kept.preset;
        }
        let known: Vec<u32> = model.accounts.iter().map(|account| account.id).collect();
        for preset in &mut model.presets {
            preset.accounts = preset.accounts.map(|account| account.filter(|account| known.contains(account)));
        }
        model.use_preset(model.preset);
        self.settings = Some(kept);
        Ok((model, wrong))
    }

    /// Writes what is new about the model. `Err` where the disk would not have it: it is tried
    /// again with the next change.
    pub fn save(&mut self, model: &Model) -> io::Result<()> {
        if model.pc.is_none() {
            return Ok(());
        }
        if model.cafe() {
            return self.save_nothing();
        }
        let kept = Kept {
            pc: model.pc,
            settings: model.settings.clone(),
            accounts: model
                .accounts
                .iter()
                .map(|account| KeptAccount {
                    id: account.id,
                    name: account.name.clone(),
                    profile: hex(&account.profile),
                })
                .collect(),
            presets: model.presets.clone(),
            preset: model.preset,
            links: model.links.clone(),
            clients: model
                .clients
                .each_ref()
                .map(|client| KeptClient { folder: client.folder.path().map(String::from), position: client.position }),
            unfinished: model.unfinished.clone(),
            next: model.next,
        };
        self.save_logins(model)?;
        if self.settings.as_ref() != Some(&kept) {
            fs::create_dir_all(&self.folder)?;
            write(&self.folder.join(SETTINGS), &serde_json::to_vec_pretty(&kept)?)?;
            self.settings = Some(kept);
        }
        Ok(())
    }

    fn save_logins(&mut self, model: &Model) -> io::Result<()> {
        let same = |account: &Account| {
            self.users
                .get(&account.id)
                .is_some_and(|(user, kept)| *user == account.user && kept.password == account.password)
        };
        if self.users.len() == model.accounts.len() && model.accounts.iter().all(same) {
            return Ok(());
        }
        let mut users = BTreeMap::new();
        for account in &model.accounts {
            let user = match self.users.get(&account.id) {
                Some((user, kept)) if *user == account.user => kept.user.clone(),
                _ if account.user.is_empty() => Vec::new(),
                _ => secret::seal(account.user.as_bytes())?,
            };
            users.insert(account.id, (account.user.clone(), KeptLogin { user, password: account.password.clone() }));
        }
        let logins: KeptLogins = users.iter().map(|(id, (_, login))| (*id, login.clone())).collect();
        fs::create_dir_all(&self.folder)?;
        write(&self.folder.join(LOGINS), &serde_json::to_vec(&logins)?)?;
        self.users = users;
        Ok(())
    }

    /// Nothing of a guest is written, and what was kept before goes.
    fn save_nothing(&mut self) -> io::Result<()> {
        if self.guest {
            return Ok(());
        }
        fs::create_dir_all(&self.folder)?;
        File::create(self.folder.join(GUEST))?;
        let kept = [SETTINGS, LOGINS].map(|name| self.folder.join(name));
        let all = kept.iter().flat_map(|file| [file.clone(), file.with_extension(FRESH), file.with_extension(DAMAGED)]);
        for file in all.chain([self.folder.join(ICON)]) {
            match fs::remove_file(file) {
                Err(why) if why.kind() != io::ErrorKind::NotFound => return Err(why),
                _ => {}
            }
        }
        self.settings = None;
        self.users.clear();
        self.guest = true;
        Ok(())
    }

    /// The user has made this PC their own after all.
    pub fn no_guest(&mut self) -> io::Result<()> {
        self.guest = false;
        self.guest_is_gone()
    }
}

/// The name of a browser profile nobody else has.
pub fn profile() -> [u8; 16] {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).expect("Windows has random numbers");
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Login, Theme};

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Scratch {
            let folder = std::env::temp_dir().join(format!("gmc-store-{}", hex(&profile())));
            fs::create_dir_all(&folder).unwrap();
            Scratch(folder)
        }

        fn store(&self) -> Store {
            Store::new(self.0.clone())
        }

        fn bytes(&self) -> Vec<u8> {
            fs::read_dir(&self.0).unwrap().flat_map(|file| fs::read(file.unwrap().path()).unwrap()).collect()
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn filled() -> Model {
        let mut model = Model { pc: Some(Pc::Home), ..Model::default() };
        model.clients[0].folder = Folder::There(r"D:\Gersang".into());
        model.clients[1].folder = Folder::There(r"D:\Gersang2".into());
        model.clients[0].position = Some(Position { left: -8, top: 0, width: 1024, height: 768 });
        model.unfinished = Some(r"E:\AK Interactive\Gersang".into());
        let id = model.add_account("본캐", "main-login-01", profile(), None).unwrap();
        model.account_mut(id).unwrap().password = Some(secret::seal(b"a password").unwrap());
        model.add_account("창고", "", profile(), None).unwrap();
        model.add_preset().unwrap();
        model.settings.theme = Theme::Dark;
        model.settings.keys[5] = "Ctrl + `".into();
        model
    }

    #[test]
    fn what_is_kept_comes_back() {
        let scratch = Scratch::new();
        let mut model = filled();
        scratch.store().save(&model).unwrap();
        let (read, wrong) = scratch.store().load().unwrap();
        assert_eq!(wrong, Vec::<String>::new());
        assert_eq!(read, model);
        // How a login stands is not kept: the homepage has forgotten it by then.
        model.accounts[0].login = Login::In;
        scratch.store().save(&model).unwrap();
        assert_eq!(scratch.store().load().unwrap().0.accounts[0].login, Login::Out);
    }

    #[test]
    fn no_file_says_who_the_user_is() {
        let scratch = Scratch::new();
        scratch.store().save(&filled()).unwrap();
        let bytes = scratch.bytes();
        for secret in ["main-login-01", "a password"] {
            let wide: Vec<u8> = secret.encode_utf16().flat_map(u16::to_le_bytes).collect();
            for part in [secret.as_bytes(), &wide] {
                assert!(!bytes.windows(part.len()).any(|window| window == part), "{secret}");
            }
        }
    }

    #[test]
    fn only_what_is_new_is_written() {
        let scratch = Scratch::new();
        let mut store = scratch.store();
        let mut model = filled();
        store.save(&model).unwrap();
        let logins = fs::read(scratch.0.join(LOGINS)).unwrap();
        fs::remove_file(scratch.0.join(SETTINGS)).unwrap();
        store.save(&model).unwrap();
        assert!(!scratch.0.join(SETTINGS).exists(), "nothing has changed");
        model.settings.lock = true;
        store.save(&model).unwrap();
        assert!(scratch.0.join(SETTINGS).exists());
        assert_eq!(fs::read(scratch.0.join(LOGINS)).unwrap(), logins, "the logins are the same");
        // Another run of the app does not seal them anew either.
        let mut again = scratch.store();
        let (mut model, _) = again.load().unwrap();
        model.settings.lock = false;
        again.save(&model).unwrap();
        assert_eq!(fs::read(scratch.0.join(LOGINS)).unwrap(), logins);
    }

    #[test]
    fn a_damaged_file_does_not_keep_the_app_from_starting() {
        let scratch = Scratch::new();
        scratch.store().save(&filled()).unwrap();
        fs::write(scratch.0.join(LOGINS), b"{\"5\":").unwrap();
        let (model, wrong) = scratch.store().load().unwrap();
        assert_eq!((model.accounts.len(), wrong.len()), (2, 1));
        assert!(model.accounts[0].user.is_empty() && model.accounts[0].password.is_none());
        assert!(scratch.0.join("logins.damaged").exists(), "it is put aside");
        fs::write(scratch.0.join(SETTINGS), b"").unwrap();
        let (model, wrong) = scratch.store().load().unwrap();
        assert_eq!((model, wrong.len()), (Model::default(), 1));
    }

    #[test]
    fn a_file_that_is_in_use_is_waited_for_and_never_written_over() {
        use std::os::windows::fs::OpenOptionsExt;
        let scratch = Scratch::new();
        let model = filled();
        scratch.store().save(&model).unwrap();
        for name in [SETTINGS, LOGINS] {
            let hold = || fs::OpenOptions::new().read(true).share_mode(0).open(scratch.0.join(name)).unwrap();
            let file = hold();
            let lets_go = std::thread::spawn(move || {
                std::thread::sleep(BUSY / 2);
                drop(file);
            });
            assert_eq!(scratch.store().load().unwrap(), (model.clone(), Vec::new()), "{name}");
            lets_go.join().unwrap();
            let _file = hold();
            assert_eq!(scratch.store().load().unwrap_err().raw_os_error(), Some(32), "{name}");
        }
        assert_eq!(scratch.store().load().unwrap(), (model, Vec::new()));
    }

    #[test]
    fn what_an_older_app_did_not_write_is_as_in_a_new_one() {
        let scratch = Scratch::new();
        fs::write(scratch.0.join(SETTINGS), br#"{"pc":"home","settings":{"tray":false},"what":1}"#).unwrap();
        let (model, wrong) = scratch.store().load().unwrap();
        assert_eq!(wrong, Vec::<String>::new());
        assert!(!model.settings.tray && model.settings.notify);
        assert_eq!((model.presets.len(), model.preset), (1, 1));
        assert!(model.next > 1, "a number that is in use is not given again");
    }

    #[test]
    fn a_guest_leaves_nothing() {
        let scratch = Scratch::new();
        let mut store = scratch.store();
        let mut model = filled();
        store.save(&model).unwrap();
        model.pc = Some(Pc::Cafe);
        store.save(&model).unwrap();
        model.settings.lock = true;
        store.save(&model).unwrap();
        let left: Vec<_> = fs::read_dir(&scratch.0).unwrap().map(|file| file.unwrap().file_name()).collect();
        assert_eq!(left, [GUEST]);
        assert!(scratch.store().left_by_a_guest());
        assert_eq!(scratch.store().load().unwrap().0, Model::default(), "the next run asks again");
        store.guest_is_gone().unwrap();
        store.guest_is_gone().unwrap();
        assert!(!scratch.store().left_by_a_guest());
    }

    #[test]
    fn nothing_is_written_before_the_user_has_said_whose_pc_it_is() {
        let scratch = Scratch::new();
        scratch.store().save(&Model::default()).unwrap();
        assert_eq!(fs::read_dir(&scratch.0).unwrap().count(), 0);
    }
}
