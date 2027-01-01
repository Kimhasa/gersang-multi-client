//! What every part of the app holds on to: what is known, and the ways to change it. Each
//! change is told to the page and, where it is to last, written down.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager};

use crate::code;
use crate::files::Files;
use crate::log;
use crate::model::Model;
use crate::play::Play;
use crate::site::Site;
use crate::store::Store;
use crate::update::Update;
use crate::view::{Snapshot, snapshot};

pub type Shared = Arc<App>;

pub struct App {
    pub handle: AppHandle,
    model: Mutex<Model>,
    /// What the page was told last. Its number goes up with everything that is told.
    told: Mutex<Option<Snapshot>>,
    store: Mutex<Store>,
    /// The window of the homepage and the browsers in it.
    pub site: Mutex<Site>,
    pub files: Files,
    /// What goes on while clients run. It is there as soon as the window is.
    pub play: OnceLock<Play>,
    /// The settings code that was read last, until the user has looked through it.
    pub code: Mutex<code::Read>,
    pub update: Update,
}

/// What a lock is around, whatever has become of the thread that had it last. Nothing is
/// changed halfway in here: a thread that stops while it has a lock has only read.
pub fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(|broken| broken.into_inner())
}

/// Starts a thread for something that takes a while. One that stops by a mistake in it is
/// written down, and takes nothing with it.
pub fn spawn(name: &str, work: impl FnOnce() + Send + 'static) {
    let started = std::thread::Builder::new().name(name.into()).spawn(work);
    if let Err(why) = started {
        log::line(&format!("no thread for {name}: {why}"));
    }
}

/// Does `work`. A mistake in it is written down, as every one is, and ends nothing else: for
/// what has to go on after it, or has to be put right.
pub fn safely<T>(work: impl FnOnce() -> T) -> Option<T> {
    catch_unwind(AssertUnwindSafe(work)).ok()
}

impl App {
    pub fn new(handle: AppHandle, model: Model, store: Store) -> Shared {
        Arc::new(App {
            handle,
            model: Mutex::new(model),
            told: Mutex::new(None),
            store: Mutex::new(store),
            site: Mutex::default(),
            files: Files::default(),
            play: OnceLock::new(),
            code: Mutex::default(),
            update: Update::default(),
        })
    }

    /// Reads something of what is known. `read` is short and asks nothing of a window: a
    /// window may be waiting for the same lock.
    pub fn look<T>(&self, read: impl FnOnce(&Model) -> T) -> T {
        read(&held(&self.model))
    }

    /// Changes something of what is known, in the same short way, and tells of it.
    pub fn change<T>(&self, change: impl FnOnce(&mut Model) -> T) -> T {
        let answer = change(&mut held(&self.model));
        self.tell();
        self.save();
        answer
    }

    /// What the page is to show now.
    pub fn snapshot(&self) -> Snapshot {
        let mut told = held(&self.told);
        self.renew(&mut told);
        told.clone().expect("it was just made")
    }

    /// Makes `told` say what is so now. Whether that is something new.
    fn renew(&self, told: &mut Option<Snapshot>) -> bool {
        let revision = told.as_ref().map_or(0, |told| told.revision);
        let now = self.look(|model| snapshot(model, revision));
        if told.as_ref() == Some(&now) {
            return false;
        }
        *told = Some(Snapshot { revision: revision + 1, ..now });
        true
    }

    fn tell(&self) {
        let snapshot = {
            let mut told = held(&self.told);
            if !self.renew(&mut told) {
                return;
            }
            told.clone()
        };
        let _ = self.handle.emit_to("main", "snapshot", snapshot);
        crate::site::tell(self);
    }

    fn save(&self) {
        // The store is taken first and the model read after that: of two changes at once the
        // later one is what stays on the disk.
        let mut store = held(&self.store);
        let model = self.look(Model::clone);
        if let Err(why) = store.save(&model) {
            log::line(&format!("the settings could not be written: {why}"));
        }
    }

    pub fn store<T>(&self, work: impl FnOnce(&mut Store) -> T) -> T {
        work(&mut held(&self.store))
    }

    /// Waits for `wanted`, looking now and then, for `most` at the longest.
    pub fn wait_until(&self, most: Duration, wanted: impl Fn(&Model) -> bool) -> bool {
        let until = std::time::Instant::now() + most;
        loop {
            if self.look(&wanted) {
                return true;
            }
            if std::time::Instant::now() >= until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// The app, from a handle of Tauri.
pub fn of(handle: &AppHandle) -> Shared {
    handle.state::<Shared>().inner().clone()
}
