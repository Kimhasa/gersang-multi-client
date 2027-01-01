//! The version of the game, and the mark a game folder carries of its own.

use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

/// The file a game folder says its version in, relative to the folder.
pub const MARK: &str = "Online/vsn.dat";

/// A version of the game, as the launcher and the notices name it: 34804.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version(u32);

impl Version {
    /// No version was ever outside of these. A number that is says that what was read is no
    /// version, not that the game is that old or that new.
    const LOWEST: u32 = 10_000;
    const HIGHEST: u32 = 999_999;

    /// The folders of the game were laid out anew with this version, with the data in
    /// `Assets` and `DLL`. Patches do not lead from the old layout into the new one.
    pub const LAYOUT: Version = Version(34_100);

    pub const fn new(number: u32) -> Option<Version> {
        if number >= Version::LOWEST && number <= Version::HIGHEST { Some(Version(number)) } else { None }
    }

    pub const fn number(self) -> u32 {
        self.0
    }

    /// The four bytes `vsn.dat` holds for this version: its number with every bit turned.
    pub const fn mark(self) -> [u8; 4] {
        (!self.0).to_le_bytes()
    }

    pub const fn from_mark(mark: [u8; 4]) -> Option<Version> {
        Version::new(!u32::from_le_bytes(mark))
    }

    /// The CRC-32 of [`Version::mark`]. The server's lists give it for every version, so a
    /// list says by itself which version it is of.
    pub fn mark_crc(self) -> u32 {
        crc32fast::hash(&self.mark())
    }

    /// The version after this one by number. Numbers are left out now and then, so there
    /// need not be one.
    pub const fn next(self) -> Option<Version> {
        Version::new(self.0 + 1)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl fmt::Debug for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "V{}", self.0)
    }
}

/// Why a folder does not say which version it is.
#[derive(Debug)]
pub enum NoVersion {
    /// There is no `vsn.dat`.
    NoMark,
    /// It cannot be read.
    Unreadable(io::Error),
    /// It holds something that is no version.
    Unknown,
}

impl fmt::Display for NoVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoVersion::NoMark => write!(f, "there is no {MARK}"),
            NoVersion::Unreadable(e) => write!(f, "{MARK} cannot be read: {e}"),
            NoVersion::Unknown => write!(f, "{MARK} holds no version"),
        }
    }
}

/// The version of the game folder `dir`.
///
/// While an apply of this app is cut off in the folder this is not to be believed: the mark
/// is changed last, so it still says the old version over files that are partly new.
pub fn version_of(dir: &Path) -> Result<Version, NoVersion> {
    let mut mark = [0; 4];
    let read = File::open(dir.join(MARK)).and_then(|mut file| file.read_exact(&mut mark));
    match read {
        Ok(()) => Version::from_mark(mark).ok_or(NoVersion::Unknown),
        Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => Err(NoVersion::NoMark),
        // Shorter than a version.
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Err(NoVersion::Unknown),
        Err(e) => Err(NoVersion::Unreadable(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mark_of_a_version_is_the_one_the_server_sends() {
        // The CRC of the four bytes, as the list of 34804 gives it.
        assert_eq!(Version(34_804).mark_crc(), 310_473_482);
        for number in [10_000, 34_100, 34_804, 65_535, 65_536, 999_999] {
            let version = Version::new(number).unwrap();
            assert_eq!(Version::from_mark(version.mark()), Some(version));
        }
    }

    #[test]
    fn what_is_no_version_is_not_taken_for_one() {
        assert_eq!(Version::new(9_999), None);
        assert_eq!(Version::new(1_000_000), None);
        for mark in [[0; 4], [0xff; 4], *b"PK\x03\x04", 34_804u32.to_le_bytes()] {
            assert_eq!(Version::from_mark(mark), None, "{mark:?}");
        }
    }
}
