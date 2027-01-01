//! The work on the game's files: when it is begun, how far it is, and what has come of it.
//! What is done to the files is done by `gmc-engine`. One piece of work goes on at a time, and
//! whatever is found out in between is only said if none was begun meanwhile.

mod steps;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gmc_engine::{
    self as engine, Blocks, Broken, Client as Owned, ClientCheck, End, Event, Found, Hint, Host, Job, Look, Origin,
    Overlap, Progress, Reason, Room, Run, Running, Settled, State, Until, Way,
};
use gmc_game::{Latest, Server, Version};

use crate::app::{App, Shared, held, safely, spawn};
use crate::day;
use crate::model::{self, CLIENTS, Folder, Model, Slot};
use crate::words;
use crate::work::{Ground, InstallStage, Kind, Recovery, Said, Scan, Stage};

/// How often the server is asked for the newest version, and how soon after it did not answer.
const ASK: Duration = Duration::from_secs(300);
const ASK_AGAIN: Duration = Duration::from_secs(60);
/// How old an answer may be when a client is about to be started.
const FRESH: Duration = Duration::from_secs(60);
/// How long the app waits at its start to hear what the newest version is, before it says that
/// the clients can be run.
const START: Duration = Duration::from_secs(3);
/// How often it is looked whether the server has replaced a patch that was applied.
const SURVEY: Duration = Duration::from_secs(1800);
/// How long is waited before something that was in the way is asked for again.
const SETTLE_AGAIN: Duration = Duration::from_secs(10);
/// How long is waited before a download that has failed is tried again. It is twice as long
/// each time, up to half an hour.
const DOWNLOAD_AGAIN: Duration = Duration::from_secs(30);
/// How long is said what was finished last.
const SAID: Duration = Duration::from_secs(4);
const SAID_LONGER: Duration = Duration::from_secs(10);

pub struct Files {
    server: Server,
    /// What the server has said last of the newest version, and when it was asked.
    latest: Mutex<Option<Latest>>,
    asked: Mutex<Option<(Instant, bool)>>,
    surveyed: Mutex<Option<Instant>>,
    /// When a download the server has failed at is tried again, and how often that was.
    again: Mutex<Option<(Instant, u32)>>,
    settled: Mutex<Option<Instant>>,
    /// The piece of work that goes on.
    at: Mutex<Option<Arc<Order>>>,
    /// Goes up with every piece of work that is begun or done.
    turn: AtomicU64,
    /// The number of the last look at a folder on an open screen: what an earlier one finds
    /// is not wanted any more.
    looks: AtomicU64,
    /// What the last check of each client has found.
    found: Mutex<Vec<ClientCheck>>,
    /// When it was last tried to have a linked client take over what had changed in 본클.
    fitted: Mutex<[Option<Instant>; 3]>,
    /// What a client made from this folder takes, as it was when the folder was of this version.
    room: Mutex<Option<(PathBuf, Option<u32>, Room)>>,
    /// What installing the game takes, over the line and on the drive.
    install_size: Mutex<Option<(u64, u64)>>,
}

impl Default for Files {
    fn default() -> Files {
        Files {
            server: gmc_desktop::given("GMC_SERVER")
                .and_then(|at| Server::at(&at).ok())
                .unwrap_or_else(Server::official),
            latest: Mutex::default(),
            asked: Mutex::default(),
            surveyed: Mutex::default(),
            again: Mutex::default(),
            settled: Mutex::default(),
            at: Mutex::default(),
            turn: AtomicU64::new(0),
            looks: AtomicU64::new(0),
            found: Mutex::default(),
            fitted: Mutex::default(),
            room: Mutex::default(),
            install_size: Mutex::default(),
        }
    }
}

/// Tells a piece of work to stop.
#[derive(Default)]
struct Order(AtomicBool);

impl Order {
    fn stop(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    fn is_stopped(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// What the engine asks and tells while it works.
struct Hand<'a> {
    order: &'a Order,
    hear: &'a (dyn Fn(Event) + Sync),
}

impl Host for Hand<'_> {
    fn stop(&self) -> bool {
        self.order.is_stopped()
    }

    fn running(&self) -> Running {
        let mut running = Running::default();
        for (name, program) in gmc_desktop::programs::all() {
            match program {
                Some(program) => running.programs.push(program.path),
                None => running.hidden.push(name),
            }
        }
        running
    }

    fn event(&self, event: Event) {
        (self.hear)(event);
    }
}

/// The folders the engine is told of, and where it writes down what it has done.
struct Folders {
    clients: Vec<Owned>,
    records: PathBuf,
}

impl Folders {
    fn of(app: &App) -> Folders {
        let clients = app.look(|model| {
            let folder =
                |slot: Slot| Some(Owned::new(engine::Slot::from_index(slot)?, model.clients[slot].folder.path()?));
            (0..3).filter_map(folder).collect()
        });
        Folders { clients, records: app.store(|store| store.folder().join("records")) }
    }

    fn job<'a>(&'a self, app: &'a App) -> Job<'a> {
        Job { server: &app.files.server, clients: &self.clients, records: &self.records }
    }

    fn main(&self) -> Option<&Path> {
        self.clients.iter().find(|client| client.slot == engine::Slot::Main).map(|client| client.dir.as_path())
    }
}

/// The right to work on the files. There is one, and it is given back when this goes.
struct Claim {
    app: Shared,
    order: Arc<Order>,
}

impl Claim {
    fn on(app: &Shared) -> Option<Claim> {
        let mut at = held(&app.files.at);
        if at.is_some() {
            return None;
        }
        let order = Arc::new(Order::default());
        *at = Some(order.clone());
        app.files.turn.fetch_add(1, Ordering::SeqCst);
        Some(Claim { app: app.clone(), order })
    }

    /// The same for one that is asked for in the moment in which another is given back.
    fn soon(app: &Shared) -> Option<Claim> {
        (0..50).find_map(|_| {
            Claim::on(app).or_else(|| {
                std::thread::sleep(Duration::from_millis(10));
                None
            })
        })
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        self.app.files.turn.fetch_add(1, Ordering::SeqCst);
        *held(&self.app.files.at) = None;
    }
}

/// Begins a piece of work on a thread of its own, if none goes on and `ready` finds that it
/// can be begun. `ready` puts into the model that it is, in the same moment.
fn begin(app: &Shared, ready: impl FnOnce(&mut Model) -> bool, work: impl FnOnce(&Shared, &Order) + Send + 'static) {
    let Some(claim) = Claim::soon(app) else { return };
    if !app.change(|model| !model.closing && ready(model)) {
        return;
    }
    let app = app.clone();
    spawn("work", move || {
        if safely(|| work(&app, &claim.order)).is_none() {
            app.change(steps::broken_off);
        }
        drop(claim);
        safely(|| refresh(&app, true));
    });
}

/// Whether a piece of work goes on.
pub fn at_work(app: &App) -> bool {
    held(&app.files.at).is_some()
}

/// Has the work that goes on stop, as soon as it can be stopped without harm.
pub fn stop(app: &App) {
    if let Some(order) = &*held(&app.files.at) {
        order.stop();
    }
}

/// Passes on how far something is, a few times a second and not more often.
fn now_and_then(tell: impl Fn(&Progress) + Sync) -> impl Fn(&Progress) + Sync {
    let last = Mutex::new(None::<Instant>);
    move |progress| {
        {
            let mut last = held(&last);
            if last.is_some_and(|last| last.elapsed() < Duration::from_millis(100)) {
                return;
            }
            *last = Some(Instant::now());
        }
        tell(progress);
    }
}

// --- How things stand -------------------------------------------------------------------

/// Looks after the files for as long as the app runs.
pub fn start(app: &Shared) {
    let app = app.clone();
    spawn("files", move || {
        let begun = safely(|| {
            find_game(&app);
            if let Some(claim) = Claim::on(&app) {
                settle_all(&app, &claim.order);
            }
            for (slot, look) in look_at_all(&app) {
                let told = look.hints.iter().filter(|hint| !matches!(hint, Hint::Kept { .. }));
                told.for_each(|hint| crate::log::line(&format!("client {}: {hint:?}", slot + 1)));
            }
        });
        if app.look(|model| model.pc.is_some() && !model.registered().is_empty()) {
            let asking = app.clone();
            spawn("ask", move || ask(&asking));
            app.wait_until(START, |model| model.latest.version.is_some() || model.latest.failed);
        }
        app.change(|model| {
            model.work.starting = false;
            if begun.is_none() {
                steps::broken_off(model);
            }
        });
        loop {
            safely(|| follow(&app));
            std::thread::sleep(Duration::from_secs(1));
        }
    });
}

/// Where the user has never said where the game is, it is where the official programs have it.
/// That may be another client that a program like this one has started last.
fn find_game(app: &App) {
    // An install that was cut off at its last patches has made a client.
    if let Some(dir) = app.look(|model| model.unfinished.clone()).map(PathBuf::from).filter(|dir| is_whole(dir)) {
        return app.change(|model| steps::is_installed(model, &dir));
    }
    if app.look(|model| model.clients[0].folder != Folder::None || model.unfinished.is_some()) {
        return;
    }
    if let Some(folder) = gmc_desktop::game::folder().and_then(|folder| engine::main_of(&folder)) {
        app.change(|model| model.clients[0].folder = Folder::There(folder.display().to_string()));
    }
}

/// Finishes or takes back what was cut off in the folders, 본클 first.
fn settle_all(app: &Shared, order: &Order) {
    *held(&app.files.settled) = Some(Instant::now());
    for slot in 0..3 {
        let folders = Folders::of(app);
        let Some(client) = folders.clients.iter().find(|client| client.slot.index() == slot) else { continue };
        let look = engine::look(&folders.clients, client.slot, &folders.records);
        if !matches!(look.state, State::Gone { .. }) && !settle(app, order, &folders, slot, &look) {
            // The others may share its files: they wait for it.
            return;
        }
    }
    app.change(|model| model.work.recovery = None);
}

/// Whether nothing is left to settle in the folder of `slot`.
fn settle(app: &Shared, order: &Order, folders: &Folders, slot: Slot, look: &Look) -> bool {
    let cut_off = look.state == State::Broken(Broken::CutOff);
    if cut_off {
        app.change(|model| model.work.recovery = Some((slot, Recovery::Runs)));
    }
    let own = engine::Slot::from_index(slot).expect("there are three clients");
    let settled = engine::settle(&folders.clients, own, &folders.records, &Hand { order, hear: &|_| {} });
    let why = match settled {
        Ok(settled) => {
            app.change(|model| {
                let client = &mut model.clients[slot];
                client.cleaned = matches!(settled, Settled::Restored { .. });
                if let Settled::Finished { lost, .. } | Settled::Restored { lost, .. } = &settled {
                    client.damage = steps::lost(lost);
                }
            });
            return true;
        }
        Err(why) => why,
    };
    crate::log::line(&format!("client {} was not settled: {why}", slot + 1));
    if !cut_off || why == Reason::ChangedOutside {
        // There was nothing that would keep it from being used, or its files have to be
        // checked, which a look at it says.
        return true;
    }
    app.change(|model| {
        let said = words::why(&why);
        let state = match &why {
            Reason::InUse(used) => {
                Recovery::Waits { clients: used.clients.iter().map(|slot| slot.index()).collect(), why: said }
            }
            _ => Recovery::Failed(said),
        };
        model.work.recovery = Some((slot, state));
    });
    false
}

/// Tries again to settle what could not be.
pub fn recover(app: &Shared) {
    begin(app, steps::recovery_begins, settle_all);
}

/// What is to be done by itself at this moment.
fn follow(app: &Shared) {
    if at_work(app) || app.look(|model| model.closing || model.pc.is_none()) {
        return;
    }
    let over = app.look(|model| match &model.work.recovery {
        Some((_, Recovery::Waits { clients, .. })) => clients.iter().all(|slot| !model.clients[*slot].live),
        _ => false,
    });
    // Something else may still be in the way, and is not asked for all the time.
    if over && (*held(&app.files.settled)).is_none_or(|when| when.elapsed() > SETTLE_AGAIN) {
        return recover(app);
    }
    let asked = *held(&app.files.asked);
    if asked.is_none_or(|(when, answered)| when.elapsed() >= if answered { ASK } else { ASK_AGAIN }) {
        ask(app);
    }
    if let Some(slot) = app.look(steps::fits_by_itself) {
        fit(app, slot);
    }
    let again = held(&app.files.again).is_some_and(|(when, _)| Instant::now() >= when);
    if app.look(|model| steps::downloads_by_itself(model, again)) {
        patch(app, Until::Ready);
    } else if again && app.look(steps::installs_by_itself) {
        install(app);
    }
}

/// Has what was downloaded be asked for again in a while, where the server has `failed` at it.
fn try_again(app: &App, failed: bool) {
    let mut again = held(&app.files.again);
    let times = again.map_or(0, |(_, times)| times);
    *again = failed.then(|| (Instant::now() + DOWNLOAD_AGAIN * (1 << times.min(6)), times + 1));
}

/// Asks the server for the newest version, and looks what it means for the clients.
pub fn ask(app: &Shared) {
    if app.change(|model| std::mem::replace(&mut model.latest.asking, true)) {
        app.wait_until(Duration::from_secs(40), |model| !model.latest.asking);
        return;
    }
    let known = held(&app.files.latest).clone();
    let (server, stop) = (&app.files.server, || false);
    let answer = safely(|| match &known {
        Some(known) => server.newer(known, &stop).map(|newer| newer.unwrap_or_else(|| known.clone())),
        None => server.latest(&stop),
    });
    *held(&app.files.asked) = Some((Instant::now(), matches!(answer, Some(Ok(_)))));
    match answer {
        Some(Ok(latest)) => {
            let version = latest.version;
            let news = known.is_none_or(|known| known.version != version);
            *held(&app.files.latest) = Some(latest);
            app.change(|model| {
                model.latest =
                    model::Latest { version: Some(version.number()), at: day::clock(), asking: false, failed: false };
                if held(&app.files.at).is_none() {
                    steps::falls_behind(model);
                }
            });
            refresh(app, news);
        }
        failed => {
            if let Some(Err(why)) = failed {
                crate::log::line(&format!("the newest version could not be asked: {why}"));
            }
            app.change(|model| (model.latest.asking, model.latest.failed) = (false, true));
        }
    }
}

/// Asks unless it was asked a moment ago. For the start of a client: the game lets nobody in
/// with an old version.
pub fn ask_if_old(app: &Shared) {
    if (*held(&app.files.asked)).is_none_or(|(when, _)| when.elapsed() > FRESH) {
        ask(app);
    }
}

/// Says what `change` puts into the model, unless a piece of work was begun since `turn`.
fn say(app: &App, turn: u64, change: impl FnOnce(&mut Model)) {
    app.change(|model| {
        if held(&app.files.at).is_none() && app.files.turn.load(Ordering::SeqCst) == turn {
            change(model);
        }
    });
}

fn look_at_all(app: &App) -> Vec<(Slot, Look)> {
    let turn = app.files.turn.load(Ordering::SeqCst);
    let folders = Folders::of(app);
    let look = |client: &Owned| (client.slot.index(), engine::look(&folders.clients, client.slot, &folders.records));
    let looks: Vec<(Slot, Look)> = folders.clients.iter().map(look).collect();
    let gone: Vec<Vec<String>> =
        folders.clients.iter().zip(&looks).map(|(client, (_, look))| taken_away(app, client, look)).collect();
    say(app, turn, |model| {
        for ((slot, look), gone) in looks.iter().zip(gone) {
            steps::looked(model, *slot, look);
            steps::taken_away(model, *slot, gone);
        }
        steps::without_targets(model);
        steps::falls_behind(model);
    });
    looks
}

/// The files that were brought to a client and are not there any more. One that has only
/// another size may have been changed by the user, and is told of by a check.
fn taken_away(app: &App, client: &Owned, look: &Look) -> Vec<String> {
    let mut paths: Vec<String> = app.look(|model| {
        let known = model.clients[client.slot.index()].damage.iter();
        known.filter(|damage| damage.load.is_none()).map(|damage| damage.path.clone()).collect()
    });
    for hint in &look.hints {
        if let Hint::DeliveredDiffer { paths: differ } = hint {
            paths.extend(differ.iter().map(words::path).filter(|path| !paths.contains(path)).collect::<Vec<_>>());
        }
    }
    paths.retain(|path| client.dir.join(path).try_exists().is_ok_and(|there| !there));
    paths
}

/// Looks at the folders, and now and then at what there is to patch in them: `thorough` is for
/// when something is sure to have changed.
fn refresh(app: &Shared, thorough: bool) {
    if at_work(app) {
        return;
    }
    let turn = app.files.turn.load(Ordering::SeqCst);
    let state = |model: &Model| model.clients.each_ref().map(|client| (client.folder.clone(), client.version));
    let before = app.look(state);
    let looks = look_at_all(app);
    let changed = app.look(state) != before;
    // Without an answer of the server there is nothing to hold the folders against.
    let Some(latest) = held(&app.files.latest).as_ref().map(|latest| latest.version) else { return };
    if looks.is_empty() {
        return;
    }
    let due = (*held(&app.files.surveyed)).is_none_or(|when| when.elapsed() >= SURVEY);
    let unsettled = looks.iter().any(|(_, look)| look.state == State::NeedsFit || look.prepared.is_some());
    if (thorough || changed || due || unsettled) && app.look(|model| steps::asks_for_survey(model, latest, changed)) {
        let folders = Folders::of(app);
        let order = Order::default();
        match engine::survey(&folders.job(app), &Hand { order: &order, hear: &|_| {} }) {
            Ok(survey) => {
                *held(&app.files.surveyed) = Some(Instant::now());
                say(app, turn, |model| steps::surveyed(model, &survey, &looks));
            }
            Err(why) => crate::log::line(&format!("it could not be found out what there is to patch: {why}")),
        }
    }
}

// --- Patching and mending ---------------------------------------------------------------

/// Says something for a moment.
fn said(app: &Shared, said: Said) {
    let long = if said.failed { SAID_LONGER } else { SAID };
    app.change(|model| model.work.result = Some(said.clone()));
    let app = app.clone();
    spawn("said", move || {
        std::thread::sleep(long);
        app.change(|model| model.work.result = model.work.result.take().filter(|other| *other != said));
    });
}

/// Has the engine change the clients. The model follows it, and says what has come of it.
fn carry_out(app: &Shared, order: &Order, until: Until, work: impl FnOnce(&Job, &Hand) -> Run) {
    let folders = Folders::of(app);
    let further = now_and_then(|progress| app.change(|model| steps::went_on(model, progress)));
    let hear = |event| match event {
        Event::Stage(stage) => app.change(|model| steps::stage_begins(model, stage)),
        Event::Progress(progress) => further(&progress),
        Event::Client(outcome) => app.change(|model| steps::settled(model, &outcome)),
        Event::Target(version) => app.change(|model| model.work.target = Some(version.number())),
    };
    let run = work(&folders.job(app), &Hand { order, hear: &hear });
    written_down(&run);
    let result = app.change(|model| {
        let result = steps::patched(model, &run, until);
        // The others may have to be patched, and are not said to be ready meanwhile.
        steps::falls_behind(model);
        result
    });
    if let Some(result) = result {
        said(app, result);
    }
}

/// Patches what there is to patch, or mends what is damaged, whichever it is. It goes on where
/// it was paused or has failed.
pub fn patch(app: &Shared, until: Until) {
    begin(
        app,
        move |model| steps::patch_begins(model, until),
        move |app, order| {
            let repair = app.look(|model| model.work.repair);
            if repair && !knows_damage(app, order) {
                return;
            }
            let targets: Vec<engine::Slot> =
                app.look(Model::targets).into_iter().filter_map(engine::Slot::from_index).collect();
            carry_out(app, order, until, |job, hand| {
                if repair {
                    let mut found = held(&app.files.found).clone();
                    found.retain(|one| targets.contains(&one.slot));
                    return engine::repair(job, &found, Blocks::Fetch, hand);
                }
                if until == Until::Applied {
                    // What was kept of the files before the last patch has had its time.
                    for slot in &targets {
                        let _ = engine::forget_kept(job.clients, *slot, hand);
                    }
                }
                engine::patch(job, &targets, until, hand)
            });
            // What was found in one that is mended by now says nothing of it any more.
            let open = app.look(|model| model.clients.each_ref().map(|client| !client.damage.is_empty()));
            held(&app.files.found).retain(|one| open[one.slot.index()]);
            try_again(app, app.look(|model| model.work.download_error.is_some()));
        },
    );
}

/// Sees to it that what a repair is to mend is known of the files as they are now. Whether
/// there is something to mend.
fn knows_damage(app: &Shared, order: &Order) -> bool {
    let found = held(&app.files.found).clone();
    let unknown: Vec<Slot> = app.look(|model| {
        let version = |slot: Slot| model.clients[slot].version;
        let is_of =
            |one: &ClientCheck, slot| one.slot.index() == slot && one.version.map(Version::number) == version(slot);
        // What has gone since the last check is not in what that has found.
        let is_checked = |slot: Slot| model.clients[slot].damage.iter().all(|damage| damage.load.is_some());
        let known =
            |slot: Slot| is_checked(slot) && found.iter().any(|one| is_of(one, slot) && !one.damaged.is_empty());
        model.targets().into_iter().filter(|slot| !known(*slot)).collect()
    });
    if unknown.is_empty() {
        return true;
    }
    app.change(|model| steps::checks_first(model, &unknown));
    let (goes_on, result) = go_through(app, order, &unknown, |model, result| {
        let goes_on = result.is_none() && !order.is_stopped() && steps::patch_begins(model, Until::Applied);
        (goes_on, result)
    });
    result.into_iter().for_each(|result| said(app, result));
    goes_on
}

/// Has a linked client take over what something else has changed in 본클. It is not tried all
/// the time where that does not work.
fn fit(app: &Shared, slot: Slot) {
    let own = engine::Slot::from_index(slot).expect("there are three clients");
    {
        let mut fitted = held(&app.files.fitted);
        if fitted[slot].is_some_and(|when| when.elapsed() < SURVEY) {
            return;
        }
        fitted[slot] = Some(Instant::now());
    }
    begin(
        app,
        move |model| steps::fit_begins(model, slot),
        move |app, order| {
            carry_out(app, order, Until::Applied, |job, hand| engine::fit(job, own, Origin::Main, hand));
        },
    );
}

/// Puts into the log what has gone wrong.
fn written_down(run: &Run) {
    if let End::Refused(why) | End::Failed(why) = &run.end {
        crate::log::line(&format!("the work was not done: {why}"));
    }
    for client in &run.clients {
        let number = client.slot.index() + 1;
        if let Err(why) = &client.result {
            crate::log::line(&format!("client {number}: {why} ({:?})", client.folder));
        }
        if !client.notes.is_empty() {
            // There can be one for every file of the game.
            let (first, all) = (&client.notes[..client.notes.len().min(5)], client.notes.len());
            crate::log::line(&format!("client {number}: {all} notes, first {first:?}"));
        }
    }
}

/// Goes through all of the game's files.
pub fn check(app: &Shared) {
    check_these(app, app.look(Model::registered));
}

/// Goes through the files of the clients that are not used before that.
pub fn check_unsure(app: &Shared) {
    check_these(app, app.look(Model::unsure));
}

fn check_these(app: &Shared, slots: Vec<Slot>) {
    let these = slots.clone();
    begin(
        app,
        move |model| steps::check_begins(model, &these),
        move |app, order| {
            if let Some(result) = go_through(app, order, &slots, |_, result| result) {
                said(app, result);
            }
        },
    );
}

/// Checks the files of `slots`. `then` is given what there is to say of it, in the moment in
/// which the model comes to know what was found.
fn go_through<T>(app: &Shared, order: &Order, slots: &[Slot], then: impl FnOnce(&mut Model, Option<Said>) -> T) -> T {
    let folders = Folders::of(app);
    let own: Vec<engine::Slot> = slots.iter().filter_map(|slot| engine::Slot::from_index(*slot)).collect();
    let change = |change: &dyn Fn(&mut Scan)| app.change(|model| model.work.scan.as_mut().map_or((), change));
    let further = now_and_then(|progress| change(&|scan| scan.percent = steps::percent(progress)));
    let hear = |event| match event {
        Event::Stage(engine::Stage::Check(slot)) => change(&|scan| scan.slot = slot.index()),
        Event::Progress(progress) => further(&progress),
        _ => {}
    };
    let checked = engine::check(&folders.job(app), &own, &Hand { order, hear: &hear });
    if let End::Refused(why) | End::Failed(why) = &checked.end {
        crate::log::line(&format!("the files were not all checked: {why}"));
    }
    let result = app.change(|model| {
        let result = steps::scanned(model, &checked);
        let result = then(model, result);
        steps::falls_behind(model);
        result
    });
    let seen: Vec<ClientCheck> = checked.clients.into_iter().filter(|one| one.failed.is_none()).collect();
    let mut found = held(&app.files.found);
    found.retain(|old| seen.iter().all(|new| new.slot != old.slot));
    found.extend(seen);
    result
}

// --- The folders of the clients ---------------------------------------------------------

/// How much room a client made from 본클 takes. It is added up once for each version.
fn room(app: &App, folders: &Folders) -> Option<Room> {
    let main = folders.main()?;
    let version = app.look(|model| model.clients[0].version);
    if let Some((folder, of, room)) = &*held(&app.files.room)
        && folder == main
        && *of == version
    {
        return Some(room.clone());
    }
    let order = Order::default();
    match engine::room(main, &Hand { order: &order, hear: &|_| {} }) {
        Ok(room) => {
            *held(&app.files.room) = Some((main.to_owned(), version, room.clone()));
            Some(room)
        }
        Err(why) => {
            crate::log::line(&format!("the size of the game could not be added up: {why}"));
            None
        }
    }
}

/// The name of the folder of a client: that of the game with its number.
fn own_name(main: &str, slot: Slot) -> String {
    let name = Path::new(main).file_name().map_or("Gersang".into(), |name| name.to_string_lossy().into_owned());
    format!("{name}{}", slot + 1)
}

/// Where a client is to be: beside 본클. One that is there already comes first, by the names
/// this app and others give them.
fn suggested(main: &str, slot: Slot) -> String {
    let beside = Path::new(main).with_file_name(own_name(main, slot));
    let other = Path::new(main).with_file_name(own_name(main, slot) + "_CreatedByStation");
    let there: Vec<&PathBuf> =
        [&beside, &other].into_iter().filter(|folder| gmc_game::is_game_folder(folder)).collect();
    let version = |folder: &Path| gmc_game::version_of(folder).ok();
    let own = version(Path::new(main));
    let best = there.iter().find(|folder| version(folder) == own).or(there.first());
    best.map_or(&beside, |folder| folder).display().to_string()
}

/// Opens the screen that makes a client, or gives it another folder.
pub fn open_create(app: &Shared, slot: Slot) {
    let Some(main) =
        app.look(|model| model.clients[0].folder.usable().map(String::from)).filter(|_| matches!(slot, 1 | 2))
    else {
        return;
    };
    let path = app.look(|model| model.clients[slot].folder.path().map(String::from));
    let changing = path.is_some();
    let path = path.unwrap_or_else(|| suggested(&main, slot));
    if app.change(|model| steps::create_opens(model, slot, changing, path)) {
        look_at_ground(app);
    }
}

/// Looks at the folder on the open screen.
fn look_at_ground(app: &Shared) {
    let number = app.files.looks.fetch_add(1, Ordering::SeqCst) + 1;
    let asked = app.look(|model| {
        let create = model.create.as_ref().map(|create| (create.slot, create.path.clone()));
        create.or_else(|| model.install.as_ref().map(|install| (0, install.path.clone())))
    });
    let Some((slot, path)) = asked else { return };
    let app = app.clone();
    spawn("look", move || {
        let is_last = || app.files.looks.load(Ordering::SeqCst) == number;
        let unknown = || (path.clone(), Ground { kind: Kind::Unreadable, ..Ground::default() });
        let (dir, ground) = safely(|| ground_at(&app, slot, &path)).unwrap_or_else(unknown);
        let begun = if slot == 0 { engine::install_begun(Path::new(&dir)) } else { None };
        app.change(|model| {
            if is_last() {
                steps::ground_is_known(model, dir, ground, begun.map_or(0, |begun| begun.fetched));
            }
        });
        if slot == 0 {
            // The server may take its time, and the folder is shown before it answers.
            let size = safely(|| install_size(&app, &is_last)).flatten();
            app.change(|model| {
                if is_last() {
                    steps::size_is_known(model, size);
                }
            });
        }
    });
}

/// What is at `path`: the path as Windows writes it, and what the folder is good for.
fn ground_at(app: &App, slot: Slot, path: &str) -> (String, Ground) {
    let folders = Folders::of(app);
    let own = engine::Slot::from_index(slot).expect("there are three clients");
    let judged = engine::judge(Path::new(path), own, &folders.clients);
    let room = if slot == 0 { None } else { room(app, &folders) };
    // One that is no path at all is shown as it was given.
    let dir = if judged.dir.as_os_str().is_empty() { path.into() } else { judged.dir.display().to_string() };
    (dir, steps::ground(&judged, room.as_ref()))
}

/// Asks the server for as long as the answer is wanted.
struct Asks<'a>(&'a (dyn Fn() -> bool + Sync));

impl Host for Asks<'_> {
    fn stop(&self) -> bool {
        !(self.0)()
    }

    fn running(&self) -> Running {
        Running::default()
    }
}

/// What installing the game takes, over the line and on the drive.
fn install_size(app: &App, wanted: &(dyn Fn() -> bool + Sync)) -> Option<(u64, u64)> {
    if let Some(size) = *held(&app.files.install_size) {
        return Some(size);
    }
    match engine::install_need(&Folders::of(app).job(app), &Asks(wanted)) {
        Ok(need) => {
            *held(&app.files.install_size) = Some((need.download, need.room));
            Some((need.download, need.room))
        }
        Err(Reason::Stopped) => None,
        Err(why) => {
            crate::log::line(&format!("the size of the install could not be asked: {why}"));
            None
        }
    }
}

/// Takes the folder the user has picked for the open screen. One that is in use for something
/// else is taken for the place the folder of the client is to be made in.
pub fn pick_create(app: &Shared, picked: &Path) {
    let folders = Folders::of(app);
    let asked = app.look(|model| Some((model.create.as_ref()?.slot, model.clients[0].folder.path()?.to_owned())));
    let Some((slot, main)) = asked else { return };
    let path = inside(picked, slot, &own_name(&main, slot), &folders);
    if app.change(|model| steps::folder_changes(model, path.display().to_string())) {
        look_at_ground(app);
    }
}

fn inside(picked: &Path, slot: Slot, name: &str, folders: &Folders) -> PathBuf {
    let own = engine::Slot::from_index(slot).expect("there are three clients");
    let judged = engine::judge(picked, own, &folders.clients);
    let itself = matches!(
        judged.found,
        Found::Empty | Found::Client { .. } | Found::Broken { .. } | Found::Protected { how: Overlap::Same, .. }
    );
    if itself { picked.to_owned() } else { picked.join(name) }
}

pub fn set_method(app: &App, copy: bool) {
    app.change(|model| steps::method_changes(model, copy));
}

/// Calls off what `create` has begun. What was made is removed again.
pub fn stop_making(app: &App) {
    app.change(steps::making_stops);
    stop(app);
}

/// Makes the client the open screen is about, or takes over the one that is there.
pub fn create(app: &Shared) {
    begin(app, steps::create_begins, |app, order| {
        let folders = Folders::of(app);
        let Some((slot, dir, copy, adopts)) = app.look(|model| {
            let create = model.create.as_ref()?;
            let adopts = matches!(create.stage, Stage::Adopts(_));
            Some((create.slot, PathBuf::from(&create.path), create.copy, adopts))
        }) else {
            return;
        };
        let own = engine::Slot::from_index(slot).expect("there are three clients");
        let further = now_and_then(|progress| {
            app.change(|model| steps::makes(model, progress));
        });
        let hear = |event| {
            if let Event::Progress(progress) = event {
                further(&progress);
            }
        };
        let hand = Hand { order, hear: &hear };
        let done = if adopts {
            engine::adopt(&folders.clients, own, &dir, &folders.records, &hand)
        } else {
            engine::make(&folders.clients, own, &dir, if copy { Way::Copy } else { Way::Links }, &hand)
        };
        if let Err(why) = &done {
            crate::log::line(&format!("client {} was not made: {why}", slot + 1));
        }
        let made = done.is_ok();
        if app.change(|model| steps::made(model, slot, done, adopts)) {
            look_at_ground(app);
        }
        if made {
            let what = if adopts { "폴더 변경" } else { "생성" };
            said(app, Said { title: format!("{} {what} 완료", CLIENTS[slot]), ..Said::default() });
        }
    });
}

/// Deletes the folder on the open screen.
pub fn delete(app: &Shared) {
    begin(app, steps::deletion_begins, |app, order| {
        let folders = Folders::of(app);
        let Some(dir) = app.look(|model| {
            let create = model.create.as_ref().map(|create| &create.path);
            create.or(model.install.as_ref().map(|install| &install.path)).map(PathBuf::from)
        }) else {
            return;
        };
        let done = engine::delete(&folders.clients, &dir, &Hand { order, hear: &|_| {} });
        if let Err(why) = &done {
            crate::log::line(&format!("a folder was not deleted: {why}"));
        }
        let freed =
            app.change(|model| steps::deleted(model, &dir, done.as_ref().map(|deleted| deleted.left.is_empty())));
        if freed {
            look_at_ground(app);
        }
    });
}

/// Leaves the open screen. What was begun on it goes on, and what has failed is said until it
/// is opened again.
pub fn leave(app: &App) {
    app.files.looks.fetch_add(1, Ordering::SeqCst);
    app.change(steps::screen_closes);
}

// --- The folder of the game -------------------------------------------------------------

/// Takes the folder the user has picked for the game.
pub fn pick_game(app: &Shared, picked: &Path) {
    // Whoever picks the folder around it means the game in it.
    let within = picked.join("Gersang");
    let dir =
        if !gmc_game::is_game_folder(picked) && gmc_game::is_game_folder(&within) { within } else { picked.to_owned() };
    begin(app, steps::taking_begins, move |app, order| {
        let folders = Folders::of(app);
        let hand = Hand { order, hear: &|_| {} };
        let done = engine::adopt(&folders.clients, engine::Slot::Main, &dir, &folders.records, &hand);
        if let Err(why) = &done {
            crate::log::line(&format!("the folder that was picked for the game was not taken: {why}"));
        }
        let refused = app.change(|model| {
            steps::game_is_taken(model, &dir, done);
            model.rejected.clone().filter(|_| model.clients[0].folder.usable().is_some())
        });
        // The folder the game has goes on being good, and is not to look as if it were not.
        if let Some(refused) = refused {
            let app = app.clone();
            spawn("said", move || {
                std::thread::sleep(SAID_LONGER);
                app.change(|model| model.rejected = model.rejected.take().filter(|other| *other != refused));
            });
        }
    });
}

/// Where the game goes that is not there yet: to the drive with the most room.
fn install_folder() -> String {
    let clients: [Owned; 0] = [];
    let room = |letter: char| {
        let root = PathBuf::from(format!(r"{letter}:\AK Interactive\Gersang"));
        let drive = engine::judge(&root, engine::Slot::Main, &clients).drive?;
        (drive.usable && !drive.removable && !drive.network).then_some((drive.free, root))
    };
    let best = ('C'..='Z').filter_map(room).max_by_key(|(free, _)| *free);
    best.map_or(r"C:\AK Interactive\Gersang".into(), |(_, folder)| folder.display().to_string())
}

/// Opens the screen that installs the game.
pub fn open_install(app: &Shared) {
    let path = app.look(|model| model.unfinished.clone()).unwrap_or_else(install_folder);
    look_at_install(app, path);
}

pub fn pick_install(app: &Shared, picked: &Path) {
    let path = inside(picked, 0, "Gersang", &Folders::of(app));
    look_at_install(app, path.display().to_string());
}

fn look_at_install(app: &Shared, path: String) {
    if app.change(|model| steps::install_opens(model, path)) {
        look_at_ground(app);
    }
}

/// Installs the game, or goes on with it. A game that is there already is taken as it is.
pub fn install(app: &Shared) {
    if let Some(there) = app.look(|model| {
        let install = model.install.as_ref()?;
        matches!(install.ground.kind, Kind::Client { .. }).then(|| install.path.clone())
    }) {
        return pick_game(app, Path::new(&there));
    }
    begin(app, steps::install_begins, |app, order| {
        let folders = Folders::of(app);
        let Some(dir) = app.look(|model| model.install.as_ref().map(|install| PathBuf::from(&install.path))) else {
            return;
        };
        let further = now_and_then(|progress| {
            app.change(|model| steps::installs(model, progress));
        });
        let hear = |event| match event {
            Event::Stage(stage) => app.change(|model| steps::install_goes_to(model, stage)),
            Event::Progress(progress) => further(&progress),
            _ => {}
        };
        let run = engine::install(&folders.job(app), &dir, &Hand { order, hear: &hear });
        written_down(&run);
        app.change(|model| steps::installed(model, &dir, &run.end, is_whole(&dir)));
        try_again(app, app.look(steps::installs_by_itself));
        if run.end == End::Done {
            said(app, Said { title: "게임 설치 완료".into(), ..Said::default() });
        }
    });
}

/// Whether an install has put all of the game in place, if not the patches that came after it.
fn is_whole(dir: &Path) -> bool {
    gmc_game::is_game_folder(dir) && engine::install_begun(dir).is_none()
}

/// Pauses the install, or goes on with it.
pub fn pause_install(app: &Shared) {
    if app.look(|model| model.install.as_ref().is_some_and(|install| install.stage == InstallStage::Runs)) {
        stop(app);
    } else {
        install(app);
    }
}

/// Gives the install up. What is there stays, and is gone on with when it is begun again.
pub fn stop_install(app: &App) {
    app.change(steps::install_stops);
    stop(app);
}

/// Removes what the app keeps of its own work on the files. For a guest, who leaves nothing.
pub fn forget_records(app: &App) {
    let records = app.store(|store| store.folder().join("records"));
    let _ = fs::remove_dir_all(records);
}
