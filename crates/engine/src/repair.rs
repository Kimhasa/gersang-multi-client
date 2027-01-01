//! Mending the files that a check has found damaged.
//!
//! It takes the same way as a patch: the files are laid ready, checked, and put in place with
//! a journal, all of them or none. It differs in where the files come from, and in that every
//! file whose place is taken is kept: one that differs from the server's need not be damaged.

use std::path::Path;

use gmc_game::{Stop, Version};

use crate::apply::{Site, holds};
use crate::basis::{Basis, Due};
use crate::catalog::Catalog;
use crate::check::{ClientCheck, Mend, can_be_checked, can_only_be_kept};
use crate::client::{Kind, Slot};
use crate::folder::Form;
use crate::hands::Hands;
use crate::host::Host;
use crate::meter::Meter;
use crate::mixed;
use crate::names::Names;
use crate::needs::{FromMain, Goal, Task, is_own};
use crate::patch::{Patching, Work};
use crate::plan::{Plan, Purpose};
use crate::reason::Reason;
use crate::run::{Job, Run, Until};

#[cfg(test)]
mod tests;

/// Whether files that cannot be fetched by themselves are mended too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocks {
    Fetch,
    Leave,
}

/// Puts the files that [`crate::check`] has found damaged in place anew. What stood there is
/// kept until [`crate::forget_kept`] is called: a file that differs from the server's need
/// not be damaged.
///
/// Files that are what they should be by now are left alone. Going on after a pause, or after
/// some of the clients failed, is the same call again.
pub fn repair(job: &Job, found: &[ClientCheck], blocks: Blocks, host: &dyn Host) -> Run {
    let (hands, meter) = (Hands::new(host), Meter::new(host));
    let stop = || host.stop();
    let slots: Vec<Slot> = found.iter().filter(|client| !client.damaged.is_empty()).map(|client| client.slot).collect();
    let mut work = Patching::new(job, slots, Until::Applied, Work::Mend { found, blocks }, &hands, &meter, &stop);
    work.go();
    work.end()
}

/// A client whose files are to be mended.
pub struct Sick<'a> {
    pub form: &'a Form,
    pub site: &'a Site<'a>,
    /// See [`crate::mixed`].
    pub is_mixed: bool,
    pub found: &'a ClientCheck,
}

/// What mending a client comes to.
pub struct Cure {
    pub goal: Goal,
    /// Whether some of what was found is left as it is, or some files could not be looked into.
    pub is_partial: bool,
}

impl Sick<'_> {
    /// The version whose files these are to be.
    pub fn version(&self) -> Result<Version, Reason> {
        if let Some(broken) = self.form.broken.as_ref().filter(|broken| !can_be_checked(broken, self.is_mixed)) {
            return Err(Reason::Broken(broken.clone()));
        }
        // What was found says nothing about another version.
        self.found.version.filter(|_| self.found.version == self.form.version).ok_or(Reason::ChangedOutside)
    }

    /// Works out which files have to be put in place.
    pub fn cure(
        &self,
        blocks: Blocks,
        basis: &Basis,
        catalog: &Catalog,
        main: Option<&Path>,
        stop: Stop,
    ) -> Result<Cure, Reason> {
        let version = self.version()?;
        let root = &self.site.root;
        let (mut names, mut files, mut is_partial) = (Names::new(root), Vec::new(), self.found.unread > 0);
        for damage in &self.found.damaged {
            if stop() {
                return Err(Reason::Stopped);
            }
            let Some(due) = basis.get(&damage.path) else { continue };
            if let (Kind::Linked, Some(main)) = (self.form.kind, main)
                && !is_own(&mut names, root, main, &due.file.path)?
            {
                continue;
            }
            let spot = names.find(&due.file.path)?;
            if spot.there.is_some() && (!due.is_fixed() || self.is_right(basis, due)) {
                continue;
            }
            if blocks == Blocks::Leave && matches!(damage.mend, Mend::Block { .. }) {
                is_partial = true;
                continue;
            }
            files.push(due.file.clone());
        }
        if files.is_empty() {
            return Ok(Cure { goal: Goal::UpToDate(version), is_partial });
        }
        let mut versions: Vec<Version> = files.iter().filter_map(|file| file.version).collect();
        versions.sort_unstable();
        versions.dedup();
        let mut plan = Plan::new(Purpose::Mend, self.site.id, Some(version), version, files);
        plan.sources = catalog.sources(&versions);
        let task = Task { plan, from_main: FromMain::Nothing, is_renewal: false, notes: Vec::new() };
        Ok(Cure { goal: Goal::Do(task), is_partial })
    }

    /// Whether a file is what it should be by now. One that cannot be read is not.
    fn is_right(&self, basis: &Basis, due: &Due) -> bool {
        let path = due.file.path.under(&self.site.root);
        basis.contents(due).any(|(size, crc)| holds(&path, size, crc).unwrap_or(false))
    }
}

/// Makes a folder that something else has changed after a cut off patch ready to be mended.
/// What that patch has left is given up, but for files that are just what is needed.
pub fn make_way(site: &Site, plan: Option<&Plan>, basis: &Basis) -> Result<(), Reason> {
    mixed::mark(&site.ours, site.hands)?;
    site.give_up(plan, &|path| can_only_be_kept(basis, path))
}
