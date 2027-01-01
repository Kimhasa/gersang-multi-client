//! The list the server has for every version: which files the version consists of.
//!
//! Every list seen so far names the same two files, and what its last column means is not
//! known. So exactly that is taken and nothing else: a list with another file, another
//! column or another option is one whose meaning would have to be guessed at.

use encoding_rs::EUC_KR;

use crate::error::ServerError;
use crate::version::Version;

/// What the list of a version says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub version: Version,
    /// The CRC-32 of the first file in the version's bundle. It ties the bundle to the list.
    pub first_crc: u32,
}

/// The name of the bundle that holds the files of `version`.
pub fn bundle_name(version: Version) -> String {
    format!("_patchdata_{version}.gsz")
}

const COLUMNS: &str =
    "#INDEX\tZIP FileName\tOrigin FileName\tFile Path\tZIP File CheckSum\tOrigin File CheckSum\tZIP CRC\tFile Option";
const END: &str = ";EOF";

/// Whether `bytes` are a list that was cut off on the way, and not one of an unknown form:
/// it begins as a list does and has no end.
pub(crate) fn is_cut_off(bytes: &[u8]) -> bool {
    let text = String::from_utf8_lossy(bytes);
    text.starts_with(';') && text.trim_end().lines().last().is_none_or(|line| line != END)
}

/// Reads the list the server gave for `version`.
pub fn parse(version: Version, bytes: &[u8]) -> Result<Manifest, ServerError> {
    let unknown = |detail: String| ServerError::form(version, format!("list: {detail}"));
    let (text, broken) = EUC_KR.decode_without_bom_handling(bytes);
    if broken {
        return Err(unknown("not Korean text".to_owned()));
    }
    let mut lines = text.trim_end().lines();
    if lines.next_back() != Some(END) {
        return Err(unknown(format!("does not end with {END}")));
    }
    let mut lines = lines.filter(|line| !line.starts_with(';'));
    if lines.next() != Some(COLUMNS) {
        return Err(unknown("other columns".to_owned()));
    }
    let rows: Vec<&str> = lines.collect();
    let [mark, bundle] = rows[..] else {
        return Err(unknown(format!("{} files", rows.len())));
    };

    // The mark's CRC is worked out from the version asked for, so a list that some cache on
    // the way gives for another version is found out here.
    let [_, "vsn.dat.gsz", "vsn.dat", r"\Online\", packed, original, crc, "1"] = columns(mark)[..] else {
        return Err(unknown(format!("first file is {mark:?}")));
    };
    let numbers = (number(packed), number(original), number(crc));
    if !matches!(numbers, (Some(_), Some(_), Some(crc)) if crc == version.mark_crc()) {
        return Err(unknown("the mark is not that of this version".to_owned()));
    }

    let name = bundle_name(version);
    let stem = name.trim_end_matches(".gsz");
    match columns(bundle)[..] {
        [_, zip, original, "\\", packed, "0", crc, "6"] if zip == name && original == stem => {
            match (number(packed), number(crc)) {
                (Some(_), Some(first_crc)) => Ok(Manifest { version, first_crc }),
                _ => Err(unknown(format!("second file is {bundle:?}"))),
            }
        }
        _ => Err(unknown(format!("second file is {bundle:?}"))),
    }
}

fn columns(row: &str) -> Vec<&str> {
    row.split('\t').collect()
}

fn number(text: &str) -> Option<u32> {
    // `parse` would take a leading plus as well.
    if text.bytes().all(|b| b.is_ascii_digit()) { text.parse().ok() } else { None }
}

/// The versions the server's notes tell of, the newest first: every `[... V34804]` on a line
/// of its own.
///
/// The notes are written by people for people, so they say nothing for certain. They are
/// used as evidence that a version was there once, never that one was not.
pub fn versions_in_notes(bytes: &[u8]) -> Vec<Version> {
    let (text, _) = EUC_KR.decode_without_bom_handling(bytes);
    text.lines()
        .filter_map(|line| line.trim().strip_prefix('[')?.strip_suffix(']')?.rsplit_once(" V"))
        .filter_map(|(_, version)| Version::new(number(version.trim())?))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const V: Version = Version::new(34_804).unwrap();

    /// The list of 34804 as the server sent it, but for the path in its second line.
    fn real() -> String {
        [
            ";\tBased on Gersang Text DB Common Parser System V1.0 (2004. 06. 08. Optimized by actdoll)",
            ";\tFilename: made up",
            ";\u{c778}\u{b371}\u{c2a4}\t\u{c555}\u{cd95} \u{d30c}\u{c77c}\u{ba85}",
            COLUMNS,
            "1\tvsn.dat.gsz\tvsn.dat\t\\Online\\\t430075001\t82655113\t310473482\t1",
            "2\t_patchdata_34804.gsz\t_patchdata_34804\t\\\t819120037\t0\t3056700687\t6",
            ";EOF",
            "",
        ]
        .join("\r\n")
    }

    fn read(text: &str) -> Result<Manifest, ServerError> {
        parse(V, &EUC_KR.encode(text).0)
    }

    #[test]
    fn list_of_a_version_is_read() {
        assert_eq!(read(&real()), Ok(Manifest { version: V, first_crc: 3_056_700_687 }));
        // Nor does it matter how the lines end, or that something is said in a comment.
        assert!(read(&real().replace("\r\n", "\n")).is_ok());
        assert!(read(&real().replace("#INDEX", ";more\r\n#INDEX")).is_ok());
    }

    #[test]
    fn list_of_any_other_form_is_refused() {
        for (from, to, what) in [
            ("\t1\r\n2", "\t2\r\n2", "another option of the mark"),
            ("\t6\r\n", "\t7\r\n", "another option of the bundle"),
            ("\t0\t3056700687", "\t5\t3056700687", "a checksum where there was none"),
            ("\t6\r\n", "\t6\t1\r\n", "one more column"),
            ("310473482", "310473483", "the mark of another version"),
            ("_patchdata_34804.gsz", "_patchdata_34803.gsz", "the bundle of another version"),
            ("\\Online\\", "\\Online\\Map\\", "another folder"),
            (";EOF", "3\tx.gsz\tx\t\\\t1\t1\t1\t6\r\n;EOF", "one more file"),
            ("File Option", "File Options", "another name of a column"),
            ("819120037", "-1", "a checksum that is no number"),
            (";EOF\r\n", "", "no end"),
        ] {
            let text = real().replacen(from, to, 1);
            assert_ne!(text, real(), "{what}");
            assert!(matches!(read(&text), Err(ServerError::UnknownForm { version: Some(V), .. })), "{what} was taken");
        }
        let row = real().lines().nth(5).unwrap().to_owned();
        assert!(read(&real().replace(&format!("{row}\r\n"), "")).is_err(), "a list without a bundle was taken");
        for page in ["<html><body>404</body></html>", "", ";EOF"] {
            assert!(read(page).is_err());
        }
        assert!(parse(V, b"\xff\xff\xff\r\n;EOF").is_err());
    }

    #[test]
    fn list_that_was_cut_off_is_told_from_one_of_another_form() {
        let whole = real();
        assert!(!is_cut_off(whole.as_bytes()));
        assert!(is_cut_off(&whole.as_bytes()[..whole.len() / 2]) && is_cut_off(&whole.as_bytes()[..3]));
        assert!(!is_cut_off(b"<html></html>"));
    }

    #[test]
    fn versions_are_found_in_the_notes_by_their_headings() {
        let notes = "-2026.12.30-\r\n[\u{ac70}\u{c0c1} \u{d328}\u{ce58} V34804]\r\n1. text\r\n [\u{ac70}\u{c0c1} \u{d328}\u{ce58} V34803] \r\n\
                     - mended (v34402)\r\n- V34801 is named here\r\n[no version]\r\n[x V12]\r\n";
        let numbers: Vec<u32> = versions_in_notes(&EUC_KR.encode(notes).0).iter().map(|v| v.number()).collect();
        assert_eq!(numbers, [34_804, 34_803]);
    }
}
