//! What an earlier run has left in the folder of a client: finishing it, undoing it, using
//! it or throwing it away.

use std::path::{Path, PathBuf};

use gmc_game::{GamePath, Version};

use crate::apply::{Left, Outcome, Site, files_in, why_cut};
use crate::client::{Client, Kind, Slot};
use crate::disk::{self, Id};
use crate::folder::{has_drive, leans_on, version_in};
use crate::hands::Hands;
use crate::host::{Event, Host, Stage};
use crate::mixed;
use crate::names::Names;
use crate::needs::is_own;
use crate::ours::{Fitted, Made, Marker, Ours, Stamp};
use crate::plan::{Plan, Purpose};
use crate::reason::Reason;
use crate::record::Record;
use crate::text::Read;
use crate::usage::Usage;

/// What an earlier run had left in a client's folder, and what became of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Settled {
    /// Nothing.
    Clean,
    /// Files of a patch that wait to be applied, or for the rest of them to be fetched.
    Prepared(Prepared),
    /// A patch was cut off after its last file was in place. It is finished. `lost` are files
    /// of it that are not in place any more: something took them away, and they have to be
    /// mended.
    Finished { version: Version, lost: Vec<GamePath> },
    /// A patch was cut off halfway. The folder is as it was before, but for the files `lost`,
    /// which something took away.
    Restored { version: Option<Version>, lost: Vec<GamePath> },
}

/// Files of a patch that lie in a client's folder and are not applied. With `files` equal to
/// `of_files` they are all there, and applying them needs no download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    pub target: Version,
    pub files: u32,
    pub of_files: u32,
    /// How much of the drive they take up.
    pub bytes: u64,
    /// How much had to come over the line for them, and how much has.
    pub fetched: u64,
    pub to_fetch: u64,
}

impl Prepared {
    /// What waits in a folder that is of the version `version` now. `None` where nothing
    /// does, or nothing that is of use to a folder of this version.
    pub fn read(ours: &Ours, root: Id, version: Option<Version>) -> Option<Prepared> {
        let plan = Plan::read(&ours.plan()).whole()?;
        if plan.root != root || plan.start != version || plan.purpose == Purpose::Mend {
            return None;
        }
        let waiting = waiting(ours);
        let is_there = |name: &str, len: u64| waiting.iter().any(|(there, size)| there == name && *size == len);
        let there: Vec<_> = plan.files.iter().filter(|file| is_there(&file.name(), file.size)).collect();
        Some(Prepared {
            target: plan.target,
            files: there.len() as u32,
            of_files: plan.files.len() as u32,
            bytes: waiting.iter().map(|(_, len)| len).sum(),
            fetched: there.iter().map(|file| file.packed).sum(),
            to_fetch: plan.files.iter().map(|file| file.packed).sum(),
        })
    }
}

/// The files that lie ready, or in part, with their lengths.
fn waiting(ours: &Ours) -> Vec<(String, u64)> {
    let mut files = Vec::new();
    // What cannot be read counts as not there, and is fetched again.
    let _ = files_in(&ours.fresh(), "", &mut files);
    files
}

/// Finishes or undoes what was cut off in the folder of `slot`. To be called for every client
/// when the app starts, the main one first, before anything of it is shown.
///
/// Fails with [`Reason::InUse`] while the game runs from the folder; the app then asks again
/// later. Until it has succeeded the client is neither to be started nor patched.
pub fn settle(clients: &[Client], slot: Slot, records: &Path, host: &dyn Host) -> Result<Settled, Reason> {
    host.event(Event::Stage(Stage::Settle));
    let client = find(clients, slot)?;
    let (ours, hands) = (Ours::of(&client.dir), Hands::new(host));
    if !ours.exists()? {
        return Ok(Settled::Clean);
    }
    let _lock = ours.lock(slot, &hands)?;
    settle_held(clients, client, records, &hands)
}

/// The client in `slot`, if its folder is there.
pub fn find(clients: &[Client], slot: Slot) -> Result<&Client, Reason> {
    let client = clients.iter().find(|client| client.slot == slot).ok_or(Reason::NoFolder { drive: false })?;
    match disk::look(&client.dir) {
        Ok(Some(_)) => Ok(client),
        Ok(None) => Err(Reason::NoFolder { drive: !has_drive(&client.dir) }),
        Err(e) => Err(Reason::disk("looking at the folder", &e)),
    }
}

/// [`settle`], for a client whose lock is held.
pub fn settle_held(clients: &[Client], client: &Client, records: &Path, hands: &Hands) -> Result<Settled, Reason> {
    let dir = &client.dir;
    let site = Site::new(dir, hands).map_err(|e| Reason::disk("looking at the folder", &e))?;
    let version = version_in(dir);
    if site.left()? != Left::Cut {
        // It stays where anything is in it.
        let _ = hands.remove_folder(&site.ours.work());
        let waiting = Plan::read(&site.ours.plan()).whole();
        if client.slot == Slot::Main
            && let Some(plan) = &waiting
        {
            // It was ended between telling the linked clients and the first change.
            unmark(clients, plan.id(), hands);
        }
        let version = version?;
        if let Some(prepared) = Prepared::read(&site.ours, site.id, version) {
            return mixed::refused(&site.ours).map(|()| Settled::Prepared(prepared));
        }
        // The folder has moved on without what waits here.
        if waiting
            .is_some_and(|plan| plan.root != site.id || Some(plan.target) <= version && plan.purpose != Purpose::Mend)
        {
            let _ = throw_away(&site.ours, hands);
        }
        return mixed::refused(&site.ours).map(|()| Settled::Clean);
    }
    // Removing what a patch has left behind is no matter to a game that runs.
    if why_cut(dir, site.id, &site.ours).is_some()
        && let Some(used) = Usage::read(clients, hands.host).of(client.slot)
    {
        return Err(Reason::InUse(used));
    }
    let outcome = site.settle(&mut |plan, lost| carried_out(clients, client, records, plan, lost, hands));
    if outcome == Err(Reason::ChangedOutside) {
        // It took reading files to find that out. From now on a look at the folder tells it.
        let _ = mixed::mark(&site.ours, hands);
    }
    let settled = match outcome? {
        Outcome::Nothing => Settled::Clean,
        Outcome::Finished { version, lost, .. } => Settled::Finished { version, lost },
        Outcome::Restored { version, plan, lost } => {
            if client.slot == Slot::Main {
                unmark(clients, plan, hands);
            }
            Settled::Restored { version, lost }
        }
    };
    mixed::refused(&site.ours).map(|()| settled)
}

/// Writes down everywhere else what follows from the plan being carried out in the folder of
/// `client`. `lost` are files of it that are not in place any more.
///
/// Has to come before the folder is tidied. As long as the plan lies in it, a run that is cut
/// off here is found by the next start, which comes by here again.
pub fn carried_out(clients: &[Client], client: &Client, records: &Path, plan: &Plan, lost: &[GamePath], hands: &Hands) {
    if plan.purpose == Purpose::Mend {
        // It brings back what was there, and says nothing new.
        if client.slot == Slot::Main {
            has_mended(clients, plan, hands);
        }
        return;
    }
    // Nothing depends on it.
    let _ = Record::note(records, plan, hands);
    if client.slot == Slot::Main {
        for other in clients.iter().filter(|other| other.slot != Slot::Main && leans_on(&other.dir, &client.dir)) {
            if has_all_from(client, other, plan) {
                unmark(std::slice::from_ref(other), plan.id(), hands);
            }
        }
    }
    // A client that lacks some of the files has not followed yet: fitting it brings them back.
    if let (Some(main), true) = (main_dir(clients), lost.is_empty()) {
        has_followed(client, &main, plan, hands);
    }
}

/// Whether everything that `plan` has brought to the main client is behind the links of `other`,
/// so that this one has nothing to follow with. A patch the server has put up again can be like
/// that. Any other has a version, which each client says for itself.
fn has_all_from(main: &Client, other: &Client, plan: &Plan) -> bool {
    let mut names = Names::new(&other.dir);
    plan.all().all(|file| is_own(&mut names, &other.dir, &main.dir, &file.path) == Ok(false))
}

/// Writes down in a linked client that it has followed the main one.
pub fn has_followed(client: &Client, main: &Path, plan: &Plan, hands: &Hands) {
    let ours = Ours::of(&client.dir);
    if client.slot == Slot::Main || !leans_on(&client.dir, main) {
        return;
    }
    if version_in(main).ok().flatten() != Some(plan.target) {
        return;
    }
    let _ = Fitted::of(plan.root, main, plan.target).write(&ours, hands);
    let known = Marker::known(&ours, Kind::Linked, plan.root);
    let _ = Marker { kind: Kind::Linked, made: Made::Whole, unfit: None, ..known }.write(&ours, hands);
}

/// Writes down in the linked clients that files of the main one were mended by `plan`. They are
/// what they were when the clients were fitted to it, if not by their dates.
fn has_mended(clients: &[Client], plan: &Plan, hands: &Hands) {
    unmark(clients, plan.id(), hands);
    let Some(main) = clients.iter().find(|client| client.slot == Slot::Main) else { return };
    let mended: Vec<String> = plan.files.iter().map(|file| file.path.key()).collect();
    for client in clients.iter().filter(|client| client.slot != Slot::Main && leans_on(&client.dir, &main.dir)) {
        let Ok(root) = Id::of(&client.dir) else { continue };
        let ours = Ours::of(&client.dir);
        let Some(mut then) = Fitted::read(&ours, root).filter(|then| then.version == plan.target) else { continue };
        let is_mended = |stamp: &Stamp| mended.contains(&stamp.path.key());
        let now = Fitted::of(root, &main.dir, plan.target);
        then.programs.retain(|stamp| !is_mended(stamp));
        then.programs.extend(now.programs.into_iter().filter(is_mended));
        // Nothing depends on it.
        let _ = then.write(&ours, hands);
    }
}

/// Tells every linked client that the plan `plan` of the main one is about to change the data
/// they share. Whatever happens after that, none of them is started before it was fitted.
pub fn mark(clients: &[Client], plan: u64, hands: &Hands) -> Result<(), Reason> {
    let Some(main) = clients.iter().find(|client| client.slot == Slot::Main) else { return Ok(()) };
    for client in clients.iter().filter(|client| client.slot != Slot::Main && leans_on(&client.dir, &main.dir)) {
        let written = Id::of(&client.dir).and_then(|root| {
            let ours = Ours::of(&client.dir);
            let known = Marker::known(&ours, Kind::Linked, root);
            // The first plan it has not followed is the one that counts.
            if known.unfit.is_some() || known.made != Made::Whole {
                return Ok(());
            }
            Marker { kind: Kind::Linked, unfit: Some(plan), ..known }.write(&ours, hands)
        });
        // One that cannot be told must not be left believing that it is whole.
        written.map_err(|e| crate::ours::no_rights("marking a linked client", &e))?;
    }
    Ok(())
}

/// Takes back what [`mark`] has told the linked clients: the plan was not carried out.
pub fn unmark(clients: &[Client], plan: u64, hands: &Hands) {
    for client in clients.iter().filter(|client| client.slot != Slot::Main) {
        let Ok(root) = Id::of(&client.dir) else { continue };
        let ours = Ours::of(&client.dir);
        if let (Ok(true), Read::Whole(marker)) = (ours.exists(), Marker::read(&ours, root))
            && marker.unfit == Some(plan)
        {
            let _ = Marker { unfit: None, ..marker }.write(&ours, hands);
        }
    }
}

/// Removes the files that wait, and the plan they wait for. Answers how much room they took.
fn throw_away(ours: &Ours, hands: &Hands) -> Result<u64, Reason> {
    let bytes = waiting(ours).iter().map(|(_, len)| len).sum();
    clear(&ours.fresh(), hands)?;
    hands.remove_file(&ours.plan()).map_err(|e| Reason::disk("removing a file of the app's own", &e))?;
    // Stays where files are kept in it.
    let _ = hands.remove_folder(&ours.work());
    Ok(bytes)
}

fn clear(dir: &Path, hands: &Hands) -> Result<(), Reason> {
    hands.clear(dir).map_err(|(path, e)| match disk::is_in_use(&e) {
        true => Reason::Leftover { path },
        false => Reason::disk("removing files of the app's own", &e),
    })
}

/// Removes the files of a patch that wait in the folder of `slot`. Answers how many bytes
/// became free. A patch that is cut off is not touched: that is [`settle`]'s to do.
pub fn discard(clients: &[Client], slot: Slot, host: &dyn Host) -> Result<u64, Reason> {
    let client = find(clients, slot)?;
    let (ours, hands) = (Ours::of(&client.dir), Hands::new(host));
    if Left::read(&ours)? != Left::Waiting {
        return Ok(0);
    }
    let _lock = ours.lock(slot, &hands)?;
    if Left::read(&ours)? != Left::Waiting {
        return Ok(0);
    }
    throw_away(&ours, &hands)
}

/// Deletes the files that were kept in the folder of `slot`. Answers how many bytes became
/// free.
pub fn forget_kept(clients: &[Client], slot: Slot, host: &dyn Host) -> Result<u64, Reason> {
    let client = find(clients, slot)?;
    let (ours, hands) = (Ours::of(&client.dir), Hands::new(host));
    if !ours.exists()? {
        return Ok(0);
    }
    let _lock = ours.lock(slot, &hands)?;
    let bytes = kept_in(&ours);
    clear(&ours.kept(), &hands)?;
    let _ = hands.remove_folder(&ours.work());
    Ok(bytes)
}

/// How much room the files take up that are kept.
pub fn kept_in(ours: &Ours) -> u64 {
    let mut files = Vec::new();
    let _ = files_in(&ours.kept(), "", &mut files);
    files.iter().map(|(_, len)| len).sum()
}

/// The folder of the main client, where there is one.
pub fn main_dir(clients: &[Client]) -> Option<PathBuf> {
    clients.iter().find(|client| client.slot == Slot::Main).map(|client| client.dir.clone())
}
