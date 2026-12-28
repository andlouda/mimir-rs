//! The turn of all windows at the files beside the vault, and what may be
//! written with it and without it (`docs/SPEC.md`, "Das Register neben dem
//! Tresor": without that lock there is no yes).
//!
//! Whoever has the turn has an [`Alone`], and only [`Beside::alone`] makes one.
//! What can make less of what is restricted asks for it, so a yes, a loss that
//! counts as said or a draft that goes cannot be written without it. What is
//! written without the turn restricts no less than what is there
//! ([`Beside::write_no`]).

use std::fs::File;
use std::marker::PhantomData;

use super::super::lock;
use super::{Beside, Now, Said};
use crate::line_file;
use crate::patience::Deadline;

/// Every other window waits. It ends with the turn it was made in.
#[derive(Debug, Clone, Copy)]
pub(in crate::seal) struct Alone<'a>(PhantomData<&'a ()>);

impl Beside {
    /// The turn of all windows at the files beside the vault. Never taken
    /// twice by one thread. One that does not get it in time goes on without
    /// (`None`): a "no" is never dropped for a program that stands still.
    /// Nothing may be called a loss then, and nothing may be given.
    pub(in crate::seal) fn alone<T>(&self, step: impl FnOnce(Option<Alone<'_>>) -> T) -> T {
        crate::turns::taking("the turn at the files beside the vault");
        let Some(store) = self.store() else {
            // There are no files, and nobody to wait for.
            return step(Some(Alone(PhantomData)));
        };
        let directory = File::open(store.directory()).ok();
        let deadline = Deadline::after(crate::audit::RECORD_PATIENCE);
        let mut gave_up = *lock(&self.gave_up);
        let held = directory
            .as_ref()
            .and_then(|directory| line_file::alone(directory, deadline, &mut gave_up).ok());
        *lock(&self.gave_up) = gave_up;
        let done = step(held.is_some().then_some(Alone(PhantomData)));
        drop(held);
        done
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
