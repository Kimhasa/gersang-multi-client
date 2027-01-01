//! A 7z file as the game is installed from: files packed together into blocks by LZMA2, and
//! the list of them, packed by LZMA, at the end.

use std::io::Write;

use lzma_rust2::{Lzma2Options, Lzma2Writer, LzmaOptions, LzmaWriter};

use crate::game::Files;

/// The dictionary of the blocks, and how 7z writes its size down.
const DICTIONARY: u32 = 1 << 20;
const DICTIONARY_CODE: u8 = 16;

/// 2026-12-29 12:00:00 UTC, in the units of Windows.
const TIME: u64 = 134_114_616_000_000_000;

/// Packs `files` into blocks of at least `block` bytes each, but for the last.
pub fn install(files: &Files, block: usize) -> Vec<u8> {
    let (empty, full): (Vec<_>, Vec<_>) = files.iter().partition(|(_, bytes)| bytes.is_empty());
    let mut blocks: Vec<Vec<&Vec<u8>>> = Vec::new();
    let mut room = 0;
    for (_, bytes) in &full {
        if room == 0 {
            blocks.push(Vec::new());
            room = block;
        }
        blocks.last_mut().expect("there is one by now").push(bytes);
        room = room.saturating_sub(bytes.len());
    }
    let packed: Vec<Vec<u8>> = blocks.iter().map(|files| pack(files)).collect();

    let mut list = vec![0x01, 0x04];
    packed_parts(&mut list, 0, &packed);
    list.extend([0x07, 0x0b]);
    number(&mut list, blocks.len() as u64);
    list.push(0);
    for _ in &blocks {
        // One method with one property: LZMA2 and the size of its dictionary.
        list.extend([1, 0x21, 0x21, 1, DICTIONARY_CODE]);
    }
    list.push(0x0c);
    for files in &blocks {
        number(&mut list, files.iter().map(|bytes| bytes.len() as u64).sum());
    }
    list.push(0);
    list.extend([0x08, 0x0d]);
    blocks.iter().for_each(|files| number(&mut list, files.len() as u64));
    list.push(0x09);
    for files in &blocks {
        files[..files.len() - 1].iter().for_each(|bytes| number(&mut list, bytes.len() as u64));
    }
    list.extend([0x0a, 1]);
    blocks.iter().flatten().for_each(|bytes| list.extend(crc32fast::hash(bytes).to_le_bytes()));
    list.extend([0, 0]);
    list.push(0x05);

    // Every folder is listed as well, those above others first.
    let mut folders: Vec<&str> =
        files.keys().flat_map(|path| path.match_indices('/').map(|(at, _)| &path[..at])).collect();
    folders.sort_unstable();
    folders.dedup();
    let names: Vec<&str> =
        full.iter().chain(&empty).map(|(path, _)| path.as_str()).chain(folders.iter().copied()).collect();
    let without = names.len() - full.len();
    number(&mut list, names.len() as u64);
    property(&mut list, 0x0e, &bits(names.len(), |at| at >= full.len()));
    property(&mut list, 0x0f, &bits(without, |at| at < empty.len()));
    let mut units = vec![0];
    for name in &names {
        name.encode_utf16().chain([0]).for_each(|unit| units.extend(unit.to_le_bytes()));
    }
    property(&mut list, 0x11, &units);
    let mut times = vec![1, 0];
    names.iter().for_each(|_| times.extend(TIME.to_le_bytes()));
    property(&mut list, 0x14, &times);
    list.extend([0, 0]);

    let options = LzmaOptions { dict_size: 1 << 16, ..LzmaOptions::with_preset(1) };
    let mut writer = LzmaWriter::new_no_header(Vec::new(), &options, false).expect("the options are sound");
    writer.write_all(&list).expect("writing to memory does not fail");
    let properties = writer.props();
    let packed_list = writer.finish().expect("writing to memory does not fail");

    let mut out = vec![0; 32];
    packed.iter().for_each(|bytes| out.extend(bytes));
    let list_at = out.len() as u64 - 32;
    out.extend(&packed_list);
    let mut end = vec![0x17];
    packed_parts(&mut end, list_at, &[packed_list]);
    end.extend([0x07, 0x0b, 1, 0, 1, 0x23, 0x03, 0x01, 0x01, 5, properties]);
    end.extend((1u32 << 16).to_le_bytes());
    end.push(0x0c);
    number(&mut end, list.len() as u64);
    end.extend([0x0a, 1]);
    end.extend(crc32fast::hash(&list).to_le_bytes());
    end.extend([0, 0]);

    let mut place = Vec::new();
    place.extend((out.len() as u64 - 32).to_le_bytes());
    place.extend((end.len() as u64).to_le_bytes());
    place.extend(crc32fast::hash(&end).to_le_bytes());
    out[..8].copy_from_slice(b"7z\xbc\xaf\x27\x1c\x00\x04");
    out[8..12].copy_from_slice(&crc32fast::hash(&place).to_le_bytes());
    out[12..32].copy_from_slice(&place);
    out.extend(end);
    out
}

fn pack(files: &[&Vec<u8>]) -> Vec<u8> {
    let mut options = Lzma2Options::with_preset(1);
    options.lzma_options.dict_size = DICTIONARY;
    let mut writer = Lzma2Writer::new(Vec::new(), options);
    files.iter().for_each(|bytes| writer.write_all(bytes).expect("writing to memory does not fail"));
    writer.finish().expect("writing to memory does not fail")
}

fn packed_parts(out: &mut Vec<u8>, at: u64, parts: &[Vec<u8>]) {
    out.push(0x06);
    number(out, at);
    number(out, parts.len() as u64);
    out.push(0x09);
    parts.iter().for_each(|part| number(out, part.len() as u64));
    out.push(0);
}

fn property(out: &mut Vec<u8>, kind: u8, bytes: &[u8]) {
    out.push(kind);
    number(out, bytes.len() as u64);
    out.extend(bytes);
}

fn bits(count: usize, set: impl Fn(usize) -> bool) -> Vec<u8> {
    let mut bytes = vec![0; count.div_ceil(8)];
    (0..count).filter(|at| set(*at)).for_each(|at| bytes[at / 8] |= 0x80 >> (at % 8));
    bytes
}

/// Writes a number as 7z does: the ones at the top of the first byte say how many follow.
fn number(out: &mut Vec<u8>, value: u64) {
    let more = (0..8).find(|more| value < 1 << (7 * (more + 1))).unwrap_or(8);
    let first = if more == 8 { 0xff } else { !(0xffu8 >> more) | (value >> (8 * more)) as u8 };
    out.push(first);
    out.extend(&value.to_le_bytes()[..more as usize]);
}
