//! The log of the app: a small file for when something has to be found out later. It says what
//! went wrong and never with whom: no names, no IDs, no addresses of this PC.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// How large the file may be before it is begun anew. The one before it is kept.
const MOST: u64 = 512 * 1024;

static FILE: Mutex<Option<PathBuf>> = Mutex::new(None);

fn before(file: &Path) -> PathBuf {
    file.with_extension("old.txt")
}

/// Has lines go to `file` from now on. Until then they go nowhere.
pub fn begin(file: PathBuf) {
    *crate::app::held(&FILE) = Some(file);
}

/// Has them go nowhere again, and removes those that are in `file`.
pub fn forget(file: &Path) {
    let mut own = crate::app::held(&FILE);
    *own = None;
    for file in [file.to_owned(), before(file)] {
        let _ = fs::remove_file(file);
    }
}

pub fn line(text: &str) {
    #[cfg(debug_assertions)]
    eprintln!("{text}");
    let own = crate::app::held(&FILE);
    let Some(file) = &*own else { return };
    if fs::metadata(file).is_ok_and(|about| about.len() > MOST) {
        let _ = fs::rename(file, before(file));
    }
    if let Ok(mut out) = OpenOptions::new().create(true).append(true).open(file) {
        // One write for the whole line: two threads at once do not mix theirs.
        let _ = out.write_all(format!("{} {} {text}\r\n", crate::day::Day::today(), crate::day::clock()).as_bytes());
    }
}
