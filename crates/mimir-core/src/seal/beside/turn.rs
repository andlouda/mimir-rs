//! The turn of all windows at the directory of the entries, and what may be
//! written with it and without it (`docs/SPEC.md`, "Das Register neben dem
//! Tresor" and "Was du nach dem Ja wegnimmst, gilt": without that lock there is
//! no yes).
//!
//! Whoever has the turn has an [`Alone`], and only [`of_all_windows`] makes one.
//! What can make less of what is restricted asks for it, so a yes, a loss that
//! counts as said or a draft that goes cannot be written without it. What is
//! written without the turn restricts no less than what is there
//! ([`Beside::write_no`]).
//!
//! The lock is one for the whole directory, and it is not the same thread's
//! twice: a step that takes the turn inside another one has the outer one's
//! answer, whether that got it or not. So a change that begins with the turn
//! ([`crate::access`]) goes through everything below it in one, and waits once.

use std::cell::RefCell;
use std::fs::File;
use std::marker::PhantomData;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use super::super::lock;
use super::{Beside, Now, Said};
use crate::line_file;
use crate::patience::Deadline;
use crate::store::Store;

/// Every other window waits. It ends with the turn it was made in.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Alone<'a>(PhantomData<&'a ()>);

thread_local! {
    /// The turns this thread is in: at which store, and whether it got it. By
    /// the store and not by its directory: two windows are two stores, also in
    /// a test that has both on one thread.
    static IN_TURN: RefCell<Vec<(usize, bool)>> = const { RefCell::new(Vec::new()) };
}

/// This thread is in a turn, until this is dropped.
struct Within(());

impl Within {
    fn begin(store: usize, alone: bool) -> Self {
        IN_TURN.with(|turns| turns.borrow_mut().push((store, alone)));
        Self(())
    }
}

impl Drop for Within {
    fn drop(&mut self) {
        IN_TURN.with(|turns| {
            turns.borrow_mut().pop();
        });
    }
}

/// The turn of all windows at the directory of this store. One that does not
/// get it in time goes on without (`None`): a "no" is never dropped for a
/// program that stands still. Nothing may be called a loss then, and nothing
/// may be given. `gave_up` is when the caller last waited for nothing.
///
/// Without a store there are no files, and nobody to wait for.
pub(crate) fn of_all_windows<T>(
    store: Option<&Arc<Store>>,
    gave_up: &Mutex<Option<Instant>>,
    step: impl FnOnce(Option<Alone<'_>>) -> T,
) -> T {
    crate::turns::taking("the turn at the files beside the vault");
    let Some(store) = store else {
        return step(Some(Alone(PhantomData)));
    };
    let of = Arc::as_ptr(store).addr();
    let outer = IN_TURN.with(|turns| {
        let turns = turns.borrow();
        turns.iter().rev().find(|(at, _)| *at == of).copied()
    });
    if let Some((_, alone)) = outer {
        return step(alone.then_some(Alone(PhantomData)));
    }
    let directory = File::open(store.directory()).ok();
    let deadline = Deadline::after(crate::audit::RECORD_PATIENCE);
    let mut waited = *lock(gave_up);
    let held = directory
        .as_ref()
        .and_then(|directory| line_file::alone(directory, deadline, &mut waited).ok());
    *lock(gave_up) = waited;
    let within = Within::begin(of, held.is_some());
    let done = step(held.is_some().then_some(Alone(PhantomData)));
    drop(within);
    drop(held);
    done
}

impl Beside {
    /// The turn of all windows at the files beside the vault
    /// ([`of_all_windows`]).
    pub(in crate::seal) fn alone<T>(&self, step: impl FnOnce(Option<Alone<'_>>) -> T) -> T {
        of_all_windows(self.store().as_ref(), &self.gave_up, step)
    }

    /// What it says, read in the turn: nobody is in the middle of a write.
    pub(in crate::seal) fn now_in_turn(&self, _turn: Alone<'_>) -> Now {
        self.with(&self.on_disk())
    }

    /// Writes this in the place of what is there, whatever that restricts.
    /// `false` if it is only in memory.
    pub(super) fn write(&self, said: Said, _turn: Alone<'_>) -> bool {
        self.put_down(said)
    }

    /// Writes a "no" without the turn: with everything that is there already.
    /// What does not fit may be half a write of another window, and is not
    /// written down as a loss.
    fn write_no(&self, mut said: Said) -> bool {
        let there = match self.with(&self.on_disk()) {
            Now::Is(there) => there.limits,
            Now::Lost | Now::Unread => None,
        };
        if let Some(there) = there {
            let limits = said.limits.as_ref();
            if !limits.is_some_and(|limits| limits.restricts_no_less_than(&there)) {
                said.as_well(&there);
            }
        }
        self.put_down(said)
    }

    /// For what restricts and is written in any case: whole with the turn, and
    /// beside what is there without it.
    pub(super) fn write_by(&self, said: Said, turn: Option<Alone<'_>>) -> bool {
        match turn {
            Some(turn) => self.write(said, turn),
            None => self.write_no(said),
        }
    }
}
