//! What is being done with the game's files, and what that leaves the user free to do. The
//! work itself is done by `gmc-engine`; what it says is put in here.

use crate::model::{Account, CLIENTS, Damage, Folder, Model, Slot, Start, Update, Why};

/// How far a patch is, or a repair, which goes the same way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Patch {
    /// There is nothing to do.
    #[default]
    None,
    /// Something is to be downloaded, or put in place once it is.
    New,
    Downloads,
    Paused,
    /// What was downloaded is looked through before it is used.
    Checks,
    /// Files are put in place. That is not interrupted. This client was begun last, and others
    /// may be at it as well: see [`Model::at_it`].
    Applies(Slot),
    Failed,
}

/// Putting away what a patch has left that was cut off, by a PC that went down.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Recovery {
    Runs,
    /// Its files are in use: by these clients, or by something the app does not know.
    Waits {
        clients: Vec<Slot>,
        why: Why,
    },
    Failed(Why),
}

/// Looking through all of the game's files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scan {
    pub slot: Slot,
    pub percent: u8,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Work {
    /// The folders are looked at for the first time: nothing is known of them yet.
    pub starting: bool,
    pub patch: Patch,
    /// The version the clients are to be patched to.
    pub target: Option<u32>,
    /// How far all of it is.
    pub percent: u8,
    /// How much there is to download, and how much of it is there, in bytes.
    pub total: Option<u64>,
    pub done: u64,
    /// All of it is downloaded, and only to be put in place.
    pub staged: bool,
    /// Damaged files are replaced, instead of old ones.
    pub repair: bool,
    /// Why the download failed. `None` where that is not what failed.
    pub download_error: Option<Why>,
    /// What was finished last. It is said for a moment.
    pub result: Option<Said>,
    pub recovery: Option<(Slot, Recovery)>,
    pub scan: Option<Scan>,
    /// A folder the user has picked for the game is looked through before it is used.
    pub taking: bool,
}

/// What has come of something the band showed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Said {
    pub title: String,
    pub note: String,
    pub failed: bool,
}

/// What was found where a folder is to be.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Nothing,
    Empty,
    /// It was deleted from here a moment ago.
    Removed,
    /// A client that can be used as it is, and whether it has all of the game to itself.
    Client {
        copy: bool,
    },
    /// What was begun here was cut off, and can be gone on with.
    Begun,
    /// A client that is no good any more, such as one that was cut off from 본클.
    BrokenClient,
    /// The folder has other files in it.
    Other,
    Unreadable,
    /// It is the folder of another client.
    Taken(Slot),
    /// It is inside the folder of a client.
    Inside(Slot),
    /// The folder of a client is inside it.
    Around(Slot),
}

/// What the app knows of a folder it is to make a client in, or to install the game in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ground {
    pub kind: Kind,
    /// Why no client can be there, whatever is there now.
    pub refused: Option<String>,
    /// The drive can hold clients.
    pub usable: bool,
    /// It can hold folders that lead to 본클 as well.
    pub links: bool,
    pub free: u64,
    /// What a client needs there that uses the files of 본클, and one that has its own.
    pub link: u64,
    pub copy: u64,
}

/// What goes on with the folder on an open screen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    /// The folder is looked at.
    #[default]
    Looks,
    /// It is known what there is, and the user is to decide.
    Ready,
    /// In percent.
    Makes(u8),
    /// The client that is there already is looked through before it is used.
    Adopts(u8),
    Deletes,
    NotMade(Why),
    NotAdopted(Why),
    NotDeleted(Why),
}

impl Stage {
    pub fn runs(&self) -> bool {
        matches!(self, Stage::Makes(_) | Stage::Adopts(_) | Stage::Deletes)
    }

    pub fn failed(&self) -> bool {
        matches!(self, Stage::NotMade(_) | Stage::NotAdopted(_) | Stage::NotDeleted(_))
    }
}

/// Making a client, or giving it another folder.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Create {
    pub slot: Slot,
    /// It has a folder, and is to have another one.
    pub changing: bool,
    pub path: String,
    /// It is to have all of the game to itself.
    pub copy: bool,
    pub ground: Ground,
    pub stage: Stage,
    /// The screen has been left. What was begun there goes on, and what has failed is said
    /// on the card of the client until the screen is opened again.
    pub away: bool,
    /// It has been called off, and what was made is being removed.
    pub stops: bool,
}

/// How the folder a client is to be made in looks, one thing after another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fit {
    /// The client that is there can be used as it is.
    pub adopt: bool,
    /// What is there cannot be used, and may be deleted.
    pub broken: bool,
    /// What is there cannot be used or built on.
    pub invalid: bool,
    pub low: bool,
    pub refused: bool,
    /// The drive cannot hold a client of the kind the user chose.
    pub format: bool,
}

impl Ground {
    pub fn fresh(&self) -> bool {
        matches!(self.kind, Kind::Nothing | Kind::Empty | Kind::Removed | Kind::Begun)
    }

    /// Whether what is there may be deleted.
    pub fn removable(&self) -> bool {
        matches!(self.kind, Kind::Client { .. } | Kind::Begun | Kind::BrokenClient)
    }

    pub fn short_of(&self, needed: u64) -> bool {
        needed > self.free
    }
}

impl Create {
    /// What a client of the kind the user chose needs on the drive.
    pub fn needed(&self) -> u64 {
        if self.copy { self.ground.copy } else { self.ground.link }
    }

    pub fn fit(&self) -> Fit {
        let ground = &self.ground;
        let adopt = matches!(ground.kind, Kind::Client { .. });
        Fit {
            adopt,
            broken: ground.kind == Kind::BrokenClient,
            invalid: matches!(self.stage, Stage::NotAdopted(_)) || !(adopt || ground.fresh()),
            // Of one that was begun a part is there, and how much is only known to the engine.
            low: ground.fresh() && ground.kind != Kind::Begun && ground.short_of(self.needed()),
            refused: ground.refused.is_some(),
            format: ground.fresh() && !(ground.usable && (self.copy || ground.links)),
        }
    }

    /// How many things there are for the user to change before a client can be made there.
    pub fn problems(&self) -> usize {
        let fit = self.fit();
        [fit.invalid, fit.low, fit.refused, fit.format].into_iter().filter(|wrong| *wrong).count()
    }

    /// What the user is to change.
    pub fn to_change(&self) -> Option<&'static str> {
        let (fit, ground) = (self.fit(), &self.ground);
        if fit.broken {
            return Some("클라 폴더 변경 또는 삭제 필요");
        }
        // The other method is no way out where the drive has no room for either.
        let neither = !ground.usable || ground.short_of(ground.link) || fit.format && ground.short_of(ground.copy);
        if fit.invalid || fit.refused || (fit.low || fit.format) && neither {
            return Some("클라 폴더 변경 필요");
        }
        (fit.low || fit.format).then_some("생성 방식 또는 클라 폴더 변경 필요")
    }

    /// Whether it was not made for something the user has to change first. Such a client has
    /// not failed: it only waits.
    pub fn only_unfit(&self) -> bool {
        matches!(self.stage, Stage::NotMade(_)) && self.problems() > 0
    }
}

/// Installing the game.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Install {
    pub path: String,
    pub ground: Ground,
    pub stage: InstallStage,
    /// The screen was left while the folder on it was being deleted.
    pub away: bool,
    /// The server is asked how much it takes.
    pub asks: bool,
    /// What it takes on the drive. 0 where that is not known.
    pub room: u64,
    /// How much there is to download, and how much of it is there, in bytes.
    pub total: u64,
    pub done: u64,
    pub files: u32,
    pub all_files: u32,
    pub step: InstallStep,
    /// How far all of it is.
    pub percent: u8,
    /// It is the server that it has failed at, which may be there again in a while.
    pub again: bool,
}

/// What an install is at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InstallStep {
    /// It is found out what there is to do.
    #[default]
    Begins,
    /// The files of the game are downloaded and put in place.
    Files,
    /// The patches are downloaded that came after them.
    Downloads,
    /// What was downloaded is looked through before it is used.
    Checks,
    /// The patches are put in place. That is not interrupted.
    Applies,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum InstallStage {
    #[default]
    Looks,
    /// The screen is open, and nothing has been begun.
    Ready,
    Deletes,
    NotDeleted(Why),
    Runs,
    /// It has been called off, and comes to its end.
    Stops,
    Paused,
    Failed(Why),
}

impl InstallStage {
    /// Whether it has been begun: the first card and the band below show it then, and not the
    /// screen.
    pub fn begun(&self) -> bool {
        matches!(self, InstallStage::Runs | InstallStage::Stops | InstallStage::Paused | InstallStage::Failed(_))
    }
}

fn names(slots: &[Slot]) -> String {
    slots.iter().map(|slot| CLIENTS[*slot]).collect::<Vec<_>>().join(", ")
}

impl Model {
    /// The clients that have a folder they can be used from.
    pub fn registered(&self) -> Vec<Slot> {
        (0..3).filter(|slot| self.clients[*slot].folder.usable().is_some()).collect()
    }

    /// Whether the client uses the files of 본클.
    pub fn shares(&self, slot: Slot) -> bool {
        slot != 0 && !self.clients[slot].copy
    }

    /// The clients there is something to patch or to repair for.
    pub fn targets(&self) -> Vec<Slot> {
        let wanted = |slot: &Slot| {
            let client = &self.clients[*slot];
            if self.work.repair {
                !client.damage.is_empty()
            } else {
                client.update.is_some_and(|update| update != Update::Done)
            }
        };
        self.registered().into_iter().filter(wanted).collect()
    }

    pub fn damaged(&self) -> Vec<Slot> {
        self.registered().into_iter().filter(|slot| !self.clients[*slot].damage.is_empty()).collect()
    }

    /// The clients whose files have to be checked, with nothing found in them yet.
    pub fn unsure(&self) -> Vec<Slot> {
        let unsure = |slot: &Slot| self.clients[*slot].unsure && self.clients[*slot].damage.is_empty();
        self.registered().into_iter().filter(unsure).collect()
    }

    /// What has to be done with the files of a client before it is used.
    fn unsure_words(&self, slot: Slot) -> Option<String> {
        let client = &self.clients[slot];
        let what = if client.damage.is_empty() { "검사" } else { "복구" };
        client.unsure.then(|| format!("{} 파일 {what} 필요", CLIENTS[slot]))
    }

    /// How much is downloaded to repair all that is damaged. 0 where that is not known yet.
    pub fn to_mend(&self) -> u64 {
        let mut blocks = Vec::new();
        let mut once = |damage: &&Damage| match damage.block {
            Some(block) if blocks.contains(&block) => false,
            Some(block) => {
                blocks.push(block);
                true
            }
            None => true,
        };
        let damaged = self.clients.iter().filter(|client| client.folder.usable().is_some());
        damaged.flat_map(|client| &client.damage).filter(&mut once).filter_map(|damage| damage.load).sum()
    }

    /// What `slots` are called in a line on a patch: the game, where they are all there are.
    pub fn called(&self, slots: &[Slot]) -> String {
        if slots.len() == self.registered().len() { "게임".into() } else { names(slots) }
    }

    /// The clients whose files are changed at this moment, `begun` being one of them.
    pub fn at_it(&self, begun: Slot) -> String {
        let is_at_it = |slot: &Slot| {
            let client = &self.clients[*slot];
            *slot == begun || client.repairs || client.update == Some(Update::Applies)
        };
        names(&(0..3).filter(is_at_it).collect::<Vec<Slot>>())
    }

    /// The clients that have to be closed before the files of `slots` can be changed.
    pub fn in_the_way(&self, slots: &[Slot]) -> Option<String> {
        let main = slots.contains(&0);
        let busy: Vec<Slot> = self
            .registered()
            .into_iter()
            .filter(|slot| self.clients[*slot].busy() && (slots.contains(slot) || main && self.shares(*slot)))
            .collect();
        (!busy.is_empty()).then(|| format!("{} 종료 필요", names(&busy)))
    }

    /// Whether files are downloaded or put in place at this moment. While that is paused, the
    /// folders are as free as they were before it.
    pub fn transfers(&self) -> bool {
        matches!(self.work.patch, Patch::Downloads | Patch::Checks | Patch::Applies(_))
    }

    /// Whether the folder of a client is made, looked through or deleted.
    pub fn making(&self) -> Option<&Create> {
        self.create.as_ref().filter(|create| create.stage.runs())
    }

    pub fn making_of(&self, slot: Slot) -> Option<&Create> {
        self.making().filter(|create| create.slot == slot)
    }

    pub fn installing(&self) -> Option<&Install> {
        self.install.as_ref().filter(|install| install.stage.begun())
    }

    /// Whether the folder the game is to be installed in is being deleted.
    pub fn clearing(&self) -> bool {
        self.install.as_ref().is_some_and(|install| install.stage == InstallStage::Deletes)
    }

    /// Whether a folder is being deleted. Half gone it is of no use to anyone.
    pub fn deletes(&self) -> bool {
        self.clearing() || self.create.as_ref().is_some_and(|create| create.stage == Stage::Deletes)
    }

    /// What goes on with the game's files, in words. Nothing else is begun with them then.
    pub fn at_work(&self) -> Option<String> {
        if let Some(install) = self.installing() {
            let words = match install.stage {
                InstallStage::Failed(_) => "게임 설치 실패",
                InstallStage::Stops => "게임 설치 중단 중",
                _ => "게임 설치 중",
            };
            return Some(words.into());
        }
        if self.clearing() {
            return Some("설치 폴더 삭제 중".into());
        }
        if let Some(create) = self.making() {
            return Some(making_words(create));
        }
        if self.work.starting {
            return Some("상태 확인 중".into());
        }
        if let Some((slot, recovery)) = &self.work.recovery {
            return Some(match recovery {
                Recovery::Runs => format!("{} 중단된 패치 정리 중", CLIENTS[*slot]),
                _ => "중단된 패치 정리 필요".into(),
            });
        }
        if self.work.scan.is_some() {
            return Some("게임 파일 검사 중".into());
        }
        if self.work.taking {
            return Some("게임 폴더 확인 중".into());
        }
        self.transfers().then(|| if self.work.repair { "파일 복구 중" } else { "게임 패치 중" }.into())
    }

    /// Why the client cannot be run as the game's files are now.
    pub fn run_lock(&self, slot: Slot) -> Option<String> {
        let (work, client) = (&self.work, &self.clients[slot]);
        let shared_with = |owner: Slot| slot == owner || owner == 0 && self.shares(slot);
        if matches!(self.clients[0].folder, Folder::Gone(_)) && self.shares(slot) {
            return Some("게임 폴더 없음".into());
        }
        match client.folder {
            Folder::There(_) => {}
            Folder::Broken(_) => return Some("클라 폴더 손상".into()),
            _ => return Some(if slot == 0 { "게임 폴더 없음" } else { "클라 폴더 없음" }.into()),
        }
        if work.starting {
            return Some("상태 확인 중".into());
        }
        if let Some((owner, recovery)) = &work.recovery {
            if *recovery == Recovery::Runs {
                return Some(format!("{} 중단된 패치 정리 중", CLIENTS[*owner]));
            }
            if shared_with(*owner) {
                return Some("중단된 패치 정리 필요".into());
            }
        }
        if work.scan.is_some() {
            return Some("게임 파일 검사 중".into());
        }
        if work.taking {
            return Some("게임 폴더 확인 중".into());
        }
        if matches!(work.patch, Patch::Applies(_)) || work.patch == Patch::Checks && work.staged {
            return Some(if work.repair { "파일 복구 중" } else { "게임 패치 중" }.into());
        }
        if work.repair && self.transfers() && self.damaged().into_iter().any(shared_with) {
            return Some("파일 복구 중".into());
        }
        // Those that use the files of 본클 wait with it.
        let unsure =
            [slot, 0].into_iter().filter(|owner| shared_with(*owner)).find_map(|owner| self.unsure_words(owner));
        if unsure.is_some() {
            return unsure;
        }
        if client.update.is_some() {
            return Some(if self.transfers() { "게임 패치 중" } else { "게임 패치 필요" }.into());
        }
        // Nobody has looked at its folder yet.
        client.version.is_none().then(|| "상태 확인 중".into())
    }

    pub fn can_run(&self, slot: Slot) -> bool {
        self.can_start(slot) && !self.clients[slot].busy()
    }

    /// Whether the client can be run once it is not in use: with a login that is there, or
    /// that comes by itself.
    fn can_start(&self, slot: Slot) -> bool {
        self.clients[slot].folder.usable().is_some()
            && self.making_of(slot).is_none()
            && self.run_lock(slot).is_none()
            && self.account_of(slot).is_some_and(Account::can_play)
    }

    /// Whether clients are being started one after another.
    pub fn starting(&self) -> bool {
        self.clients.iter().any(|client| client.starts())
    }

    /// Why the folder of the client cannot be made or changed.
    pub fn create_lock(&self, slot: Slot) -> Option<String> {
        if self.clients[0].folder.usable().is_none() {
            return Some("게임 폴더 선택 필요".into());
        }
        self.at_work()
            .or_else(|| self.starting().then(|| "클라 실행 중".into()))
            .or_else(|| self.unsure_words(0))
            .or_else(|| self.clients[slot].busy().then(|| format!("{} 종료 필요", CLIENTS[slot])))
    }

    /// Why the folder of the game cannot be changed.
    pub fn game_lock(&self) -> Option<String> {
        self.at_work().or_else(|| self.any_busy().then(|| "클라 사용 중".into()))
    }

    /// Why the game's files cannot be checked.
    pub fn check_lock(&self) -> Option<String> {
        self.at_work().or_else(|| {
            let why = if self.clients[0].folder.usable().is_none() {
                "게임 폴더 선택 필요"
            } else if !self.targets().is_empty() && !self.work.repair && self.unsure().is_empty() {
                "게임 패치 필요"
            } else if self.any_busy() {
                "클라 사용 중"
            } else {
                return None;
            };
            Some(why.into())
        })
    }

    /// What is finished before the app closes, in words.
    pub fn before_closing(&self) -> Option<String> {
        if self.clearing() {
            return Some("설치 폴더 삭제 후 앱 종료".into());
        }
        if let Some(create) = self.create.as_ref().filter(|create| create.stage == Stage::Deletes) {
            return Some(format!("{} 폴더 삭제 후 앱 종료", CLIENTS[create.slot]));
        }
        if let Some((slot, Recovery::Runs)) = &self.work.recovery {
            return Some(format!("{} 중단된 패치 정리 후 앱 종료", CLIENTS[*slot]));
        }
        if let Patch::Applies(slot) = self.work.patch {
            let what = if self.work.repair { "파일 복구" } else { "패치 적용" };
            return Some(format!("{} {what} 후 앱 종료", self.at_it(slot)));
        }
        None
    }
}

/// What goes on with the folder of a client, in words.
pub fn making_what(create: &Create) -> &'static str {
    match create.stage {
        Stage::Deletes => "폴더 삭제 중",
        Stage::Adopts(_) if create.stops => "폴더 검사 취소 중",
        Stage::Adopts(_) => "폴더 검사 중",
        _ if create.stops => "생성 취소 중",
        _ => "생성 중",
    }
}

pub fn making_words(create: &Create) -> String {
    format!("{} {}", CLIENTS[create.slot], making_what(create))
}

/// The client whose turn it is to be started, if one is.
pub fn turn(model: &Model) -> Option<Slot> {
    model.clients.iter().position(|client| matches!(client.start, Start::LogsIn | Start::Opens))
}
