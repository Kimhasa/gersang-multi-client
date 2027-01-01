//! Taking over a client's folder that is there already, whoever made it.
//!
//! Only the links in it are changed here. Its files are then brought in line with the main
//! client's the way every linked client's are: see [`crate::fit`]. Nothing of the main client
//! is written to, and a file of the client's own that differs is left alone unless it is a
//! program.

use std::io;
use std::path::Path;

use gmc_game::{GamePath, LAUNCHER, Server, missing_in};

use crate::client::{Client, Kind, Slot};
use crate::delete::unlink_ours;
use crate::disk::{self, Id, Thing};
use crate::folder::{self, Form, HALVES, Sight, is_run_time, links_in};
use crate::hands::{Hands, when_let_go};
use crate::host::Host;
use crate::judge::{Found, judge};
use crate::listing::Listing;
use crate::make::{copy_own, lock_if_allowed, main_is_off, set_link, whole_main};
use crate::meter::Meter;
use crate::ours::{FOLDER, Made, Marker, Ours, no_rights};
use crate::patch::{Origin, fit_with};
use crate::reason::{Broken, Reason};
use crate::run::{End, Job};
use crate::settle::{Settled, settle_held};
use crate::space::{self, Want, reason_of};
use crate::usage::Usage;

#[cfg(test)]
mod tests;

/// Takes over a folder that is there already, for the main client as for the others. Links of
/// it that are lost are set anew, and a patch that was cut off in it is settled.
///
/// What the folder is stays: a client with links goes on with links, and a copy as a copy. If
/// this is cut off, asking for the same again goes on from there.
pub fn adopt(clients: &[Client], slot: Slot, dir: &Path, records: &Path, host: &dyn Host) -> Result<Client, Reason> {
    let judged = judge(dir, slot, clients);
    if let Some(refusal) = judged.refused {
        return Err(Reason::Refused(refusal));
    }
    match judged.found {
        Found::Client { .. } => {}
        Found::Nothing => return Err(Reason::NoFolder { drive: false }),
        Found::Unreadable { code } => return Err(Reason::Disk { code, what: "reading the folder".to_owned() }),
        Found::Broken { why: Broken::LinkInside { path }, .. } => return Err(Reason::LinkInside { path }),
        // A link in the place of the app's own folder is taken away.
        Found::Broken { why: Broken::NotOurs, .. } if is_link(&judged.dir.join(FOLDER)) => {}
        Found::Broken { why, .. } => return Err(Reason::Broken(why)),
        Found::Empty | Found::Other | Found::Protected { .. } => {
            return Err(Reason::NotAClient { missing: missing_in(&judged.dir).unwrap_or(LAUNCHER) });
        }
    }
    let client = Client::new(slot, &judged.dir);
    let (hands, meter) = (Hands::new(host), Meter::new(host));
    // The clients as they are to be. The folder of this one may have been another.
    let mut all: Vec<Client> = clients.iter().filter(|client| client.slot != slot).cloned().collect();
    all.push(client.clone());
    all.sort_by_key(|client| client.slot);
    let taking =
        Taking { clients: &all, client: &client, records, hands: &hands, meter: &meter, stop: &|| host.stop() };
    if slot == Slot::Main {
        taking.main()?
    } else {
        taking.other()?
    }
    Ok(client)
}

fn is_link(path: &Path) -> bool {
    disk::look(path).is_ok_and(|item| item.is_some_and(|item| item.thing.is_link()))
}

struct Taking<'a> {
    clients: &'a [Client],
    client: &'a Client,
    records: &'a Path,
    hands: &'a Hands<'a>,
    meter: &'a Meter<'a>,
    stop: &'a (dyn Fn() -> bool + Sync),
}

impl Taking<'_> {
    fn main(&self) -> Result<(), Reason> {
        let ours = Ours::of(&self.client.dir);
        unlink_ours(&ours, self.hands)?;
        // A folder the app has never been in stays as it is.
        if ours.exists()? {
            let _lock = ours.lock(Slot::Main, self.hands)?;
            self.settle()?;
            // It may have been another client's until now.
            for path in [ours.marker(), ours.fitted()] {
                self.hands.remove_file(&path).map_err(|e| no_rights("removing what was written of the folder", &e))?;
            }
        }
        whole_main(self.clients).map(drop)
    }

    fn settle(&self) -> Result<(), Reason> {
        match settle_held(self.clients, self.client, self.records, self.hands)? {
            Settled::Finished { lost, .. } if !lost.is_empty() => Err(Reason::Incomplete { paths: lost }),
            _ => Ok(()),
        }
    }

    fn other(&self) -> Result<(), Reason> {
        let (client, hands) = (self.client, self.hands);
        let (main, _) = whole_main(self.clients)?;
        main_is_off(self.clients, hands.host)?;
        if let Some(used) = Usage::read(self.clients, hands.host).of(client.slot) {
            return Err(Reason::InUse(used));
        }
        let kind = {
            let ours = Ours::of(&client.dir);
            unlink_ours(&ours, hands)?;
            let _main_lock = lock_if_allowed(main, hands)?;
            let _lock = ours.lock(client.slot, hands)?;
            self.settle()?;
            self.set_links(&ours, &main.dir)?
        };
        if kind != Kind::Linked {
            return Ok(());
        }
        // The server is not asked for anything: all of it comes from the main client.
        let server = Server::official();
        let job = Job { server: &server, clients: self.clients, records: self.records };
        let run = fit_with(&job, client.slot, Origin::Main, true, hands, self.meter);
        match run.end {
            End::Done => Ok(()),
            End::Paused => Err(Reason::Stopped),
            End::Refused(reason) | End::Failed(reason) => Err(reason),
        }
    }

    fn see(&self, main: &Path) -> Result<Form, Reason> {
        match folder::see(&self.client.dir, false, Some(main)) {
            Ok(Sight::Client(form)) => Ok(form),
            Ok(_) => Err(Reason::ChangedOutside),
            Err(e) => Err(Reason::disk("reading the folder", &e)),
        }
    }

    /// Has every link of the folder lead where it should, and answers what the folder is.
    fn set_links(&self, ours: &Ours, main: &Path) -> Result<Kind, Reason> {
        let (dir, hands) = (&self.client.dir, self.hands);
        let form = self.see(main)?;
        match form.broken {
            Some(why) if !why.adopting_helps() => return Err(Reason::Broken(why)),
            _ => {}
        }
        let failed = |e: &io::Error| no_rights("changing a link", e);
        if form.kind != Kind::Linked {
            for path in links_in(dir).map_err(|e| failed(&e))?.iter().filter(|path| is_run_time(path.top())) {
                self.unlink(path)?;
            }
            return Ok(form.kind);
        }

        let root = Id::of(dir).map_err(|e| failed(&e))?;
        let known = Marker::known(ours, Kind::Linked, root);
        let write = |marker: Marker| marker.write(ours, hands).map_err(|e| failed(&e));
        let links = links_in(dir).map_err(|e| failed(&e))?;
        let is_right = |path: &GamePath| {
            let thing = disk::look(&path.under(dir)).ok().flatten().map(|item| item.thing);
            thing == Some(Thing::Junction) && folder::leads_to_same(dir, main, path)
        };
        // What stands for both of these is a link, or nothing where this was cut off before.
        let is_no_folder = |half: &GamePath| {
            disk::look(&half.under(dir)).is_ok_and(|item| item.is_none_or(|item| item.thing != Thing::Folder))
        };
        let halves: Vec<GamePath> = HALVES.iter().filter_map(|half| GamePath::new(half).ok()).collect();
        let wrong: Vec<&GamePath> = links
            .iter()
            .filter(|path| !halves.iter().any(|half| half.key() == path.key()))
            .filter(|path| is_run_time(path.top()) || !is_right(path))
            .collect();
        if !wrong.is_empty() || known.made != Made::Whole || halves.iter().any(is_no_folder) {
            // From here on it is known what the folder was, whatever is left of its links.
            write(Marker { kind: Kind::Linked, made: Made::Adopting, ..known.clone() })?;
            for half in halves.iter().filter(|half| is_no_folder(half)) {
                self.make_real(half, main)?;
            }
            for path in wrong {
                // What was seen behind a link that is gone by now is none of this folder's.
                if !is_link(&path.under(dir)) {
                    continue;
                }
                if is_run_time(path.top()) || !path.under(main).is_dir() {
                    self.unlink(path)?;
                } else {
                    set_link(dir, main, path, hands)?;
                }
            }
            // One that was made ready before this was cut off may be left.
            hands.remove_folder(&ours.link()).map_err(|e| failed(&e))?;
            hands.clear(&ours.half()).map_err(|(_, e)| failed(&e))?;
        }
        // Its own files have not followed yet, and until they have it is not to be started.
        write(Marker { kind: Kind::Linked, made: Made::Whole, unfit: Some(Marker::TAKEN_OVER), ..known })?;
        match self.see(main)?.broken {
            Some(why) => Err(Reason::Broken(why)),
            None => Ok(Kind::Linked),
        }
    }

    fn unlink(&self, path: &GamePath) -> Result<(), Reason> {
        let link = path.under(&self.client.dir);
        let is_folder = disk::look(&link).is_ok_and(|item| item.is_some_and(|item| item.thing.is_like_folder()));
        let removed = if is_folder { self.hands.remove_folder(&link) } else { self.hands.remove_file(&link) };
        removed.map_err(|e| no_rights("removing a link", &e))
    }

    /// Puts a folder of the client's own in the place of a link that stands for all of
    /// `Online` or `Assets`. It is made ready beside, for in between there is nothing.
    fn make_real(&self, half: &GamePath, main: &Path) -> Result<(), Reason> {
        let (dir, hands) = (&self.client.dir, self.hands);
        let listing = Listing::of(main, false, self.stop)?;
        let is_in = |path: &GamePath| path.is_in(half.as_str());
        let files: Vec<_> = listing.files.iter().filter(|file| is_in(&file.path)).collect();
        let want = Want { dir: dir.clone(), sizes: files.iter().map(|file| file.len).collect() };
        space::check(&[want], hands.host).remove(0)?;

        // Laid out as the client itself is, so that everything in it has the path it will
        // have there.
        let ready = Ours::of(dir).half();
        let writing = |e: &io::Error| reason_of(dir, &format!("making {half}"), e);
        hands.clear(&ready).map_err(|(_, e)| writing(&e))?;
        hands.folder(&ready).map_err(|e| writing(&e))?;
        for folder in listing.folders.iter().filter(|path| is_in(path)) {
            hands.folder(&folder.under(&ready)).map_err(|e| writing(&e))?;
        }
        for path in listing.shared.iter().filter(|path| is_in(path)) {
            hands.junction(&path.under(&ready), &path.under(main)).map_err(|e| writing(&e))?;
        }
        for file in files {
            copy_own(file, main, &ready, hands, self.stop, self.meter)?;
        }
        let (real, link) = (half.under(&ready), half.under(dir));
        let before = disk::final_path(&link);
        self.unlink(half)?;
        // A virus scanner may still be at the files that were put into it.
        when_let_go(|| hands.rename_through(&real, &link)).map_err(|e| {
            if let Ok(before) = before {
                // Whoever made the client can go on using it.
                let _ = hands.junction(&link, &before);
            }
            writing(&e)
        })
    }
}
