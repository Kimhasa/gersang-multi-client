//! Paths of files inside a game folder, as patches name them.

use std::fmt;
use std::path::{Path, PathBuf};

/// A path inside a game folder: relative, with `/` between its parts, and safe to join to
/// the folder.
///
/// It is checked when it is made and cannot be changed after that, so whoever holds one
/// needs no check of their own. Names come from the server, and from files that lie in a game
/// folder where anyone can write; neither is to name a place outside of it.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GamePath(String);

/// A name that is not used as a path. Holds the name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadPath(pub String);

/// The longest part of a path that NTFS has room for, in the units Windows counts in.
const LONGEST_PART: usize = 255;

impl GamePath {
    pub fn new(name: &str) -> Result<GamePath, BadPath> {
        let bad = || BadPath(name.to_owned());
        let parts: Vec<&str> = name.split(['\\', '/']).collect();
        if parts.iter().any(|part| !is_plain(part)) {
            return Err(bad());
        }
        Ok(GamePath(parts.join("/")))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The path under `root`, for calls into the file system.
    pub fn under(&self, root: &Path) -> PathBuf {
        let mut path = root.to_path_buf();
        path.extend(self.parts());
        path
    }

    pub fn parts(&self) -> impl DoubleEndedIterator<Item = &str> {
        self.0.split('/')
    }

    /// The last part.
    pub fn name(&self) -> &str {
        self.0.rsplit('/').next().unwrap_or(&self.0)
    }

    /// The first part: a file at the top of the game folder, or one of its folders.
    pub fn top(&self) -> &str {
        self.0.split('/').next().unwrap_or(&self.0)
    }

    /// The folder the path is in. `None` at the top of the game folder.
    pub fn parent(&self) -> Option<GamePath> {
        self.0.rsplit_once('/').map(|(parent, _)| GamePath(parent.to_owned()))
    }

    /// The folders above the path, the topmost first.
    pub fn folders(&self) -> impl Iterator<Item = GamePath> + '_ {
        self.0.match_indices('/').map(|(at, _)| GamePath(self.0[..at].to_owned()))
    }

    /// The path of `name` in the folder this is the path of.
    pub fn join(&self, name: &str) -> Result<GamePath, BadPath> {
        GamePath::new(&format!("{}/{name}", self.0))
    }

    /// What two paths have in common that Windows takes for the same file: `Online/Map` and
    /// `Online/map` differ in nothing else.
    pub fn key(&self) -> String {
        fold(&self.0)
    }

    /// Whether the path is `folder` or lies in it, whatever the case of its letters.
    pub fn is_in(&self, folder: &str) -> bool {
        let (path, folder) = (self.key(), fold(folder));
        path.strip_prefix(&folder).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    }
}

impl fmt::Display for GamePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl fmt::Debug for GamePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0, f)
    }
}

/// `text` as Windows compares names: without regard to case.
///
/// Windows folds letter by letter, so a letter that would become two is left as it is.
pub fn fold(text: &str) -> String {
    text.chars()
        .map(|letter| {
            if letter.is_ascii() {
                return letter.to_ascii_lowercase();
            }
            let mut upper = letter.to_uppercase();
            match (upper.next(), upper.next()) {
                (Some(one), None) => one,
                _ => letter,
            }
        })
        .collect()
}

/// Whether `part` is an ordinary name of a file or folder, that Windows takes as it is
/// written and that names nothing else.
pub fn is_plain(part: &str) -> bool {
    // Short names such as `ONLINE~1` are a second spelling of a long one, which would get
    // past every check made on names.
    is_name(part) && !part.contains('~')
}

/// Whether Windows takes `part` as it is written for the name of a file or folder. It can be
/// a second name of something that has another.
pub fn is_name(part: &str) -> bool {
    !(part.is_empty()
        || part.encode_utf16().count() > LONGEST_PART
        // `.` and `..` end in a dot too. Windows drops dots and spaces at the end.
        || part.ends_with([' ', '.'])
        || is_device(part)
        || part.chars().any(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '/' | '\\')))
}

/// Whether Windows takes `part` for a device: `NUL`, and `NUL.txt` as well.
fn is_device(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let numbered = |prefix: &str| {
        stem.strip_prefix(prefix).is_some_and(|rest| {
            let mut digits = rest.chars();
            // The raised digits count as digits here.
            matches!((digits.next(), digits.next()), (Some('0'..='9' | '\u{b9}' | '\u{b2}' | '\u{b3}'), None))
        })
    };
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") || numbered("COM") || numbered("LPT")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(name: &str) -> GamePath {
        GamePath::new(name).unwrap_or_else(|_| panic!("{name:?} was refused"))
    }

    #[test]
    fn names_of_the_patches_are_taken_with_either_separator() {
        assert_eq!(ok(r"Assets\Textures\Objects\00-s(3x3).AGF").as_str(), "Assets/Textures/Objects/00-s(3x3).AGF");
        assert_eq!(ok("Gersang.exe").parent(), None);
        assert_eq!(ok(r"Online\Map\a.gcs").parent(), Some(ok("Online/Map")));
        assert_eq!(ok("Online/Map/a.gcs").folders().collect::<Vec<_>>(), [ok("Online"), ok("Online/Map")]);
        assert_eq!(
            (ok("Online/Map/a.gcs").name().to_owned(), ok("Online/Map").top().to_owned()),
            ("a.gcs".into(), "Online".into())
        );
        assert_eq!(ok("거상/한글 이름.txt").as_str(), "거상/한글 이름.txt");
    }

    /// W09: a name that is short for another, or that Windows reads as something else, would
    /// get past every check made on names.
    #[test]
    fn w09_names_that_lead_elsewhere_are_refused() {
        for name in [
            "",
            "/",
            r"\Online\a",
            "a//b",
            "a/",
            "..",
            r"..\a",
            r"Online\..\..\a",
            ".",
            "a/./b",
            r"C:\a",
            "C:a",
            "a:b",
            r"\\server\share\a",
            r"\\?\C:\a",
            "ONLINE~1/vsn.dat",
            "LONGNA~1.AGF",
            "NUL",
            "nul.txt",
            "Online/CON",
            "com1.gcs",
            "LPT9",
            "COM\u{b9}",
            "aux/x",
            "PRN.tar.gz",
            "a.",
            "a ",
            "Online./x",
            "a\tb",
            "a\nb",
            "a\0b",
            "a*",
            "a?",
            "a|b",
            "a<b",
            "a>b",
            "a\"b",
        ] {
            assert_eq!(GamePath::new(name), Err(BadPath(name.to_owned())), "{name:?} was taken");
        }
        for name in ["Console.gcs", "Null.gcs", "COM10.gcs", "Com.gcs", "LPT.txt", "a.b.c", ".a"] {
            ok(name);
        }
        let part = |len: usize| "n".repeat(len);
        ok(&part(255));
        assert!(GamePath::new(&part(256)).is_err() && GamePath::new(&format!("a/{}/b", part(256))).is_err());
    }

    #[test]
    fn paths_that_differ_only_in_case_have_one_key() {
        assert_eq!(ok("Online/Map/map.gcs").key(), ok(r"Online\map\MAP.gcs").key());
        assert_ne!(ok("Online/Map1").key(), ok("Online/Map").key());
        assert!(ok("online/MAP/x.gcs").is_in("Online/Map") && ok("Online/Map").is_in("online/map"));
        assert!(!ok("Online/Map2/x.gcs").is_in("Online/Map") && !ok("Online").is_in("Online/Map"));
        // Letters outside of ASCII fold one by one, and one that would become two stays.
        assert_eq!(fold("\u{e9}"), fold("\u{c9}"));
        assert_eq!(fold("stra\u{df}e"), "stra\u{df}e");
    }
}
