//! The lists and notes of the server, and the mark that says which version is the newest.

use encoding_rs::EUC_KR;

use crate::pack::bundle;

/// The four bytes a game folder says its version with.
pub fn mark(version: u32) -> [u8; 4] {
    (!version).to_le_bytes()
}

/// The file that says which version is the newest: a bundle with the mark in it.
pub fn mark_file(version: u32) -> Vec<u8> {
    bundle([("vsn.dat", &mark(version)[..])])
}

/// What the lists give as the checksum of a file. It is worked out from its CRC-32.
fn checksum(bytes: &[u8]) -> u32 {
    (((crc32fast::hash(bytes) >> 2) ^ 0x004d_6b48) & !3) | 1
}

/// The list of a version. `first` is the CRC-32 of the first file in its bundle.
pub fn list(version: u32, first: u32) -> Vec<u8> {
    let (mark, packed) = (mark(version), mark_file(version));
    let lines = [
        ";\tMade up for tests".to_owned(),
        ";\u{c778}\u{b371}\u{c2a4}\t\u{c555}\u{cd95} \u{d30c}\u{c77c}\u{ba85}".to_owned(),
        "#INDEX\tZIP FileName\tOrigin FileName\tFile Path\tZIP File CheckSum\tOrigin File CheckSum\tZIP CRC\tFile Option"
            .to_owned(),
        format!(
            "1\tvsn.dat.gsz\tvsn.dat\t\\Online\\\t{}\t{}\t{}\t1",
            checksum(&packed),
            checksum(&mark),
            crc32fast::hash(&mark)
        ),
        format!("2\t_patchdata_{version}.gsz\t_patchdata_{version}\t\\\t819120037\t0\t{first}\t6"),
        ";EOF".to_owned(),
        String::new(),
    ];
    korean(&lines.join("\r\n"))
}

/// The notes on the versions given, the newest first.
pub fn notes(versions: impl IntoIterator<Item = u32>) -> Vec<u8> {
    let mut versions: Vec<u32> = versions.into_iter().collect();
    versions.sort_unstable_by(|a, b| b.cmp(a));
    let notes: Vec<String> = versions
        .iter()
        .map(|version| {
            format!(
                "-2026.12.30-\r\n[\u{ac70}\u{c0c1} \u{d328}\u{ce58} V{version}]\r\n1. (v{}) \u{c218}\u{c815}\r\n",
                version - 1
            )
        })
        .collect();
    korean(&notes.join("\r\n"))
}

fn korean(text: &str) -> Vec<u8> {
    EUC_KR.encode(text).0.into_owned()
}
