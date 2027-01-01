//! Everything that changes the disk goes through here and through nothing else.
//!
//! That gives the tests one place to end the app at: before any single change, as if the PC
//! had gone down right there. Once that has happened nothing is changed any more, so no code
//! that would have run after the end can tidy up behind it.

use std::convert::Infallible;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_SHARE_READ, SetFileAttributesW};

use crate::disk::{self, ACCESS_DENIED, Item, Thing};
use crate::host::{Fate, Host, Moment};
use crate::pool;

/// How many threads delete the files of a folder. One takes twice as long, and more gain nothing.
const REMOVERS: usize = 4;

/// What changes the disk on behalf of one piece of work.
pub struct Hands<'a> {
    pub host: &'a dyn Host,
    dead: AtomicBool,
}

impl<'a> Hands<'a> {
    pub fn new(host: &'a dyn Host) -> Hands<'a> {
        Hands { host, dead: AtomicBool::new(false) }
    }

    /// Whether a test has ended the app.
    pub fn is_dead(&self) -> bool {
        self.dead.load(Ordering::Relaxed)
    }

    fn may(&self, moment: Moment) -> io::Result<()> {
        if !self.is_dead() {
            match self.host.fate(moment) {
                Fate::Go => return Ok(()),
                Fate::Fail(code) => return Err(io::Error::from_raw_os_error(code)),
                Fate::Die => self.dead.store(true, Ordering::Relaxed),
            }
        }
        Err(io::Error::other("the app was ended"))
    }

    /// Makes a file where there is nothing yet.
    pub fn create(&self, path: &Path) -> io::Result<NewFile<'_>> {
        self.may(Moment::Create(path))?;
        // Others may look at it, a virus scanner above all, but not write to it.
        let file = OpenOptions::new().write(true).create_new(true).share_mode(FILE_SHARE_READ).open(path)?;
        Ok(NewFile { hands: self, path: path.to_path_buf(), file })
    }

    /// Opens a file to write on behind its end, and makes it where there is none.
    pub fn append(&self, path: &Path) -> io::Result<NewFile<'_>> {
        self.may(Moment::Create(path))?;
        let file = OpenOptions::new().append(true).create(true).share_mode(FILE_SHARE_READ).open(path)?;
        Ok(NewFile { hands: self, path: path.to_path_buf(), file })
    }

    /// Writes a small file of the app's own. It is there whole or not at all, and one that
    /// was there stays until the new one is.
    pub fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let beside = path.with_extension("tmp");
        when_free(|| self.remove_file(&beside))?;
        let mut file = self.create(&beside)?;
        file.write(bytes)?;
        file.flush()?;
        drop(file);
        when_let_go(|| {
            self.may(Moment::Move(&beside, path))?;
            fs::rename(&beside, path)
        })
    }

    /// Moves a file or folder on its drive. Fails where something is at `to`.
    pub fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.may(Moment::Move(from, to))?;
        disk::rename(from, to, false)
    }

    /// The same, and it is on the disk when this returns.
    pub fn rename_through(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.may(Moment::Move(from, to))?;
        disk::rename(from, to, true)
    }

    /// Makes a folder. Nothing is wrong with one that is there already.
    pub fn folder(&self, path: &Path) -> io::Result<()> {
        let is_folder = |item: Item| item.thing == Thing::Folder;
        if let Some(item) = disk::look(path)? {
            return if is_folder(item) { Ok(()) } else { Err(io::ErrorKind::AlreadyExists.into()) };
        }
        self.may(Moment::Folder(path))?;
        match fs::create_dir(path) {
            // Another thread was faster.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && disk::look(path)?.is_some_and(is_folder) => Ok(()),
            made => made,
        }
    }

    /// Makes a folder and those above it that are missing.
    pub fn folders(&self, path: &Path) -> io::Result<()> {
        if disk::look(path)?.is_none() {
            path.parent().map_or(Ok(()), |above| self.folders(above))?;
        }
        self.folder(path)
    }

    /// Makes a folder that is not shown unless Windows is told to show hidden ones.
    pub fn hidden_folder(&self, path: &Path) -> io::Result<()> {
        if disk::look(path)?.is_none() {
            self.folder(path)?;
            let path: Vec<u16> = std::os::windows::ffi::OsStrExt::encode_wide(path.as_os_str()).chain([0]).collect();
            // SAFETY: the path ends with a zero and lives until the call returns. One that is
            // too long for the call fails, and the folder is then shown: no harm is done.
            unsafe { SetFileAttributesW(path.as_ptr(), FILE_ATTRIBUTE_HIDDEN) };
        }
        Ok(())
    }

    pub fn junction(&self, link: &Path, target: &Path) -> io::Result<()> {
        self.may(Moment::Link(link))?;
        disk::make_junction(link, target)
    }

    /// Deletes a file, or the link of one. Nothing is wrong with one that is gone.
    pub fn remove_file(&self, path: &Path) -> io::Result<()> {
        disk::look(path)?.map_or(Ok(()), |item| self.remove_found(path, &item))
    }

    fn remove_found(&self, path: &Path, item: &Item) -> io::Result<()> {
        self.may(Moment::Remove(path))?;
        release(path, item)?;
        gone(fs::remove_file(path))
    }

    /// Deletes an empty folder, or the link of one. What the link leads to stays as it is.
    pub fn remove_folder(&self, path: &Path) -> io::Result<()> {
        let Some(item) = disk::look(path)? else { return Ok(()) };
        self.may(Moment::Remove(path))?;
        release(path, &item)?;
        gone(fs::remove_dir(path))
    }

    /// Deletes a folder of the app's own with everything in it. Links are only unlinked.
    /// What cannot be deleted is passed over, and the first of it comes back.
    pub fn clear(&self, dir: &Path) -> Result<(), (PathBuf, io::Error)> {
        let items = match disk::list(dir) {
            Ok(items) => items,
            Err(e) if disk::is_missing(&e) => return Ok(()),
            Err(e) => return Err((dir.to_path_buf(), e)),
        };
        let (folders, files): (Vec<Item>, Vec<Item>) = items.into_iter().partition(|item| item.thing.is_like_folder());
        let Ok(removed) = pool::map(&files, REMOVERS, |item| {
            let path = dir.join(&item.name);
            Ok::<_, Infallible>(self.remove_found(&path, item).map_err(|e| (path, e)))
        });
        let mut first = removed.into_iter().find_map(Result::err);
        for item in folders {
            let path = dir.join(&item.name);
            let removed = match item.thing {
                Thing::Folder => self.clear(&path),
                _ => self.remove_folder(&path).map_err(|e| (path, e)),
            };
            first = first.or(removed.err());
        }
        match first {
            Some(first) => Err(first),
            None => self.remove_folder(dir).map_err(|e| (dir.to_path_buf(), e)),
        }
    }
}

/// What is read-only cannot be deleted. The attribute of a link would be that of what it leads
/// to.
fn release(path: &Path, item: &Item) -> io::Result<()> {
    if !item.read_only || item.thing.is_link() {
        return Ok(());
    }
    let mut rights = fs::symlink_metadata(path)?.permissions();
    #[allow(clippy::permissions_set_readonly_false, reason = "this is Windows, where it is one attribute")]
    rights.set_readonly(false);
    fs::set_permissions(path, rights)
}

fn gone(removed: io::Result<()>) -> io::Result<()> {
    match removed {
        Err(e) if disk::is_missing(&e) => Ok(()),
        other => other,
    }
}

/// A file that is being written.
pub struct NewFile<'a> {
    hands: &'a Hands<'a>,
    path: PathBuf,
    file: File,
}

impl NewFile<'_> {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.hands.may(Moment::Write(&self.path))?;
        self.file.write_all(bytes)
    }

    /// Has the disk write the file down for good, and everything that was handed over to it
    /// before.
    pub fn flush(&self) -> io::Result<()> {
        self.hands.may(Moment::Flush(&self.path))?;
        self.file.sync_all()
    }

    /// Hands the file to the disk. The next flush of any file on the drive writes it down.
    pub fn hand_over(&self) -> io::Result<()> {
        self.hands.may(Moment::Flush(&self.path))?;
        disk::hand_over(&self.file)
    }

    /// Sets when the file was last changed. Nothing depends on it.
    pub fn date(&self, time: Option<SystemTime>) {
        if let Some(time) = time {
            let _ = self.file.set_modified(time);
        }
    }
}

/// How often a file that another program holds is tried again, and how long is waited
/// between. A virus scanner looks at every new file for a moment.
const TRIES: u32 = 10;
const BETWEEN: Duration = Duration::from_millis(200);

/// Does something that another program may be in the way of, and tries again while one is.
pub fn when_free<T>(act: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    try_while(disk::is_in_use, act)
}

/// The same for what Windows only calls denied while another program is in the way: to move a
/// folder with an open file in it, or to put a file in the place of an open one.
pub fn when_let_go<T>(act: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    try_while(|e| disk::is_in_use(e) || e.raw_os_error() == Some(ACCESS_DENIED), act)
}

fn try_while<T>(is_held: impl Fn(&io::Error) -> bool, mut act: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut tries = 1;
    loop {
        match act() {
            Err(e) if is_held(&e) && tries < TRIES => {
                tries += 1;
                std::thread::sleep(BETWEEN);
            }
            done => return done,
        }
    }
}
