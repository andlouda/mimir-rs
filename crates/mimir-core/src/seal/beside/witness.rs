//! The note beside the vault that says which writes of its register were the
//! last (`docs/SPEC.md`, "Zwei Fenster" under "Das Register im Tresor").

use super::super::{HeldNote, HELD_KIND};
use super::{Alone, Beside};
use crate::limits::register::Revisions;
use crate::limits::writes::write_read;
use crate::store::StoreError;

/// The id of the note, and what it is about.
const WITNESS: &str = "11a1750be51de07e11a1750be51de082";
pub(super) const WITNESS_ABOUT: &str = "limits_count";

/// Why the note of the last write says nothing ([`Beside::witness`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::seal) enum NoWitness {
    /// What it says is nothing Mimir writes.
    Damaged,
    /// It cannot be opened right now.
    Unread,
}

impl Beside {
    /// Which writes of the register of the vault were the last, as the note
    /// beside it says; none where there is no note.
    ///
    /// It has no key. So it may say that a copy is not the last word, and never
    /// that something is not restricted.
    pub(in crate::seal) fn witness(&self) -> Result<Revisions, NoWitness> {
        let Some(store) = self.store() else {
            return Ok(Revisions::default());
        };
        let entry = match store.get::<HeldNote>(HELD_KIND, WITNESS) {
            Ok(entry) => entry,
            Err(StoreError::Damaged { .. }) => return Err(NoWitness::Damaged),
            Err(_) => return Err(NoWitness::Unread),
        };
        let Some(note) = entry.and_then(|entry| entry.value) else {
            return Ok(Revisions::default());
        };
        let (sessions, bars) = note.entry.split_once(' ').ok_or(NoWitness::Damaged)?;
        Ok(Revisions {
            sessions: write_read(sessions).ok_or(NoWitness::Damaged)?,
            bars: write_read(bars).ok_or(NoWitness::Damaged)?,
        })
    }

    /// The last write of the levels and sets it says; 0 where it says none.
    pub(super) fn noted(&self) -> u64 {
        self.witness().map_or(0, |last| last.sessions)
    }

    /// Whether a vault that ended with this write left all there was. The very
    /// number: a higher one is none Mimir wrote, and would go on fitting
    /// whatever is written later.
    pub(in crate::seal) fn was_the_end(&self, of: u64) -> bool {
        self.witness().is_ok_and(|last| last.sessions == of)
    }

    /// Notes that these writes are the last. Called with the turn; without it
    /// (`alone` is `None`) the numbers are only raised.
    pub(in crate::seal) fn bear_witness(&self, last: Revisions, alone: Option<Alone<'_>>) {
        let noted = self.witness();
        let last = match noted {
            Ok(noted) if alone.is_none() => last.or_later(noted),
            _ => last,
        };
        if noted == Ok(last) {
            return;
        }
        if let Some(store) = self.store() {
            let note = HeldNote {
                kind: WITNESS_ABOUT.to_owned(),
                entry: format!("{} {}", last.sessions, last.bars),
            };
            let _ = store.put(HELD_KIND, WITNESS, &note);
        }
    }
}
