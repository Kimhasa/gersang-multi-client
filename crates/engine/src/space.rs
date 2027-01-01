//! Whether the drives have room for what is to be written.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::disk::Volume;
use crate::host::Host;
use crate::reason::Reason;

/// What is left free on a drive. Windows and the other programs on the PC need some too, and
/// what is counted here is not all there is to a file.
pub const MARGIN: u64 = 256 << 20;

/// Files that are to be written somewhere.
pub struct Want {
    pub dir: PathBuf,
    pub sizes: Vec<u64>,
}

/// Finds out for each of `wants`, in this order, whether there is room for it beside those
/// before it that there is room for. One that does not fit does not keep those behind it
/// from fitting.
pub fn check(wants: &[Want], host: &dyn Host) -> Vec<Result<(), Reason>> {
    // By the names of the drives, for one drive can be reached by several paths.
    let mut taken: HashMap<String, u64> = HashMap::new();
    wants
        .iter()
        .map(|want| {
            let volume = Volume::of(&want.dir).map_err(|e| Reason::disk("asking about the drive", &e))?;
            let needed: u64 = want.sizes.iter().map(|size| volume.room_for(*size)).sum();
            if needed == 0 {
                return Ok(());
            }
            let free = host.room(&want.dir, volume.free);
            let before = taken.entry(volume.name).or_insert(MARGIN);
            if *before + needed > free {
                let left = free.saturating_sub(*before - MARGIN);
                return Err(Reason::NotEnoughSpace { drive: volume.root, needed: needed + MARGIN, free: left });
            }
            *before += needed;
            Ok(())
        })
        .collect()
}

/// The reason for an error met while writing to `dir`.
pub fn reason_of(dir: &Path, what: &str, e: &std::io::Error) -> Reason {
    if crate::disk::is_full(e)
        && let Ok(volume) = Volume::of(dir)
    {
        // How much more it would have taken is not known here.
        return Reason::NotEnoughSpace { drive: volume.root, needed: volume.free + MARGIN, free: volume.free };
    }
    crate::ours::no_rights(what, e)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Caller;

    #[test]
    fn clients_are_given_room_in_turn() {
        let dir = tempfile::tempdir().unwrap();
        let want = |mib: u64| Want { dir: dir.path().join("not/there/yet"), sizes: vec![mib << 20] };
        let caller = Caller::new();
        caller.give_room(MARGIN + (100 << 20));
        let found = check(&[want(60), want(50), want(40), want(1), want(0)], &caller);
        assert_eq!(found.iter().map(Result::is_ok).collect::<Vec<_>>(), [true, false, true, false, true]);
        assert!(
            matches!(&found[1], Err(Reason::NotEnoughSpace { needed, free, .. })
                if *needed == MARGIN + (50 << 20) && *free == MARGIN + (40 << 20)),
            "{found:?}"
        );
        // A file takes up whole steps of the drive.
        caller.give_room(MARGIN + 1000);
        assert!(check(&[Want { dir: dir.path().to_path_buf(), sizes: vec![1] }], &caller)[0].is_err());
    }
}
