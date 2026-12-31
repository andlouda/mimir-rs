//! A look at the programs of one pane, with a place of its own (finding M4
//! of the review of `w-auto6`).
//!
//! [`super::bounded`] leaves a look that hangs behind, and has eight places
//! for the whole of Mimir. Who sits at the terminal of a pane is asked again
//! and again, and it looks at what the programs there have open: one file of
//! a file system that never answers would take all eight in some seconds,
//! and then no command ran in any pane and no program of a client could be
//! told. So this look takes none of them. Each pane has one place: while a
//! look hangs in it, nothing is known of **this** pane, and every other pane
//! and every other question goes on.

use std::collections::BTreeSet;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use super::FILE_PATIENCE;

/// The panes a look is under way in, by the number of their first process.
static UNDER_WAY: Mutex<BTreeSet<u32>> = Mutex::new(BTreeSet::new());
/// Rung whenever one of them ends.
static ENDED: Condvar = Condvar::new();

fn under_way() -> MutexGuard<'static, BTreeSet<u32>> {
    UNDER_WAY.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The place of a pane, given back when the look is over, however it ends.
struct Place(u32);

impl Drop for Place {
    fn drop(&mut self) {
        under_way().remove(&self.0);
        ENDED.notify_all();
    }
}

/// The place of this pane, waited for until then; `None` while another look
/// has it.
fn place_of(pane: u32, until: Instant) -> Option<Place> {
    let mut panes = under_way();
    while !panes.insert(pane) {
        let left = until.checked_duration_since(Instant::now())?;
        let (again, _) = ENDED
            .wait_timeout(panes, left)
            .unwrap_or_else(PoisonError::into_inner);
        panes = again;
    }
    Some(Place(pane))
}

/// Does `work` for the pane whose first process is `pane` and gives up after
/// [`FILE_PATIENCE`], as [`super::bounded`] does. `None` for that, and while
/// an earlier look in this pane still hangs.
pub(crate) fn bounded_in<T: Send + 'static>(
    pane: u32,
    work: impl FnOnce() -> Option<T> + Send + 'static,
) -> Option<T> {
    let until = Instant::now() + FILE_PATIENCE;
    let place = place_of(pane, until)?;
    let (tells, told) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("asks-a-pane".to_owned())
        .spawn(move || {
            let done = work();
            // Before the answer: whoever hears it may look again at once.
            drop(place);
            let _ = tells.send(done);
        })
        .ok()?;
    told.recv_timeout(until.saturating_duration_since(Instant::now()))
        .ok()
        .flatten()
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;

    use super::bounded_in;

    /// The production change this fails for: the looks of a pane sharing the
    /// eight places of `lineage::bounded`, or one that hangs taking more than
    /// the place of its own pane.
    #[test]
    fn a_look_that_hangs_costs_its_own_pane_and_no_other() {
        // Numbers no process of the system has.
        let (hung, others) = (u32::MAX, u32::MAX - 100);
        let (lets_go, never) = channel::<()>();
        assert_eq!(
            bounded_in(hung, move || never.recv().ok().map(|()| 1)),
            None
        );
        // Asked again and again, as the window and the gate do: one thread
        // hangs and not one for each time.
        for _ in 0..3 {
            assert_eq!(bounded_in(hung, || Some(2)), None);
        }
        for other in 0..20 {
            assert_eq!(bounded_in(others + other, || Some(3)), Some(3));
        }
        assert_eq!(super::super::bounded(|| Some(4)), Some(4));
        // The file answers at last: the pane has its place back.
        lets_go.send(()).unwrap();
        assert_eq!(bounded_in(hung, || Some(5)), Some(5));
    }
}
