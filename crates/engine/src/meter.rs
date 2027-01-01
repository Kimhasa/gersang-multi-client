//! How far the work is, for whoever draws it.

use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::host::{Event, Host, Progress, Stage};

/// Nobody sees more changes than this.
const BETWEEN: Duration = Duration::from_millis(40);

/// Counts what is done and tells the caller of it.
pub struct Meter<'a> {
    host: &'a dyn Host,
    state: Mutex<State>,
}

struct State {
    progress: Progress,
    /// The part of all the work that the present stage takes up.
    from: f64,
    to: f64,
    told: Instant,
}

impl<'a> Meter<'a> {
    pub fn new(host: &'a dyn Host) -> Meter<'a> {
        let state = State { progress: Progress::default(), from: 0.0, to: 0.0, told: Instant::now() };
        Meter { host, state: Mutex::new(state) }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Goes on to the next stage, which has so many bytes and files to it. `share` says how
    /// much of the work that is left it takes, from 0 to 1. That is a guess, and any will do:
    /// what is told never goes back.
    pub fn stage(&self, stage: Stage, total: u64, of_files: u32, share: f64) {
        let progress = {
            let mut state = self.state();
            state.from = state.to;
            state.to += (1.0 - state.to) * share.clamp(0.0, 1.0);
            let overall = state.from.max(state.progress.overall);
            state.progress = Progress { done: 0, total, files: 0, of_files, overall };
            state.told = Instant::now();
            state.progress
        };
        self.host.event(Event::Stage(stage));
        self.host.event(Event::Progress(progress));
    }

    /// So many bytes and files more are done.
    pub fn add(&self, bytes: u64, files: u32) {
        let progress = {
            let mut state = self.state();
            let (from, to) = (state.from, state.to);
            let progress = &mut state.progress;
            // What is done twice counts once.
            progress.done = (progress.done + bytes).min(progress.total);
            progress.files = (progress.files + files).min(progress.of_files);
            let part = match (progress.total, progress.of_files) {
                (0, 0) => 1.0,
                (0, all) => f64::from(progress.files) / f64::from(all),
                (total, _) => progress.done as f64 / total as f64,
            };
            progress.overall = progress.overall.max(from + (to - from) * part);
            let is_all = progress.done == progress.total && progress.files == progress.of_files;
            let progress = *progress;
            if !is_all && state.told.elapsed() < BETWEEN {
                return;
            }
            state.told = Instant::now();
            progress
        };
        self.host.event(Event::Progress(progress));
    }

    /// Everything is done.
    pub fn end(&self) {
        let progress = {
            let mut state = self.state();
            state.progress.overall = 1.0;
            state.progress
        };
        self.host.event(Event::Progress(progress));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Caller;

    #[test]
    fn progress_never_goes_back() {
        let caller = Caller::new();
        let meter = Meter::new(&caller);
        meter.stage(Stage::Plan, 0, 0, 0.02);
        meter.stage(Stage::Download, 1000, 10, 0.8);
        for _ in 0..10 {
            meter.add(100, 1);
        }
        // Planned anew, with more to do than before.
        meter.stage(Stage::Download, 5000, 20, 0.8);
        meter.add(9000, 30);
        meter.stage(Stage::Place, 0, 0, 0.5);
        meter.end();
        let told = caller.progress();
        assert!(told.windows(2).all(|pair| pair[0].overall <= pair[1].overall), "{told:?}");
        assert!(told.iter().all(|now| now.done <= now.total && now.files <= now.of_files && now.overall <= 1.0));
        assert_eq!(told.last().unwrap().overall, 1.0);
    }
}
