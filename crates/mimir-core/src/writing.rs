//! Which writes are under way, and whether one failed while the program
//! ended (`docs/SPEC.md`, "Ein Ende, das nicht sauber war").
//!
//! A thread that writes a file gets a moment at the end and is then cut off
//! with the process. The file is whole and old then, and until 26 December
//! 2026 such an end counted as clean: nobody heard that the last change was
//! lost. So everything that writes a file of Mimir's says here that it does
//! ([`file`]), and the end asks ([`all_done_by`]).
//!
//! A write that failed earlier in the run is not counted: whoever asked for
//! it was told then. One that fails after the end began has nobody left to
//! tell.

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

#[derive(Debug, Default)]
struct State {
    under_way: usize,
    ending: bool,
    failed: bool,
}

#[derive(Debug, Default)]
struct Writes {
    state: Mutex<State>,
    fewer: Condvar,
}

static OF_THIS_RUN: Writes = Writes {
    state: Mutex::new(State {
        under_way: 0,
        ending: false,
        failed: false,
    }),
    fewer: Condvar::new(),
};

/// Something that writes and is not done yet, until it is dropped.
#[derive(Debug)]
#[must_use]
pub struct UnderWay {
    writes: &'static Writes,
}

impl Writes {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn begin(&'static self) -> UnderWay {
        self.state().under_way += 1;
        UnderWay { writes: self }
    }

    fn failed(&self) {
        let mut state = self.state();
        state.failed |= state.ending;
    }

    fn all_done_by(&self, until: Instant) -> bool {
        let wait = until.saturating_duration_since(Instant::now());
        let (state, _) = self
            .fewer
            .wait_timeout_while(self.state(), wait, |state| state.under_way > 0)
            .unwrap_or_else(PoisonError::into_inner);
        state.under_way == 0 && !state.failed
    }
}

impl Drop for UnderWay {
    fn drop(&mut self) {
        // One that ends in a panic wrote nobody knows what.
        if std::thread::panicking() {
            self.writes.failed();
        }
        self.writes.state().under_way -= 1;
        self.writes.fewer.notify_all();
    }
}

/// Says that something of several writes is under way, until what this gives
/// is dropped. Whether one of them fails is told by [`file`].
pub fn under_way() -> UnderWay {
    OF_THIS_RUN.begin()
}

/// A write that waits for its turn. Dropped without [`Queued::done`] it was
/// never made: once the end has begun, that is a write that failed.
#[derive(Debug)]
#[must_use]
pub struct Queued {
    _under_way: UnderWay,
    done: bool,
}

/// Says that something is going to be written, until it is done or dropped.
pub fn queued() -> Queued {
    Queued {
        _under_way: under_way(),
        done: false,
    }
}

impl Queued {
    pub fn done(mut self) {
        self.done = true;
    }
}

impl Drop for Queued {
    fn drop(&mut self) {
        if !self.done {
            OF_THIS_RUN.failed();
        }
    }
}

/// Does a write of a file, counted while it is under way. An error is handed
/// on and, once the end has begun, remembered.
pub fn file<T, E>(write: impl FnOnce() -> Result<T, E>) -> Result<T, E> {
    let _under_way = under_way();
    let written = write();
    if written.is_err() {
        OF_THIS_RUN.failed();
    }
    written
}

/// The program ends: a write that fails from now on is one the user will not
/// hear of in this run.
pub fn end_begins() {
    OF_THIS_RUN.state().ending = true;
}

/// Waits until no write is under way, at most until then. `false` if one
/// still is, or if one failed since [`end_begins`].
pub fn all_done_by(until: Instant) -> bool {
    OF_THIS_RUN.all_done_by(until)
}
