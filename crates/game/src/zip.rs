//! What is in a bundle: the directory at the end of its ZIP file.
//!
//! It is read here and not by a library, because a library takes whatever a ZIP file may be.
//! The bundles are all of one plain kind, and one that is not is refused whole: see
//! [`crate::manifest`] for why.

use std::collections::HashSet;

use crate::path::GamePath;

/// A file in a bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: GamePath,
    /// How long the file is once unpacked.
    pub size: u64,
    /// How many bytes it takes up in the bundle, without its header.
    pub packed: u64,
    /// The CRC-32 of the unpacked file.
    pub crc: u32,
    pub method: Method,
    /// When the file was last changed, as ZIP files write it down.
    pub time: DosTime,
    /// Where its header begins, and where the header of the next file does: everything of
    /// this file is between the two.
    pub at: u64,
    pub end: u64,
    flags: u16,
    /// Its name as it is written in the bundle.
    name: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Stored,
    Deflated,
}

/// What a bundle holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Directory {
    /// The files, in the order they lie in the bundle.
    pub entries: Vec<Entry>,
    /// Tells this directory from every other: its length and its CRC-32. Two bundles with
    /// the same one hold the same files.
    pub print: u64,
}

/// A bundle of a kind that is not known. Says what about it is not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unknown(pub String);

fn unknown<T>(detail: impl Into<String>) -> Result<T, Unknown> {
    Err(Unknown(detail.into()))
}

/// Where the directory of a bundle is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub at: u64,
    pub len: u64,
    count: usize,
}

/// How much of the end of a bundle is asked for first. The directories of all bundles so far
/// but the largest few fit into it, and those take one more request.
pub const TAIL: u64 = 64 << 10;

const END_LEN: usize = 22;
const ENTRY_LEN: usize = 46;
const HEADER_LEN: usize = 30;

/// Far beyond any bundle so far (1,902 files, 175 KB), and little enough to hold in memory.
const MOST_ENTRIES: usize = 100_000;
const LONGEST_DIRECTORY: u64 = 16 << 20;

/// What deflate can do at best. A file that claims to grow more than this when unpacked was
/// not packed by it.
const BEST_RATIO: u64 = 1032;

/// The flags an entry may carry: how hard the packer tried (1 and 2), sizes that follow the
/// file (3), and a name in UTF-8 (11). Any other says that the file is encrypted, or is
/// something newer than this.
const KNOWN_FLAGS: u16 = 0b1000_0000_1110;
const SIZES_FOLLOW: u16 = 1 << 3;
const UTF8: u16 = 1 << 11;

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

/// Finds the directory of a bundle that is `len` bytes long and ends with `tail`.
pub fn find(tail: &[u8], len: u64) -> Result<Place, Unknown> {
    // A comment may follow the end record. No bundle has one, but one would change nothing.
    let last = tail.len().checked_sub(END_LEN);
    let found = last.and_then(|last| {
        (0..=last).rev().find(|at| {
            tail[*at..].starts_with(b"PK\x05\x06") && at + END_LEN + usize::from(u16_at(tail, at + 20)) == tail.len()
        })
    });
    let Some(at) = found else { return unknown("no end of a ZIP file") };
    let end = &tail[at..];
    let end_at = len - (tail.len() - at) as u64;
    if at >= 20 && tail[at - 20..].starts_with(b"PK\x06\x07") {
        return unknown("a ZIP64 file");
    }
    if (u16_at(end, 4), u16_at(end, 6)) != (0, 0) || u16_at(end, 8) != u16_at(end, 10) {
        return unknown("a ZIP file in several parts");
    }
    let (count, len, at) = (usize::from(u16_at(end, 10)), u64::from(u32_at(end, 12)), u64::from(u32_at(end, 16)));
    if count == usize::from(u16::MAX) || len == u64::from(u32::MAX) || at == u64::from(u32::MAX) {
        return unknown("a ZIP64 file");
    }
    if count == 0 || count > MOST_ENTRIES || len > LONGEST_DIRECTORY {
        return unknown(format!("a directory of {count} files and {len} bytes"));
    }
    if at + len != end_at {
        return unknown("the directory is not where it is said to be");
    }
    Ok(Place { at, len, count })
}

/// Reads the directory of a bundle: the bytes that [`find`] said it is in.
pub fn read(place: Place, bytes: &[u8]) -> Result<Directory, Unknown> {
    if bytes.len() as u64 != place.len {
        return unknown("the directory is cut off");
    }
    let mut entries = Vec::with_capacity(place.count);
    let mut keys = HashSet::with_capacity(place.count);
    let mut rest = bytes;
    for _ in 0..place.count {
        if rest.len() < ENTRY_LEN || !rest.starts_with(b"PK\x01\x02") {
            return unknown("the directory holds something else than files");
        }
        let field = |at| usize::from(u16_at(rest, at));
        let len = ENTRY_LEN + field(28) + field(30) + field(32);
        if rest.len() < len {
            return unknown("the directory is cut off");
        }
        let entry = read_entry(&rest[..len], place.at)?;
        if !keys.insert(entry.path.key()) {
            return unknown(format!("{} is in it twice", entry.path));
        }
        entries.push(entry);
        rest = &rest[len..];
    }
    if !rest.is_empty() {
        return unknown("the directory is longer than its files");
    }

    entries.sort_by_key(|entry| entry.at);
    // Whatever is between one file and the next belongs to the first of them.
    for at in 0..entries.len() {
        let end = entries.get(at + 1).map_or(place.at, |next| next.at);
        let entry = &mut entries[at];
        if entry.at + (HEADER_LEN + entry.name.len()) as u64 + entry.packed > end {
            return unknown(format!("{} runs into the next file", entry.path));
        }
        entry.end = end;
    }
    let print = (place.len << 32) | u64::from(crc32fast::hash(bytes));
    Ok(Directory { entries, print })
}

fn read_entry(bytes: &[u8], directory_at: u64) -> Result<Entry, Unknown> {
    let name = &bytes[ENTRY_LEN..ENTRY_LEN + usize::from(u16_at(bytes, 28))];
    let flags = u16_at(bytes, 8);
    let shown = String::from_utf8_lossy(name);
    if flags & !KNOWN_FLAGS != 0 {
        return unknown(format!("{shown} has the flags {flags:#06x}"));
    }
    // Without the flag nothing says which letters the bytes outside of ASCII are.
    let text = std::str::from_utf8(name).ok().filter(|text| text.is_ascii() || flags & UTF8 != 0);
    let Some(path) = text.and_then(|text| GamePath::new(text).ok()) else {
        return unknown(format!("the name {shown:?}"));
    };
    let method = match u16_at(bytes, 10) {
        0 => Method::Stored,
        8 => Method::Deflated,
        other => return unknown(format!("{path} is packed by method {other}")),
    };
    let (packed, size, at) = (u32_at(bytes, 20), u32_at(bytes, 24), u32_at(bytes, 42));
    if [packed, size, at].contains(&u32::MAX) || u16_at(bytes, 34) != 0 {
        return unknown(format!("{path} is in a ZIP64 file or in another part"));
    }
    // What made the entry, and in the upper half of the attributes what Unix thinks it is.
    let (made_by, attributes) = (bytes[5], u32_at(bytes, 38));
    let kind = (attributes >> 16) & 0xf000;
    if attributes & 0x10 != 0 || (made_by == 3 && ![0, 0x8000].contains(&kind)) {
        return unknown(format!("{path} is not an ordinary file"));
    }
    let (packed, size, at) = (u64::from(packed), u64::from(size), u64::from(at));
    let fits = match method {
        Method::Stored => size == packed,
        Method::Deflated => size <= packed.saturating_mul(BEST_RATIO),
    };
    if !fits || at >= directory_at {
        return unknown(format!("{path} is said to be {size} bytes, packed into {packed}"));
    }
    let time = DosTime(u32_at(bytes, 12));
    let crc = u32_at(bytes, 16);
    Ok(Entry { path, size, packed, crc, method, time, at, end: at, flags, name: name.to_vec() })
}

impl Entry {
    /// How long the header in front of the file is at the least.
    pub const HEADER: usize = HEADER_LEN;

    /// Reads the header in front of the file, of which `bytes` holds what has arrived.
    /// Answers how long it is, or `None` while it is not all there.
    ///
    /// The header says once more what the directory says. The two have to agree: where they
    /// do not, the bundle is damaged or is being replaced this moment.
    pub fn check_header(&self, bytes: &[u8]) -> Result<Option<usize>, Unknown> {
        if bytes.len() < HEADER_LEN {
            return Ok(None);
        }
        let name_len = usize::from(u16_at(bytes, 26));
        let len = HEADER_LEN + name_len + usize::from(u16_at(bytes, 28));
        let method = match self.method {
            Method::Stored => 0,
            Method::Deflated => 8,
        };
        let sizes = (u32_at(bytes, 14), u64::from(u32_at(bytes, 18)), u64::from(u32_at(bytes, 22)));
        let same_sizes =
            sizes == (self.crc, self.packed, self.size) || (self.flags & SIZES_FOLLOW != 0 && sizes == (0, 0, 0));
        let same = bytes.starts_with(b"PK\x03\x04")
            && u16_at(bytes, 6) == self.flags
            && u16_at(bytes, 8) == method
            && same_sizes
            && name_len == self.name.len()
            && self.at + len as u64 + self.packed <= self.end;
        if !same {
            return unknown(format!("{} has another header than the directory says", self.path));
        }
        if bytes.len() < len {
            return Ok(None);
        }
        if bytes[HEADER_LEN..HEADER_LEN + name_len] != self.name[..] {
            return unknown(format!("{} has another name in its header", self.path));
        }
        Ok(Some(len))
    }
}

/// A date and time as ZIP files write it down: to two seconds, and without saying where it
/// is that late.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DosTime(pub u32);

impl DosTime {
    /// Seconds since 1970, taking the time for that of a clock in Korea, where the bundles
    /// are made. `None` for what is no date.
    pub fn since_1970(self) -> Option<u64> {
        let (time, date) = (self.0 & 0xffff, self.0 >> 16);
        let (year, month, day) = (1980 + (date >> 9), (date >> 5) & 15, date & 31);
        let (hour, minute, second) = (time >> 11, (time >> 5) & 63, (time & 31) * 2);
        if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 59 {
            return None;
        }
        let seconds = days_since_1970(year, month, day) * 86_400 + u64::from(hour * 3600 + minute * 60 + second);
        seconds.checked_sub(9 * 3600)
    }
}

/// How many days after the first of January 1970 a date is.
pub(crate) fn days_since_1970(year: u32, month: u32, day: u32) -> u64 {
    // Counted from March, so that the day a leap year has more is the last of the year.
    let (year, month) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    let day_of_year = (153 * month + 2) / 5 + day - 1;
    u64::from(365 * year + year / 4 - year / 100 + year / 400 + day_of_year) - 719_468
}
