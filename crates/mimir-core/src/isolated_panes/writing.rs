//! How the entries of the panes that ran isolated get onto the disk
//! (`docs/SPEC.md`, "Isolation: was über ein Terminal hinaus gilt", "Seit
//! wann die Einträge vollständig sind"; finding N2 of the review of 27
//! December 2026, M2 and M3 of the one of the day after).
//!
//! An entry that could not be written used to leave the record as it was:
//! whole, by its own word, and without the isolation. If Mimir then ended
//! without a word, the next run read that as "nothing ran isolated". Now a
//! record that lacks something **never says that it is whole**:
//!
//! 1. The count of the entries goes up **before** a new entry is written.
//!    Cut off in between, it says more than there is.
//! 2. Where a write fails, the entry that says since when the record is
//!    whole is **taken away** ([`Store::withdraw`]): a file can be removed
//!    from a disk that is full.
//! 3. What failed is owed, and tried again with every later write and at
//!    the end of the core. Only once nothing is owed that entry comes back.
//! 4. A run that ends before any of this leaves its file behind
//!    (`super::all_runs`).
//!
//! That entry is one for all runs on the directory. Each reads it, adds what
//! it writes itself and puts it back, all in the turn of all runs; no run
//! keeps a count of its own. Without that turn nothing is added and nothing
//! comes back: then the word that the record is whole goes.
//!
//! So the next start finds a record that is not whole, begins it anew, and
//! says so once (`super::starting`). The limit: a disk that lets nothing be
//! removed either keeps the old word.

use std::collections::BTreeSet;
use std::sync::PoisonError;

use super::all_runs::{keeps_the_time, Turn};
use super::pane_records::{horizon_of, horizon_there, HORIZON_ID, KIND};
use super::{IsolatedPanes, Place};
use crate::store::Store;

impl IsolatedPanes {
    /// Writes the entries with these ids as they are now, and those an
    /// earlier write owes. `false` where one of **these** was not written
    /// although the place can be used: whoever asked is told. One that is
    /// owed was told when it failed. Whether the record says that it is whole
    /// is not in the answer: an entry that is there is not told as one that
    /// is missing. While that word is away the record is "not known"
    /// ([`IsolatedPanes::records`]), and if it does not come back until the
    /// end of the run the next start says so ([`IsolatedPanes::ends`]). A
    /// place that cannot be used takes nothing, and that is said once for the
    /// whole run, not for every pane ([`IsolatedPanes::unread_to_say`]).
    /// Blocking.
    pub(crate) fn write(&self, ids: &[String]) -> bool {
        let Place::Open(store) = &self.place else {
            return true;
        };
        let _turn = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let due: BTreeSet<String> = {
            let known = self.known();
            if ids.is_empty() && !known.owes_the_disk() {
                return true;
            }
            known.owed.iter().chain(ids).cloned().collect()
        };
        let all_runs = Turn::take(store);
        if all_runs.is_some() {
            self.count_first(store, ids);
        } else if self.is_uncounted(store, ids) {
            // Nobody changes the count without the turn.
            self.withdraw(store);
        }
        let mut written = true;
        for id in &due {
            let entry = self.known().written_out(id);
            let Some(entry) = entry else {
                continue;
            };
            let is_written = store.put(KIND, id, &entry).is_ok();
            self.known().was_written(id, is_written);
            written &= is_written || !ids.contains(id);
        }
        self.settle(store, all_runs.as_ref());
        written
    }

    /// Whether the count the disk has now lacks one of these entries, or one
    /// of this run's from before.
    fn is_uncounted(&self, store: &Store, ids: &[String]) -> bool {
        horizon_of(store).is_some_and(|horizon| {
            let mut known = self.known();
            known.sees(&horizon);
            !known.uncounted(ids).is_empty()
        })
    }

    /// Puts the entries that are new into the count, before any of them is
    /// written. `false` where the count could not be written: then the
    /// record says no more that it is whole. While nothing says that it is,
    /// there is no count: they go into it when that comes back. In the turn
    /// of all runs, if there is anything to add.
    pub(super) fn count_first(&self, store: &Store, ids: &[String]) -> bool {
        let Some(mut horizon) = horizon_of(store) else {
            return true;
        };
        let new = {
            let mut known = self.known();
            known.sees(&horizon);
            known.uncounted(ids)
        };
        if new.is_empty() {
            return true;
        }
        // The number is one a file gave: never past what fits.
        let more = u64::try_from(new.len()).unwrap_or(u64::MAX);
        horizon.entries = horizon.entries.saturating_add(more);
        let put = store.put(KIND, HORIZON_ID, &horizon).is_ok();
        if put {
            self.known().are_counted(new);
        } else {
            self.withdraw(store);
        }
        put
    }

    /// Whether the record says that it is whole exactly if it is: takes that
    /// word away while anything is owed, or while the next start would not
    /// know of this run, and gives it back once neither is so.
    fn settle(&self, store: &Store, all_runs: Option<&Turn>) {
        let is_open = self.run.is_open(all_runs);
        let (owes, withdrawn) = {
            let known = self.known();
            (!known.owed.is_empty(), known.withdrawn)
        };
        if owes || !is_open {
            self.withdraw(store);
            return;
        }
        let (Some(mut horizon), Some(all_runs)) = (withdrawn, all_runs) else {
            return;
        };
        // It is there: another run began the record anew, or it could not be
        // taken away.
        if horizon_of(store).is_some() {
            self.known().withdrawn = None;
            self.count_first(store, &[]);
            return;
        }
        if !all_runs.is_still_of(horizon.known_since_ms) {
            // Another run began it anew since and took that away itself: the
            // older word is nobody's to give back.
            self.known().withdrawn = None;
            return;
        }
        let new = self.known().uncounted(&[]);
        let more = u64::try_from(new.len()).unwrap_or(u64::MAX);
        horizon.entries = horizon.entries.saturating_add(more);
        if store.put(KIND, HORIZON_ID, &horizon).is_ok() {
            let mut known = self.known();
            known.are_counted(new);
            known.withdrawn = None;
        } else {
            let _ = store.withdraw(KIND, HORIZON_ID);
        }
    }

    /// Takes away the entry that says since when the record is whole, and
    /// keeps what it said. Tried again with every write while something is
    /// owed. The one change of it that needs no turn: it gives nothing. One
    /// that lies ahead of the clock only goes if its time stays
    /// ([`keeps_the_time`]): the clock may have been set back, and the record
    /// must not begin earlier for it.
    pub(super) fn withdraw(&self, store: &Store) {
        if let Some(horizon) = horizon_of(store) {
            let mut known = self.known();
            known.sees(&horizon);
            known.withdrawn = Some(horizon);
        } else if let Some(ahead) = horizon_there(store) {
            if !keeps_the_time(store, ahead.known_since_ms) {
                return;
            }
        }
        let _ = store.withdraw(KIND, HORIZON_ID);
    }

    /// The run ends in order: everything it noted is written, and then the
    /// next start does not have to ask what became of it. Where something
    /// could not be written, or the word that the record is whole did not come
    /// back, the next start says that, and not that the run ended without a
    /// word. Blocking.
    pub(crate) fn ends(&self) {
        let unwritten: Vec<String> = self.known().unwritten.iter().cloned().collect();
        let _ = self.write(&unwritten);
        self.run.ends_in_order();
    }
}

#[cfg(test)]
#[path = "writing_tests.rs"]
mod tests;
