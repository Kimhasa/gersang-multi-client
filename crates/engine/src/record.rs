//! What was last applied to a client, kept among the app's own data.
//!
//! The server was seen to put up a patch a second time with other files in it. A client that
//! had the first one says it is up to date, and only this record tells that it is not. A
//! record that is lost, or that is of an older state of the folder, costs nothing but that.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

use gmc_game::Version;

use crate::disk::Id;
use crate::hands::Hands;
use crate::plan::{Plan, Planned, Source};
use crate::text::{self, Lines};

/// How many of the newest patches are remembered. Older ones were never put up again.
pub const REMEMBERED: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    root: Id,
    pub version: Version,
    /// The patches, the newest first.
    pub sources: Vec<Source>,
    pub files: Vec<Planned>,
}

const KIND: &str = "applied";

fn path_of(records: &Path, root: Id) -> PathBuf {
    records.join(format!("applied-{root}"))
}

impl Record {
    /// What was applied to the folder `root`, which is of the version `version` now.
    pub fn read(records: &Path, root: Id, version: Version) -> Option<Record> {
        let lines = text::read_page(&path_of(records, root), KIND).whole()?;
        let mut lines = lines.iter().map(|line| line.iter().map(String::as_str).collect::<Vec<_>>());
        let ["of", folder, of_version] = lines.next()?[..] else { return None };
        let of_version = Version::new(of_version.parse().ok()?)?;
        let mut record =
            Record { root: folder.parse().ok()?, version: of_version, sources: Vec::new(), files: Vec::new() };
        for line in lines {
            if let Some(source) = Source::parse(&line) {
                record.sources.push(source);
            } else {
                record.files.push(Planned::parse(&line)?);
            }
        }
        (record.root == root && record.version == version).then_some(record)
    }

    /// Writes down that `plan` was applied. What is known of the patches before it is kept
    /// as long as it can matter.
    pub fn note(records: &Path, plan: &Plan, hands: &Hands) -> io::Result<()> {
        let mut record =
            Record { root: plan.root, version: plan.target, sources: plan.sources.clone(), files: plan.files.clone() };
        if let Some(old) = plan.start.and_then(|start| Record::read(records, plan.root, start)) {
            let replaced: HashSet<String> = plan.files.iter().map(|file| file.path.key()).collect();
            record.files.extend(old.files.into_iter().filter(|file| !replaced.contains(&file.path.key())));
            let known: Vec<Version> = plan.sources.iter().map(|source| source.version).collect();
            record.sources.extend(old.sources.into_iter().filter(|source| !known.contains(&source.version)));
        }
        record.sources.sort_by_key(|source| std::cmp::Reverse(source.version));
        record.sources.truncate(REMEMBERED);
        record.files.retain(|file| record.sources.iter().any(|source| Some(source.version) == file.version));

        let head = vec!["of".to_owned(), record.root.to_string(), record.version.to_string()];
        let sources = record.sources.iter().map(Source::line);
        let files = record.files.iter().map(Planned::line);
        let lines: Lines = [head].into_iter().chain(sources).chain(files).collect();
        hands.folders(records)?;
        hands.write(&path_of(records, record.root), &text::page(KIND, lines.iter().map(Vec::as_slice)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::Purpose;
    use crate::testing::Caller;
    use gmc_game::GamePath;

    fn v(number: u32) -> Version {
        Version::new(number).unwrap()
    }

    fn plan(root: Id, start: u32, target: u32, files: &[(&str, u32)]) -> Plan {
        let planned = |(path, version): &(&str, u32)| Planned {
            path: GamePath::new(path).unwrap(),
            size: 5,
            crc: *version,
            packed: 3,
            version: Some(v(*version)),
        };
        let mut plan = Plan::new(Purpose::Patch, root, Some(v(start)), v(target), files.iter().map(planned).collect());
        let source = |version| Source { version: v(version), len: 9, etag: Some("\"a:9\"".to_owned()), print: 7 };
        plan.sources = vec![source(target)];
        plan
    }

    #[test]
    fn newest_patches_are_remembered_across_several_runs() {
        let dir = tempfile::tempdir().unwrap();
        let (caller, records) = (Caller::new(), dir.path().join("app/records"));
        let (hands, root) = (Hands::new(&caller), Id::of(dir.path()).unwrap());
        let note = |start, target, files: &[(&str, u32)]| {
            Record::note(&records, &plan(root, start, target, files), &hands).unwrap();
            let record = Record::read(&records, root, v(target)).unwrap();
            let files: Vec<(String, u32)> = record.files.iter().map(|file| (file.path.to_string(), file.crc)).collect();
            (record.sources.iter().map(|source| source.version.number()).collect::<Vec<_>>(), files)
        };
        let own = |files: &[(&str, u32)]| files.iter().map(|(path, crc)| (path.to_string(), *crc)).collect::<Vec<_>>();
        assert_eq!(
            note(34_800, 34_801, &[("a", 34_801), ("b", 34_801)]),
            (vec![34_801], own(&[("a", 34_801), ("b", 34_801)]))
        );
        assert_eq!(
            note(34_801, 34_803, &[("A", 34_803)]),
            (vec![34_803, 34_801], own(&[("A", 34_803), ("b", 34_801)]))
        );
        note(34_803, 34_804, &[("c", 34_804)]);
        let (versions, files) = note(34_804, 34_805, &[("d", 34_805)]);
        assert_eq!(versions, [34_805, 34_804, 34_803]);
        assert_eq!(files, own(&[("d", 34_805), ("c", 34_804), ("A", 34_803)]));

        // Something else has patched the folder since.
        assert_eq!(Record::read(&records, root, v(34_806)), None);
        // What came before is not known to be in the folder any more.
        assert_eq!(note(34_810, 34_811, &[("e", 34_811)]), (vec![34_811], own(&[("e", 34_811)])));
    }
}
