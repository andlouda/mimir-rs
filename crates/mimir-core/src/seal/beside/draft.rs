//! The draft of the end of a vault (`docs/SPEC.md`, "Das Register neben dem
//! Tresor", "Ende des Tresors"): written before the proof, undone if the vault
//! stays, and what is kept beside the vault once it is gone.
//!
//! There is one place for it, and every window writes there. Nothing vouches
//! for what lies in it. So the window that asked for the end remembers what it
//! wrote ([`Draft`]): it undoes nothing but that, and at the end it goes by its
//! memory where something else lies there (finding H1 of the review of
//! `ea61f7d0`: a wrong proof in one window erased the draft of the other, and
//! everything that was restricted was gone without a word).

use super::super::lock;
use super::{Beside, NoWitness, Now, OnDisk, Said};
use crate::limits::register::Revisions;

/// What a window wrote for an end it asked for.
#[derive(Debug, Clone)]
pub(in crate::seal) struct Draft {
    /// Which write of the place it was.
    write: u64,
    said: Said,
    /// The draft it was written over, if that was all the last register said:
    /// of another window that waits for its proof, or of an end that broke off.
    before: Option<Said>,
}

impl Beside {
    /// Writes the draft of an end after these writes of the register (`last`),
    /// and notes that they are the last, in one turn. `earlier`: what this
    /// window wrote for an end it asked for before, and never undid. `false` if
    /// it is only in memory.
    pub(in crate::seal) fn write_draft(
        &self,
        said: Said,
        last: Revisions,
        earlier: Option<Draft>,
    ) -> (Draft, bool) {
        self.alone(|alone| {
            let before = match earlier {
                Some(earlier) if self.stands(earlier.write) => earlier.before,
                _ => match self.with(&self.on_disk()) {
                    Now::Is(there) if self.is_of_the_end(&there) => Some(there),
                    _ => None,
                },
            };
            self.bear_witness(last, alone);
            let written = self.write_by(said.clone(), alone);
            // As it is remembered, and read back.
            let (write, said) = lock(&self.memory)
                .as_ref()
                .map_or((0, said), |wrote| (wrote.write, wrote.said.clone()));
            let draft = Draft {
                write,
                said,
                before,
            };
            (draft, written)
        })
    }

    /// The end this was written for does not happen: what was there before is
    /// there again. If another window wrote since, it is not this one's any
    /// more, and stays. So does this one without the turn, where another window
    /// may be writing its own right now: it counts for nothing while there is a
    /// vault, and for what the vault restricted once there is none.
    pub(in crate::seal) fn undo_draft(&self, draft: Draft) {
        self.alone(|alone| {
            let Some(alone) = alone else {
                return;
            };
            if self.stands(draft.write) {
                let _ = self.write(draft.before.unwrap_or_default(), alone);
            }
        });
    }

    /// Whether this run has no place for files at all (no data directory): then
    /// nothing is ever written, and no start waits for it.
    pub(in crate::seal) fn has_no_place(&self) -> bool {
        self.store().is_none()
    }

    /// Whether what this window wrote for an end is still what is there, or is
    /// there again: another window whose own end did not happen puts it back
    /// under a number of its own ([`Beside::undo_draft`]; finding L3 of the
    /// review of `9e941716`).
    pub(in crate::seal) fn is_there(&self, draft: &Draft) -> bool {
        self.stands(draft.write) || self.on_disk().now == Now::Is(draft.said.clone())
    }

    /// Whether nobody touched what this window wrote for an end: the files say
    /// it to the letter, under its number. That the number is not lower than
    /// this one says nothing of that ([`Beside::stands`]): whoever takes the
    /// draft away or spoils it leaves none (finding L1 of the review of
    /// `9e941716`). What could not be written, or cannot be opened right now,
    /// is nobody's doing.
    fn is_untouched(&self, draft: &Draft, disk: &OnDisk) -> bool {
        let has_files = !self.has_no_place();
        let memory = lock(&self.memory);
        memory.as_ref().is_some_and(|wrote| {
            let to_the_letter =
                disk.write == wrote.write && disk.now == Now::Is(wrote.said.clone());
            wrote.write == draft.write
                && self.is_last(wrote, disk)
                && (to_the_letter || !has_files || !wrote.on_disk || disk.now == Now::Unread)
        })
    }

    /// Whether this write of this run is what is there, on the disk or not.
    fn stands(&self, write: u64) -> bool {
        let disk = self.on_disk();
        let memory = lock(&self.memory);
        memory
            .as_ref()
            .is_some_and(|wrote| wrote.write == write && self.is_last(wrote, &disk))
    }

    /// Whether this says that it is all a vault left that ended with the last
    /// write there is a note of.
    fn is_of_the_end(&self, said: &Said) -> bool {
        said.of.is_some_and(|of| self.was_the_end(of))
    }

    /// Whether another window took this very end over already, and all of it is
    /// here.
    fn has_all_of(&self, end: &Said) -> bool {
        let Now::Is(here) = self.with(&self.on_disk()) else {
            return false;
        };
        let all = end.limits.clone().unwrap_or_default();
        !end.unsaid
            && here.of.is_some()
            && here.of == end.of
            && here.limits.unwrap_or_default().restricts_no_less_than(&all)
    }

    /// The vault is gone, and the draft is what it restricted: it holds from
    /// now on, with what is here already, and the draft goes. A draft that does
    /// not read, or after which the register was written again, is a loss. All
    /// in one turn: another window may be in the middle of such a write that
    /// the vault does not take any more, or take the same draft. `false` if the
    /// draft goes on counting as one, as it does without the turn: it holds from
    /// its own place until somebody has it.
    ///
    /// `mine`: what this window wrote for this very end. It read that from the
    /// register, so where something else is in the draft's place, or nothing,
    /// that is put back and holds, never less. If what is there is no draft of
    /// this end at all, or restricts less, no window left it so, and the log
    /// hears of it.
    pub(in crate::seal) fn take_draft(&self, draft: &Self, mine: Option<&Draft>) -> bool {
        let nothing = |now: &Now| *now == Now::Is(Said::default());
        if mine.is_none() && nothing(&draft.with(&draft.on_disk())) {
            return true;
        }
        self.alone(|alone| {
            let disk = draft.on_disk();
            let now = match mine {
                Some(mine) if !draft.is_untouched(mine, &disk) => {
                    let taken_over = disk.write > mine.write && nothing(&disk.now);
                    if taken_over && self.has_all_of(&mine.said) {
                        return true;
                    }
                    let all = mine.said.limits.clone().unwrap_or_default();
                    let left_so = match &disk.now {
                        Now::Is(there) => {
                            let limits = there.limits.clone().unwrap_or_default();
                            self.is_of_the_end(there) && limits.restricts_no_less_than(&all)
                        }
                        // Without the turn it may be half a write.
                        Now::Lost => alone.is_none(),
                        Now::Unread => true,
                    };
                    let mut said = mine.said.clone();
                    said.unsaid |= !left_so;
                    // Whatever comes in between, the next start finds it.
                    let _ = draft.write_by(said.clone(), alone);
                    Now::Is(said)
                }
                _ => draft.with(&disk),
            };
            if nothing(&now) {
                return true;
            }
            let Some(alone) = alone else {
                return false;
            };
            let mut left = match now {
                Now::Is(said) if self.is_of_the_end(&said) => said,
                Now::Unread => return false,
                Now::Is(_) | Now::Lost => {
                    if self.witness() == Err(NoWitness::Unread) {
                        return false;
                    }
                    Said::lost(Some(self.noted()))
                }
            };
            let Some(before) = self.now_in_turn(alone).written_down() else {
                return false;
            };
            if let Some(limits) = &before.limits {
                left.as_well(limits);
            }
            left.unsaid |= before.unsaid;
            left.apart = before.apart;
            self.write(left, alone) && draft.write(Said::default(), alone)
        })
    }
}
