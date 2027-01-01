//! A folder that something else has changed after a patch was cut off in it.
//!
//! Its files can be of two versions, and nobody has written down which is of which. So it is
//! neither patched nor started before each of them was held against what the server has for
//! the version the folder says it is of. The folder is marked until then, so that nothing
//! that is cut off in between makes it look whole.

use crate::disk;
use crate::hands::Hands;
use crate::ours::Ours;
use crate::reason::Reason;
use crate::text;

pub fn is_mixed(ours: &Ours) -> Result<bool, Reason> {
    let found = disk::look(&ours.mixed()).map_err(|e| Reason::disk("looking at the app's own files", &e))?;
    Ok(found.is_some())
}

/// Fails where the folder is such a one.
pub fn refused(ours: &Ours) -> Result<(), Reason> {
    if is_mixed(ours)? { Err(Reason::ChangedOutside) } else { Ok(()) }
}

pub fn mark(ours: &Ours, hands: &Hands) -> Result<(), Reason> {
    if is_mixed(ours)? {
        return Ok(());
    }
    // What counts is that it is there.
    hands.write(&ours.mixed(), &text::page("mixed", [])).map_err(|e| Reason::disk("marking the folder", &e))
}

/// All files of the folder are what they should be.
pub fn unmark(ours: &Ours, hands: &Hands) -> Result<(), Reason> {
    hands.remove_file(&ours.mixed()).map_err(|e| Reason::disk("removing a mark", &e))
}
