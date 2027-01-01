//! What Windows is asked about files, folders and drives, and the few things that are done
//! to them which the standard library does not offer.
//!
//! Nothing here follows a link unless it says so.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Component, Path, PathBuf, Prefix};
use std::ptr::{null, null_mut};
use std::str::FromStr;

use windows_sys::Wdk::Storage::FileSystem::NtFlushBuffersFileEx;
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_ADD_FILE, FILE_ADD_SUBDIRECTORY, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_READONLY,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TAG_INFO, FILE_CASE_SENSITIVE_INFO, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO, FILE_INFO_BY_HANDLE_CLASS, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_STANDARD_INFO, FileAttributeTagInfo,
    FileCaseSensitiveInfo, FileIdInfo, FileStandardInfo, GetDiskFreeSpaceExW, GetDiskFreeSpaceW, GetDriveTypeW,
    GetFileInformationByHandleEx, GetVolumeInformationW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW,
    MOVEFILE_WRITE_THROUGH, MoveFileExW,
};
use windows_sys::Win32::System::IO::{DeviceIoControl, IO_STATUS_BLOCK};
use windows_sys::Win32::System::Ioctl::FSCTL_SET_REPARSE_POINT;

/// The errors of Windows that say something the engine acts on.
const FILE_NOT_FOUND: i32 = 2;
pub const ACCESS_DENIED: i32 = 5;
pub const SHARING_VIOLATION: i32 = 32;
pub const LOCK_VIOLATION: i32 = 33;
pub const HANDLE_DISK_FULL: i32 = 39;
pub const DISK_FULL: i32 = 112;
const VIRUS_INFECTED: i32 = 225;
const VIRUS_DELETED: i32 = 226;

const JUNCTION: u32 = 0xa000_0003;
const SYMLINK: u32 = 0xa000_000c;
const SHARE_ALL: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
/// Opens a link and not what it leads to, and folders as well as files.
const ITSELF: u32 = FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS;

/// Which file or folder something is, whatever its path says: the number of its drive and
/// its number on it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id {
    volume: u64,
    file: u128,
}

impl Id {
    /// What `path` leads to in the end.
    pub fn of(path: &Path) -> io::Result<Id> {
        Id::of_file(&open(path, FILE_READ_ATTRIBUTES, FILE_FLAG_BACKUP_SEMANTICS)?)
    }

    pub fn of_file(file: &File) -> io::Result<Id> {
        let info: FILE_ID_INFO = ask(file, FileIdInfo)?;
        Ok(Id { volume: info.VolumeSerialNumber, file: u128::from_le_bytes(info.FileId.Identifier) })
    }
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:x}-{:x}", self.volume, self.file)
    }
}

impl fmt::Debug for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl FromStr for Id {
    type Err = ();

    fn from_str(text: &str) -> Result<Id, ()> {
        let (volume, file) = text.split_once('-').ok_or(())?;
        let volume = u64::from_str_radix(volume, 16).map_err(drop)?;
        Ok(Id { volume, file: u128::from_str_radix(file, 16).map_err(drop)? })
    }
}

fn open(path: &Path, access: u32, flags: u32) -> io::Result<File> {
    OpenOptions::new().access_mode(access).share_mode(SHARE_ALL).custom_flags(flags).open(path)
}

/// Asks Windows for one of the plain structures it keeps on an open file.
fn ask<T: Copy>(file: &File, class: FILE_INFO_BY_HANDLE_CLASS) -> io::Result<T> {
    let mut info = std::mem::MaybeUninit::<T>::zeroed();
    // SAFETY: the handle is open, and `info` is as large as the call is told. The structures
    // asked for hold nothing but numbers, for which every pattern of bits is a value.
    let filled = unsafe {
        GetFileInformationByHandleEx(file.as_raw_handle(), class, info.as_mut_ptr().cast(), size_of::<T>() as u32)
    };
    if filled == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call has filled it, and it was zeroed before that.
    Ok(unsafe { info.assume_init() })
}

/// What is at a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Thing {
    File,
    Folder,
    /// A link from a folder to another, that needs no special rights to be made.
    Junction,
    /// A link of a file or a folder.
    Symlink {
        folder: bool,
    },
    /// Something else that is redirected, with the number Windows has for its kind.
    Other(u32),
}

impl Thing {
    pub fn is_link(self) -> bool {
        matches!(self, Thing::Junction | Thing::Symlink { .. })
    }

    /// Whether it takes a folder's place: it is one, or leads to one.
    pub fn is_like_folder(self) -> bool {
        matches!(self, Thing::Folder | Thing::Junction | Thing::Symlink { folder: true })
    }

    fn of(attributes: u32, path: &Path) -> io::Result<Thing> {
        let folder = attributes & FILE_ATTRIBUTE_DIRECTORY != 0;
        if attributes & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
            return Ok(if folder { Thing::Folder } else { Thing::File });
        }
        let info: FILE_ATTRIBUTE_TAG_INFO = ask(&open(path, FILE_READ_ATTRIBUTES, ITSELF)?, FileAttributeTagInfo)?;
        Ok(match info.ReparseTag {
            JUNCTION => Thing::Junction,
            SYMLINK => Thing::Symlink { folder },
            tag => Thing::Other(tag),
        })
    }
}

/// Something in a folder.
#[derive(Debug, Clone)]
pub struct Item {
    pub name: OsString,
    pub thing: Thing,
    pub len: u64,
    /// When it was last changed, in the units of Windows: 100 ns since 1601.
    pub modified: u64,
    pub read_only: bool,
}

impl Item {
    fn new(name: OsString, data: &fs::Metadata, path: &Path) -> io::Result<Item> {
        let thing = Thing::of(data.file_attributes(), path)?;
        let read_only = data.file_attributes() & FILE_ATTRIBUTE_READONLY != 0;
        Ok(Item { name, thing, len: data.file_size(), modified: data.last_write_time(), read_only })
    }
}

/// What is at `path`. `None` where there is nothing.
pub fn look(path: &Path) -> io::Result<Option<Item>> {
    match fs::symlink_metadata(path) {
        Ok(data) => Item::new(path.file_name().unwrap_or_default().to_owned(), &data, path).map(Some),
        Err(e) if is_missing(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Everything in the folder `dir`. `dir` itself may be a link.
pub fn list(dir: &Path) -> io::Result<Vec<Item>> {
    fs::read_dir(dir)?
        .map(|entry| {
            let entry = entry?;
            // Comes with the listing and costs nothing more.
            Item::new(entry.file_name(), &entry.metadata()?, &entry.path())
        })
        .collect()
}

pub fn is_missing(e: &io::Error) -> bool {
    matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory)
}

/// Whether another program is in the way for now.
pub fn is_in_use(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(SHARING_VIOLATION | LOCK_VIOLATION))
}

/// Whether something has taken a file away, or keeps everyone from it, as a guard against
/// viruses does. A folder that is not there is another matter: its drive may be gone.
pub fn is_taken(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(FILE_NOT_FOUND | VIRUS_INFECTED | VIRUS_DELETED))
}

pub fn is_full(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(DISK_FULL | HANDLE_DISK_FULL))
}

/// Opens a file to read it, in the way of nobody.
pub fn open_shared(path: &Path) -> io::Result<File> {
    OpenOptions::new().read(true).share_mode(SHARE_ALL).open(path)
}

/// Opens a file so that nobody else can open it to read it, and so not start it if it is a
/// program. It can still be moved.
pub fn hold(path: &Path) -> io::Result<File> {
    OpenOptions::new().read(true).share_mode(FILE_SHARE_DELETE).open(path)
}

/// Finds out whether a file can be moved, without moving it, and which it is. The error is
/// the one moving it would bring.
pub fn try_move(path: &Path) -> io::Result<(Id, u32)> {
    let file = open(path, DELETE | FILE_READ_ATTRIBUTES, ITSELF)?;
    let info: FILE_STANDARD_INFO = ask(&file, FileStandardInfo)?;
    Ok((Id::of_file(&file)?, info.NumberOfLinks))
}

/// Finds out whether files and folders can be made in `dir`, without making any.
pub fn try_fill(dir: &Path) -> io::Result<()> {
    open(dir, FILE_ADD_FILE | FILE_ADD_SUBDIRECTORY, FILE_FLAG_BACKUP_SEMANTICS).map(drop)
}

/// The same for folders alone: at the top of the drive with Windows on it, whoever is no
/// administrator may make nothing else.
pub fn try_make_folder(dir: &Path) -> io::Result<()> {
    open(dir, FILE_ADD_SUBDIRECTORY, FILE_FLAG_BACKUP_SEMANTICS).map(drop)
}

/// Opens a folder, and keeps it from being moved, deleted or replaced by a link as long as
/// the file is held. Fails where it is a link already.
pub fn hold_folder(path: &Path) -> io::Result<File> {
    // Asking for no more than its attributes would keep nobody from anything.
    let file = OpenOptions::new()
        .access_mode(FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(ITSELF)
        .open(path)?;
    let attributes = file.metadata()?.file_attributes();
    if attributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT) == FILE_ATTRIBUTE_DIRECTORY {
        Ok(file)
    } else {
        Err(io::ErrorKind::NotADirectory.into())
    }
}

/// Whether Windows was told to take `a` and `A` in this folder for two names.
pub fn is_case_sensitive(dir: &Path) -> bool {
    // Windows before 10 does not know the question, and has no such folders.
    open(dir, FILE_READ_ATTRIBUTES, FILE_FLAG_BACKUP_SEMANTICS)
        .and_then(|file| ask::<FILE_CASE_SENSITIVE_INFO>(&file, FileCaseSensitiveInfo))
        .is_ok_and(|info| info.Flags & 1 != 0)
}

/// Where `path` is once every link and every substituted drive in it is followed, in the
/// letters it has on the disk.
pub fn final_path(path: &Path) -> io::Result<PathBuf> {
    fs::canonicalize(path).map(plain)
}

/// A path without the prefix that turns off what Windows does to paths. The game and people
/// know it without.
pub fn plain(path: PathBuf) -> PathBuf {
    let mut parts = path.components();
    let Some(Component::Prefix(prefix)) = parts.next() else { return path };
    let mut start = match prefix.kind() {
        Prefix::VerbatimDisk(letter) => OsString::from(format!("{}:", letter as char)),
        Prefix::VerbatimUNC(server, share) => {
            let mut start = OsString::from(r"\\");
            start.push(server);
            start.push(r"\");
            start.push(share);
            start
        }
        _ => return path,
    };
    start.push(parts.as_path());
    PathBuf::from(start)
}

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

/// `path` for calls that would refuse a long one otherwise.
fn wide_long(path: &Path) -> Vec<u16> {
    match path.components().next() {
        Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_)) => {
            let mut long = OsString::from(r"\\?\");
            long.push(path.as_os_str());
            // Without the prefix Windows would do this by itself.
            backslashes(wide(&long))
        }
        _ => wide(path.as_os_str()),
    }
}

fn backslashes(path: Vec<u16>) -> Vec<u16> {
    path.into_iter().map(|unit| if unit == u16::from(b'/') { u16::from(b'\\') } else { unit }).collect()
}

/// Moves a file or folder on its drive. Fails where something is at `to`: nothing is ever
/// replaced. With `through`, it is on the disk when this returns.
pub fn rename(from: &Path, to: &Path, through: bool) -> io::Result<()> {
    let (from, to) = (wide_long(from), wide_long(to));
    let flags = if through { MOVEFILE_WRITE_THROUGH } else { 0 };
    // SAFETY: both are strings that end with a zero and live until the call returns.
    match unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), flags) } {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

/// Hands what was written to a file to the disk, and leaves it to the next flush of any file
/// on the same drive to have the disk write it down for good. Many files are so written
/// down at the cost of one.
pub fn hand_over(file: &File) -> io::Result<()> {
    /// The data and all that is known of the file, without telling the disk to write down
    /// what it holds.
    const NO_SYNC: u32 = 2;
    let mut status = IO_STATUS_BLOCK::default();
    // SAFETY: the handle is open. No parameters are given, and `status` is only written to.
    let outcome = unsafe { NtFlushBuffersFileEx(file.as_raw_handle(), NO_SYNC, null(), 0, &mut status) };
    // Not every file system knows this. All of them know how to flush.
    if outcome < 0 { file.sync_all() } else { Ok(()) }
}

/// Makes a link at `link`, where there is nothing yet, to the folder `target`.
pub fn make_junction(link: &Path, target: &Path) -> io::Result<()> {
    fs::create_dir(link)?;
    let made = set_junction(link, target);
    if made.is_err() {
        // It is the empty folder made a moment ago.
        let _ = fs::remove_dir(link);
    }
    made
}

fn set_junction(link: &Path, target: &Path) -> io::Result<()> {
    // What the link says to Windows, and what it shows to people. Behind a link nothing turns
    // the strokes in a path around any more, and one with the wrong ones leads nowhere.
    let shown = plain(target.to_path_buf());
    let mut told = OsString::from(r"\??\");
    told.push(&shown);
    let (told, shown) = (backslashes(wide(&told)), backslashes(wide(shown.as_os_str())));
    let bytes = |units: &[u16]| (units.len() * 2) as u16;

    let mut data = Vec::new();
    data.extend(JUNCTION.to_le_bytes());
    data.extend((8 + bytes(&told) + bytes(&shown)).to_le_bytes());
    data.extend([0; 2]);
    // Where each text begins and how long it is, without the zero at its end.
    for field in [0, bytes(&told) - 2, bytes(&told), bytes(&shown) - 2] {
        data.extend(field.to_le_bytes());
    }
    told.iter().chain(&shown).for_each(|unit| data.extend(unit.to_le_bytes()));
    redirect(link, &data)
}

/// Has the empty folder `link` stand for something else, as `data` says.
pub fn redirect(link: &Path, data: &[u8]) -> io::Result<()> {
    let folder = OpenOptions::new().write(true).custom_flags(ITSELF).open(link)?;
    let mut returned = 0;
    // SAFETY: the handle is open, and the length given is that of `data`. No answer is asked
    // for beyond `returned`, which outlives the call.
    let set = unsafe {
        DeviceIoControl(
            folder.as_raw_handle(),
            FSCTL_SET_REPARSE_POINT,
            data.as_ptr().cast(),
            data.len() as u32,
            null_mut(),
            0,
            &mut returned,
            null_mut(),
        )
    };
    if set == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// A drive, or a folder another drive is mounted in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Volume {
    pub root: PathBuf,
    /// The name Windows has for it, which is the same however it is reached.
    pub name: String,
    pub file_system: String,
    /// Files take up room in steps of this.
    pub cluster: u64,
    pub network: bool,
    pub removable: bool,
    /// Whether folders on it can be links.
    pub links: bool,
    /// For whoever runs this.
    pub free: u64,
}

impl Volume {
    /// The drive that `path` is on. Asked of the nearest folder above it that is there.
    pub fn of(path: &Path) -> io::Result<Volume> {
        const NETWORK: u32 = 4;
        const REMOVABLE: u32 = 2;
        /// Of what a file system says it can do: that things on it can be redirected.
        const REPARSE_POINTS: u32 = 0x80;

        let there = nearest(path).ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        let there = wide(there.as_os_str());
        let mut buffer = [0u16; 1024];
        // SAFETY: here and below, every path ends with a zero, every buffer is as long as the
        // call is told, and every number the call writes to outlives it.
        let found = unsafe { GetVolumePathNameW(there.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32) };
        let root = PathBuf::from(filled(found, &buffer)?);
        let root_name = wide(root.as_os_str());
        // A drive of another PC has no such name. Its path has to do then.
        let found =
            unsafe { GetVolumeNameForVolumeMountPointW(root_name.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32) };
        let name = filled(found, &buffer).unwrap_or_else(|_| root.clone().into_os_string());
        let mut can = 0;
        let found = unsafe {
            GetVolumeInformationW(
                root_name.as_ptr(),
                null_mut(),
                0,
                null_mut(),
                null_mut(),
                &mut can,
                buffer.as_mut_ptr(),
                buffer.len() as u32,
            )
        };
        let file_system = filled(found, &buffer)?.to_string_lossy().into_owned();
        let (mut sectors, mut bytes, mut free_clusters, mut clusters) = (0, 0, 0, 0);
        let known = unsafe {
            GetDiskFreeSpaceW(root_name.as_ptr(), &mut sectors, &mut bytes, &mut free_clusters, &mut clusters)
        } != 0;
        let cluster = if known { u64::from(sectors) * u64::from(bytes) } else { 4096 };
        let mut free = 0;
        let known = unsafe { GetDiskFreeSpaceExW(root_name.as_ptr(), &mut free, null_mut(), null_mut()) };
        if known == 0 {
            return Err(io::Error::last_os_error());
        }
        let kind = unsafe { GetDriveTypeW(root_name.as_ptr()) };
        Ok(Volume {
            root,
            name: name.to_string_lossy().into_owned(),
            file_system,
            cluster: cluster.max(1),
            network: kind == NETWORK,
            removable: kind == REMOVABLE,
            links: can & REPARSE_POINTS != 0 && kind != NETWORK,
            free,
        })
    }

    /// How much of the drive a file of `len` bytes takes up.
    pub fn room_for(&self, len: u64) -> u64 {
        len.next_multiple_of(self.cluster)
    }

    /// Whether moves on it survive a power cut, which only NTFS is known for: it writes down
    /// what it is about to do.
    pub fn is_ntfs(&self) -> bool {
        self.file_system.eq_ignore_ascii_case("NTFS")
    }
}

/// The text a call has filled a buffer with, or its error.
fn filled(succeeded: i32, buffer: &[u16]) -> io::Result<OsString> {
    if succeeded == 0 {
        return Err(io::Error::last_os_error());
    }
    let len = buffer.iter().position(|unit| *unit == 0).unwrap_or(buffer.len());
    Ok(OsString::from_wide(&buffer[..len]))
}

/// The nearest of `path` and the folders above it that is there.
pub fn nearest(path: &Path) -> Option<&Path> {
    path.ancestors().find(|path| !path.as_os_str().is_empty() && path.exists())
}

/// Whether a cloud service keeps `path`, or a folder above it, in step with its own copy.
pub fn is_synced(path: &Path) -> bool {
    /// Files that are there but have to be fetched first, and the wish to have them here or
    /// not. Only what such a service manages has any of these.
    const CLOUD: u32 = 0x0004_0000 | 0x0008_0000 | 0x0010_0000 | 0x0040_0000;
    /// The kinds of redirection those services use differ in one digit.
    const CLOUD_TAG: u32 = 0x9000_001a;

    let marked = path.ancestors().any(|path| {
        let attributes = fs::symlink_metadata(path).map_or(0, |data| data.file_attributes());
        let tag = || matches!(Thing::of(attributes, path), Ok(Thing::Other(tag)) if tag & 0xffff_0fff == CLOUD_TAG);
        attributes & CLOUD != 0 || attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 && tag()
    });
    // OneDrive says where its folders are. Without files that wait to be fetched, nothing
    // else about them tells.
    marked
        || ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"].iter().any(|name| {
            let Some(folder) = std::env::var_os(name).filter(|folder| !folder.is_empty()) else { return false };
            let (Ok(folder), Some(path)) = (final_path(Path::new(&folder)), nearest(path)) else { return false };
            final_path(path).is_ok_and(|path| is_inside(&path, &folder))
        })
}

/// Whether `path` is `folder` or in it, going by their text. Both are final paths.
pub fn is_inside(path: &Path, folder: &Path) -> bool {
    let fold = |part: Component| gmc_game::fold(&part.as_os_str().to_string_lossy());
    let mut parts = path.components().map(fold);
    folder.components().map(fold).all(|part| parts.next() == Some(part))
}

/// The folders on the way from `path` up to its drive, `path` first, as what they are.
/// Links are followed first, so that every one of them really lies in the next.
pub fn ids_above(path: &Path) -> io::Result<Vec<Id>> {
    let path = final_path(nearest(path).ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?)?;
    path.ancestors().map(Id::of).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn junction_leads_to_its_folder_and_goes_without_it() {
        let dir = tempfile::tempdir().unwrap();
        let (target, link) = (dir.path().join("\u{bcf8}\u{d074} folder"), dir.path().join("link"));
        fs::create_dir(&target).unwrap();
        fs::write(target.join("a.txt"), "a").unwrap();
        make_junction(&link, &target).unwrap();
        assert_eq!(look(&link).unwrap().unwrap().thing, Thing::Junction);
        assert_eq!(look(&target).unwrap().unwrap().thing, Thing::Folder);
        assert_eq!(fs::read(link.join("a.txt")).unwrap(), b"a");
        assert_eq!(Id::of(&link).unwrap(), Id::of(&target).unwrap());
        assert_eq!(final_path(&link).unwrap(), final_path(&target).unwrap());
        assert_eq!(plain(fs::read_link(&link).unwrap()), target);
        // Where something is already, none is made, and what is there stays.
        assert!(make_junction(&link, &target).is_err() && link.exists());
        fs::create_dir(target.join("deep")).unwrap();
        make_junction(&dir.path().join("deep link"), &target.join("deep/")).unwrap();
        make_junction(&target.join("deep/back"), &dir.path().join("\u{bcf8}\u{d074} folder/deep")).unwrap();
        assert!(dir.path().join("deep link/back/back").is_dir());
        fs::remove_dir(&link).unwrap();
        assert_eq!(fs::read(target.join("a.txt")).unwrap(), b"a");
    }

    #[test]
    fn nothing_is_replaced_by_a_move() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        fs::write(&a, "a").unwrap();
        fs::write(&b, "b").unwrap();
        for through in [false, true] {
            assert!(rename(&a, &b, through).is_err());
        }
        assert_eq!((fs::read(&a).unwrap(), fs::read(&b).unwrap()), (b"a".to_vec(), b"b".to_vec()));
        rename(&a, &dir.path().join("c"), true).unwrap();
        assert!(!a.exists());
    }

    #[test]
    fn paths_longer_than_windows_usually_takes_work() {
        let dir = tempfile::tempdir().unwrap();
        let deep = (0..6).fold(dir.path().to_path_buf(), |path, _| path.join("n".repeat(60)));
        fs::create_dir_all(&deep).unwrap();
        let (a, b) = (deep.join("a"), deep.join("b"));
        fs::write(&a, "a").unwrap();
        rename(&a, &b, false).unwrap();
        assert!(try_move(&b).is_ok() && look(&b).unwrap().is_some() && look(&a).unwrap().is_none());
        assert!(Id::of(&b).is_ok() && final_path(&b).unwrap().ends_with("b"));
    }

    #[test]
    fn file_that_is_held_cannot_be_read_and_can_be_moved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Run.exe");
        fs::write(&path, "program").unwrap();
        let held = hold(&path).unwrap();
        assert!(is_in_use(&File::open(&path).unwrap_err()) && is_in_use(&open_shared(&path).unwrap_err()));
        assert!(try_move(&path).is_ok());
        rename(&path, &dir.path().join("moved"), false).unwrap();
        drop(held);

        // One that others opened in the usual way cannot be moved, and that shows before.
        let path = dir.path().join("moved");
        let reader = OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(&path).unwrap();
        assert!(is_in_use(&try_move(&path).unwrap_err()));
        drop(reader);
        assert!(try_move(&path).is_ok());
    }

    #[test]
    fn written_file_is_handed_to_the_disk() {
        let dir = tempfile::tempdir().unwrap();
        let mut file = File::create(dir.path().join("a")).unwrap();
        file.write_all(&[7; 100_000]).unwrap();
        hand_over(&file).unwrap();
    }

    #[test]
    fn drive_is_described() {
        let dir = tempfile::tempdir().unwrap();
        let volume = Volume::of(&dir.path().join("not/there/yet")).unwrap();
        assert!(volume.root.has_root() && !volume.network && volume.free > 0, "{volume:?}");
        assert!(volume.cluster.is_power_of_two() && volume.room_for(1) == volume.cluster && volume.room_for(0) == 0);
        assert!(!is_case_sensitive(dir.path()) && !is_synced(dir.path()));
        assert!(try_fill(dir.path()).is_ok() && try_make_folder(dir.path()).is_ok());
    }

    #[test]
    fn folder_that_is_held_stays_where_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, link) = (dir.path().join("folder"), dir.path().join("link"));
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("a"), "a").unwrap();
        make_junction(&link, &folder).unwrap();
        assert!(hold_folder(&link).is_err() && hold_folder(&folder.join("a")).is_err());
        let held = hold_folder(&folder).unwrap();
        let again = hold_folder(&folder).unwrap();
        assert!(rename(&folder, &dir.path().join("moved"), false).is_err());
        // What is in it can still be deleted, and then the folder itself cannot.
        fs::remove_file(folder.join("a")).unwrap();
        assert!(fs::remove_dir(&folder).is_err());
        drop((held, again));
        fs::remove_dir(&folder).unwrap();
    }

    #[test]
    fn folders_are_found_inside_each_other_by_what_they_are() {
        let dir = tempfile::tempdir().unwrap();
        let (outer, link) = (dir.path().join("outer"), dir.path().join("link"));
        fs::create_dir_all(outer.join("inner")).unwrap();
        make_junction(&link, &outer).unwrap();
        let above = ids_above(&link.join("inner/not/there")).unwrap();
        assert!(above.contains(&Id::of(&outer).unwrap()) && above.contains(&Id::of(dir.path()).unwrap()));
        assert!(!ids_above(&outer).unwrap().contains(&Id::of(&outer.join("inner")).unwrap()));
        assert!(is_inside(Path::new(r"C:\Games\Gersang"), Path::new(r"c:\games")));
        assert!(!is_inside(Path::new(r"C:\Games2"), Path::new(r"C:\Games")));
        let id = Id::of(&outer).unwrap();
        assert_eq!(id.to_string().parse(), Ok(id));
    }
}
