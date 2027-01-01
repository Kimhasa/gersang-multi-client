//! Bringing clients to the newest version, all of them in one go.

use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gmc_game::{LAUNCHER, Version};

use crate::apply::{Failed, Site};
use crate::basis::{Bases, Basis};
use crate::catalog::Catalog;
use crate::check::ClientCheck;
use crate::client::{Client, Kind, Slot};
use crate::disk;
use crate::folder::{self, Form, Sight, leans_on, version_in};
use crate::hands::Hands;
use crate::host::{Event, Host, Stage};
use crate::look::why_unpatchable;
use crate::make::set_link;
use crate::meter::Meter;
use crate::mixed;
use crate::needs::{FromMain, Goal, Planner, Task, differing_from_main};
use crate::ours::{Lock, Ours};
use crate::plan::{Plan, Planned, Purpose};
use crate::pool;
use crate::reason::{InUse, Reason};
use crate::record::REMEMBERED;
use crate::repair::{Blocks, Cure, Sick, make_way};
use crate::run::{ClientOutcome, Done, End, FolderState, Job, Note, Run, Until};
use crate::settle::{self, Settled, has_followed, main_dir, settle_held};
use crate::space::{self, Want};
use crate::stock::{Donor, Halt, NotCopied, Shelf, Stock, copy, not_written};
use crate::usage::{Usage, Watch};

#[cfg(test)]
mod tests;

/// How often everything is planned anew because the server or a folder has changed since. A
/// patch that is put up in the middle of a download is met once.
const REPLANS: u32 = 3;

/// Where the files come from that a linked client is fitted with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// From the server, and where that is not possible from the main client.
    Server,
    /// From the main client: also those of its programs that no patch brought.
    Main,
}

/// Brings the clients in `targets` to the newest version. Linked clients take part whenever
/// the main one does: their data changes with it.
///
/// All of them take part in one download. Then the main client and the copies are changed at the
/// same time, and after them the linked ones, which follow the main one. A client that fails is
/// put back and does not keep the others from being patched, but for the linked ones when it is
/// the main client.
///
/// Going on after a pause, after the app was closed or after some of the clients failed is
/// the same call again: what lies ready is used, and clients that are done are left alone.
pub fn patch(job: &Job, targets: &[Slot], until: Until, host: &dyn Host) -> Run {
    let hands = Hands::new(host);
    let meter = Meter::new(host);
    let stop = || host.stop();
    let mut slots = targets.to_vec();
    if let (true, Some(main)) = (targets.contains(&Slot::Main), main_dir(job.clients)) {
        slots.extend(job.clients.iter().filter(|client| leans_on(&client.dir, &main)).map(|client| client.slot));
    }
    let mut work = Patching::new(job, slots, until, Work::Patch, &hands, &meter, &stop);
    work.go();
    work.end()
}

/// Brings the own files of a linked client to where the main client is, after that one was
/// patched by the official launcher or changed in another way. Needs the main client to be
/// off where files are taken from it.
pub fn fit(job: &Job, slot: Slot, from: Origin, host: &dyn Host) -> Run {
    fit_with(job, slot, from, false, &Hands::new(host), &Meter::new(host))
}

/// [`fit`], as part of a larger piece of work. With `fill`, files of its own that the client
/// lacks are taken from the main one too, whatever they are: they are settings most often,
/// and are otherwise the client's own matter.
pub fn fit_with(job: &Job, slot: Slot, from: Origin, fill: bool, hands: &Hands, meter: &Meter) -> Run {
    let stop = || hands.host.stop();
    let main = main_dir(job.clients);
    let is_linked =
        |client: &Client| slot != Slot::Main && main.as_ref().is_some_and(|main| leans_on(&client.dir, main));
    if !job.clients.iter().any(|client| client.slot == slot && is_linked(client)) {
        return Run::refused(Reason::Internal("only a linked client can be fitted".to_owned()));
    }
    let mut work = Patching::new(job, vec![slot], Until::Applied, Work::Fit { from, fill }, hands, meter, &stop);
    work.go();
    work.end()
}

/// What the clients are changed for.
#[derive(Debug, Clone, Copy)]
pub enum Work<'a> {
    /// They are brought to the newest version.
    Patch,
    /// They are linked, and follow the main client: see [`fit_with`].
    Fit { from: Origin, fill: bool },
    /// Files of the version they are of are put in place anew.
    Mend { found: &'a [ClientCheck], blocks: Blocks },
}

/// A client that takes part, and how far it is.
struct Member<'a> {
    client: &'a Client,
    site: Site<'a>,
    _lock: Lock<'a>,
    form: Option<Form>,
    task: Option<Task>,
    outcome: Option<Result<Done, Reason>>,
    state: FolderState,
    notes: Vec<Note>,
    /// The main client where only linked ones are to be patched: it is read and not changed.
    is_base: bool,
    /// Whether it is a folder as [`crate::mixed`] tells of.
    is_mixed: bool,
    /// What its files should be, and whether they all are once its task is done. Only where
    /// it is mended.
    basis: Option<Arc<Basis>>,
    is_partial: bool,
}

impl Member<'_> {
    fn is_open(&self) -> bool {
        !self.is_base && self.outcome.is_none()
    }

    fn is_linked(&self) -> bool {
        self.form.as_ref().is_some_and(|form| form.kind == Kind::Linked)
    }
}

/// What changing a client came to.
struct Changed {
    result: Result<Done, Reason>,
    /// What the folder is like after that, where anything was done to it.
    state: FolderState,
    notes: Vec<Note>,
}

impl From<Reason> for Changed {
    fn from(reason: Reason) -> Changed {
        Changed { result: Err(reason), state: FolderState::Unchanged, notes: Vec::new() }
    }
}

pub struct Patching<'a> {
    job: &'a Job<'a>,
    until: Until,
    work: Work<'a>,
    hands: &'a Hands<'a>,
    meter: &'a Meter<'a>,
    stop: &'a (dyn Fn() -> bool + Sync),
    main: Option<PathBuf>,
    members: Vec<Member<'a>>,
    /// The clients that did not even get to take part.
    out: Vec<ClientOutcome>,
    target: Option<Version>,
    begun: bool,
}

impl<'a> Patching<'a> {
    pub fn new(
        job: &'a Job<'a>,
        mut slots: Vec<Slot>,
        until: Until,
        work: Work<'a>,
        hands: &'a Hands<'a>,
        meter: &'a Meter<'a>,
        stop: &'a (dyn Fn() -> bool + Sync),
    ) -> Patching<'a> {
        slots.sort_unstable();
        slots.dedup();
        let main = main_dir(job.clients);
        let mut work = Patching {
            job,
            until,
            work,
            hands,
            meter,
            stop,
            main,
            members: Vec::new(),
            out: Vec::new(),
            target: None,
            begun: false,
        };
        work.gather(&slots);
        work
    }

    /// Locks and settles the clients that take part, the main one first.
    fn gather(&mut self, slots: &[Slot]) {
        self.meter.stage(Stage::Settle, 0, 0, 0.01);
        let leans = |slot: &Slot| {
            let client = self.job.clients.iter().find(|client| client.slot == *slot);
            client.zip(self.main.as_ref()).is_some_and(|(client, main)| leans_on(&client.dir, main))
        };
        let is_base = !self.is_mending() && !slots.contains(&Slot::Main) && slots.iter().any(leans);
        for slot in is_base.then_some(Slot::Main).iter().chain(slots) {
            match self.join(*slot) {
                Ok(mut member) => {
                    member.is_base = is_base && *slot == Slot::Main;
                    self.members.push(member);
                }
                Err(_) if is_base && *slot == Slot::Main => {}
                Err(reason) => self.leave_out(*slot, reason),
            }
        }
    }

    fn is_mending(&self) -> bool {
        matches!(self.work, Work::Mend { .. })
    }

    fn join(&self, slot: Slot) -> Result<Member<'a>, Reason> {
        let client = settle::find(self.job.clients, slot)?;
        let lock = Ours::of(&client.dir).lock(slot, self.hands)?;
        let site = Site::new(&client.dir, self.hands).map_err(|e| Reason::disk("looking at the folder", &e))?;
        let settled = match settle_held(self.job.clients, client, self.job.records, self.hands) {
            // Mending is the way out of this.
            Err(Reason::ChangedOutside) if self.is_mending() => None,
            settled => Some(settled?),
        };
        let state = match &settled {
            // What is missing in it would be missing in the next version too.
            Some(Settled::Finished { lost, .. }) if !lost.is_empty() && !self.is_mending() => {
                return Err(Reason::Incomplete { paths: lost.clone() });
            }
            Some(Settled::Finished { .. }) => FolderState::Changed,
            Some(Settled::Restored { .. }) => FolderState::Restored,
            Some(Settled::Clean | Settled::Prepared(_)) | None => FolderState::Unchanged,
        };
        Ok(Member {
            client,
            site,
            _lock: lock,
            form: None,
            task: None,
            outcome: None,
            state,
            notes: Vec::new(),
            is_base: false,
            is_mixed: settled.is_none(),
            basis: None,
            is_partial: false,
        })
    }

    fn leave_out(&mut self, slot: Slot, reason: Reason) {
        let outcome = ClientOutcome { slot, result: Err(reason), folder: FolderState::Unchanged, notes: Vec::new() };
        self.hands.host.event(Event::Client(outcome.clone()));
        self.out.push(outcome);
    }

    /// What became of a client is settled.
    fn settled(&mut self, at: usize, result: Result<Done, Reason>) {
        let member = &mut self.members[at];
        if !member.is_open() {
            return;
        }
        member.task = None;
        member.outcome = Some(result.clone());
        let outcome =
            ClientOutcome { slot: member.client.slot, result, folder: member.state, notes: member.notes.clone() };
        self.hands.host.event(Event::Client(outcome));
    }

    fn fail_all(&mut self, reason: &Reason) {
        for at in 0..self.members.len() {
            self.settled(at, Err(reason.clone()));
        }
    }

    /// A linked client never goes past the main one.
    fn follow_main(&mut self) {
        if self.is_mending() {
            // None of them goes anywhere.
            return;
        }
        let is_main_out = self.out.iter().any(|outcome| outcome.slot == Slot::Main)
            || self.members.iter().any(|member| {
                member.client.slot == Slot::Main
                    && matches!(&member.outcome, Some(Err(reason)) if *reason != Reason::Stopped)
            });
        if is_main_out {
            for at in 0..self.members.len() {
                if self.members[at].is_linked() {
                    self.settled(at, Err(Reason::MainFirst));
                }
            }
        }
    }

    pub fn go(&mut self) {
        for _ in 0..=REPLANS {
            if !self.members.iter().any(Member::is_open) {
                return;
            }
            match self.round() {
                Ok(()) => return,
                Err(Halt::Changed) => {}
                Err(Halt::Failed(reason)) => return self.fail_all(&reason),
            }
        }
        // Something is changed all the time. It cannot be told what would be put together.
        self.fail_all(&Reason::NotReady);
    }

    /// Plans everything that is not done yet and carries it out.
    fn round(&mut self) -> Result<(), Halt> {
        self.meter.stage(Stage::Plan, 0, 0, 0.02);
        let host = self.hands.host;
        let mut catalog = match self.work {
            Work::Fit { from: Origin::Main, .. } => None,
            Work::Fit { from: Origin::Server, .. } => match Catalog::open(self.job.server, host, true) {
                Ok(catalog) => Some(catalog),
                Err(Reason::Stopped) => return Err(Reason::Stopped.into()),
                Err(_) => None,
            },
            Work::Patch | Work::Mend { .. } => Some(Catalog::open(self.job.server, host, true)?),
        };
        let mut bases = if self.is_mending() { Some(Bases::ask(self.job.server, self.stop)?) } else { None };
        self.plan(catalog.as_mut(), bases.as_mut());
        self.follow_main();
        self.precheck();
        self.follow_main();
        self.lay_ready(catalog.as_ref(), bases.as_ref())?;
        self.follow_main();
        if self.until == Until::Ready {
            for at in 0..self.members.len() {
                if let Some(target) = self.members[at].task.as_ref().map(|task| task.plan.target) {
                    self.settled(at, Ok(Done::Ready(target)));
                }
            }
            return Ok(());
        }
        if let Some(catalog) = &catalog {
            // The last moment at which it costs nothing to find out that it is another patch.
            let mut versions: Vec<Version> =
                self.plans().flat_map(|plan| &plan.sources).map(|source| source.version).collect();
            versions.sort_unstable();
            versions.dedup();
            if !catalog.changed(&versions, self.stop)?.is_empty() {
                return Err(Halt::Changed);
            }
        }
        self.apply(catalog.as_mut())
    }

    fn plans(&self) -> impl Iterator<Item = &Plan> {
        self.members.iter().filter_map(|member| member.task.as_ref()).map(|task| &task.plan)
    }

    fn plan(&mut self, mut catalog: Option<&mut Catalog>, mut bases: Option<&mut Bases>) {
        let main_dir = self.main.clone();
        let planner = Planner { records: self.job.records, main: main_dir.as_deref(), stop: self.stop };
        // What the linked clients are to follow.
        let mut main_version = None;
        for at in 0..self.members.len() {
            let member = &self.members[at];
            let (client, is_main) = (member.client, member.client.slot == Slot::Main);
            let main = main_dir.as_deref().filter(|_| !is_main);
            let form = match folder::see(&client.dir, is_main, main) {
                Ok(Sight::Client(form)) => form,
                Ok(_) => {
                    let missing = gmc_game::missing_in(&client.dir).unwrap_or(gmc_game::LAUNCHER);
                    self.settled(at, Err(Reason::NotAClient { missing }));
                    continue;
                }
                Err(e) => {
                    self.settled(at, Err(Reason::disk("reading the folder", &e)));
                    continue;
                }
            };
            if !member.is_open() {
                main_version = main_version.or(form.version.filter(|_| is_main && form.broken.is_none()));
                self.members[at].form = Some(form);
                continue;
            }
            if let (Some(catalog), Some(bases)) = (&mut catalog, &mut bases) {
                let cure = self.cure(at, &form, catalog, bases, main);
                self.members[at].form = Some(form);
                self.take_up(at, cure);
                continue;
            }
            let goal = match (&mut catalog, form.kind, self.work) {
                (Some(catalog), ..) => planner.plan(catalog, client, &form, main_version),
                (None, Kind::Linked, Work::Fit { fill, .. }) => {
                    fit_from_main(&form, &self.members[at].site, main_version, fill)
                }
                _ => Err(Reason::Internal("only a linked client can be fitted".to_owned())),
            };
            let latest = catalog.as_ref().map(|catalog| catalog.latest);
            let is_fitting = matches!(self.work, Work::Fit { .. });
            let member = &mut self.members[at];
            if is_main && let Ok(goal) = &goal {
                main_version = Some(match goal {
                    Goal::UpToDate(version) => *version,
                    Goal::Do(task) => task.plan.target,
                });
            }
            let is_behind = form.kind == Kind::Linked && main_version < latest && !is_fitting;
            member.form = Some(form);
            match goal {
                Ok(Goal::UpToDate(_)) if is_behind => self.settled(at, Err(Reason::MainFirst)),
                Ok(Goal::UpToDate(version)) => self.settled(at, Ok(Done::UpToDate(version))),
                Ok(Goal::Do(mut task)) => {
                    member.notes = std::mem::take(&mut task.notes);
                    member.task = Some(task);
                }
                Err(reason) => self.settled(at, Err(reason)),
            }
        }
        let target = catalog.filter(|_| !self.is_mending()).map(|catalog| catalog.latest).or(main_version);
        if let Some(target) = target.filter(|target| self.target != Some(*target)) {
            self.target = Some(target);
            self.hands.host.event(Event::Target(target));
        }
    }

    /// Works out what mending a client comes to.
    fn cure(
        &self,
        at: usize,
        form: &Form,
        catalog: &mut Catalog,
        bases: &mut Bases,
        main: Option<&Path>,
    ) -> Result<(Cure, Arc<Basis>), Reason> {
        let (member, Work::Mend { found, blocks }) = (&self.members[at], self.work) else {
            return Err(Reason::Internal("nothing was to be mended".to_owned()));
        };
        let slot = member.client.slot;
        let found = found.iter().find(|found| found.slot == slot).ok_or(Reason::ChangedOutside)?;
        let sick = Sick { form, site: &member.site, is_mixed: member.is_mixed, found };
        let basis = bases.of(catalog, sick.version()?, self.stop)?;
        Ok((sick.cure(blocks, &basis, catalog, main, self.stop)?, basis))
    }

    fn take_up(&mut self, at: usize, cure: Result<(Cure, Arc<Basis>), Reason>) {
        let (Cure { goal, is_partial }, basis) = match cure {
            Ok(cure) => cure,
            Err(reason) => return self.settled(at, Err(reason)),
        };
        let member = &mut self.members[at];
        (member.basis, member.is_partial) = (Some(basis), is_partial);
        match goal {
            Goal::Do(task) => member.task = Some(task),
            // Whoever has damaged the files has put them right again.
            Goal::UpToDate(_) => {
                let made = self.make_way(at, None).and_then(|()| self.is_whole_again(at));
                self.settled(at, made.map(|()| Done::Mended(0)));
            }
        }
    }

    /// Clears away what a cut off patch has left in a folder that is to be mended.
    fn make_way(&self, at: usize, plan: Option<&Plan>) -> Result<(), Reason> {
        let member = &self.members[at];
        match &member.basis {
            Some(basis) if member.is_mixed => make_way(&member.site, plan, basis),
            _ => Ok(()),
        }
    }

    /// All files of a folder that was mended are what they should be.
    fn is_whole_again(&self, at: usize) -> Result<(), Reason> {
        let member = &self.members[at];
        if member.is_mixed && !member.is_partial { mixed::unmark(&member.site.ours, self.hands) } else { Ok(()) }
    }

    /// Finds out what would keep each client from being changed, before anything is fetched
    /// for it.
    fn precheck(&mut self) {
        let usage = (self.until == Until::Applied).then(|| Usage::read(self.job.clients, self.hands.host));
        for at in 0..self.members.len() {
            let member = &self.members[at];
            let Some(task) = &member.task else { continue };
            let check = || {
                if let Some(used) = usage.as_ref().and_then(|usage| usage.of(member.client.slot)) {
                    return Err(Reason::InUse(used));
                }
                if let Some(reason) = why_unpatchable(&member.client.dir) {
                    return Err(reason);
                }
                self.make_way(at, Some(&task.plan))?;
                member.site.check_clear()?;
                member.site.find_moves(&task.plan).map(drop)
            };
            if let Err(reason) = check() {
                self.settled(at, Err(reason));
            }
        }
    }

    /// Lays all the files ready that come from the server.
    fn lay_ready(&mut self, catalog: Option<&Catalog>, bases: Option<&Bases>) -> Result<(), Halt> {
        let Some(catalog) = catalog else { return Ok(()) };
        let (mut shelves, mut owners) = (Vec::new(), Vec::new());
        for at in 0..self.members.len() {
            let member = &self.members[at];
            let Some(task) = &member.task else { continue };
            self.begun = true;
            match Shelf::open(member.client.slot, &member.client.dir, task.plan.clone(), self.hands) {
                Ok(shelf) => {
                    shelves.push(shelf);
                    owners.push(at);
                }
                Err(reason) => self.settled(at, Err(reason)),
            }
        }
        let watch = Watch::new(self.job.clients, self.hands.host);
        let is_off = |slot| watch.is_off(slot);
        let mut stock = Stock {
            catalog,
            hands: self.hands,
            stop: self.stop,
            meter: self.meter,
            donors: Vec::new(),
            is_off: &is_off,
            install: match self.work {
                Work::Mend { blocks: Blocks::Fetch, .. } => bases.and_then(|bases| bases.install.as_ref()),
                _ => None,
            },
        };
        stock.verify(&mut shelves)?;
        let wants: Vec<Want> =
            shelves.iter().map(|shelf| Want { dir: shelf.dir.clone(), sizes: shelf.sizes() }).collect();
        for (shelf, found) in shelves.iter_mut().zip(space::check(&wants, self.hands.host)) {
            shelf.failed = shelf.failed.take().or(found.err());
        }
        // Without the main client, there is no use in fetching anything for those that
        // follow it.
        let is_main_out =
            !self.is_mending() && shelves.iter().any(|shelf| shelf.slot == Slot::Main && shelf.failed.is_some());
        for (shelf, owner) in shelves.iter_mut().zip(&owners) {
            if is_main_out && self.members[*owner].is_linked() {
                shelf.failed.get_or_insert(Reason::MainFirst);
            }
        }
        // Held as long as files are taken from them.
        let locks;
        if shelves.iter().any(|shelf| shelf.failed.is_none() && !shelf.has_all()) {
            (stock.donors, locks) = self.donors((!self.is_mending()).then_some(catalog.latest));
        } else {
            locks = Vec::new();
        }
        let filled = stock.fill(&mut shelves);
        drop(locks);
        for (shelf, owner) in shelves.into_iter().zip(owners) {
            if let Some(reason) = shelf.failed {
                self.settled(owner, Err(reason));
            }
        }
        filled
    }

    /// The clients that may have files that others need: those that are of the version `latest`
    /// already, or any where none is said. Those that do not take part are locked like those
    /// that do.
    fn donors(&self, latest: Option<Version>) -> (Vec<Donor>, Vec<Lock<'a>>) {
        let (mut donors, mut locks) = (Vec::new(), Vec::new());
        for client in self.job.clients {
            let is_member = self.members.iter().any(|member| member.client.slot == client.slot);
            let Ok(Some(version)) = version_in(&client.dir) else { continue };
            if latest.is_some_and(|latest| latest != version) {
                continue;
            }
            if !is_member {
                let Ok(lock) = Ours::of(&client.dir).lock(client.slot, self.hands) else { continue };
                locks.push(lock);
            }
            donors.push(Donor { slot: client.slot, dir: client.dir.clone(), version });
        }
        (donors, locks)
    }

    /// Changes the clients. The main one and the copies have nothing to do with each other, and
    /// are changed at the same time. The linked ones follow the main one, one after the other.
    fn apply(&mut self, mut catalog: Option<&mut Catalog>) -> Result<(), Halt> {
        let (linked, whole): (Vec<usize>, Vec<usize>) = (0..self.members.len())
            .filter(|at| self.members[*at].task.is_some())
            .partition(|at| self.members[*at].is_linked());
        let mut left = linked.len() + whole.len();
        let mut outcome = Ok(());
        for turn in [whole].into_iter().chain(linked.into_iter().map(|at| vec![at])) {
            if (self.stop)() {
                return Err(Reason::Stopped.into());
            }
            // The main client may have failed a moment ago.
            self.follow_main();
            let share = turn.len() as f64 / left.max(1) as f64;
            left -= turn.len();
            let mut ready = Vec::new();
            for at in turn {
                let member = &self.members[at];
                let Some(task) = &member.task else { continue };
                // Someone else may have patched it while files were fetched for it.
                match member.site.is_still_at(task.plan.start) {
                    Ok(true) => ready.push(at),
                    Ok(false) => outcome = Err(Halt::Changed),
                    Err(reason) => self.settled(at, Err(reason)),
                }
            }
            self.change(&ready, share, catalog.as_deref_mut());
        }
        outcome
    }

    /// Changes the clients `turn`, all at the same time.
    fn change(&mut self, turn: &[usize], share: f64, catalog: Option<&mut Catalog>) {
        let plans: Vec<&Plan> =
            turn.iter().filter_map(|at| self.members[*at].task.as_ref()).map(|task| &task.plan).collect();
        let files = plans.iter().map(|plan| plan.files.len() as u32).sum();
        let mut slots = turn.iter().map(|at| self.members[*at].client.slot);
        let Some(first) = slots.next() else { return };
        self.meter.stage(Stage::Apply(first), 0, files, share);
        slots.for_each(|slot| self.hands.host.event(Event::Stage(Stage::Apply(slot))));
        let changed = match turn {
            [at] if self.members[*at].is_linked() && !self.is_mending() => vec![self.apply_linked(*at, catalog)],
            _ => {
                let of = |(at, plan): &(usize, &Plan)| Ok::<_, Infallible>(self.apply_whole(*at, plan));
                let each: Vec<(usize, &Plan)> = turn.iter().copied().zip(plans).collect();
                let Ok(changed) = pool::map(&each, each.len(), of);
                changed
            }
        };
        for (at, changed) in turn.iter().zip(changed) {
            let member = &mut self.members[*at];
            member.notes.extend(changed.notes);
            if changed.state != FolderState::Unchanged {
                member.state = changed.state;
            }
            self.settled(*at, changed.result);
        }
    }

    fn in_use(&self, slot: Slot) -> Result<(), Reason> {
        Usage::read(self.job.clients, self.hands.host).of(slot).map_or(Ok(()), |used| Err(Reason::InUse(used)))
    }

    /// Has nobody start the clients that read the files of the main one while these are changed.
    /// One that cannot be held is started already, and is asked about right after this.
    fn hold_followers(&self) -> Vec<File> {
        let Some(main) = &self.main else { return Vec::new() };
        let others = self.job.clients.iter().filter(|client| client.slot != Slot::Main && leans_on(&client.dir, main));
        others.filter_map(|client| disk::hold(&client.dir.join(LAUNCHER)).ok()).collect()
    }

    /// Changes the main client or a copy.
    fn apply_whole(&self, at: usize, plan: &Plan) -> Changed {
        let (clients, slot) = (self.job.clients, self.members[at].client.slot);
        let _held = if slot == Slot::Main { self.hold_followers() } else { Vec::new() };
        if let Err(reason) = self.in_use(slot) {
            return reason.into();
        }
        if slot == Slot::Main
            && let Err(reason) = settle::mark(clients, plan.id(), self.hands)
        {
            settle::unmark(clients, plan.id(), self.hands);
            return reason.into();
        }
        let mut changed = self.put_in_place(at, plan);
        // If it could not be put back, the linked clients stay marked: what they read is
        // neither the old nor the new version.
        if slot == Slot::Main && matches!(changed.state, FolderState::Unchanged | FolderState::Restored) {
            settle::unmark(clients, plan.id(), self.hands);
        }
        if self.is_mending() && changed.result.is_ok() {
            changed.result = self.is_whole_again(at).and(changed.result);
        }
        changed
    }

    /// Changes a linked client. The main one is done by now.
    fn apply_linked(&self, at: usize, catalog: Option<&mut Catalog>) -> Changed {
        let mut notes = Vec::new();
        let mut changed = self.follow(at, catalog, &mut notes).unwrap_or_else(Changed::from);
        notes.append(&mut changed.notes);
        Changed { notes, ..changed }
    }

    fn follow(&self, at: usize, catalog: Option<&mut Catalog>, notes: &mut Vec<Note>) -> Result<Changed, Reason> {
        let Some(main) = self.main.clone() else { return Err(Reason::MainFirst) };
        let member = &self.members[at];
        let (client, slot) = (member.client, member.client.slot);
        let task = member.task.clone().ok_or(Reason::MainFirst)?;
        let usage = Usage::read(self.job.clients, self.hands.host);
        if let Some(used) = usage.of(slot) {
            return Err(Reason::InUse(used));
        }
        // F09 to F11: as long as the official launcher is open, the version of the main
        // client is not settled.
        if usage.main_may_change() {
            return Err(Reason::InUse(InUse { clients: vec![Slot::Main], ..InUse::default() }));
        }
        let mut plan = task.plan;
        if version_in(&main)? != Some(plan.target) {
            return Err(Reason::MainFirst);
        }
        let form = match folder::see(&client.dir, false, Some(&main)) {
            Ok(Sight::Client(form)) => form,
            _ => return Err(Reason::NotAClient { missing: gmc_game::LAUNCHER }),
        };
        if let Some(broken) = form.broken {
            return Err(Reason::Broken(broken));
        }
        form.lacking.iter().try_for_each(|folder| set_link(&client.dir, &main, folder, self.hands))?;
        if task.from_main != FromMain::Nothing {
            if !usage.is_off(Slot::Main) {
                return Err(Reason::MainMustBeOff);
            }
            let files = differing_from_main(&client.dir, &main, task.from_main, self.stop)?;
            if !self.are_compared(&files, plan.target, catalog) {
                notes.push(Note::NotCompared);
            }
            plan = self.take_from_main(at, plan, files, &main)?;
        }
        if plan.all().next().is_some() {
            return Ok(self.put_in_place(at, &plan));
        }
        has_followed(client, &main, &plan, self.hands);
        // There was nothing to put in place, and the plan still waits for it.
        member.site.tidy(None, &[]);
        Ok(Changed { result: Ok(Done::UpToDate(plan.target)), state: FolderState::Unchanged, notes: Vec::new() })
    }

    /// Whether the server has the same files for this version. It says so only of those that
    /// came with the last patches.
    fn are_compared(&self, files: &[Planned], target: Version, catalog: Option<&mut Catalog>) -> bool {
        let Some(catalog) = catalog else { return false };
        let Ok(mut versions) = catalog.recent(target, REMEMBERED, self.stop) else { return false };
        versions.reverse();
        if catalog.load(&versions, self.stop).is_err() {
            return false;
        }
        let known: HashMap<String, (u64, u32)> =
            catalog.newest(&versions).iter().map(|file| (file.path.key(), (file.size, file.crc))).collect();
        files.iter().all(|file| known.get(&file.path.key()) == Some(&(file.size, file.crc)))
    }

    /// Copies files of the main client to where those wait that are put in place, and adds
    /// them to the plan.
    fn take_from_main(&self, at: usize, plan: Plan, files: Vec<Planned>, main: &Path) -> Result<Plan, Reason> {
        let member = &self.members[at];
        let replaced: HashSet<String> = files.iter().map(|file| file.path.key()).collect();
        let is_left = |file: &&Planned| !replaced.contains(&file.path.key());
        let mut all: Vec<Planned> = plan.files.iter().filter(is_left).cloned().collect();
        all.extend(files.iter().cloned());
        let mut whole = Plan::new(Purpose::Fit, plan.root, plan.start, plan.target, all);
        whole.sources = plan.sources;
        Shelf::open(member.client.slot, &member.client.dir, whole.clone(), self.hands)?;

        let want = Want { dir: member.client.dir.clone(), sizes: files.iter().map(|file| file.size).collect() };
        space::check(&[want], self.hands.host).remove(0)?;
        let watch = Watch::new(self.job.clients, self.hands.host);
        let new = Ours::of(&member.client.dir).fresh();
        for file in &files {
            // F18: it may be started at any moment.
            if !watch.is_off(Slot::Main) {
                return Err(Reason::MainMustBeOff);
            }
            let to = new.join(file.name());
            if crate::apply::holds(&to, file.size, file.crc).unwrap_or(false) {
                continue;
            }
            let removed = self.hands.remove_file(&to);
            removed.map_err(|e| space::reason_of(&member.client.dir, "writing a new file", &e))?;
            match copy(&file.path.under(main), &to, file, self.hands, self.stop, self.meter) {
                Ok(true) => {}
                Ok(false) | Err(NotCopied::From(_)) => {
                    return Err(Reason::Disk { code: 0, what: format!("{} of the main client changed", file.path) });
                }
                Err(NotCopied::To(e)) => return Err(not_written(&member.client.dir, file, &e)),
                Err(NotCopied::Stopped) => return Err(Reason::Stopped),
            }
        }
        Ok(whole)
    }

    /// Puts the files of a plan in place, and writes down that it was done.
    fn put_in_place(&self, at: usize, plan: &Plan) -> Changed {
        let member = &self.members[at];
        let lost = match member.site.apply(plan, &|| self.in_use(member.client.slot)) {
            Ok(lost) => lost,
            Err(Failed { reason, state, lost }) => {
                return Changed { result: Err(reason), state, notes: lost.into_iter().map(Note::Gone).collect() };
            }
        };
        self.meter.add(0, plan.files.len() as u32);
        settle::carried_out(self.job.clients, member.client, self.job.records, plan, &lost, self.hands);
        let tidied = member.site.tidy(Some(plan), &lost);
        let mut notes: Vec<Note> = tidied.kept.into_iter().map(Note::Kept).collect();
        if !tidied.is_done {
            notes.push(Note::NotTidied);
        }
        let result = match plan.purpose {
            _ if !lost.is_empty() => Err(Reason::Incomplete { paths: lost }),
            Purpose::Mend => Ok(Done::Mended(plan.files.len() as u32)),
            Purpose::Patch | Purpose::Fit => Ok(Done::Patched(plan.target)),
        };
        Changed { result, state: FolderState::Changed, notes }
    }

    pub fn end(self) -> Run {
        let mut clients = self.out;
        for member in self.members {
            if let Some(result) = member.outcome {
                clients.push(ClientOutcome {
                    slot: member.client.slot,
                    result,
                    folder: member.state,
                    notes: member.notes,
                });
            }
        }
        clients.sort_by_key(|outcome| outcome.slot);
        let first = clients.iter().find_map(|outcome| outcome.result.as_ref().err()).cloned();
        let is_paused = clients.iter().any(|outcome| outcome.result == Err(Reason::Stopped));
        let is_any_done = clients.iter().any(|outcome| outcome.result.is_ok());
        let end = match first {
            None => End::Done,
            Some(_) if is_paused => End::Paused,
            Some(reason) if !self.begun && !is_any_done => End::Refused(reason),
            Some(reason) => End::Failed(reason),
        };
        if end == End::Done {
            self.meter.end();
        }
        Run { end, target: self.target, clients }
    }
}

/// What a linked client needs where the server is not asked.
fn fit_from_main(form: &Form, site: &Site, main: Option<Version>, fill: bool) -> Result<Goal, Reason> {
    if let Some(broken) = &form.broken {
        return Err(Reason::Broken(broken.clone()));
    }
    let target = main.ok_or(Reason::MainFirst)?;
    let plan = Plan::new(Purpose::Fit, site.id, form.version, target, Vec::new());
    let from_main = if fill { FromMain::All } else { FromMain::Programs };
    Ok(Goal::Do(Task { plan, from_main, is_renewal: false, notes: Vec::new() }))
}

/// What there is to patch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Survey {
    pub latest: Version,
    /// What has to be fetched for all the clients together: files several of them need count
    /// once, and files that lie ready do not count.
    pub download: u64,
    pub files: u32,
    pub clients: Vec<Need>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Need {
    pub slot: Slot,
    pub version: Option<Version>,
    pub what: What,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    Nothing,
    /// There is a patch for it. `download` is what has to be fetched for it alone; 0 where
    /// everything lies ready.
    Patch {
        target: Version,
        download: u64,
    },
    /// It is linked, and only its own files have to follow the main client.
    Fit {
        target: Version,
        download: u64,
    },
    /// It is up to date, but the server has replaced files of its last patch since.
    Renewed {
        target: Version,
        download: u64,
    },
    /// The engine cannot patch it.
    Refused(Reason),
}

/// Finds out what there is to patch. Asks the server, reads the folders, changes nothing.
///
/// Fails with [`Reason::NotReady`] while a patch is being put up on the server.
pub fn survey(job: &Job, host: &dyn Host) -> Result<Survey, Reason> {
    let stop = &|| host.stop();
    let mut catalog = Catalog::open(job.server, host, false)?;
    let main_dir = main_dir(job.clients);
    let planner = Planner { records: job.records, main: main_dir.as_deref(), stop };
    let mut clients: Vec<&Client> = job.clients.iter().collect();
    clients.sort_by_key(|client| client.slot);

    let (mut needs, mut plans) = (Vec::new(), Vec::new());
    let (mut main_now, mut main_then) = (None, None);
    for client in clients {
        let is_main = client.slot == Slot::Main;
        let refused = |reason| Need { slot: client.slot, version: None, what: What::Refused(reason) };
        if let Err(reason) = settle::find(job.clients, client.slot) {
            needs.push(refused(reason));
            continue;
        }
        let form = match folder::see(&client.dir, is_main, main_dir.as_deref().filter(|_| !is_main)) {
            Ok(Sight::Client(form)) => form,
            Ok(_) => {
                let missing = gmc_game::missing_in(&client.dir).unwrap_or(gmc_game::LAUNCHER);
                needs.push(refused(Reason::NotAClient { missing }));
                continue;
            }
            Err(e) => {
                needs.push(refused(Reason::disk("reading the folder", &e)));
                continue;
            }
        };
        if is_main && form.broken.is_none() {
            main_now = form.version;
        }
        let goal = planner.plan(&mut catalog, client, &form, main_then.or(main_now));
        let what = match goal {
            Err(Reason::Stopped) => return Err(Reason::Stopped),
            Err(reason) => What::Refused(reason),
            Ok(Goal::UpToDate(version)) => {
                main_then = if is_main { Some(version) } else { main_then };
                What::Nothing
            }
            Ok(Goal::Do(task)) => {
                let target = task.plan.target;
                main_then = if is_main { Some(target) } else { main_then };
                let shelf = Waiting::read(&client.dir, task.plan);
                let download = shelf.missing().map(|file| file.packed).sum();
                plans.push(shelf);
                match form.kind {
                    _ if task.is_renewal => What::Renewed { target, download },
                    Kind::Linked if main_now == Some(target) => What::Fit { target, download },
                    _ => What::Patch { target, download },
                }
            }
        };
        needs.push(Need { slot: client.slot, version: form.version, what });
    }
    let mut seen: HashSet<String> = plans.iter().flat_map(|shelf| shelf.there.iter().cloned()).collect();
    let (mut download, mut files) = (0, 0);
    for file in plans.iter().flat_map(|shelf| &shelf.plan.files) {
        if seen.insert(file.name()) {
            (download, files) = (download + file.packed, files + 1);
        }
    }
    Ok(Survey { latest: catalog.latest, download, files, clients: needs })
}

/// The files of a plan that wait already, going by their names and lengths.
struct Waiting {
    plan: Plan,
    there: HashSet<String>,
}

impl Waiting {
    fn read(dir: &Path, plan: Plan) -> Waiting {
        let found = crate::disk::list(&Ours::of(dir).fresh()).unwrap_or_default();
        let found: HashMap<String, u64> =
            found.iter().map(|item| (item.name.to_string_lossy().into_owned(), item.len)).collect();
        let named = plan.files.iter().map(|file| (file.name(), file.size));
        let there = named.filter(|(name, size)| found.get(name) == Some(size)).map(|(name, _)| name).collect();
        Waiting { plan, there }
    }

    fn missing(&self) -> impl Iterator<Item = &Planned> {
        self.plan.files.iter().filter(|file| !self.there.contains(&file.name()))
    }
}
