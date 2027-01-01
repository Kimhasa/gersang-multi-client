//! The settings as one line of text, to be taken to another PC: by the clipboard, a message
//! or a mail. The line is sealed with words the user chooses. Without them it says nothing,
//! and it cannot be changed.

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
use data_encoding::BASE64URL_NOPAD;
use gmc_desktop::secret;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::day::Day;
use crate::model::{Account, Model, is_address};

/// What every line begins with. The number is that of its form: an app that knows a later one
/// begins it with another.
const MARK: &str = "GS1-";
const SALT: usize = 16;
const NONCE: usize = 24;
/// Longer than any line this app makes: ten accounts and all the rest come to two thousand.
const LONGEST: usize = 200_000;
/// How long a line can be made to last, in days.
pub const MOST_DAYS: u32 = 365;

/// How much work it is to try one guess at the words: memory in KiB, and rounds over it. It
/// takes the user a third of a second, and whoever has a stolen line that long for each guess
/// and that much memory for each at once.
const MEMORY: u32 = 128 * 1024;
const ROUNDS: u32 = 3;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct CodeAccount {
    name: String,
    user: String,
    password: Option<Zeroizing<String>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct CodePreset {
    name: String,
    /// The accounts of the clients, by their places in the list.
    accounts: [Option<usize>; 3],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct CodeLink {
    name: String,
    url: String,
}

/// What a line holds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Code {
    /// The last day it is taken on, as in "2027-01-08". `None` is for good.
    until: Option<String>,
    accounts: Vec<CodeAccount>,
    presets: Vec<CodePreset>,
    preset: usize,
    links: Vec<CodeLink>,
    keys: [String; 6],
    targets: [bool; 3],
}

/// What is wrong with a line, or with the words it was to be opened with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    NoCode,
    /// A later version of the app made it.
    Newer,
    WrongWords,
    Over,
}

/// What the user looks through before a line replaces their settings.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Review {
    until: String,
    accounts: usize,
    passwords: usize,
    presets: usize,
    links: usize,
    keys: usize,
    targets: String,
    outside: Vec<Outside>,
}

/// A link that leads somewhere else than the game's homepage: whoever made the line may have
/// put it there.
#[derive(Clone, Debug, PartialEq, Serialize)]
struct Outside {
    name: String,
    host: String,
    url: String,
}

fn key(words: &str, salt: &[u8]) -> Option<Zeroizing<[u8; 32]>> {
    let mut key = Zeroizing::new([0; 32]);
    let params = Params::new(MEMORY, ROUNDS, 1, Some(32)).ok()?;
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(words.as_bytes(), salt, &mut *key)
        .ok()?;
    Some(key)
}

impl Code {
    /// The settings of `model`, to be taken on up to `days` days from `today`.
    pub fn of(model: &Model, today: Day, days: Option<u32>) -> Code {
        let place = |id: Option<u32>| id.and_then(|id| model.accounts.iter().position(|account| account.id == id));
        let password = |sealed: &Vec<u8>| {
            let open = secret::open(sealed).ok()?;
            std::str::from_utf8(&open).ok().map(|text| Zeroizing::new(text.to_owned()))
        };
        Code {
            until: days.map(|days| Day::of(today.number() + i64::from(days)).to_string()),
            accounts: model
                .accounts
                .iter()
                .map(|account| CodeAccount {
                    name: account.name.clone(),
                    user: account.user.clone(),
                    password: account.password.as_ref().and_then(password),
                })
                .collect(),
            presets: model
                .presets
                .iter()
                .map(|preset| CodePreset { name: preset.name.clone(), accounts: preset.accounts.map(place) })
                .collect(),
            preset: model.presets.iter().position(|preset| preset.id == model.preset).unwrap_or_default(),
            links: model.links.iter().map(|link| CodeLink { name: link.name.clone(), url: link.url.clone() }).collect(),
            keys: model.settings.keys.clone(),
            targets: model.settings.targets,
        }
    }

    /// The line, sealed with `words`. `None` where the PC has not enough memory for it.
    pub fn seal(&self, words: &str) -> Option<String> {
        let mut bytes = vec![0; SALT + NONCE];
        getrandom::fill(&mut bytes).ok()?;
        let plain = Zeroizing::new(serde_json::to_vec(self).ok()?);
        let key = key(words, &bytes[..SALT])?;
        let cipher = XChaCha20Poly1305::new_from_slice(&*key).ok()?;
        let nonce = <[u8; NONCE]>::try_from(&bytes[SALT..]).ok()?;
        let sealed = cipher.encrypt(&nonce.into(), Payload { msg: &plain, aad: MARK.as_bytes() }).ok()?;
        bytes.extend(sealed);
        Some(MARK.to_owned() + &BASE64URL_NOPAD.encode(&bytes))
    }

    /// What `line` holds, opened with `words`.
    pub fn open(line: &str, words: &str, today: Day) -> Result<Code, Problem> {
        if line.len() > LONGEST {
            return Err(Problem::NoCode);
        }
        // A line that went through a message may have been broken into several.
        let line: String = line.split_whitespace().collect();
        let Some(rest) = line.strip_prefix(MARK) else {
            let form = line.strip_prefix("GS").and_then(|rest| rest.split_once('-')).map(|(form, _)| form);
            let newer = form.is_some_and(|form| !form.is_empty() && form.bytes().all(|byte| byte.is_ascii_digit()));
            return Err(if newer { Problem::Newer } else { Problem::NoCode });
        };
        let bytes = BASE64URL_NOPAD.decode(rest.as_bytes()).map_err(|_| Problem::NoCode)?;
        let (Some(salt), Some(nonce), Some(sealed)) =
            (bytes.get(..SALT), bytes.get(SALT..SALT + NONCE), bytes.get(SALT + NONCE..))
        else {
            return Err(Problem::NoCode);
        };
        let key = key(words, salt).ok_or(Problem::NoCode)?;
        let cipher = XChaCha20Poly1305::new_from_slice(&*key).map_err(|_| Problem::NoCode)?;
        let nonce = <[u8; NONCE]>::try_from(nonce).map_err(|_| Problem::NoCode)?;
        let plain = cipher
            .decrypt(&nonce.into(), Payload { msg: sealed, aad: MARK.as_bytes() })
            .map(Zeroizing::new)
            .map_err(|_| Problem::WrongWords)?;
        let code: Code = serde_json::from_slice(&plain).map_err(|_| Problem::Newer)?;
        let over = code.until.as_deref().and_then(Day::read).is_some_and(|until| until.number() < today.number());
        if over { Err(Problem::Over) } else { Ok(code) }
    }

    pub fn review(&self) -> Review {
        let targets: Vec<&str> =
            crate::model::CLIENTS.iter().zip(self.targets).filter(|(_, on)| *on).map(|(name, _)| *name).collect();
        Review {
            until: self.until.as_ref().map_or("무기한".into(), |day| format!("{day}까지")),
            accounts: self.accounts.len(),
            passwords: self.accounts.iter().filter(|account| account.password.is_some()).count(),
            presets: self.presets.len(),
            links: self.links.len(),
            keys: self.keys.iter().filter(|key| !key.is_empty()).count(),
            targets: if targets.is_empty() { "미지정".into() } else { targets.join(", ") },
            outside: self
                .links
                .iter()
                .filter_map(|link| {
                    let url: url::Url = link.url.parse().ok()?;
                    let host = url.host_str()?.to_owned();
                    (!crate::browser::is_ours(&url)).then(|| Outside {
                        name: link.name.clone(),
                        host,
                        url: link.url.clone(),
                    })
                })
                .collect(),
        }
    }

    /// Puts what the line holds in the place of what `model` has. Gives back the accounts that
    /// were there. What a line can hold is held to the same rules as what the user types: it
    /// may come from anybody.
    pub fn apply(&self, model: &mut Model) -> Vec<Account> {
        let before = std::mem::take(&mut model.accounts);
        for client in &mut model.clients {
            client.account = None;
            client.start = Default::default();
        }
        let ids: Vec<Option<u32>> = self
            .accounts
            .iter()
            .map(|account| {
                let id = model.add_account(&account.name, &account.user, crate::store::profile(), None)?;
                let sealed = account.password.as_ref().and_then(|password| secret::seal(password.as_bytes()).ok());
                model.account_mut(id)?.password = sealed;
                Some(id)
            })
            .collect();
        let account = |place: Option<usize>| place.and_then(|place| ids.get(place).copied().flatten());
        model.presets.clear();
        for preset in &self.presets {
            let mut accounts = preset.accounts.map(account);
            // An account is with one client at a time.
            for at in 1..3 {
                if accounts[..at].contains(&accounts[at]) {
                    accounts[at] = None;
                }
            }
            model.restore_preset(&preset.name, accounts);
        }
        if model.presets.is_empty() {
            model.restore_preset("1", [None; 3]);
        }
        // The clients may be running: they go on, with what is chosen from now on.
        let used = model.presets.get(self.preset).unwrap_or(&model.presets[0]).clone();
        model.preset = used.id;
        for (client, account) in model.clients.iter_mut().zip(used.accounts) {
            client.account = account;
        }
        model.links.clear();
        for link in self.links.iter().filter(|link| is_address(&link.url)) {
            model.add_link(&link.name, &link.url);
        }
        let keys = &mut model.settings.keys;
        keys.iter_mut().for_each(String::clear);
        for (index, key) in self.keys.iter().enumerate() {
            if crate::play::unfit(keys, index, key).is_none() {
                keys[index].clone_from(key);
            }
        }
        model.settings.targets = self.targets;
        before
    }
}

/// Where what was read last is kept until the user has looked through it.
pub type Read = Option<Code>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Folder, Pc};

    const TODAY: Day = Day { year: 2027, month: 1, day: 1 };

    fn filled() -> Model {
        let mut model = Model { pc: Some(Pc::Home), ..Model::default() };
        for client in &mut model.clients {
            client.folder = Folder::There(r"D:\Gersang".into());
        }
        for (name, user, password) in
            [("본캐", "main01", Some("비밀 \"!7\\x")), ("부캐1", "sub01", None), ("창고", "", None)]
        {
            let id = model.add_account(name, user, [7; 16], None).unwrap();
            model.account_mut(id).unwrap().password =
                password.map(|password| secret::seal(password.as_bytes()).unwrap());
        }
        model.add_preset().unwrap();
        model.rename_preset(model.preset, "생산");
        model.assign(Some(2), None);
        model.settings.keys[5] = "Ctrl + `".into();
        model.settings.targets = [true, false, true];
        model.links.truncate(1);
        model.add_link("카페", "https://cafe.naver.com/a");
        model
    }

    #[test]
    fn what_is_sealed_comes_out_with_the_same_words() {
        let model = filled();
        let code = Code::of(&model, TODAY, Some(7));
        let line = code.seal("ABCD-1234-EFGH").unwrap();
        assert!(line.starts_with("GS1-") && line.len() < 2000 && line.is_ascii());
        assert_eq!(Code::open(&line, "ABCD-1234-EFGH", TODAY), Ok(code.clone()));
        // As it comes out of a message that has broken it into lines.
        let broken = format!(" {}\r\n {} ", &line[..100], &line[100..]);
        assert_eq!(Code::open(&broken, "ABCD-1234-EFGH", TODAY), Ok(code.clone()));
        assert_eq!(Code::open(&line, "ABCD-1234-EFGh", TODAY), Err(Problem::WrongWords));
        assert_ne!(code.seal("ABCD-1234-EFGH").unwrap(), line, "no two lines are the same");
    }

    #[test]
    fn a_line_that_was_changed_is_not_opened() {
        let line = Code::of(&filled(), TODAY, None).seal("words").unwrap();
        for at in [4, 30, 60, line.len() - 2] {
            let other = if line.as_bytes()[at] == b'A' { "B" } else { "A" };
            let mut changed = line.clone();
            changed.replace_range(at..=at, other);
            assert_eq!(Code::open(&changed, "words", TODAY), Err(Problem::WrongWords), "{at}");
        }
    }

    #[test]
    fn what_is_no_line_is_said_to_be_none() {
        for text in ["", "GS1", "GS1-", "GS1-AAAA", "GS-1", "GSx-AAAA", "hello", "GS1-한글", "GS1-****"] {
            assert_eq!(Code::open(text, "words", TODAY), Err(Problem::NoCode), "{text}");
        }
        assert_eq!(Code::open("GS2-AAAA", "words", TODAY), Err(Problem::Newer));
        assert_eq!(Code::open(&"A".repeat(LONGEST + 1), "words", TODAY), Err(Problem::NoCode));
    }

    #[test]
    fn a_line_is_taken_up_to_its_last_day() {
        let line = Code::of(&filled(), TODAY, Some(1)).seal("words").unwrap();
        let day = |day| Day { year: 2027, month: 1, day };
        assert!(Code::open(&line, "words", day(2)).is_ok());
        assert_eq!(Code::open(&line, "words", day(3)), Err(Problem::Over));
    }

    #[test]
    fn a_line_brings_everything_it_says() {
        let from = filled();
        let code = Code::of(&from, TODAY, None);
        let mut to = Model { pc: Some(Pc::Home), ..Model::default() };
        to.clients[0].folder = Folder::There(r"E:\Game".into());
        to.settings.tray = false;
        let old = to.add_account("있던 계정", "old", [1; 16], None).unwrap();
        let gone = code.apply(&mut to);
        assert_eq!(gone.iter().map(|account| account.id).collect::<Vec<_>>(), [old]);
        let names = |model: &Model| -> Vec<(String, String)> {
            model.accounts.iter().map(|account| (account.name.clone(), account.user.clone())).collect()
        };
        assert_eq!(names(&to), names(&from));
        let password = secret::open(to.accounts[0].password.as_ref().unwrap()).unwrap();
        assert_eq!(password.as_slice(), "비밀 \"!7\\x".as_bytes());
        assert!(to.accounts.iter().all(|account| account.profile != [7; 16] && account.id != old));
        // The clients have the accounts they had there, whatever folders there are here.
        let given = |model: &Model| {
            model
                .clients
                .each_ref()
                .map(|client| client.account.and_then(|id| model.account(id)).map(|a| a.name.clone()))
        };
        assert_eq!(given(&to), given(&from));
        assert_eq!(to.presets.iter().map(|preset| preset.name.as_str()).collect::<Vec<_>>(), ["1", "생산"]);
        assert_eq!((to.links.len(), to.settings.keys[5].as_str()), (2, "Ctrl + `"));
        assert_eq!(to.settings.targets, [true, false, true]);
        // What belongs to this PC stays.
        assert!(!to.settings.tray && to.clients[0].folder == Folder::There(r"E:\Game".into()));
    }

    #[test]
    fn a_line_of_somebody_else_is_held_to_the_same_rules() {
        let mut code = Code::of(&filled(), TODAY, None);
        code.accounts[1].name = "본캐".into();
        code.presets[0].accounts = [Some(0), Some(0), Some(99)];
        code.preset = 77;
        code.keys[0] = "rm -rf".into();
        code.links[0].url = "javascript:alert(1)".into();
        code.links.extend((0..9).map(|_| CodeLink { name: "x".into(), url: "https://a.b/".into() }));
        let mut model = Model { pc: Some(Pc::Home), ..Model::default() };
        code.apply(&mut model);
        assert_eq!(model.accounts.len(), 2, "two do not have one name");
        assert_eq!(model.presets[0].accounts, [Some(model.accounts[0].id), None, None]);
        assert!(model.presets.iter().any(|preset| preset.id == model.preset));
        assert_eq!(model.settings.keys[0], "");
        assert_eq!(model.links.len(), 4);
        let review = Code::of(&filled(), TODAY, Some(7)).review();
        assert_eq!((review.until.as_str(), review.accounts, review.passwords), ("2027-01-08까지", 3, 1));
        assert_eq!((review.targets.as_str(), review.outside.len()), ("본클, 3클", 1));
        assert_eq!(review.outside[0].host, "cafe.naver.com");
    }
}
