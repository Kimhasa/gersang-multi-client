//! Whole courses: a user who presses whatever can be pressed, in any order, while clients come
//! and go, the server gets new patches, the app is ended in the middle of things, and the
//! engine does its work or fails at it. After every step the window has to make sense.

use std::collections::BTreeMap;

use gmc_engine::{ClientCheck, Damage, Differs, FolderState, Need, Prepared};
use gmc_game::{GamePath, ServerError};

use super::*;
use crate::model::{Account, Login, LoginTrouble, Pc, Start};
use crate::view::{ClientAct, FootAct, Snapshot, snapshot};

const COURSES: u64 = 400;
const STEPS: usize = 400;
const TROUBLES: [LoginTrouble; 5] =
    [LoginTrouble::Wrong, LoginTrouble::Barred, LoginTrouble::Proof, LoginTrouble::NoAnswer, LoginTrouble::Refused];

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % sides
    }

    fn one_in(&mut self, sides: u64) -> bool {
        self.roll(sides) == 0
    }

    fn pick<T: Clone>(&mut self, from: &[T]) -> T {
        from[self.roll(from.len() as u64) as usize].clone()
    }
}

/// What is on the disk at a path.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Real {
    Nothing,
    Other,
    /// Something was made or deleted here, and was cut off.
    Half,
    Client(Files),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Files {
    version: u32,
    linked: bool,
    /// The version whose patch lies ready.
    laid: Option<u32>,
    damaged: bool,
    cut_off: bool,
    /// Something else has changed it after a patch was cut off in it.
    mixed: bool,
    /// A file is gone that a patch has brought.
    taken: bool,
    /// Which programs it has. A linked client is to have those of 본클.
    programs: u32,
}

fn whole(version: u32, linked: bool) -> Real {
    let none =
        Files { version, linked, laid: None, damaged: false, cut_off: false, mixed: false, taken: false, programs: 0 };
    Real::Client(none)
}

const PLACES: [&str; 6] = [r"D:\Gersang", r"D:\Gersang2", r"D:\Gersang3", r"E:\Photos", r"E:\Old", r"E:\Spare"];

#[derive(Debug)]
enum Work {
    Patch {
        until: Until,
        repair: bool,
        target: u32,
        members: Vec<Slot>,
        done: Vec<ClientOutcome>,
        phase: usize,
    },
    /// `repair` says that what is found is repaired at once.
    Check {
        left: Vec<Slot>,
        done: Vec<ClientCheck>,
        repair: bool,
    },
    Fit {
        slot: Slot,
    },
    Create {
        slot: Slot,
        path: String,
        linked: bool,
        adopts: bool,
        left: u8,
    },
    Delete {
        path: String,
        left: u8,
    },
    Install {
        path: String,
        left: u8,
    },
    Take {
        path: String,
    },
    Settle {
        slots: Vec<Slot>,
    },
}

struct Job {
    work: Work,
    stop: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Press {
    Client(Slot, ClientAct),
    Foot(FootAct),
    Check,
    Change(Slot),
    PickCreate,
    PickInstall,
    Copy(bool),
    Delete,
    Leave,
}

struct World {
    dice: Dice,
    model: Model,
    disk: BTreeMap<&'static str, Real>,
    server: u32,
    known: Option<u32>,
    again: bool,
    /// The version of each client of which the damage is known.
    found: [Option<u32>; 3],
    job: Option<Job>,
    /// A look at the folder on the open screen is under way.
    looks: bool,
    told: Vec<String>,
}

fn version(number: u32) -> Version {
    Version::new(number).unwrap()
}

fn slot(index: usize) -> engine::Slot {
    engine::Slot::from_index(index).unwrap()
}

fn no_answer() -> Reason {
    Reason::Server(ServerError::NoAnswer("timed out".into()))
}

fn held() -> Reason {
    Reason::Held { path: GamePath::new("Online/a.dll").unwrap() }
}

fn progress(share: f64) -> Progress {
    Progress { done: (share * 100.0) as u64, total: 100, files: 1, of_files: 3, overall: share }
}

fn outcome(index: usize, result: Result<Done, Reason>) -> ClientOutcome {
    ClientOutcome { slot: slot(index), result, folder: FolderState::Unchanged, notes: Vec::new() }
}

fn place(path: &str) -> &'static str {
    PLACES.into_iter().find(|place| *place == path).unwrap_or_else(|| panic!("no such place: {path}"))
}

impl World {
    fn new(seed: u64) -> World {
        let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let server = 34804;
        let mut disk: BTreeMap<&'static str, Real> = PLACES.iter().map(|place| (*place, Real::Nothing)).collect();
        disk.insert(PLACES[0], dice.pick(&[whole(server, false), whole(server - 4, false), Real::Nothing]));
        disk.insert(PLACES[1], dice.pick(&[whole(server - 4, true), whole(server, true), Real::Nothing]));
        disk.insert(PLACES[2], dice.pick(&[whole(server - 8, false), Real::Half, Real::Nothing]));
        disk.insert(PLACES[3], Real::Other);
        disk.insert(PLACES[4], whole(server - 8, false));
        let mut model = Model { pc: Some(Pc::Home), ..Model::default() };
        for index in 0..3 {
            let is_there = matches!(disk[PLACES[index]], Real::Client(_));
            if is_there && (index == 0 || model.clients[0].folder != Folder::None) {
                model.clients[index].folder = Folder::There(PLACES[index].into());
            }
            let id = model.add_account(["본캐", "부캐1", "부캐2"][index], "login", [0; 16], Some(index)).unwrap();
            model.account_mut(id).unwrap().password = (index < 2).then(|| vec![1]);
        }
        model.settings.download = dice.one_in(2);
        let (known, again, found, job, looks, told) = (None, false, [None; 3], None, false, Vec::new());
        let mut world = World { dice, model, disk, server, known, again, found, job, looks, told };
        world.starts();
        world
    }

    fn real(&self, slot: Slot) -> Real {
        self.model.clients[slot].folder.path().map_or(Real::Nothing, |path| self.disk[place(path)])
    }

    fn files(&self, slot: Slot) -> Option<Files> {
        if let Real::Client(files) = self.real(slot) { Some(files) } else { None }
    }

    fn change(&mut self, slot: Slot, change: impl FnOnce(&mut Files)) {
        let path = place(self.model.clients[slot].folder.path().unwrap());
        if let Some(Real::Client(files)) = self.disk.get_mut(path) {
            change(files);
        }
    }

    fn look(&self, slot: Slot) -> Look {
        let of =
            |state| Look { state, kind: None, version: None, prepared: None, unpatchable: None, hints: Vec::new() };
        let files = match self.real(slot) {
            Real::Nothing => return of(State::Gone { drive: false }),
            Real::Other => return of(State::Broken(Broken::Missing { what: "Run.exe" })),
            Real::Half => return of(State::Broken(Broken::Unfinished)),
            Real::Client(files) => files,
        };
        let state = if files.cut_off {
            State::Broken(Broken::CutOff)
        } else if files.mixed {
            State::Broken(Broken::ChangedOutside)
        } else if !files.linked {
            State::Whole
        } else {
            match self.files(0) {
                None => State::Broken(Broken::MainGone),
                Some(main) if main.version != files.version => State::NeedsFit,
                Some(_) => State::Whole,
            }
        };
        let kind = if slot == 0 {
            engine::Kind::Main
        } else if files.linked {
            engine::Kind::Linked
        } else {
            engine::Kind::Copied
        };
        let prepared = files.laid.map(|target| Prepared {
            target: version(target),
            files: 3,
            of_files: 3,
            bytes: 1,
            fetched: 100,
            to_fetch: 100,
        });
        let lacks = files.linked && self.files(0).is_some_and(|main| main.programs != files.programs);
        let hints =
            if lacks && state == State::Whole { vec![Hint::MainChanged { paths: Vec::new() }] } else { Vec::new() };
        Look { state, kind: Some(kind), version: Some(version(files.version)), prepared, unpatchable: None, hints }
    }

    /// As `refresh` of the app.
    fn refresh(&mut self, thorough: bool) {
        if self.job.is_some() {
            return;
        }
        let state = |model: &Model| model.clients.each_ref().map(|client| (client.folder.clone(), client.version));
        let before = state(&self.model);
        let there: Vec<Slot> = (0..3).filter(|slot| self.model.clients[*slot].folder.path().is_some()).collect();
        let looks: Vec<(Slot, Look)> = there.iter().map(|slot| (*slot, self.look(*slot))).collect();
        for (slot, look) in &looks {
            looked(&mut self.model, *slot, look);
            let gone = self.files(*slot).filter(|files| files.taken).map(|_| r"Online\a.dll".to_string());
            taken_away(&mut self.model, *slot, gone.into_iter().collect());
        }
        without_targets(&mut self.model);
        falls_behind(&mut self.model);
        let changed = state(&self.model) != before;
        let Some(latest) = self.known else { return };
        let unsettled = looks.iter().any(|(_, look)| look.state == State::NeedsFit || look.prepared.is_some());
        if looks.is_empty()
            || !(thorough || changed || unsettled || self.dice.one_in(6))
            || !asks_for_survey(&self.model, version(latest), changed)
            || self.dice.one_in(12)
        {
            return;
        }
        let needs: Vec<Need> = there.iter().map(|slot| self.need(*slot)).collect();
        let wants = |need: &Need| matches!(need.what, What::Patch { .. } | What::Fit { .. });
        let missing = there
            .iter()
            .zip(&needs)
            .any(|(slot, need)| wants(need) && self.files(*slot).is_none_or(|files| files.laid != Some(self.server)));
        let survey =
            Survey { latest: version(self.server), download: if missing { 100 } else { 0 }, files: 3, clients: needs };
        surveyed(&mut self.model, &survey, &looks);
        self.is_fair();
    }

    fn need(&self, index: Slot) -> Need {
        let target = version(self.server);
        let main = self.files(0).filter(|_| self.files(index).is_some_and(|files| files.linked));
        let what = match (self.look(index).state, self.files(index)) {
            _ if main.is_some_and(|main| main.mixed || main.cut_off) => What::Refused(Reason::MainFirst),
            (State::Whole | State::NeedsFit, Some(files)) if files.version < self.server => {
                What::Patch { target, download: 100 }
            }
            (State::Whole, Some(_)) => What::Nothing,
            (State::NeedsFit, _) => What::Fit { target, download: 100 },
            (State::Broken(why), _) => What::Refused(Reason::Broken(why)),
            _ => What::Refused(Reason::NotAClient { missing: "Run.exe" }),
        };
        Need { slot: slot(index), version: self.files(index).map(|files| version(files.version)), what }
    }

    /// Once the app has looked, a client that is up to date can be run and one that is not
    /// cannot.
    fn is_fair(&self) {
        if self.model.work.recovery.is_some() {
            return;
        }
        for slot in 0..3 {
            let (Some(files), client) = (self.files(slot), &self.model.clients[slot]) else { continue };
            let account = self.model.account_of(slot).is_some_and(Account::can_play);
            let leans_on_mixed = files.linked && self.files(0).is_some_and(|main| main.mixed);
            let fit = self.look(slot).state == State::Whole && files.version == self.server && !leans_on_mixed;
            if !client.busy() && account {
                assert_eq!(
                    self.model.can_run(slot),
                    fit,
                    "{slot} can be run: {:?}, {files:?}",
                    self.model.run_lock(slot)
                );
            }
        }
    }

    fn starts(&mut self) {
        self.model.work.starting = true;
        let slots = (0..3).filter(|slot| self.files(*slot).is_some_and(|files| files.cut_off)).collect();
        self.job = Some(Job { work: Work::Settle { slots }, stop: false });
        for slot in 0..3 {
            if self.files(slot).is_some_and(|files| files.cut_off) {
                self.model.work.recovery = Some((slot, Recovery::Runs));
                break;
            }
        }
    }

    /// The app is ended or killed, and started again.
    fn restart(&mut self) {
        match self.job.take().map(|job| job.work) {
            Some(Work::Patch { members, phase, repair: false, .. }) => {
                if let Some(slot) = phase.checked_sub(3).and_then(|at| members.get(at)) {
                    self.change(*slot, |files| files.cut_off = true);
                }
            }
            Some(Work::Create { path, adopts: false, .. } | Work::Delete { path, .. } | Work::Install { path, .. }) => {
                self.disk.insert(place(&path), Real::Half);
            }
            _ => {}
        }
        if self.dice.one_in(3) {
            self.is_patched_by_another();
        }
        let old = std::mem::take(&mut self.model);
        self.model = Model {
            pc: old.pc,
            settings: old.settings,
            accounts: old.accounts,
            presets: old.presets,
            unfinished: old.unfinished,
            next: old.next,
            ..Model::default()
        };
        for (client, old) in self.model.clients.iter_mut().zip(old.clients) {
            client.folder = old.folder.path().map_or(Folder::None, |path| Folder::There(path.into()));
            (client.account, client.live) = (old.account, old.live);
        }
        (self.known, self.looks, self.again, self.found) = (None, false, false, [None; 3]);
        self.starts();
    }

    /// What the app does by itself every second.
    fn follow(&mut self) {
        if self.job.is_some() {
            return;
        }
        if let Some((_, Recovery::Waits { clients, .. })) = &self.model.work.recovery
            && clients.iter().all(|slot| !self.model.clients[*slot].live)
        {
            return self.recover();
        }
        if self.known.is_none() || self.dice.one_in(4) {
            if self.dice.one_in(8) {
                self.model.latest.failed = true;
                return;
            }
            let news = self.known.replace(self.server) != Some(self.server);
            self.model.latest = model::Latest { version: Some(self.server), ..model::Latest::default() };
            self.refresh(news);
        }
        if let Some(slot) = fits_by_itself(&self.model).filter(|_| self.dice.one_in(2)) {
            assert!(fit_begins(&mut self.model, slot), "what would begin by itself does not");
            self.job = Some(Job { work: Work::Fit { slot }, stop: false });
            return;
        }
        let again = self.again && self.dice.one_in(5);
        if downloads_by_itself(&self.model, again) {
            assert!(self.patch(Until::Ready), "a download that would begin by itself does not");
        } else if again && installs_by_itself(&self.model) {
            assert!(self.install(), "an install that would go on by itself does not");
        }
    }

    fn recover(&mut self) {
        assert!(recovery_begins(&mut self.model));
        let slots = (0..3).filter(|slot| self.files(*slot).is_some_and(|files| files.cut_off)).collect();
        self.job = Some(Job { work: Work::Settle { slots }, stop: false });
    }

    fn patch(&mut self, until: Until) -> bool {
        if self.job.is_some() || !patch_begins(&mut self.model, until) {
            return false;
        }
        let repair = self.model.work.repair;
        let mut members = self.model.targets();
        if members.contains(&0) && !repair {
            let linked = |slot: &Slot| self.files(*slot).is_some_and(|files| files.linked);
            members.extend((1..3).filter(linked));
        }
        members.sort_unstable();
        members.dedup();
        // What was found says nothing of another version.
        let stale = |slot: &Slot| {
            let client = &self.model.clients[*slot];
            let is_new = client.damage.iter().any(|damage| damage.load.is_none());
            is_new || self.found[*slot].is_none() || self.found[*slot] != client.version
        };
        let left: Vec<Slot> = members.iter().copied().filter(|slot| repair && stale(slot)).collect();
        if !left.is_empty() {
            checks_first(&mut self.model, &left);
            self.job = Some(Job { work: Work::Check { left, done: Vec::new(), repair }, stop: false });
            return true;
        }
        let work = Work::Patch { until, repair, target: self.server, members, done: Vec::new(), phase: 0 };
        self.job = Some(Job { work, stop: false });
        true
    }

    fn begin(&mut self, begins: impl FnOnce(&mut Model) -> bool, work: impl FnOnce(&World) -> Work) -> bool {
        if self.job.is_some() || !begins(&mut self.model) {
            return false;
        }
        self.job = Some(Job { work: work(self), stop: false });
        true
    }

    // --- The engine at its work ---

    fn works(&mut self) {
        let Some(Job { work, stop }) = self.job.take() else { return };
        let go_on = |world: &mut World, work| world.job = Some(Job { work, stop: false });
        match work {
            Work::Settle { mut slots } => {
                let Some(slot) = slots.first().copied() else {
                    self.model.work.recovery = None;
                    self.model.work.starting = false;
                    return self.refresh(true);
                };
                self.model.work.recovery = Some((slot, Recovery::Runs));
                // Those that use its files are in the way as well.
                let shares = |other: &Slot| slot == 0 && self.model.shares(*other);
                let is_in_use = |other: &Slot| self.model.clients[*other].live && (*other == slot || shares(other));
                let users: Vec<Slot> = (0..3).filter(is_in_use).collect();
                if !users.is_empty() || self.dice.one_in(6) {
                    let state = if users.is_empty() {
                        Recovery::Failed(words::why(&held()))
                    } else {
                        let clients = users.iter().map(|other| self::slot(*other)).collect();
                        let why = words::why(&Reason::InUse(engine::InUse { clients, ..Default::default() }));
                        Recovery::Waits { clients: users, why }
                    };
                    self.model.work.recovery = Some((slot, state));
                    self.model.work.starting = false;
                    return self.refresh(true);
                }
                self.change(slot, |files| files.cut_off = false);
                self.model.clients[slot].cleaned = self.files(slot).is_some_and(|files| !files.mixed);
                slots.remove(0);
                go_on(self, Work::Settle { slots });
            }
            Work::Patch { until, repair, target, members, mut done, phase } => {
                let end = self.patches(until, repair, target, &members, &mut done, phase, stop);
                match end {
                    None => {
                        let work = Work::Patch { until, repair, target, members, done, phase: phase + 1 };
                        self.job = Some(Job { work, stop });
                    }
                    Some(end) => {
                        done.sort_by_key(|outcome| outcome.slot);
                        let run = Run { end, target: Some(version(target)), clients: done };
                        self.model.work.result = patched(&mut self.model, &run, until);
                        self.again = self.model.work.download_error.is_some();
                        self.ends();
                    }
                }
            }
            Work::Fit { slot: at } => {
                stage_begins(&mut self.model, engine::Stage::Apply(slot(at)));
                let main = self.files(0).map(|main| main.programs);
                let (end, result) = match (main, self.dice.one_in(6) || self.model.clients[at].live) {
                    (Some(programs), false) => {
                        self.change(at, |files| files.programs = programs);
                        (End::Done, Ok(Done::Patched(version(self.server))))
                    }
                    _ => (End::Failed(held()), Err(held())),
                };
                let run = Run { end, target: Some(version(self.server)), clients: vec![outcome(at, result)] };
                self.model.work.result = patched(&mut self.model, &run, Until::Applied);
                self.ends();
            }
            Work::Check { mut left, mut done, repair } => {
                let failed = done.iter().find_map(|one: &ClientCheck| one.failed.clone());
                let end = if stop {
                    End::Paused
                } else if self.dice.one_in(20) {
                    End::Failed(no_answer())
                } else if let Some(at) = left.pop() {
                    if let Some(scan) = &mut self.model.work.scan {
                        (scan.slot, scan.percent) = (at, 40);
                    }
                    let damaged = self.files(at).is_some_and(|files| files.damaged || files.taken);
                    let damage = Damage {
                        path: GamePath::new("Assets/a").unwrap(),
                        what: Differs::Size,
                        mend: Mend::Alone { bytes: 5 },
                    };
                    done.push(ClientCheck {
                        slot: slot(at),
                        version: self.files(at).map(|files| version(files.version)),
                        good: 1000,
                        damaged: if damaged { vec![damage] } else { Vec::new() },
                        unknown: 0,
                        unread: self.dice.one_in(12) as u32,
                        failed: self.dice.one_in(15).then(held),
                    });
                    return go_on(self, Work::Check { left, done, repair });
                } else {
                    failed.map_or(End::Done, End::Failed)
                };
                for one in done.iter().filter(|one| one.failed.is_none()) {
                    self.found[one.slot.index()] = one.version.map(Version::number);
                    self.change(one.slot.index(), |files| {
                        files.mixed &= files.damaged || files.taken || one.unread > 0
                    });
                }
                let said = scanned(&mut self.model, &Checked { end, clients: done });
                if repair && !stop && said.is_none() {
                    assert!(self.patch(Until::Applied), "a repair does not go on");
                    return;
                }
                self.model.work.result = said;
                self.ends();
            }
            Work::Create { slot: at, path, linked, adopts, left } => {
                let real = self.disk[place(&path)];
                let done = if stop {
                    if !adopts {
                        self.disk.insert(place(&path), Real::Nothing);
                    }
                    Err(Reason::Stopped)
                } else if self.dice.one_in(12) {
                    if !adopts {
                        self.disk.insert(place(&path), Real::Half);
                    }
                    Err(held())
                } else if left > 0 {
                    makes(&mut self.model, &progress(0.5));
                    return go_on(self, Work::Create { slot: at, path, linked, adopts, left: left - 1 });
                } else if adopts {
                    match real {
                        Real::Client(_) => Ok(Owned::new(slot(at), &path)),
                        _ => Err(Reason::NotAClient { missing: "Run.exe" }),
                    }
                } else if let Some(main) = self.files(0) {
                    let made = Files { version: main.version, linked, ..main };
                    self.disk
                        .insert(place(&path), Real::Client(Files { laid: None, damaged: false, taken: false, ..made }));
                    Ok(Owned::new(slot(at), &path))
                } else {
                    Err(Reason::NoFolder { drive: false })
                };
                self.looks |= made(&mut self.model, at, done, adopts);
                self.refresh(true);
            }
            Work::Delete { path, left } => {
                if left > 0 && !stop {
                    return go_on(self, Work::Delete { path, left: left - 1 });
                }
                let why = if stop { Some(Reason::Stopped) } else { self.dice.one_in(6).then(held) };
                self.disk.insert(place(&path), if why.is_some() { Real::Half } else { Real::Nothing });
                self.looks |= deleted(&mut self.model, Path::new(&path), why.as_ref().map_or(Ok(true), Err));
                self.refresh(true);
            }
            Work::Install { path, left } => {
                self.disk.insert(place(&path), Real::Half);
                let end = if stop {
                    End::Paused
                } else if self.dice.one_in(10) {
                    End::Failed(no_answer())
                } else if left > 0 {
                    let stages = [engine::Stage::Unpack, engine::Stage::Download, engine::Stage::Apply(slot(0))];
                    install_goes_to(&mut self.model, stages[(3 - left as usize).min(2)]);
                    installs(&mut self.model, &progress(0.4));
                    return go_on(self, Work::Install { path, left: left - 1 });
                } else {
                    self.disk.insert(place(&path), whole(self.server, false));
                    End::Done
                };
                let whole = stop && self.dice.one_in(3);
                if whole {
                    self.disk.insert(place(&path), super::courses::whole(self.server - 4, false));
                }
                installed(&mut self.model, Path::new(&path), &end, whole);
                self.again = installs_by_itself(&self.model);
                self.refresh(true);
            }
            Work::Take { path } => {
                let taken = matches!(self.disk[place(&path)], Real::Client(Files { linked: false, .. }));
                let done =
                    if taken { Ok(Owned::new(slot(0), &path)) } else { Err(Reason::NotAClient { missing: "Run.exe" }) };
                game_is_taken(&mut self.model, Path::new(&path), done);
                self.refresh(true);
            }
        }
    }

    /// The clients are changed or gone through, and the folders not looked at yet.
    fn ends(&mut self) {
        falls_behind(&mut self.model);
        self.is_honest();
        self.refresh(true);
    }

    /// No client is said to be ready that is not of the newest version the app knows of.
    fn is_honest(&self) {
        let view = snapshot(&self.model, 0);
        for (slot, client) in self.model.clients.iter().enumerate().filter(|(_, one)| one.folder.usable().is_some()) {
            let behind = client.version < self.known;
            let ready = view.clients[slot].status.text == "준비 완료" || self.model.can_run(slot);
            assert!(!behind || !ready, "{slot} is said to be ready: {client:?}, newest {:?}", self.known);
        }
    }

    /// One step of a patch or a repair. How it has ended, once it has.
    #[allow(clippy::too_many_arguments)]
    fn patches(
        &mut self,
        until: Until,
        repair: bool,
        target: u32,
        members: &[Slot],
        done: &mut Vec<ClientOutcome>,
        phase: usize,
        stop: bool,
    ) -> Option<End> {
        let settle = |world: &mut World, done: &mut Vec<ClientOutcome>, at: Slot, result: Result<Done, Reason>| {
            if done.iter().all(|outcome| outcome.slot != slot(at)) {
                let outcome = outcome(at, result);
                settled(&mut world.model, &outcome);
                done.push(outcome);
            }
        };
        let open = |done: &[ClientOutcome]| -> Vec<Slot> {
            members.iter().copied().filter(|at| done.iter().all(|outcome| outcome.slot != slot(*at))).collect()
        };
        if stop || phase < 3 && self.dice.one_in(15) {
            let why = if stop { Reason::Stopped } else { no_answer() };
            open(done).into_iter().for_each(|at| settle(self, done, at, Err(why.clone())));
        }
        match phase {
            0 => {
                self.model.work.target = Some(target);
                for at in open(done) {
                    match self.files(at) {
                        None => settle(self, done, at, Err(Reason::NoFolder { drive: false })),
                        Some(files) if !repair && files.version >= target => {
                            settle(self, done, at, Ok(Done::UpToDate(version(files.version))));
                        }
                        Some(_) if until == Until::Applied && self.model.clients[at].live => {
                            settle(
                                self,
                                done,
                                at,
                                Err(Reason::InUse(engine::InUse { clients: vec![slot(at)], ..Default::default() })),
                            );
                        }
                        Some(_) => {}
                    }
                }
            }
            1 => {
                stage_begins(&mut self.model, engine::Stage::Download);
                went_on(&mut self.model, &progress(0.4));
            }
            2 => {
                stage_begins(&mut self.model, engine::Stage::Place);
                for at in open(done) {
                    if !repair {
                        self.change(at, |files| files.laid = Some(target));
                    }
                    if until == Until::Ready && !repair {
                        settle(self, done, at, Ok(Done::Ready(version(target))));
                    }
                }
            }
            _ => {
                if let Some(at) = members.get(phase - 3).copied().filter(|at| open(done).contains(at)) {
                    let linked = |world: &World, at: Slot| world.files(at).is_some_and(|files| files.linked);
                    let is_linked = linked(self, at);
                    // Those with files of their own are changed at the same time.
                    let others = open(done).into_iter().filter(|other| !is_linked && !linked(self, *other));
                    for at in others.chain([at]).collect::<Vec<Slot>>() {
                        stage_begins(&mut self.model, engine::Stage::Apply(slot(at)));
                        assert!(!self.model.can_run(at), "{at} could be run while its files are changed");
                    }
                    let main = self.files(0).map(|main| main.version);
                    let result = if is_linked && !repair && main != Some(target) {
                        Err(Reason::MainFirst)
                    } else if self.dice.one_in(8) {
                        Err(held())
                    } else if repair {
                        self.change(at, |files| (files.damaged, files.mixed, files.taken) = (false, false, false));
                        Ok(Done::Mended(1))
                    } else {
                        let programs = self.files(0).filter(|_| is_linked).map(|main| main.programs);
                        let lost = self.dice.one_in(12);
                        self.change(at, |files| {
                            (files.version, files.laid, files.taken) = (target, None, files.taken || lost);
                            files.programs = programs.unwrap_or(files.programs);
                        });
                        let paths = vec![GamePath::new("Online/a.dll").unwrap()];
                        if lost { Err(Reason::Incomplete { paths }) } else { Ok(Done::Patched(version(target))) }
                    };
                    settle(self, done, at, result);
                }
            }
        }
        if !open(done).is_empty() {
            return None;
        }
        let first = done.iter().find_map(|outcome| outcome.result.as_ref().err()).cloned();
        Some(match first {
            None => End::Done,
            Some(_) if done.iter().any(|outcome| outcome.result == Err(Reason::Stopped)) => End::Paused,
            Some(why) if phase == 0 => End::Refused(why),
            Some(why) => End::Failed(why),
        })
    }

    // --- The user ---

    /// All that can be pressed at this moment.
    fn offered(&self) -> Vec<Press> {
        let view = snapshot(&self.model, 0);
        let mut all: Vec<Press> = Vec::new();
        for (slot, client) in view.clients.iter().enumerate() {
            if client.action.off.is_none() {
                all.push(Press::Client(slot, client.action.does));
            }
            if view.folders[slot].off.is_none() {
                all.push(Press::Change(slot));
            }
        }
        let screen = view.create.as_ref().map(|create| (&create.foot, &create.off, create.found.removable));
        let screen =
            screen.or(view.install.as_ref().map(|install| (&install.foot, &install.off, install.found.removable)));
        let band = screen.map_or(&view.foot, |(foot, ..)| foot);
        if band.action.off.is_none() {
            all.push(Press::Foot(band.action.does));
        }
        if view.check_off.is_none() {
            all.push(Press::Check);
        }
        if let Some((_, off, removable)) = screen {
            all.push(Press::Leave);
            if off.is_none() {
                all.push(if view.create.is_some() { Press::PickCreate } else { Press::PickInstall });
                if removable {
                    all.push(Press::Delete);
                }
            }
        }
        if let Some(create) = view.create.as_ref().filter(|create| create.method_off.is_none()) {
            all.push(Press::Copy(create.method == "link"));
        }
        all
    }

    /// Has these clients start, after those that do already. Whether there was one that can.
    fn run(&mut self, slots: &[Slot]) -> bool {
        let slots: Vec<Slot> = slots.iter().copied().filter(|slot| self.model.can_run(*slot)).collect();
        slots.iter().for_each(|slot| self.model.clients[*slot].start = Start::Queued);
        self.model.in_turn |= self.model.clients.iter().filter(|client| client.starts()).count() > 1;
        self.goes_on();
        !slots.is_empty()
    }

    /// One starts at a time, and the next one when that is over.
    fn goes_on(&mut self) {
        let clients = &mut self.model.clients;
        if clients.iter().all(|client| client.start != Start::Opens)
            && let Some(next) = clients.iter_mut().find(|client| client.start == Start::Queued)
        {
            next.start = Start::Opens;
        }
        self.model.in_turn &= self.model.starting();
    }

    /// Does what the commands of the app do. Whether anything came of it.
    fn press(&mut self, press: Press) -> bool {
        let before = self.model.clone();
        let any = self.dice.pick(&PLACES).to_string();
        let begun = match press {
            Press::Client(slot, does) => match does {
                ClientAct::Run => self.run(&[slot]),
                ClientAct::CancelRun => {
                    self.model.clients[slot].start = Start::None;
                    self.goes_on();
                    true
                }
                ClientAct::Show => true,
                ClientAct::Sign => {
                    self.model.set_login(self.model.clients[slot].account.unwrap(), Login::In);
                    true
                }
                ClientAct::Account => {
                    self.model.set_password(self.model.clients[slot].account.unwrap(), Some(vec![2]));
                    true
                }
                ClientAct::Starter => {
                    self.model.clients[slot].start = Start::None;
                    true
                }
                ClientAct::Create => self.open_create(slot),
                ClientAct::Folder => self.take(any),
                ClientAct::InstallStop => {
                    install_stops(&mut self.model);
                    self.job.iter_mut().for_each(|job| job.stop = true);
                    true
                }
            },
            Press::Foot(does) => match does {
                FootAct::RunAll => self.run(&[0, 1, 2]),
                FootAct::StopAll => {
                    self.model.in_turn = false;
                    self.model
                        .clients
                        .iter_mut()
                        .filter(|client| client.starts())
                        .for_each(|client| client.start = Start::None);
                    true
                }
                FootAct::Patch => self.patch(Until::Applied),
                FootAct::PatchPause | FootAct::ScanCancel | FootAct::CreateCancel => {
                    making_stops(&mut self.model);
                    self.job.as_mut().is_some_and(|job| {
                        job.stop = true;
                        true
                    })
                }
                FootAct::Check => {
                    let left = self.model.unsure();
                    self.begin(
                        |model| check_begins(model, &model.unsure()),
                        |_| Work::Check { left, done: Vec::new(), repair: false },
                    )
                }
                FootAct::Recover => {
                    self.recover();
                    true
                }
                FootAct::InstallOpen => {
                    let path = self.model.unfinished.clone().unwrap_or_else(|| PLACES[5].into());
                    let opens = install_opens(&mut self.model, path);
                    self.looks |= opens;
                    opens
                }
                FootAct::InstallPause => {
                    let runs = self.model.install.as_ref().is_some_and(|install| install.stage == InstallStage::Runs);
                    if runs {
                        self.job.as_mut().is_some_and(|job| {
                            job.stop = true;
                            true
                        })
                    } else {
                        self.install()
                    }
                }
                FootAct::Create => self.begin(create_begins, |world| {
                    let create = world.model.create.as_ref().unwrap();
                    let adopts = matches!(create.stage, Stage::Adopts(_));
                    Work::Create { slot: create.slot, path: create.path.clone(), linked: !create.copy, adopts, left: 3 }
                }),
                FootAct::Install => self.install(),
                FootAct::AddAccount => true,
                FootAct::None => false,
            },
            Press::Check => {
                let left = self.model.registered();
                self.begin(
                    |model| check_begins(model, &model.registered()),
                    |_| Work::Check { left, done: Vec::new(), repair: false },
                )
            }
            Press::Change(0) => self.take(any),
            Press::Change(slot) => self.open_create(slot),
            Press::PickCreate => {
                let changes = folder_changes(&mut self.model, any);
                self.looks |= changes;
                changes
            }
            Press::PickInstall => {
                let opens = install_opens(&mut self.model, any);
                self.looks |= opens;
                opens
            }
            Press::Copy(copy) => {
                method_changes(&mut self.model, copy);
                false
            }
            Press::Delete => self.begin(deletion_begins, |world| {
                let create = world.model.create.as_ref().map(|create| create.path.clone());
                let path = create.or(world.model.install.as_ref().map(|install| install.path.clone())).unwrap();
                Work::Delete { path, left: 2 }
            }),
            Press::Leave => {
                self.looks = false;
                screen_closes(&mut self.model);
                true
            }
        };
        begun || self.model != before
    }

    fn install(&mut self) -> bool {
        let install = self.model.install.as_ref().unwrap();
        if matches!(install.ground.kind, Kind::Client { .. }) {
            let path = install.path.clone();
            return self.take(path);
        }
        self.begin(install_begins, |world| Work::Install {
            path: world.model.install.as_ref().unwrap().path.clone(),
            left: 3,
        })
    }

    fn take(&mut self, path: String) -> bool {
        self.begin(taking_begins, |_| Work::Take { path })
    }

    fn open_create(&mut self, slot: Slot) -> bool {
        let path = self.model.clients[slot].folder.path().map(String::from);
        let changing = path.is_some();
        self.looks |= create_opens(&mut self.model, slot, changing, path.unwrap_or_else(|| PLACES[slot].into()));
        // One that has failed is shown once more as it is.
        self.model.create.as_ref().is_some_and(|create| create.slot == slot && !create.away)
    }

    /// What `look_at_ground` finds.
    fn looks(&mut self) {
        self.looks = false;
        let create = self.model.create.as_ref().map(|create| (create.slot, create.path.clone()));
        let asked = create.or(self.model.install.as_ref().map(|install| (0, install.path.clone())));
        let Some((slot, path)) = asked else { return };
        let owner = (0..3).find(|other| *other != slot && self.model.clients[*other].folder.path() == Some(&path));
        let kind = match (owner, self.disk[place(&path)]) {
            (Some(owner), _) => Kind::Taken(owner),
            (_, Real::Nothing) => Kind::Nothing,
            (_, Real::Other) => Kind::Other,
            (_, Real::Half) => Kind::Begun,
            (_, Real::Client(files)) => Kind::Client { copy: !files.linked },
        };
        let free = self.dice.pick(&[1u64, 20, 100]) << 30;
        let ground = Ground {
            kind,
            refused: self.dice.one_in(15).then(|| "쓰기 권한 없음".into()),
            usable: !self.dice.one_in(15),
            links: !self.dice.one_in(15),
            free,
            link: 2 << 30,
            copy: 30 << 30,
        };
        ground_is_known(&mut self.model, path, ground, self.dice.pick(&[0, 1 << 30]));
        size_is_known(&mut self.model, self.dice.pick(&[None, Some((10 << 30, 15 << 30))]));
    }

    /// What happens without the user and the app.
    fn happens(&mut self) {
        for slot in 0..3 {
            let client = &mut self.model.clients[slot];
            if client.start == Start::Opens && self.dice.one_in(3) {
                if self.dice.one_in(6) {
                    let answers_not = Start::Failed(Why::just("게임 실행기 응답 없음"));
                    client.start = self.dice.pick(&[answers_not, Start::NoStarter, Start::NoLogin]);
                    if client.start == Start::NoLogin {
                        let (id, why) = (client.account.unwrap(), self.dice.pick(&TROUBLES));
                        self.model.set_login(id, Login::Failed(why));
                    }
                } else {
                    (client.start, client.live) = (Start::None, true);
                }
                self.goes_on();
            } else if client.live && self.dice.one_in(15) {
                client.live = false;
            }
        }
        if self.dice.one_in(80) {
            self.server += 4;
        }
        if self.dice.one_in(90) && self.job.is_none() {
            self.is_patched_by_another();
        }
        if self.dice.one_in(60) {
            let slot = self.dice.roll(3) as usize;
            self.change_if_there(slot, |files| files.damaged = true);
        }
        if self.dice.one_in(80) {
            let slot = self.dice.roll(3) as usize;
            self.change_if_there(slot, |files| files.taken = !files.taken);
        }
        if self.dice.one_in(200) && self.job.is_none() {
            let place = self.dice.pick(&PLACES);
            self.disk.insert(place, Real::Nothing);
        }
    }

    /// The official launcher has been at 본클.
    fn is_patched_by_another(&mut self) {
        let server = self.server;
        self.change_if_there(0, |files| {
            (files.version, files.laid, files.programs) = (server, None, files.programs + 1);
            files.mixed |= files.cut_off;
        });
    }

    fn change_if_there(&mut self, slot: Slot, change: impl FnOnce(&mut Files)) {
        if self.model.clients[slot].folder.path().is_some() {
            self.change(slot, change);
        }
    }

    fn step(&mut self) {
        match self.dice.roll(10) {
            0..=2 => {
                let offered = self.offered();
                if offered.is_empty() {
                    return;
                }
                let press = self.dice.pick(&offered);
                self.told.push(format!("{press:?}"));
                assert!(self.press(press), "nothing comes of {press:?}");
            }
            3..=6 => {
                self.told.push(format!("work {:?}", self.job.as_ref().map(|job| (&job.work, job.stop))));
                self.works();
            }
            7 if self.looks => {
                self.told.push("look".into());
                self.looks();
            }
            7 | 8 => {
                self.told.push("follow".into());
                self.follow();
            }
            _ if self.dice.one_in(30) => {
                self.told.push("restart".into());
                self.restart();
            }
            _ => self.happens(),
        }
        self.makes_sense();
    }

    fn makes_sense(&self) {
        let (view, work) = (snapshot(&self.model, 0), &self.model.work);
        words_of(&view).for_each(|words| assert!(!words.trim().is_empty() && !words.contains('\u{b7}'), "{words:?}"));
        self.is_honest();
        if self.job.is_none() {
            // Nothing is said to go on when nothing does.
            assert!(work.scan.is_none() && !work.starting && !work.taking, "a check or the start hangs");
            assert!(!matches!(work.patch, Patch::Downloads | Patch::Checks | Patch::Applies(_)), "a patch hangs");
            assert!(!matches!(work.recovery, Some((_, Recovery::Runs))), "a recovery hangs");
            assert!(self.model.making().is_none(), "a folder hangs");
            let stage = self.model.install.as_ref().map(|install| &install.stage);
            let hangs = [InstallStage::Runs, InstallStage::Stops, InstallStage::Deletes];
            assert!(stage.is_none_or(|stage| !hangs.contains(stage)), "an install hangs");
            for client in &self.model.clients {
                assert!(
                    !client.repairs && !matches!(client.update, Some(Update::Applies | Update::Done)),
                    "{client:?}"
                );
            }
            // What waits for a look gets one.
            let waits = self.model.create.as_ref().is_some_and(|create| create.stage == Stage::Looks)
                || stage == Some(&InstallStage::Looks);
            assert!(!waits || self.looks, "nobody looks at the folder on the screen");
            // There is always a way on.
            assert!(!self.offered().is_empty() || self.model.any_busy(), "there is nothing left to press");
        }
        if matches!(work.patch, Patch::Paused | Patch::Failed) {
            assert!(!self.model.targets().is_empty(), "a patch is left that is for nobody");
        }
    }
}

/// Every word the window shows of how things stand.
fn words_of(view: &Snapshot) -> impl Iterator<Item = &str> {
    let cards = view.clients.iter().flat_map(|client| {
        let reason = client.reason.as_ref().map(|reason| reason.text.as_str());
        let off = client.action.off.as_deref();
        [Some(client.status.text.as_str()), reason, Some(client.action.label), off, client.account_off.as_deref()]
    });
    let screens = view.create.as_ref().map(|create| &create.foot).into_iter();
    let bands = screens.chain(view.install.as_ref().map(|install| &install.foot)).chain([&view.foot]);
    let bands = bands.flat_map(|foot| [Some(foot.title.as_str()), Some(foot.action.label), foot.action.off.as_deref()]);
    let folders = view.folders.iter().map(|row| row.off.as_deref());
    cards.chain(bands).chain(folders).chain([view.check_off.as_deref()]).flatten()
}

/// Plays one course. What went wrong in it, if anything did.
fn play(seed: u64) -> Result<(), String> {
    let mut world = World::new(seed);
    for step in 0..STEPS {
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| world.step())).is_err() {
            let told = world.told[world.told.len().saturating_sub(14)..].join("\n");
            let (work, clients) = (&world.model.work, &world.model.clients);
            return Err(format!("course {seed}, step {step}:\n{told}\n{work:#?}\n{clients:#?}"));
        }
    }
    Ok(())
}

#[test]
fn whatever_is_done_the_window_makes_sense() {
    let given = |name| std::env::var(name).ok().and_then(|number| number.parse::<u64>().ok());
    // One that went wrong can be played again by itself.
    let courses = given("COURSE").map_or(1..=given("COURSES").unwrap_or(COURSES), |course| course..=course);
    let threads = std::thread::available_parallelism().map_or(1, |threads| threads.get() as u64 / 2).max(1);
    let wrong: Vec<String> = std::thread::scope(|scope| {
        let part = |own: u64| {
            let mut courses = courses.clone().filter(move |seed| seed % threads == own);
            move || courses.find_map(|seed| play(seed).err())
        };
        let parts: Vec<_> = (0..threads).map(|own| scope.spawn(part(own))).collect();
        parts.into_iter().filter_map(|part| part.join().expect("a course is caught when it goes wrong")).collect()
    });
    assert!(wrong.is_empty(), "{}", wrong[0]);
}
