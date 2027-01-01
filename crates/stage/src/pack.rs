//! ZIP files as the game's server has them.

use std::io::Write;

use flate2::Compression;
use flate2::write::DeflateEncoder;

/// 2026-12-30 21:00:02, for every file whose time does not matter.
pub const TIME: u32 = ((46 << 9 | 12 << 5 | 30) << 16) | (21 << 11 | 1);

/// A file of a bundle as it is about to be written, for tests that want one that is odd.
/// What is changed here is changed both in front of the file and in the directory.
#[derive(Debug, Clone)]
pub struct Raw {
    pub name: Vec<u8>,
    pub flags: u16,
    pub method: u16,
    pub time: u32,
    pub crc: u32,
    pub size: u32,
    pub made_by: u16,
    pub attributes: u32,
    pub packed: Vec<u8>,
}

/// Packs files into a bundle, in the order given: deflated, with backslashes in the names
/// and nothing that a ZIP file could have beyond that.
pub fn bundle<'a>(files: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> Vec<u8> {
    bundle_with(files, |_| {})
}

/// [`bundle`], with each file changed by `change` before it is written.
pub fn bundle_with<'a>(
    files: impl IntoIterator<Item = (&'a str, &'a [u8])>,
    mut change: impl FnMut(&mut Raw),
) -> Vec<u8> {
    let (mut out, mut directory, mut count) = (Vec::new(), Vec::new(), 0u16);
    for (path, bytes) in files {
        let mut raw = Raw {
            name: path.replace('/', "\\").into_bytes(),
            flags: 0,
            method: 8,
            time: TIME,
            crc: crc32fast::hash(bytes),
            size: bytes.len() as u32,
            made_by: 0,
            attributes: 0,
            packed: deflate(bytes),
        };
        change(&mut raw);
        let at = out.len() as u32;
        // What the head of the file and its place in the directory have in common.
        let mut common = Vec::new();
        for field in [20, raw.flags, raw.method] {
            common.extend(field.to_le_bytes());
        }
        for field in [raw.time, raw.crc, raw.packed.len() as u32, raw.size] {
            common.extend(field.to_le_bytes());
        }
        common.extend((raw.name.len() as u16).to_le_bytes());
        common.extend(0u16.to_le_bytes());

        out.extend(b"PK\x03\x04");
        out.extend(&common);
        out.extend(&raw.name);
        out.extend(&raw.packed);

        directory.extend(b"PK\x01\x02");
        directory.extend(raw.made_by.to_le_bytes());
        directory.extend(&common);
        // No comment, the first part of the file, no inner attributes.
        directory.extend([0; 6]);
        directory.extend(raw.attributes.to_le_bytes());
        directory.extend(at.to_le_bytes());
        directory.extend(&raw.name);
        count += 1;
    }
    let at = out.len() as u32;
    out.extend(&directory);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend(count.to_le_bytes());
    out.extend(count.to_le_bytes());
    out.extend((directory.len() as u32).to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend([0; 2]);
    out
}

fn deflate(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = DeflateEncoder::new(Vec::with_capacity(bytes.len() / 2 + 64), Compression::new(1));
    encoder.write_all(bytes).and_then(|()| encoder.finish()).expect("writing to memory does not fail")
}
