//! From which folders the game runs at the moment.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gmc_game::{LAUNCHER, NEXT_LAUNCHER, PATCHER, PROGRAMS, fold};

use crate::client::{Client, Slot};
use crate::disk::{self, Id};
use crate::folder::leans_on;
use crate::host::Host;
use crate::reason::InUse;

/// What runs from which client.
#[derive(Debug, Default)]
pub struct Usage {
    /// The names of the programs that run from each client's folder.
    programs: Vec<(Slot, String)>,
    others: Vec<PathBuf>,
    unknown: bool,
    /// The clients that take data from the main one.
    leaning: Vec<Slot>,
}

impl Usage {
    /// Asks the caller which programs run, and works out whose they are.
    pub fn read(clients: &[Client], host: &dyn Host) -> Usage {
        let running = host.running();
        let is_game = |name: &str| PROGRAMS.iter().any(|program| fold(program) == name);
        let main = clients.iter().find(|client| client.slot == Slot::Main).map(|client| client.dir.as_path());
        let roots: Vec<(Slot, Id)> =
            clients.iter().filter_map(|client| Some((client.slot, Id::of(&client.dir).ok()?))).collect();

        let mut usage = Usage { unknown: running.hidden.iter().any(|name| is_game(&fold(name))), ..Usage::default() };
        if let Some(main) = main {
            let leans = |client: &&Client| client.slot != Slot::Main && leans_on(&client.dir, main);
            usage.leaning = clients.iter().filter(leans).map(|client| client.slot).collect();
        }
        // Most programs are in a few folders. A program can run by a path that leads through
        // links, so the folders it is in are compared as what they are.
        let mut seen: HashMap<&Path, Vec<Slot>> = HashMap::new();
        for program in &running.programs {
            let Some(folder) = program.parent() else { continue };
            let name = program.file_name().map(|name| fold(&name.to_string_lossy())).unwrap_or_default();
            let slots = seen.entry(folder).or_insert_with(|| match disk::ids_above(folder) {
                Ok(above) => roots.iter().filter(|(_, id)| above.contains(id)).map(|(slot, _)| *slot).collect(),
                // What it is called has to do where it cannot be looked at.
                Err(_) => {
                    let around = clients.iter().filter(|client| disk::is_inside(folder, &client.dir));
                    around.map(|client| client.slot).collect()
                }
            });
            usage.programs.extend(slots.iter().map(|slot| (*slot, name.clone())));
            let is_other = slots.is_empty() && is_game(&name) && !usage.others.iter().any(|other| other == folder);
            if is_other && main.is_some_and(|main| leans_on(folder, main)) {
                usage.others.push(folder.to_path_buf());
            }
        }
        usage
    }

    /// What keeps the files of `slot` from being changed. Those of the main client are also
    /// read by the clients that have links to them, the ones the app was never told of
    /// included (W04, F16).
    pub fn of(&self, slot: Slot) -> Option<InUse> {
        let counts = |user: Slot| user == slot || slot == Slot::Main && self.leaning.contains(&user);
        let mut clients: Vec<Slot> = self.programs.iter().map(|(user, _)| *user).filter(|user| counts(*user)).collect();
        clients.sort_unstable();
        clients.dedup();
        let others = if slot == Slot::Main { self.others.clone() } else { Vec::new() };
        let found = InUse { clients, others, unknown: self.unknown };
        (found != InUse::default()).then_some(found)
    }

    /// Whether the main client is at rest as far as files are taken from it: nothing runs
    /// from it.
    pub fn is_off(&self, slot: Slot) -> bool {
        !self.unknown && self.programs.iter().all(|(user, _)| *user != slot)
    }

    /// Whether the official programs that change the main client run from it. Its version may
    /// then change at any moment.
    pub fn main_may_change(&self) -> bool {
        let changers = [LAUNCHER, NEXT_LAUNCHER, PATCHER].map(fold);
        self.unknown || self.programs.iter().any(|(user, name)| *user == Slot::Main && changers.contains(name))
    }
}

/// What keeps the folder `dir` from being deleted, whether it is a client's or not.
pub fn runs_in(dir: &Path, clients: &[Client], host: &dyn Host) -> Option<InUse> {
    let id = Id::of(dir).ok();
    let slot = clients.iter().find(|client| id.is_some() && Id::of(&client.dir).ok() == id).map(|client| client.slot);
    // Any will do for a folder that is nobody's: it only has to be told from no other.
    let stands_for = slot.unwrap_or(Slot::Third);
    let found = Usage::read(&[Client::new(stands_for, dir)], host).of(stands_for)?;
    let is_run = !found.clients.is_empty();
    Some(InUse {
        clients: slot.into_iter().filter(|_| is_run).collect(),
        others: if is_run && slot.is_none() { vec![dir.to_path_buf()] } else { Vec::new() },
        unknown: found.unknown,
    })
}

/// Which clients are off, asked again every now and then while files are read from them.
pub struct Watch<'a> {
    clients: &'a [Client],
    host: &'a dyn Host,
    last: Mutex<Option<(Instant, Usage)>>,
}

impl<'a> Watch<'a> {
    const BETWEEN: Duration = Duration::from_millis(250);

    pub fn new(clients: &'a [Client], host: &'a dyn Host) -> Watch<'a> {
        Watch { clients, host, last: Mutex::new(None) }
    }

    pub fn is_off(&self, slot: Slot) -> bool {
        let mut last = self.last.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let (_, usage) = match last.take() {
            Some((asked, usage)) if asked.elapsed() < Watch::BETWEEN => last.insert((asked, usage)),
            _ => last.insert((Instant::now(), Usage::read(self.clients, self.host))),
        };
        usage.is_off(slot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk::make_junction;
    use crate::testing::Caller;
    use std::fs;

    /// The three clients, one of them linked, and a linked folder that is none of them.
    #[test]
    fn w04_f16_programs_are_told_to_the_clients_they_can_disturb() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        for name in ["main", "linked", "copied", "stray", "elsewhere"] {
            fs::create_dir_all(at(name).join("Online")).unwrap();
            fs::create_dir_all(at(name).join("XIGNCODE")).unwrap();
        }
        fs::create_dir(at("main/Online/Map")).unwrap();
        fs::create_dir(at("copied/Online/Map")).unwrap();
        for name in ["linked", "stray"] {
            make_junction(&at(name).join("Online/Map"), &at("main/Online/Map")).unwrap();
        }
        make_junction(&at("door"), &at("copied")).unwrap();
        let clients = [
            Client::new(Slot::Main, at("main")),
            Client::new(Slot::Second, at("linked")),
            Client::new(Slot::Third, at("copied")),
        ];

        let users = |program: &str| {
            let caller = Caller::new();
            caller.run(at(program));
            let usage = Usage::read(&clients, &caller);
            Slot::ALL.map(|slot| {
                usage
                    .of(slot)
                    .map(|used| (used.clients.iter().map(|slot| slot.index()).collect::<Vec<_>>(), used.others))
            })
        };
        let by = |slots: &[usize]| Some((slots.to_vec(), Vec::new()));
        assert_eq!(users("main/Gersang.exe"), [by(&[0]), None, None]);
        assert_eq!(users("main/XIGNCODE/guard.xem"), [by(&[0]), None, None]);
        assert_eq!(users("LINKED/gersang.exe"), [by(&[1]), by(&[1]), None]);
        assert_eq!(users("copied/Gersang.exe"), [None, None, by(&[2])]);
        assert_eq!(users("door/Gersang.exe"), [None, None, by(&[2])]);
        assert_eq!(users("stray/Gersang.exe"), [Some((Vec::new(), vec![at("stray")])), None, None]);
        assert_eq!(users("elsewhere/Gersang.exe"), [None, None, None]);
        // Another program in a folder like that has nothing to do with the game.
        assert_eq!(users("stray/notepad.exe"), [None, None, None]);

        let caller = Caller::new();
        caller.hide("Gersang.exe");
        let usage = Usage::read(&clients, &caller);
        assert!(Slot::ALL.iter().all(|slot| usage.of(*slot).is_some_and(|used| used.unknown) && !usage.is_off(*slot)));
        caller.stop_all();
        caller.hide("System");
        assert!(Usage::read(&clients, &caller).of(Slot::Main).is_none());

        caller.run(at("main/AutopatchUpdater.exe"));
        let usage = Usage::read(&clients, &caller);
        assert!(usage.main_may_change() && !usage.is_off(Slot::Main) && usage.of(Slot::Second).is_none());
    }
}
