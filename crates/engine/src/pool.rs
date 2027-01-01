//! Doing many small things at once. Opening, copying and flushing files is mostly waiting,
//! for the disk or for whatever looks at every file that is touched.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// How many threads work on the files of one disk. More of them gain nothing, and keep the
/// PC busy that the user goes on using.
pub fn threads() -> usize {
    std::thread::available_parallelism().map_or(4, |count| count.get()).clamp(2, 8)
}

/// Does `act` for every item. The first failure ends it, and comes back once those that were
/// under way are done.
pub fn each<T: Sync, E: Send>(items: &[T], threads: usize, act: impl Fn(&T) -> Result<(), E> + Sync) -> Result<(), E> {
    if items.len() < 2 || threads < 2 {
        return items.iter().try_for_each(act);
    }
    let (next, failed) = (AtomicUsize::new(0), Mutex::new(None));
    std::thread::scope(|scope| {
        for _ in 0..threads.min(items.len()) {
            scope.spawn(|| {
                while let Some(item) = items.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if let Err(e) = act(item) {
                        // Takes the rest of the work away from the others.
                        next.store(items.len(), Ordering::Relaxed);
                        failed.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get_or_insert(e);
                        return;
                    }
                }
            });
        }
    });
    failed.into_inner().unwrap_or_else(|poisoned| poisoned.into_inner()).map_or(Ok(()), Err)
}

/// [`each`], with what `act` makes of every item, in the order of the items.
pub fn map<T: Sync, U: Send, E: Send>(
    items: &[T],
    threads: usize,
    act: impl Fn(&T) -> Result<U, E> + Sync,
) -> Result<Vec<U>, E> {
    let made: Vec<Mutex<Option<U>>> = items.iter().map(|_| Mutex::new(None)).collect();
    let places: Vec<(&T, &Mutex<Option<U>>)> = items.iter().zip(&made).collect();
    each(&places, threads, |(item, place)| {
        *place.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(act(item)?);
        Ok(())
    })?;
    // Without a failure, every item was done.
    Ok(made
        .into_iter()
        .filter_map(|place| place.into_inner().unwrap_or_else(|poisoned| poisoned.into_inner()))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_is_done_unless_something_fails() {
        let items: Vec<usize> = (0..1000).collect();
        for threads in [1, 8] {
            assert_eq!(map(&items, threads, |item| Ok::<_, ()>(item * 2)).unwrap()[999], 1998);
            let done = AtomicUsize::new(0);
            let outcome = each(&items, threads, |item| {
                done.fetch_add(1, Ordering::Relaxed);
                if *item == 10 { Err("ten") } else { Ok(()) }
            });
            assert_eq!(outcome, Err("ten"));
            assert!(done.into_inner() < 1000);
        }
        assert_eq!(map(&[] as &[u8], 4, |_| Ok::<u8, ()>(0)), Ok(Vec::new()));
    }
}
