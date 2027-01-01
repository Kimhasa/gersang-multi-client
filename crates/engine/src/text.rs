//! The form of the small files the app keeps beside a client.
//!
//! They are lines of fields with tabs between them, and every line ends in its own CRC-32.
//! A line that was cut off by a power failure, or that someone has edited, is told from one
//! that is as it was written. The files can be read by a person, for the day one of them has
//! to be.

use std::fs;
use std::path::Path;

use crate::disk::is_missing;

/// The number of the form. It goes up when an older version of the app could no longer make
/// sense of a file. Such a file is then left alone by the older one: see [`Read::Newer`].
const FORMAT: u32 = 1;

/// What became of reading one of the files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Read<T> {
    Missing,
    /// It is not as it was written, or cannot be read at all.
    Damaged,
    /// A later version of the app wrote it.
    Newer,
    Whole(T),
}

impl<T> Read<T> {
    pub fn whole(self) -> Option<T> {
        if let Read::Whole(value) = self { Some(value) } else { None }
    }

    /// Makes something of what was read. `None` says that it makes no sense.
    pub fn and_then<U>(self, make: impl FnOnce(T) -> Option<U>) -> Read<U> {
        match self {
            Read::Missing => Read::Missing,
            Read::Damaged => Read::Damaged,
            Read::Newer => Read::Newer,
            Read::Whole(value) => make(value).map_or(Read::Damaged, Read::Whole),
        }
    }
}

pub type Lines = Vec<Vec<String>>;

/// Writes a line. A field cannot hold a tab or the end of a line: paths have neither, and
/// from anything else they are taken out.
pub fn line(fields: &[&str]) -> String {
    let mut line = String::new();
    for field in fields {
        line.extend(field.chars().map(|c| if c.is_control() { ' ' } else { c }));
        line.push('\t');
    }
    let crc = crc32fast::hash(line.as_bytes());
    line + &format!("{crc:08x}\n")
}

/// The first line of a file of the kind `kind`.
pub fn head(kind: &str) -> String {
    line(&["gmc", kind, &FORMAT.to_string()])
}

/// A whole file: the lines given, between one that says what it is and one that says that
/// nothing is missing.
pub fn page<'a>(kind: &str, lines: impl IntoIterator<Item = &'a [String]>) -> Vec<u8> {
    let (mut text, mut count) = (head(kind), 0);
    for fields in lines {
        text += &line(&fields.iter().map(String::as_str).collect::<Vec<_>>());
        count += 1;
    }
    text += &line(&["end", &count.to_string()]);
    text.into_bytes()
}

/// Reads the lines that are whole, up to the first that is not, and whether there was one.
fn lines(text: &str) -> (Lines, bool) {
    let mut lines = Vec::new();
    for line in text.split_inclusive('\n') {
        let whole = line.strip_suffix('\n').and_then(|line| line.rsplit_once('\t')).filter(|(fields, crc)| {
            let crc = u32::from_str_radix(crc, 16).ok().filter(|_| crc.len() == 8);
            // The tab in front of the CRC counts too.
            crc == Some(crc32fast::hash(&line.as_bytes()[..=fields.len()]))
        });
        let Some((fields, _)) = whole else { return (lines, true) };
        lines.push(fields.split('\t').map(str::to_owned).collect());
    }
    (lines, false)
}

/// Reads a file that is written on at its end, line by line. The last line may be cut off,
/// and whatever is behind one that is does not count. Says whether that was so.
pub fn read_log(path: &Path, kind: &str) -> Read<(Lines, bool)> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if is_missing(&e) => return Read::Missing,
        Err(_) => return Read::Damaged,
    };
    // The end may be cut off in the middle of a letter.
    let text = String::from_utf8_lossy(&bytes);
    let (mut lines, cut) = lines(&text);
    let Some([gmc, found, format]) = lines.first().map(Vec::as_slice) else { return Read::Damaged };
    if gmc != "gmc" || found != kind {
        return Read::Damaged;
    }
    match format.parse::<u32>() {
        Ok(FORMAT) => {}
        Ok(format) if format > FORMAT => return Read::Newer,
        _ => return Read::Damaged,
    }
    lines.remove(0);
    Read::Whole((lines, cut))
}

/// Reads a file that is written in one go, and is of no use unless all of it is there.
pub fn read_page(path: &Path, kind: &str) -> Read<Lines> {
    read_log(path, kind).and_then(|(mut lines, cut)| {
        let end = lines.pop().filter(|_| !cut)?;
        (end == ["end".to_owned(), lines.len().to_string()]).then_some(lines)
    })
}

/// A number that stands for some bytes: FNV-1a. It tells plans apart, and guards nothing
/// against anyone.
pub fn digest(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(fields: &[&str]) -> Vec<String> {
        fields.iter().map(|field| field.to_string()).collect()
    }

    #[test]
    fn page_that_is_cut_off_or_changed_anywhere_is_not_believed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("page");
        assert_eq!(read_page(&path, "plan"), Read::Missing);
        let written = [strings(&["a", "", "\u{ac70}\u{c0c1}.gcs"]), strings(&["b\tc\nd"])];
        let page = page("plan", written.iter().map(Vec::as_slice));
        fs::write(&path, &page).unwrap();
        assert_eq!(read_page(&path, "plan"), Read::Whole(vec![written[0].clone(), strings(&["b c d"])]));
        assert_eq!(read_page(&path, "marker"), Read::Damaged);
        for len in 0..page.len() {
            fs::write(&path, &page[..len]).unwrap();
            assert_eq!(read_page(&path, "plan"), Read::Damaged, "cut off after {len}");
        }
        for at in 0..page.len() {
            let mut changed = page.clone();
            changed[at] ^= 1;
            fs::write(&path, &changed).unwrap();
            assert!(!matches!(read_page(&path, "plan"), Read::Whole(_)), "changed at {at}");
        }
    }

    /// F17: what a later version of the app wrote is not taken for damaged.
    #[test]
    fn f17_file_of_a_later_version_is_told_apart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("journal");
        fs::write(&path, line(&["gmc", "journal", "2"]) + "something unknown").unwrap();
        assert_eq!(read_log(&path, "journal"), Read::Newer);
        assert_eq!(read_page(&path, "journal"), Read::Newer);
    }

    #[test]
    fn log_is_read_up_to_where_it_was_cut_off() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("journal");
        let (first, second) = (line(&["M", "Online/Map/a"]), line(&["M", "Online/Map/\u{ac70}"]));
        for cut in 0..=second.len() {
            let text = [head("journal").as_bytes(), first.as_bytes(), &second.as_bytes()[..cut]].concat();
            fs::write(&path, text).unwrap();
            let Read::Whole((lines, was_cut)) = read_log(&path, "journal") else { panic!("cut after {cut}") };
            assert_eq!(lines.len(), if cut == second.len() { 2 } else { 1 }, "cut after {cut}");
            assert_eq!(was_cut, cut != 0 && cut != second.len(), "cut after {cut}");
        }
    }
}
