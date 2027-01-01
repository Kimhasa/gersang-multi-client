//! What is in the full install: the list at the end of the 7z file the game is installed
//! from.
//!
//! The list is read without fetching the file, which is 17 GB long. It gives the size and
//! the CRC-32 of every file, so it is also what the files of an installed game are checked
//! against where no patch has replaced them.
//!
//! As with the bundles, only the one kind of file seen so far is taken: every block packed
//! by LZMA2 and nothing else.

use std::io::Read;
use std::ops::Range;

use crate::error::ServerError;
use crate::net::RemoteFile;
use crate::path::{GamePath, fold};
use crate::version::{MARK, Version};

/// The full install, as its list describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Install {
    pub file: RemoteFile,
    /// The parts the files are packed in. Each unpacks by itself.
    pub blocks: Vec<Block>,
    /// Every file, those of one block together and in the order they come out of it. Files
    /// without contents come last.
    pub files: Vec<Packed>,
    /// The folders that are listed, those among them that hold nothing as well.
    pub folders: Vec<GamePath>,
}

/// A part of the install that unpacks by itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    /// Where it is in the 7z file.
    pub at: u64,
    pub packed: u64,
    pub size: u64,
    /// How much of what was unpacked before the decoder has to look back on.
    pub dictionary: u32,
    /// Its files, by their places in [`Install::files`].
    pub files: Range<usize>,
}

/// A file of the full install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packed {
    pub path: GamePath,
    pub size: u64,
    pub crc: u32,
    /// When it was last changed, in the units of Windows: 100 ns since 1601.
    pub modified: Option<u64>,
}

impl Install {
    /// The version the game is of once it is installed: the one whose mark is in it.
    pub fn version(&self) -> Option<Version> {
        let mark = self.files.iter().find(|file| file.path.key() == fold(MARK) && file.size == 4)?;
        // The list has the checksum of the mark and not the mark itself. No two versions have
        // one in common.
        std::iter::successors(Some(Version::LAYOUT), |version| version.next())
            .find(|version| version.mark_crc() == mark.crc)
    }
}

/// The beginning of a 7z file says where its list is, and is this long.
pub(crate) const START: u64 = 32;

/// Far beyond the list there is (647 KB, 7.4 MB unpacked), and little enough for the memory.
const LONGEST_LIST: u64 = 64 << 20;
const MOST_FILES: u64 = 1_000_000;
const MOST_BLOCKS: u64 = 10_000;
/// The largest dictionary 7-Zip offers. A decoder needs as much memory.
const LARGEST_DICTIONARY: u32 = 1 << 30;

type Parsed<T> = Result<T, String>;

pub(crate) fn unknown(detail: impl std::fmt::Display) -> ServerError {
    ServerError::form(None, format!("full install: {detail}"))
}

/// Reads the first bytes of the 7z file, which is `len` bytes long: where the list is.
pub(crate) fn list_place(start: &[u8], len: u64) -> Parsed<Checked> {
    let mut bytes = Bytes(start);
    if bytes.take(6)? != b"7z\xbc\xaf\x27\x1c" {
        return Err("not a 7z file".to_owned());
    }
    bytes.take(2)?;
    let crc = bytes.u32()?;
    if crc32fast::hash(bytes.0) != crc {
        return Err("its first bytes are damaged".to_owned());
    }
    let (at, size, crc) = (bytes.u64()?, bytes.u64()?, bytes.u32()?);
    Checked { at: START.saturating_add(at), size, crc }.inside(len)
}

/// Bytes of the 7z file, and the CRC-32 they have to have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Checked {
    pub at: u64,
    pub size: u64,
    pub crc: u32,
}

impl Checked {
    fn inside(self, len: u64) -> Parsed<Checked> {
        if self.size == 0 || self.size > LONGEST_LIST || self.at.saturating_add(self.size) > len {
            return Err(format!("a list of {} bytes at {}", self.size, self.at));
        }
        Ok(self)
    }

    pub(crate) fn matches(&self, bytes: &[u8]) -> bool {
        bytes.len() as u64 == self.size && crc32fast::hash(bytes) == self.crc
    }
}

/// How the list itself is packed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PackedList {
    pub at: u64,
    pub packed: u64,
    size: u64,
    properties: u8,
    dictionary: u32,
    crc: u32,
}

/// Reads what the end of the 7z file says of the list: that it is packed, and how.
pub(crate) fn packed_list(end: &[u8], len: u64) -> Parsed<PackedList> {
    let mut bytes = Bytes(end);
    if bytes.byte()? != ENCODED_HEADER {
        return Err("a list that is not packed".to_owned());
    }
    let streams = streams(&mut bytes)?;
    let [folder] = &streams.folders[..] else { return Err("a list in several blocks".to_owned()) };
    let Coder::Lzma { properties, dictionary } = folder.coder else {
        return Err("a list that LZMA did not pack".to_owned());
    };
    let (Some(crc), &[packed]) = (folder.crc, &streams.packed[..]) else {
        return Err("a list without a checksum".to_owned());
    };
    let place = Checked { at: START.saturating_add(streams.at), size: packed, crc }.inside(len)?;
    if folder.size > LONGEST_LIST {
        return Err(format!("a list of {} bytes", folder.size));
    }
    Ok(PackedList { at: place.at, packed, size: folder.size, properties, dictionary, crc })
}

impl PackedList {
    pub(crate) fn unpack(&self, bytes: &[u8]) -> Parsed<Vec<u8>> {
        let mut list = Vec::with_capacity(self.size as usize);
        lzma_rust2::LzmaReader::new_with_props(bytes, self.size, self.properties, self.dictionary, None)
            .map_err(|e| e.to_string())
            .and_then(|reader| reader.take(self.size + 1).read_to_end(&mut list).map_err(|e| e.to_string()))
            .map_err(|e| format!("its list does not unpack: {e}"))?;
        if list.len() as u64 != self.size || crc32fast::hash(&list) != self.crc {
            return Err("its list is damaged".to_owned());
        }
        Ok(list)
    }
}

/// Reads the unpacked list of the 7z file `file`.
pub(crate) fn parse(file: RemoteFile, list: &[u8]) -> Parsed<Install> {
    let mut bytes = Bytes(list);
    if bytes.byte()? != HEADER || bytes.byte()? != MAIN_STREAMS {
        return Err("a list of another kind".to_owned());
    }
    let streams = streams(&mut bytes)?;
    if bytes.byte()? != FILES {
        return Err("a list without files".to_owned());
    }
    let items = files(&mut bytes)?;
    if bytes.byte()? != END {
        return Err("a list that goes on behind the files".to_owned());
    }

    if streams.packed.len() != streams.folders.len() {
        return Err("a block in several parts".to_owned());
    }
    let mut at = START.saturating_add(streams.at);
    let mut blocks = Vec::with_capacity(streams.folders.len());
    let mut contents = Vec::new();
    for (folder, packed) in streams.folders.iter().zip(&streams.packed) {
        let Coder::Lzma2 { dictionary } = folder.coder else {
            return Err("a block that LZMA2 did not pack".to_owned());
        };
        let first = contents.len();
        for (size, crc) in &folder.contents {
            contents.push((*size, crc.ok_or("a file without a checksum")?));
        }
        let sum = folder.contents.iter().try_fold(0u64, |sum, (size, _)| sum.checked_add(*size));
        if sum != Some(folder.size) || at.saturating_add(*packed) > file.len {
            return Err("a block that does not add up".to_owned());
        }
        blocks.push(Block { at, packed: *packed, size: folder.size, dictionary, files: first..contents.len() });
        at += packed;
    }

    // The files are listed in the order their contents come in, with those that have none in
    // between.
    let (mut files, mut empty, mut folders) = (Vec::with_capacity(items.len()), Vec::new(), Vec::new());
    let mut contents = contents.into_iter();
    let mut keys = std::collections::HashSet::with_capacity(items.len());
    for item in items {
        let path = GamePath::new(&item.name).map_err(|bad| format!("the name {:?}", bad.0))?;
        if item.kind == Kind::Odd || !keys.insert(path.key()) {
            return Err(format!("{path} is in it twice, or is no ordinary file"));
        }
        match item.kind {
            Kind::Folder => folders.push(path),
            Kind::Empty => empty.push(Packed { path, size: 0, crc: 0, modified: item.modified }),
            _ => {
                let (size, crc) = contents.next().ok_or("more files than contents")?;
                files.push(Packed { path, size, crc, modified: item.modified });
            }
        }
    }
    if contents.next().is_some() {
        return Err("more contents than files".to_owned());
    }
    files.append(&mut empty);
    Ok(Install { file, blocks, files, folders })
}

// What the parts of a list begin with. The names are those of the 7z format.
const END: u8 = 0x00;
const HEADER: u8 = 0x01;
const MAIN_STREAMS: u8 = 0x04;
const FILES: u8 = 0x05;
const PACK_INFO: u8 = 0x06;
const UNPACK_INFO: u8 = 0x07;
const SUBSTREAMS: u8 = 0x08;
const SIZE: u8 = 0x09;
const CRC: u8 = 0x0a;
const FOLDER: u8 = 0x0b;
const UNPACK_SIZE: u8 = 0x0c;
const STREAM_COUNT: u8 = 0x0d;
const EMPTY_STREAM: u8 = 0x0e;
const EMPTY_FILE: u8 = 0x0f;
const ANTI: u8 = 0x10;
const NAMES: u8 = 0x11;
const MODIFIED: u8 = 0x14;
const ENCODED_HEADER: u8 = 0x17;

/// The bytes of a list that are still to be read.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, count: usize) -> Parsed<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count).ok_or("a list that is cut off")?;
        self.0 = rest;
        Ok(taken)
    }

    fn byte(&mut self) -> Parsed<u8> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Parsed<u32> {
        Ok(self.take(4)?.iter().rev().fold(0, |value, byte| (value << 8) | u32::from(*byte)))
    }

    fn u64(&mut self) -> Parsed<u64> {
        Ok(self.take(8)?.iter().rev().fold(0, |value, byte| (value << 8) | u64::from(*byte)))
    }

    /// A number in the way 7z writes them: the ones at the top of the first byte say how
    /// many bytes follow it, and what is left of that byte is the highest part.
    fn number(&mut self) -> Parsed<u64> {
        let first = self.byte()?;
        let more = first.leading_ones() as usize;
        let low = self.take(more)?.iter().rev().fold(0, |value, byte| (value << 8) | u64::from(*byte));
        let high = if more >= 7 { 0 } else { u64::from(first & (0x7f >> more)) };
        Ok(low | if more >= 8 { 0 } else { high << (8 * more) })
    }

    fn count(&mut self, most: u64) -> Parsed<usize> {
        match self.number()? {
            count if count <= most => Ok(count as usize),
            count => Err(format!("a list with {count} things of a kind")),
        }
    }

    /// Yes and no for `count` things, eight to a byte.
    fn bits(&mut self, count: usize) -> Parsed<Vec<bool>> {
        let bytes = self.take(count.div_ceil(8))?;
        Ok((0..count).map(|at| bytes[at / 8] & (0x80 >> (at % 8)) != 0).collect())
    }

    /// The same, with a byte in front that says yes for all of them.
    fn defined(&mut self, count: usize) -> Parsed<Vec<bool>> {
        if self.byte()? != 0 { Ok(vec![true; count]) } else { self.bits(count) }
    }

    fn checksums(&mut self, count: usize) -> Parsed<Vec<Option<u32>>> {
        self.defined(count)?.into_iter().map(|there| there.then(|| self.u32()).transpose()).collect()
    }
}

#[derive(Debug, Clone, Copy)]
enum Coder {
    Lzma { properties: u8, dictionary: u32 },
    Lzma2 { dictionary: u32 },
}

/// What the format calls a folder: a block, with what comes out of it.
struct Folder {
    coder: Coder,
    size: u64,
    crc: Option<u32>,
    contents: Vec<(u64, Option<u32>)>,
}

struct Streams {
    at: u64,
    packed: Vec<u64>,
    folders: Vec<Folder>,
}

fn streams(bytes: &mut Bytes) -> Parsed<Streams> {
    if bytes.byte()? != PACK_INFO {
        return Err("a list without packed parts".to_owned());
    }
    let at = bytes.number()?;
    let count = bytes.count(MOST_BLOCKS)?;
    let mut packed = Vec::new();
    loop {
        match bytes.byte()? {
            END => break,
            SIZE => packed = (0..count).map(|_| bytes.number()).collect::<Parsed<_>>()?,
            CRC => drop(bytes.checksums(count)?),
            other => return Err(format!("{other:#x} among the packed parts")),
        }
    }
    if packed.len() != count {
        return Err("packed parts without sizes".to_owned());
    }

    if bytes.byte()? != UNPACK_INFO || bytes.byte()? != FOLDER {
        return Err("a list without blocks".to_owned());
    }
    let count = bytes.count(MOST_BLOCKS)?;
    if bytes.byte()? != 0 {
        return Err("blocks that are described elsewhere".to_owned());
    }
    let coders = (0..count).map(|_| coder(bytes)).collect::<Parsed<Vec<_>>>()?;
    if bytes.byte()? != UNPACK_SIZE {
        return Err("blocks without sizes".to_owned());
    }
    let mut folders = Vec::with_capacity(count);
    for coder in coders {
        folders.push(Folder { coder, size: bytes.number()?, crc: None, contents: Vec::new() });
    }
    loop {
        match bytes.byte()? {
            END => break,
            CRC => {
                for (folder, crc) in folders.iter_mut().zip(bytes.checksums(count)?) {
                    folder.crc = crc;
                }
            }
            other => return Err(format!("{other:#x} among the blocks")),
        }
    }

    match bytes.byte()? {
        END => {
            for folder in &mut folders {
                folder.contents = vec![(folder.size, folder.crc)];
            }
        }
        SUBSTREAMS => {
            substreams(bytes, &mut folders)?;
            if bytes.byte()? != END {
                return Err("blocks that go on behind their files".to_owned());
            }
        }
        other => return Err(format!("{other:#x} behind the blocks")),
    }
    Ok(Streams { at, packed, folders })
}

fn coder(bytes: &mut Bytes) -> Parsed<Coder> {
    // One coder, that takes one stream and gives one: the byte then holds nothing but the
    // length of its name and whether it has properties.
    let (count, flags) = (bytes.number()?, bytes.byte()?);
    if count != 1 || flags & 0xf0 != 0x20 {
        return Err("a block that several methods packed".to_owned());
    }
    let name = bytes.take(usize::from(flags & 0x0f))?;
    let len = bytes.count(16)?;
    let properties = bytes.take(len)?;
    let coder = match (name, properties) {
        ([0x03, 0x01, 0x01], [properties, dictionary @ ..]) if dictionary.len() == 4 => {
            let dictionary = Bytes(dictionary).u32()?;
            Coder::Lzma { properties: *properties, dictionary }
        }
        ([0x21], [size @ 0..=40]) => {
            // Two sizes to every power of two, from 4 KB up.
            let dictionary = if *size == 40 { u32::MAX } else { (2 | u32::from(size & 1)) << (size / 2 + 11) };
            Coder::Lzma2 { dictionary }
        }
        _ => return Err(format!("the method {name:02x?}")),
    };
    let (Coder::Lzma { dictionary, .. } | Coder::Lzma2 { dictionary }) = coder;
    if dictionary > LARGEST_DICTIONARY {
        return Err(format!("a dictionary of {dictionary} bytes"));
    }
    Ok(coder)
}

/// Reads how each block divides into files.
fn substreams(bytes: &mut Bytes, folders: &mut [Folder]) -> Parsed<()> {
    let mut next = bytes.byte()?;
    let mut counts = vec![1; folders.len()];
    if next == STREAM_COUNT {
        for count in &mut counts {
            *count = bytes.count(MOST_FILES)?;
        }
        next = bytes.byte()?;
    }
    let with_sizes = next == SIZE;
    for (folder, count) in folders.iter_mut().zip(&counts) {
        // The last size is not written down: it is what is left of the block.
        let mut left = folder.size;
        for _ in 1..*count {
            let size = if with_sizes { bytes.number()? } else { return Err("files without sizes".to_owned()) };
            left = left.checked_sub(size).ok_or("files that are longer than their block")?;
            folder.contents.push((size, None));
        }
        if *count > 0 {
            folder.contents.push((left, None));
        }
    }
    if with_sizes {
        next = bytes.byte()?;
    }
    // A block that is one file has said its checksum already.
    let known = |folder: &Folder| folder.contents.len() == 1 && folder.crc.is_some();
    let missing = folders.iter().filter(|folder| !known(folder)).map(|folder| folder.contents.len()).sum();
    let mut checksums = Vec::new();
    while next != END {
        match next {
            CRC => checksums = bytes.checksums(missing)?,
            other => return Err(format!("{other:#x} among the files of a block")),
        }
        next = bytes.byte()?;
    }
    let mut checksums = checksums.into_iter();
    for folder in folders {
        if known(folder) {
            folder.contents[0].1 = folder.crc;
            continue;
        }
        for (_, crc) in &mut folder.contents {
            *crc = checksums.next().flatten();
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    File,
    Empty,
    Folder,
    /// Something that is to be deleted. An install has no use for that.
    Odd,
}

struct Item {
    name: String,
    kind: Kind,
    modified: Option<u64>,
}

fn files(bytes: &mut Bytes) -> Parsed<Vec<Item>> {
    let count = bytes.count(MOST_FILES)?;
    let mut items: Vec<Item> =
        (0..count).map(|_| Item { name: String::new(), kind: Kind::File, modified: None }).collect();
    loop {
        let property = bytes.byte()?;
        if property == END {
            return Ok(items);
        }
        let len = bytes.count(LONGEST_LIST)?;
        let mut bytes = Bytes(bytes.take(len)?);
        let empty = items.iter().filter(|item| item.kind != Kind::File).count();
        match property {
            EMPTY_STREAM => {
                for (item, empty) in items.iter_mut().zip(bytes.bits(count)?) {
                    // A folder, unless a later property says it is a file without contents.
                    item.kind = if empty { Kind::Folder } else { Kind::File };
                }
            }
            EMPTY_FILE | ANTI => {
                let marked = bytes.bits(empty)?;
                for (item, marked) in items.iter_mut().filter(|item| item.kind != Kind::File).zip(marked) {
                    if marked {
                        item.kind = if property == ANTI { Kind::Odd } else { Kind::Empty };
                    }
                }
            }
            NAMES => {
                if bytes.byte()? != 0 {
                    return Err("names that are written elsewhere".to_owned());
                }
                let units: Vec<u16> = bytes.0.as_chunks().0.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
                let mut names = units.split(|unit| *unit == 0);
                for item in &mut items {
                    let name = names.next().ok_or("fewer names than files")?;
                    item.name = String::from_utf16(name).map_err(|_| "a name that is not text")?;
                }
            }
            MODIFIED => {
                let there = bytes.defined(count)?;
                if bytes.byte()? != 0 {
                    return Err("times that are written elsewhere".to_owned());
                }
                for (item, there) in items.iter_mut().zip(there) {
                    item.modified = there.then(|| bytes.u64()).transpose()?;
                }
            }
            // Attributes, other times and room that is left free. Nothing depends on them.
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_read_as_7z_writes_them() {
        for (bytes, value) in [
            (&[0x00][..], 0),
            (&[0x7f], 127),
            (&[0x80, 0x80], 128),
            (&[0xbf, 0xff], 0x3fff),
            (&[0xc0, 0x00, 0x40], 0x4000),
            (&[0xe1, 0x02, 0x03, 0x04], 0x0104_0302),
            (&[0xfe, 1, 2, 3, 4, 5, 6, 7], 0x07_0605_0403_0201),
            (&[0xff, 1, 2, 3, 4, 5, 6, 7, 8], 0x0807_0605_0403_0201),
        ] {
            assert_eq!(Bytes(bytes).number(), Ok(value), "{bytes:02x?}");
        }
        assert!(Bytes(&[0xff, 1, 2]).number().is_err());
    }

    #[test]
    fn what_is_no_7z_file_is_refused() {
        assert!(list_place(b"PK\x03\x04", 100).is_err() && list_place(&[0; 32], 100).is_err());
        let mut start = b"7z\xbc\xaf\x27\x1c\x00\x04".to_vec();
        let mut place = Vec::new();
        place.extend(1000u64.to_le_bytes());
        place.extend(41u64.to_le_bytes());
        place.extend(7u32.to_le_bytes());
        start.extend(crc32fast::hash(&place).to_le_bytes());
        start.extend(&place);
        assert_eq!(list_place(&start, 1073), Ok(Checked { at: 1032, size: 41, crc: 7 }));
        // Said to be behind the end of the file, or damaged.
        assert!(list_place(&start, 1072).is_err());
        start[20] ^= 1;
        assert!(list_place(&start, 5000).is_err());
    }
}
