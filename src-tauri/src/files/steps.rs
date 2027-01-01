//! What the work on the game's files does to what the app knows: whether a piece of it can
//! be begun, how far it is, and what has come of it. No file is touched here, so that every
//! course the work can take can be played through in a test.

use std::path::Path;

use gmc_engine::{
    self as engine, Broken, Checked, Client as Owned, ClientOutcome, Done, End, Found, Hint, Judged, Look, Mend,
    Overlap, Progress, Reason, Refusal, Room, Run, State, Survey, Until, What,
};
use gmc_game::{GamePath, Version};

use crate::model::{self, Client, Damage, Folder, Model, Slot, Update, Why};
use crate::view::thousands;
use crate::words;
use crate::work::{Create, Ground, Install, InstallStage, InstallStep, Kind, Patch, Recovery, Said, Scan, Stage};

pub fn percent(progress: &Progress) -> u8 {
    (progress.overall.clamp(0.0, 1.0) * 100.0) as u8
}

/// The app itself has failed in the middle of something. The disk is safe, as after a power
/// cut, and what there was is said to have failed.
pub fn broken_off(model: &mut Model) {
    let why = words::why(&Reason::Internal(String::new()));
    if let Some(create) = &mut model.create {
        create.stage = match create.stage {
            Stage::Makes(_) => Stage::NotMade(why.clone()),
            Stage::Adopts(_) => Stage::NotAdopted(why.clone()),
            Stage::Deletes => Stage::NotDeleted(why.clone()),
            _ => create.stage.clone(),
        };
        create.stops = false;
    }
    if let Some(install) = &mut model.install {
        install.stage = match install.stage {
            InstallStage::Runs | InstallStage::Stops => InstallStage::Failed(why.clone()),
            InstallStage::Deletes => InstallStage::NotDeleted(why.clone()),
            _ => install.stage.clone(),
        };
    }
    (model.work.scan, model.work.taking) = (None, false);
    if let Some((_, recovery @ Recovery::Runs)) = &mut model.work.recovery {
        *recovery = Recovery::Failed(why.clone());
    }
    if model.transfers() {
        not_patched(model, Some(why));
    }
    falls_behind(model);
}

/// A patch or a repair has ended without being done. `common` is why, where that is the
/// matter of no client in particular.
fn not_patched(model: &mut Model, common: Option<Why>) {
    needed_again(model);
    model.work.patch = Patch::Failed;
    model.work.download_error = common;
}

/// Nothing goes on with the clients any more. Those that are done have nothing to patch, and
/// for the others it is as it was.
fn needed_again(model: &mut Model) {
    for client in &mut model.clients {
        client.repairs = false;
        client.update = match client.update {
            Some(Update::Done) => None,
            Some(Update::Waits | Update::Applies) => Some(Update::Needed),
            other => other,
        };
    }
}

/// Whether it is the server that keeps a patch from being downloaded. That goes for every
/// client alike and says nothing of any of them.
fn is_of_the_server(why: &Reason) -> bool {
    matches!(why, Reason::Server(_) | Reason::NotReady | Reason::DamagedPatch { .. })
}

/// Whether a patch is to be downloaded without the user: while nobody plays, who may need the
/// line for themselves. `again` says that one the server had failed at may be tried once more.
pub fn downloads_by_itself(model: &Model, again: bool) -> bool {
    let work = &model.work;
    let failed = work.patch == Patch::Failed && work.download_error.is_some();
    model.settings().download
        && (work.patch == Patch::New || failed && again)
        && !work.staged
        && !work.repair
        && !model.any_busy()
        && model.at_work().is_none()
}

/// Whether an install the server had failed at may be gone on with.
pub fn installs_by_itself(model: &Model) -> bool {
    let waits = |install: &Install| matches!(install.stage, InstallStage::Failed(_)) && install.again;
    model.install.as_ref().is_some_and(waits) && !model.any_busy()
}

/// Whether what a survey finds would be of use: a patch that was paused or has failed is as
/// it is until the user goes on with it, until there is another, or until the folders have
/// changed.
pub fn asks_for_survey(model: &Model, latest: Version, changed: bool) -> bool {
    let work = &model.work;
    match work.patch {
        Patch::None | Patch::New => true,
        Patch::Paused | Patch::Failed => changed || work.target != Some(latest.number()),
        _ => false,
    }
}

/// What an interrupted patch has left is settled, once more where it could not be.
pub fn recovery_begins(model: &mut Model) -> bool {
    let Some((_, recovery)) = &mut model.work.recovery else { return false };
    *recovery = Recovery::Runs;
    true
}

/// Puts into the model what a folder is like.
pub fn looked(model: &mut Model, slot: Slot, look: &Look) {
    let client = &mut model.clients[slot];
    let Some(path) = client.folder.path().map(String::from) else { return };
    client.copy = look.kind != Some(engine::Kind::Linked);
    client.version = look.version.map(Version::number);
    client.unsure = look.state == State::Broken(Broken::ChangedOutside);
    client.lags = look.state == State::Whole && look.hints.iter().any(|hint| matches!(hint, Hint::MainChanged { .. }));
    client.folder = match &look.state {
        // What was cut off in it is told of by itself, and the folder is no less there.
        State::Whole | State::NeedsFit | State::Broken(Broken::CutOff | Broken::ChangedOutside) => Folder::There(path),
        State::Gone { .. } => Folder::Gone(path),
        State::Broken(why) => {
            client.problem = Some(words::broken(why));
            Folder::Broken(path)
        }
    };
    if !matches!(client.folder, Folder::There(_)) {
        client.update = None;
        client.damage.clear();
    }
}

/// Puts into the model which files a patch has brought to a client and something has taken
/// away since, a virus scanner for one. They may be back by the next look.
pub fn taken_away(model: &mut Model, slot: Slot, paths: Vec<String>) {
    let client = &mut model.clients[slot];
    if client.folder.usable().is_some() && client.damage.iter().all(|damage| damage.load.is_none()) {
        client.damage = paths.into_iter().map(gone).collect();
    }
}

fn gone(path: String) -> Damage {
    Damage { path, load: None, block: None }
}

/// The server has a newer version than some of the clients. They are not run as they are, and
/// that is so before it is known what there is to patch in them.
pub fn falls_behind(model: &mut Model) {
    let Some(latest) = model.latest.version.filter(|_| !model.transfers() && model.work.scan.is_none()) else { return };
    let there = |client: &&mut model::Client| client.folder.usable().is_some();
    let mut needed = false;
    for client in model.clients.iter_mut().filter(there) {
        if client.update.is_none() && client.version.is_some_and(|version| version < latest) {
            client.update = Some(Update::Needed);
        }
        needed |= client.update == Some(Update::Needed);
    }
    // One that has to be checked comes first.
    if needed && model.work.patch == Patch::None && model.clients.iter().all(|client| !client.unsure) {
        forget_transfer(model);
        (model.work.patch, model.work.target) = (Patch::New, Some(latest));
    }
}

/// Puts into the model what there is to patch.
pub fn surveyed(model: &mut Model, survey: &Survey, looks: &[(Slot, Look)]) {
    // One that has to be checked comes first, and what can be patched is not known before.
    let unsure = model.clients.iter().any(|client| client.unsure);
    for need in &survey.clients {
        let client = &mut model.clients[need.slot.index()];
        if client.folder.usable().is_none() {
            continue;
        }
        if unsure && matches!(need.what, What::Refused(_)) {
            client.update = None;
            continue;
        }
        client.skipped = false;
        client.problem = None;
        client.renewed = matches!(need.what, What::Renewed { .. });
        client.update = match &need.what {
            What::Nothing => None,
            What::Patch { .. } | What::Fit { .. } | What::Renewed { .. } => Some(Update::Needed),
            What::Refused(why) => {
                client.problem = Some(words::why(why));
                Some(Update::Failed)
            }
        };
        if client.update.is_none() {
            client.cleaned = false;
        }
    }
    let work = &mut model.work;
    work.target = Some(survey.latest.number());
    work.repair = false;
    work.download_error = None;
    work.total = Some(survey.download);
    (work.done, work.percent, work.staged) = (0, 0, false);
    let updates: Vec<Update> = model.clients.iter().filter_map(|client| client.update).collect();
    model.work.patch = if updates.is_empty() || unsure {
        Patch::None
    } else if !updates.contains(&Update::Needed) {
        Patch::Failed
    } else {
        model.work.staged = survey.download == 0;
        // What an earlier run of the app had begun to download goes on where it was.
        let begun: Vec<_> = looks
            .iter()
            .filter_map(|(_, look)| look.prepared.as_ref())
            .filter(|prepared| {
                prepared.target == survey.latest && prepared.fetched > 0 && prepared.files < prepared.of_files
            })
            .collect();
        if begun.is_empty() || model.work.staged {
            Patch::New
        } else {
            let all = begun.iter().map(|prepared| prepared.to_fetch).max().unwrap_or_default().max(survey.download);
            model.work.total = Some(all);
            model.work.done = all - survey.download;
            model.work.percent = (model.work.done * 100).checked_div(all).unwrap_or_default() as u8;
            if model.settings().download {
                Patch::New
            } else {
                for client in model.clients.iter_mut().filter(|client| client.update == Some(Update::Needed)) {
                    client.update = Some(Update::Waits);
                }
                Patch::Paused
            }
        }
    };
    // One that waits for another to be checked is behind all the same.
    falls_behind(model);
}

/// A patch begins or goes on, or the repair of what is damaged where there is no patch.
pub fn patch_begins(model: &mut Model, until: Until) -> bool {
    let work = &model.work;
    if matches!(work.patch, Patch::Downloads | Patch::Checks | Patch::Applies(_))
        || work.starting
        || work.scan.is_some()
        || work.recovery.is_some()
    {
        return false;
    }
    if model.work.patch == Patch::None {
        if model.damaged().is_empty() {
            return false;
        }
        model.work.repair = true;
    }
    let targets = model.targets();
    if targets.is_empty() || until == Until::Applied && model.in_the_way(&targets).is_some() {
        return false;
    }
    let (repair, load) = (model.work.repair, model.to_mend());
    for slot in targets {
        let client = &mut model.clients[slot];
        (client.problem, client.skipped, client.cleaned) = (None, false, false);
        if !model.work.repair {
            client.update = Some(Update::Waits);
        }
    }
    let work = &mut model.work;
    (work.download_error, work.result) = (None, None);
    // Only a download goes on where it was.
    if work.staged || work.done == 0 {
        work.percent = 0;
    }
    if repair && work.done == 0 {
        work.total = Some(load).filter(|load| *load > 0);
    }
    work.patch = if work.staged || work.done > 0 { Patch::Checks } else { Patch::Downloads };
    true
}

/// A client that lacks what something else than the app has changed in 본클. It is given that
/// without being asked for, while nobody plays: it takes a moment, and the client is meant to
/// have the same files.
pub fn fits_by_itself(model: &Model) -> Option<Slot> {
    let work = &model.work;
    let rests = work.target.is_some() && work.patch == Patch::None && model.damaged().is_empty();
    if !rests || model.any_busy() || model.at_work().is_some() {
        return None;
    }
    model.registered().into_iter().find(|slot| model.clients[*slot].lags)
}

pub fn fit_begins(model: &mut Model, slot: Slot) -> bool {
    if model.at_work().is_some() || model.any_busy() || model.work.patch != Patch::None {
        return false;
    }
    let client = &mut model.clients[slot];
    (client.update, client.problem) = (Some(Update::Waits), None);
    (model.work.patch, model.work.staged, model.work.percent) = (Patch::Applies(slot), true, 0);
    true
}

/// The files of this client are not changed any more.
fn rests(client: &mut Client) {
    client.repairs = false;
    if client.update == Some(Update::Applies) {
        client.update = Some(Update::Waits);
    }
}

pub fn stage_begins(model: &mut Model, stage: engine::Stage) {
    // Several clients may be changed at the same time: each until it is told what became of it.
    if !matches!(stage, engine::Stage::Apply(_)) {
        model.clients.iter_mut().for_each(rests);
    }
    match stage {
        engine::Stage::Resume => model.work.patch = Patch::Checks,
        engine::Stage::Download => model.work.patch = Patch::Downloads,
        engine::Stage::Place => {
            model.work.patch = Patch::Checks;
            model.work.staged = true;
        }
        engine::Stage::Apply(slot) => {
            let slot = slot.index();
            model.work.patch = Patch::Applies(slot);
            if model.work.repair {
                model.clients[slot].repairs = true;
            } else {
                model.clients[slot].update = Some(Update::Applies);
            }
        }
        _ => {}
    }
}

pub fn went_on(model: &mut Model, progress: &Progress) {
    let work = &mut model.work;
    // One that goes on begins to count anew, and gets to where it was within a moment.
    work.percent = percent(progress).max(work.percent);
    // How much there is, is not known before the server has been asked.
    if work.patch == Patch::Downloads && progress.total > 0 {
        (work.done, work.total) = (progress.done, Some(progress.total));
    }
}

/// Puts into the model what has become of a client.
pub fn settled(model: &mut Model, outcome: &ClientOutcome) {
    let repair = model.work.repair;
    let client = &mut model.clients[outcome.slot.index()];
    rests(client);
    match &outcome.result {
        Ok(Done::Patched(version) | Done::UpToDate(version)) => {
            client.version = Some(version.number());
            client.update = Some(Update::Done);
            (client.renewed, client.lags) = (false, false);
        }
        Ok(Done::Mended(_)) => {
            client.damage.clear();
            client.unsure = false;
        }
        Ok(Done::Ready(_)) => {}
        Err(Reason::Stopped) => {}
        // It is of the new version, and what something has taken away from it is had anew.
        Err(Reason::Incomplete { paths }) if !repair => {
            client.update = Some(Update::Done);
            client.damage = lost(paths);
        }
        Err(Reason::MainFirst) if !repair => {
            client.skipped = true;
            client.update = Some(Update::Needed);
        }
        Err(why) if is_of_the_server(why) => {}
        Err(why) => {
            client.problem = Some(words::why(why));
            if !repair {
                client.update = Some(Update::Failed);
            }
        }
    }
}

/// Files that are not there any more.
pub fn lost(paths: &[GamePath]) -> Vec<Damage> {
    paths.iter().map(words::path).map(gone).collect()
}

/// Puts into the model what a patch or a repair has come to. What there is to say of it when
/// it is done.
pub fn patched(model: &mut Model, run: &Run, until: Until) -> Option<Said> {
    for outcome in &run.clients {
        settled(model, outcome);
    }
    let changed = |outcome: &&ClientOutcome| matches!(outcome.result, Ok(Done::Patched(_) | Done::Mended(_)));
    let changed: Vec<Slot> = run.clients.iter().filter(changed).map(|outcome| outcome.slot.index()).collect();
    match &run.end {
        End::Done if until == Until::Ready && !model.work.repair => {
            needed_again(model);
            (model.work.patch, model.work.staged) = (Patch::New, true);
            None
        }
        End::Done => {
            let title =
                model.called(&changed) + if model.work.repair { " 파일 복구 완료" } else { " 패치 완료" };
            for client in &mut model.clients {
                (client.update, client.repairs) = (None, false);
            }
            forget_transfer(model);
            // Something else may have been faster.
            (!changed.is_empty()).then(|| Said { title, ..Said::default() })
        }
        End::Paused if model.work.staged => {
            needed_again(model);
            model.work.patch = Patch::New;
            None
        }
        End::Paused => {
            for client in &mut model.clients {
                client.repairs = false;
                client.update = client.update.filter(|update| *update != Update::Done);
            }
            model.work.patch = Patch::Paused;
            None
        }
        // The band says what is to be repaired.
        End::Failed(Reason::Incomplete { .. }) if !model.work.repair && !run.clients.iter().any(is_open) => {
            for client in &mut model.clients {
                client.update = None;
            }
            forget_transfer(model);
            None
        }
        End::Refused(why) | End::Failed(why) => {
            // One that is wrong for something else says nothing of this.
            let own = run.clients.iter().any(|outcome| model.clients[outcome.slot.index()].problem.is_some());
            not_patched(model, (!own).then(|| words::why(why)));
            None
        }
    }
}

/// Whether there is still something to patch for a client.
fn is_open(outcome: &ClientOutcome) -> bool {
    !matches!(outcome.result, Ok(_) | Err(Reason::Incomplete { .. }))
}

/// Lets go of a patch or a repair nobody is left for: the folders it was for are gone, or
/// something else has patched them.
pub fn without_targets(model: &mut Model) {
    let waits = matches!(model.work.patch, Patch::New | Patch::Paused | Patch::Failed);
    if waits && model.targets().is_empty() {
        forget_transfer(model);
    }
}

pub fn forget_transfer(model: &mut Model) {
    let work = &mut model.work;
    (work.patch, work.percent, work.done, work.total) = (Patch::None, 0, 0, None);
    (work.staged, work.repair, work.download_error) = (false, false, None);
}

/// The files of `slots` are gone through.
pub fn check_begins(model: &mut Model, slots: &[Slot]) -> bool {
    if slots.is_empty() || model.check_lock().is_some() {
        return false;
    }
    model.work.result = None;
    checks_first(model, slots);
    true
}

/// The same for a repair that was begun with nothing known of how the files are now.
pub fn checks_first(model: &mut Model, slots: &[Slot]) {
    forget_transfer(model);
    model.work.scan = slots.first().map(|slot| Scan { slot: *slot, percent: 0 });
}

fn damaged(found: &engine::Damage) -> Damage {
    let (load, block) = match found.mend {
        Mend::Alone { bytes } => (bytes, None),
        Mend::Block { block, bytes } => (bytes, Some(block)),
    };
    Damage { path: words::path(&found.path), load: Some(load), block }
}

/// Puts into the model what the check has found, and says what there is to say of it.
pub fn scanned(model: &mut Model, checked: &Checked) -> Option<Said> {
    model.work.scan = None;
    // Of one that was not gone through, all that was known goes on being so.
    let (seen, failed): (Vec<_>, Vec<_>) = checked.clients.iter().partition(|found| found.failed.is_none());
    for found in &seen {
        let client = &mut model.clients[found.slot.index()];
        client.problem = None;
        client.damage = found.damaged.iter().map(damaged).collect();
        // The mark on it is gone as well.
        client.unsure &= !client.damage.is_empty() || found.unread > 0;
    }
    let good = seen.iter().map(|found| found.good).sum();
    let unread = seen.iter().map(|found| found.unread).sum();
    match &checked.end {
        End::Refused(why) | End::Failed(why) => {
            let failed: Vec<Slot> = failed.iter().map(|found| found.slot.index()).collect();
            let who = if failed.is_empty() { "게임".into() } else { model.called(&failed) };
            Some(Said { title: who + " 파일 검사 실패", note: words::why(why).short, failed: true })
        }
        End::Done if model.damaged().is_empty() && unread > 0 => {
            let title = format!("게임 파일 {}개 확인 실패", thousands(unread));
            Some(Said { title, note: words::HELD.into(), failed: true })
        }
        End::Done if model.damaged().is_empty() => {
            let note = format!("{}개 확인", thousands(good));
            Some(Said { title: "게임 파일 이상 없음".into(), note, failed: false })
        }
        _ => None,
    }
}

/// The screen that makes a client is opened, or that gives it another folder. Whether its
/// folder is to be looked at.
pub fn create_opens(model: &mut Model, slot: Slot, changing: bool, path: String) -> bool {
    if model.create_lock(slot).is_some() {
        return false;
    }
    model.rejected = None;
    // One that has failed is shown as it was left.
    if let Some(create) = model.create.as_mut().filter(|create| create.slot == slot && create.stage.failed()) {
        create.away = false;
        return false;
    }
    model.create = Some(Create { slot, changing, path, ..Create::default() });
    true
}

/// The user has picked another folder for the client. Whether it is to be looked at.
pub fn folder_changes(model: &mut Model, path: String) -> bool {
    let busy = model.at_work().is_some();
    let Some(create) = model.create.as_mut().filter(|_| !busy) else { return false };
    (create.path, create.ground, create.stage) = (path, Ground::default(), Stage::Looks);
    true
}

pub fn method_changes(model: &mut Model, copy: bool) {
    let busy = model.at_work().is_some();
    if let Some(create) = model.create.as_mut().filter(|create| !busy && !create.fit().adopt) {
        create.copy = copy;
        if create.stage.failed() {
            create.stage = Stage::Ready;
        }
    }
}

/// The folder on the open screen has been looked at. `fetched` is what was downloaded already
/// for an install that was begun in it.
pub fn ground_is_known(model: &mut Model, dir: String, mut ground: Ground, fetched: u64) {
    let mut known = |before: &Ground| {
        // The user is told that it is gone by their own doing.
        if ground.kind == Kind::Nothing && before.kind == Kind::Removed {
            ground.kind = Kind::Removed;
        }
        ground.clone()
    };
    if let Some(create) = model.create.as_mut().filter(|create| create.stage == Stage::Looks) {
        (create.ground, create.path, create.stage) = (known(&create.ground), dir, Stage::Ready);
    } else if let Some(install) = model.install.as_mut().filter(|install| install.stage == InstallStage::Looks) {
        (install.ground, install.path, install.stage) = (known(&install.ground), dir, InstallStage::Ready);
        install.done = fetched;
    }
}

/// What installing the game takes: over the line, and on the drive. `None` where the server
/// has not said it.
pub fn size_is_known(model: &mut Model, size: Option<(u64, u64)>) {
    if let Some(install) = model.install.as_mut().filter(|install| !install.stage.begun()) {
        install.asks = false;
        (install.total, install.room) = size.unwrap_or((install.total, install.room));
    }
}

/// The screen is left. What was begun on it goes on, and what has failed is said until it is
/// opened again.
pub fn screen_closes(model: &mut Model) {
    model.rejected = None;
    if let Some(create) = &mut model.create {
        if create.stage.runs() || create.stage.failed() {
            create.away = true;
        } else {
            model.create = None;
        }
    }
    match &mut model.install {
        Some(install) if install.stage == InstallStage::Deletes => install.away = true,
        Some(install) if install.stage.begun() => {}
        _ => model.install = None,
    }
}

/// The client on the open screen is made, or the one that is there is taken over.
pub fn create_begins(model: &mut Model) -> bool {
    let Some(create) = model.create.as_mut().filter(|create| !create.stage.runs()) else { return false };
    create.stage = if create.fit().adopt { Stage::Adopts(0) } else { Stage::Makes(0) };
    create.stops = false;
    model.work.result = None;
    true
}

/// It is called off again.
pub fn making_stops(model: &mut Model) {
    if let Some(create) = model.create.as_mut().filter(|create| create.stage.runs()) {
        create.stops = true;
    }
}

pub fn makes(model: &mut Model, progress: &Progress) {
    if let Some(create) = &mut model.create {
        match &mut create.stage {
            Stage::Adopts(own) | Stage::Makes(own) => *own = percent(progress),
            _ => {}
        }
    }
}

/// The folder on the open screen is deleted.
pub fn deletion_begins(model: &mut Model) -> bool {
    if let Some(create) = &mut model.create {
        if create.stage.runs() || !create.ground.removable() {
            return false;
        }
        create.stage = Stage::Deletes;
    } else if let Some(install) = model.install.as_mut().filter(|install| !install.stage.begun()) {
        let removable = matches!(install.ground.kind, Kind::Begun | Kind::BrokenClient);
        if install.stage == InstallStage::Deletes || !removable {
            return false;
        }
        install.stage = InstallStage::Deletes;
    } else {
        return false;
    }
    model.work.result = None;
    true
}

/// What the app knows of a folder from what the engine says of it.
pub fn ground(judged: &Judged, room: Option<&Room>) -> Ground {
    let kind = match &judged.found {
        Found::Nothing => Kind::Nothing,
        Found::Empty => Kind::Empty,
        Found::Client { kind, .. } => Kind::Client { copy: *kind != engine::Kind::Linked },
        Found::Broken { why: Broken::Unfinished, .. } => Kind::Begun,
        Found::Broken { .. } => Kind::BrokenClient,
        Found::Other => Kind::Other,
        Found::Unreadable { .. } => Kind::Unreadable,
        Found::Protected { slot, how } => match how {
            Overlap::Same => Kind::Taken(slot.index()),
            Overlap::Inside => Kind::Inside(slot.index()),
            Overlap::Around => Kind::Around(slot.index()),
        },
    };
    let drive = judged.drive.as_ref();
    let refused = match &judged.refused {
        // That is said of what is there.
        Some(Refusal::OtherClient { .. }) | None => None,
        Some(why) => Some(words::refusal(why).short),
    };
    let denied = drive.is_some_and(|drive| !drive.writable).then(|| "쓰기 권한 없음".to_string());
    Ground {
        kind,
        refused: refused.or(denied),
        usable: drive.is_some_and(|drive| drive.usable),
        links: drive.is_some_and(|drive| drive.links),
        free: drive.map_or(0, |drive| drive.free),
        link: room.map_or(0, |room| room.links),
        copy: room.map_or(0, |room| room.copy),
    }
}

/// Puts into the model what has come of making a client. Whether its folder is to be looked at
/// once more, for the screen that is still open.
pub fn made(model: &mut Model, slot: Slot, done: Result<Owned, Reason>, adopts: bool) -> bool {
    match done {
        Ok(client) => {
            give_folder(model, slot, client.dir.display().to_string());
            model.create = None;
            false
        }
        Err(why) => {
            let Some(create) = &mut model.create else { return false };
            create.stops = false;
            if why == Reason::Stopped {
                if create.away {
                    model.create = None;
                    return false;
                }
                create.stage = Stage::Looks;
                return true;
            }
            create.stage = if adopts { Stage::NotAdopted(words::why(&why)) } else { Stage::NotMade(words::why(&why)) };
            false
        }
    }
}

/// Gives a client a folder. What was known of the one before does not go for this one.
pub fn give_folder(model: &mut Model, slot: Slot, path: String) {
    let client = &mut model.clients[slot];
    let is_first = client.folder.path().is_none();
    let same = client.folder.usable().is_some_and(|own| own.eq_ignore_ascii_case(&path));
    client.folder = Folder::There(path);
    if !same {
        (client.update, client.problem, client.version) = (None, None, None);
        (client.skipped, client.renewed, client.cleaned) = (false, false, false);
        client.damage.clear();
        client.start = model::Start::None;
    }
    if is_first {
        model.give_free_account(slot);
    }
}

/// Puts into the model that a folder is gone, or why it is not. Whether the open screen is to
/// look at the place once more.
pub fn deleted(model: &mut Model, dir: &Path, done: Result<bool, &Reason>) -> bool {
    let path = dir.display().to_string();
    if done.is_ok() {
        for client in &mut model.clients {
            if client.folder.path().is_some_and(|own| own.eq_ignore_ascii_case(&path)) {
                // The account stays where it is: only the folder is gone.
                *client =
                    model::Client { account: client.account, position: client.position, ..model::Client::default() };
            }
        }
        if model.unfinished.as_ref().is_some_and(|own| own.eq_ignore_ascii_case(&path)) {
            model.unfinished = None;
        }
    }
    if let Some(create) = &mut model.create {
        create.changing = model.clients[create.slot].folder.path().is_some();
        create.stage = match done {
            Ok(_) if create.away => {
                model.create = None;
                return false;
            }
            Ok(_) => {
                create.ground.kind = Kind::Removed;
                Stage::Looks
            }
            Err(why) => Stage::NotDeleted(words::why(why)),
        };
    } else if let Some(install) = &mut model.install {
        if install.away {
            model.install = None;
            return false;
        }
        install.stage = match done {
            Ok(_) => {
                install.ground.kind = Kind::Removed;
                InstallStage::Looks
            }
            Err(why) => InstallStage::NotDeleted(words::why(why)),
        };
    }
    done.is_ok()
}

/// A folder the user has picked for the game is looked through.
pub fn taking_begins(model: &mut Model) -> bool {
    model.work.taking = model.game_lock().is_none();
    if model.work.taking {
        model.work.result = None;
    }
    model.work.taking
}

/// What has become of it.
pub fn game_is_taken(model: &mut Model, dir: &Path, done: Result<Owned, Reason>) {
    (model.install, model.work.taking) = (None, false);
    model.rejected = match done {
        Ok(client) => {
            give_folder(model, 0, client.dir.display().to_string());
            None
        }
        Err(why) => Some((dir.display().to_string(), words::why(&why).short)),
    };
}

/// The screen that installs the game is opened, or another folder is picked on it. Whether
/// the folder is to be looked at.
pub fn install_opens(model: &mut Model, path: String) -> bool {
    let goes_on = |install: &Install| install.stage.begun() || install.stage == InstallStage::Deletes;
    if model.install.as_ref().is_some_and(goes_on) || model.making().is_some() {
        return false;
    }
    // What was left of making a client is over: there is no game to make it from.
    (model.create, model.rejected) = (None, None);
    model.install = Some(Install { path, asks: true, ..Install::default() });
    true
}

/// The game is installed, or its install goes on.
pub fn install_begins(model: &mut Model) -> bool {
    let runs = |install: &Install| matches!(install.stage, InstallStage::Runs | InstallStage::Stops);
    let Some(install) = model.install.as_mut().filter(|install| !runs(install)) else { return false };
    if !install.stage.begun() {
        // What the screen said was of all of it, the patches as well.
        (install.done, install.total) = (0, 0);
    }
    (install.stage, install.step, install.again) = (InstallStage::Runs, InstallStep::Begins, false);
    model.unfinished = Some(install.path.clone());
    model.work.result = None;
    true
}

pub fn install_goes_to(model: &mut Model, stage: engine::Stage) {
    let Some(install) = &mut model.install else { return };
    install.step = match stage {
        engine::Stage::Unpack => InstallStep::Files,
        engine::Stage::Download => InstallStep::Downloads,
        engine::Stage::Resume | engine::Stage::Place => InstallStep::Checks,
        engine::Stage::Apply(_) => InstallStep::Applies,
        _ => install.step,
    };
}

pub fn installs(model: &mut Model, progress: &Progress) {
    let Some(install) = &mut model.install else { return };
    // One that goes on begins to count anew, and gets to where it was within a moment.
    install.percent = percent(progress).max(install.percent);
    if progress.total == 0 || !matches!(install.step, InstallStep::Files | InstallStep::Downloads) {
        return;
    }
    (install.done, install.total) = (progress.done, progress.total);
    if install.step == InstallStep::Files {
        (install.files, install.all_files) = (progress.files, progress.of_files);
    }
}

/// The install is given up. What is there stays, and is gone on with when it is begun again.
pub fn install_stops(model: &mut Model) {
    match &mut model.install {
        Some(install) if install.stage == InstallStage::Runs => install.stage = InstallStage::Stops,
        Some(install) if install.stage == InstallStage::Stops => {}
        _ => model.install = None,
    }
}

/// All of the game is in `dir`.
pub fn is_installed(model: &mut Model, dir: &Path) {
    (model.install, model.unfinished) = (None, None);
    give_folder(model, 0, dir.display().to_string());
}

/// Puts into the model what has come of the install. `whole` says that all of the game is in
/// place, if not patched yet.
pub fn installed(model: &mut Model, dir: &Path, end: &End, whole: bool) {
    let Some(install) = &mut model.install else { return };
    match end {
        End::Done => is_installed(model, dir),
        _ if whole && install.stage == InstallStage::Stops => is_installed(model, dir),
        _ if install.stage == InstallStage::Stops => model.install = None,
        End::Paused => install.stage = InstallStage::Paused,
        End::Refused(why) | End::Failed(why) => {
            (install.stage, install.again) = (InstallStage::Failed(words::why(why)), is_of_the_server(why));
        }
    }
}

#[cfg(test)]
mod courses;
#[cfg(test)]
mod tests;
