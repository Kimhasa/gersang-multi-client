//! What is to be done to one client: which files are put into its folder, and what they are.

use gmc_game::{Bundle, GAME, GamePath, LAUNCHER, MARK, Version};

use crate::disk::Id;
use crate::text::{self, Lines, Read};

/// Why a client's files are changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// It is brought to another version, or files of its version were replaced on the server.
    Patch,
    /// It is linked, and its own files follow those of the main client.
    Fit,
    /// Files of its version were damaged. What stood in their place is kept.
    Mend,
}

impl Purpose {
    const ALL: [(Purpose, &'static str); 3] =
        [(Purpose::Patch, "patch"), (Purpose::Fit, "fit"), (Purpose::Mend, "mend")];

    pub fn text(self) -> &'static str {
        Purpose::ALL.iter().find(|(purpose, _)| *purpose == self).map_or("", |(_, text)| text)
    }

    pub fn parse(text: &str) -> Option<Purpose> {
        Purpose::ALL.iter().find(|(_, known)| *known == text).map(|(purpose, _)| *purpose)
    }
}

/// A file that is to be put into the folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planned {
    pub path: GamePath,
    pub size: u64,
    pub crc: u32,
    /// How many bytes come over the line for it.
    pub packed: u64,
    /// The version whose patch brings it. `None` for one that comes from the main client.
    pub version: Option<Version>,
}

impl Planned {
    /// The name it has while it waits. It says by itself what is in the file, so that a file
    /// that was fetched for one plan is known again by the next.
    pub fn name(&self) -> String {
        let path = text::digest(self.path.key().as_bytes()) as u32;
        format!("{:08x}-{:x}-{path:08x}", self.crc, self.size)
    }
}

impl Planned {
    pub fn line(&self) -> Vec<String> {
        vec![
            "file".to_owned(),
            self.path.as_str().to_owned(),
            self.size.to_string(),
            format!("{:08x}", self.crc),
            self.packed.to_string(),
            version_text(self.version),
        ]
    }

    pub fn parse(line: &[&str]) -> Option<Planned> {
        let ["file", path, size, crc, packed, version] = line[..] else { return None };
        Some(Planned {
            path: GamePath::new(path).ok()?,
            size: size.parse().ok()?,
            crc: u32::from_str_radix(crc, 16).ok()?,
            packed: packed.parse().ok()?,
            version: parse_version(version)?,
        })
    }
}

/// A bundle of the server as it was when files were taken from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub version: Version,
    pub len: u64,
    pub etag: Option<String>,
    /// Of its directory: see [`gmc_game::Directory::print`].
    pub print: u64,
}

impl Source {
    pub fn of(bundle: &Bundle) -> Source {
        Source {
            version: bundle.version,
            len: bundle.file.len,
            etag: bundle.file.etag.clone(),
            print: bundle.directory.print,
        }
    }

    pub fn line(&self) -> Vec<String> {
        vec![
            "bundle".to_owned(),
            self.version.to_string(),
            self.len.to_string(),
            self.etag.clone().unwrap_or_else(|| "-".to_owned()),
            format!("{:016x}", self.print),
        ]
    }

    pub fn parse(line: &[&str]) -> Option<Source> {
        let ["bundle", version, len, etag, print] = line[..] else { return None };
        Some(Source {
            version: parse_version(version)??,
            len: len.parse().ok()?,
            etag: Some(etag.to_owned()).filter(|etag| etag != "-"),
            print: u64::from_str_radix(print, 16).ok()?,
        })
    }
}

/// The CRC-32 and the length that [`Planned::name`] has put into a name.
pub fn contents_of(name: &str) -> Option<(u32, u64)> {
    let mut parts = name.split('-');
    let (crc, size, path) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || crc.len() != 8 || path.len() != 8 {
        return None;
    }
    Some((u32::from_str_radix(crc, 16).ok()?, u64::from_str_radix(size, 16).ok()?))
}

/// What is to be done to one client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub purpose: Purpose,
    /// The folder it is for. A plan that was copied along with a folder is not that of the
    /// copy.
    pub root: Id,
    /// `None` where the folder does not say its version.
    pub start: Option<Version>,
    pub target: Version,
    /// The files, in the order they are put in place.
    pub files: Vec<Planned>,
    /// The bundles they come from.
    pub sources: Vec<Source>,
}

/// When a file is put in place: those of one turn in any order, and none before all of the turn
/// before it are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Turn {
    /// They are what the game and its guard are most likely to hold, and trouble is best met
    /// before anything else was moved.
    Programs,
    Others,
    /// Until it is back in its place, nobody can start the game through it.
    Launcher,
}

impl Turn {
    pub fn of(path: &GamePath) -> Turn {
        let key = path.key();
        if key == gmc_game::fold(LAUNCHER) {
            Turn::Launcher
        } else if key == gmc_game::fold(GAME) || key.ends_with(".exe") || key.ends_with(".dll") {
            Turn::Programs
        } else {
            Turn::Others
        }
    }
}

const KIND: &str = "plan";

impl Plan {
    pub fn new(purpose: Purpose, root: Id, start: Option<Version>, target: Version, mut files: Vec<Planned>) -> Plan {
        files.sort_by_cached_key(|file| (Turn::of(&file.path), file.path.key()));
        Plan { purpose, root, start, target, files, sources: Vec::new() }
    }

    /// The file that says the version of the folder, where that changes. It is put in place
    /// behind all others.
    pub fn mark(&self) -> Option<Planned> {
        let path = GamePath::new(MARK).ok()?;
        (self.start != Some(self.target)).then(|| Planned {
            path,
            size: 4,
            crc: self.target.mark_crc(),
            packed: 0,
            version: Some(self.target),
        })
    }

    /// Everything that is put in place, in that order.
    pub fn all(&self) -> impl Iterator<Item = Planned> {
        self.files.iter().cloned().chain(self.mark())
    }

    pub fn page(&self) -> Vec<u8> {
        let head = vec![
            "for".to_owned(),
            self.purpose.text().to_owned(),
            self.root.to_string(),
            version_text(self.start),
            self.target.to_string(),
        ];
        let sources = self.sources.iter().map(Source::line);
        let files = self.files.iter().map(Planned::line);
        let lines: Lines = [head].into_iter().chain(sources).chain(files).collect();
        text::page(KIND, lines.iter().map(Vec::as_slice))
    }

    /// Tells this plan from every other.
    pub fn id(&self) -> u64 {
        text::digest(&self.page())
    }

    pub fn read(path: &std::path::Path) -> Read<Plan> {
        text::read_page(path, KIND).and_then(|lines| {
            let mut lines = lines.iter().map(|line| line.iter().map(String::as_str).collect::<Vec<_>>());
            let head = lines.next()?;
            let ["for", purpose, root, start, target] = head[..] else { return None };
            let mut plan = Plan {
                purpose: Purpose::parse(purpose)?,
                root: root.parse().ok()?,
                start: parse_version(start)?,
                target: parse_version(target)??,
                files: Vec::new(),
                sources: Vec::new(),
            };
            for line in lines {
                match Source::parse(&line) {
                    Some(source) => plan.sources.push(source),
                    None => plan.files.push(Planned::parse(&line)?),
                }
            }
            Some(plan)
        })
    }
}

/// A version in the app's own files. "-" where there is none.
pub fn version_text(version: Option<Version>) -> String {
    version.map_or("-".to_owned(), |version| version.to_string())
}

pub fn parse_version(text: &str) -> Option<Option<Version>> {
    if text == "-" { Some(None) } else { Version::new(text.parse().ok()?).map(Some) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str) -> Planned {
        Planned {
            path: GamePath::new(path).unwrap(),
            size: 5,
            crc: crc32fast::hash(path.as_bytes()),
            packed: 3,
            version: Version::new(34_804),
        }
    }

    #[test]
    fn launcher_and_mark_come_last_and_programs_first() {
        let dir = tempfile::tempdir().unwrap();
        let files = ["Run.exe", "Assets/a.AGF", "Gersang.exe", "Online/Map/x.gcs"].map(file).to_vec();
        let (start, target) = (Version::new(34_800), Version::new(34_804).unwrap());
        let plan = Plan::new(Purpose::Patch, Id::of(dir.path()).unwrap(), start, target, files);
        let order: Vec<String> = plan.all().map(|file| file.path.as_str().to_owned()).collect();
        assert_eq!(order, ["Gersang.exe", "Assets/a.AGF", "Online/Map/x.gcs", "Run.exe", MARK]);

        let path = dir.path().join("plan");
        std::fs::write(&path, plan.page()).unwrap();
        assert_eq!(Plan::read(&path), Read::Whole(plan.clone()));
        let mended = Plan { start: Some(target), ..plan.clone() };
        assert!(mended.mark().is_none() && mended.id() != plan.id());
    }

    #[test]
    fn name_of_a_waiting_file_says_what_is_in_it() {
        let (a, b) = (file("Online/Map/a.gcs"), file("Online/map/A.GCS"));
        assert_eq!(contents_of(&a.name()), Some((a.crc, 5)));
        // The same file for Windows, and so the same name if it holds the same.
        assert_eq!(Planned { crc: a.crc, ..b.clone() }.name(), a.name());
        assert_ne!(Planned { crc: a.crc, ..file("Online/Map/b.gcs") }.name(), a.name());
        for odd in ["", "a", "0-0-0", "00000000-5", "00000000-5-00000000-1", "0000000g-5-00000000"] {
            assert_eq!(contents_of(odd), None, "{odd:?}");
        }
    }
}
