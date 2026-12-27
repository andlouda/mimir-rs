//! How the entries of the panes that ran isolated get onto the disk
//! (`docs/SPEC.md`, "Isolation: was über ein Terminal hinaus gilt", "Seit
//! wann die Einträge vollständig sind"; finding N2 of the review of 27
//! December 2026).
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
//!
//! So the next start finds a record that is not whole, begins it anew, and
//! says so once (`IsolatedPanes::begin_the_record`). The limit: a disk that
//! lets nothing be removed either keeps the old word.

use std::collections::BTreeSet;
use std::sync::PoisonError;

use super::pane_records::{HORIZON_ID, KIND};
use super::{IsolatedPanes, Place};
use crate::store::Store;

impl IsolatedPanes {
    /// Writes the entries with these ids as they are now, and those an
    /// earlier write owes. `false` where one of **these** was not written
    /// although the place can be used: whoever asked is told. One that is
    /// owed was told when it failed. A place that cannot be used takes
    /// nothing, and that is said once for the whole run, not for every pane
    /// ([`IsolatedPanes::unread_to_say`]). Blocking.
    pub(crate) fn write(&self, ids: &[String]) -> bool {
        let Place::Open(store) = &self.place else {
            return true;
        };
        let _turn = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let counted = self.count_first(store, ids);
        let due: BTreeSet<String> = {
            let known = self.known();
            known.owed.iter().chain(ids).cloned().collect()
        };
        let mut written = true;
        for id in &due {
            let entry = self.known().here.get(id).cloned();
            let Some(entry) = entry else {
                continue;
            };
            if store.put(KIND, id, &entry).is_ok() {
                self.known().owed.remove(id);
            } else {
                self.known().owed.insert(id.clone());
                written &= !ids.contains(id);
            }
        }
        let whole = self.settle(store);
        written && (counted || whole)
    }

    /// Puts the entries that are new into the count, before any of them is
    /// written. `false` where the count could not be written: then the
    /// record says no more that it is whole.
    pub(super) fn count_first(&self, store: &Store, ids: &[String]) -> bool {
        let horizon = {
            let mut known = self.known();
            let new: BTreeSet<String> = ids
                .iter()
                .filter(|id| known.here.contains_key(*id) && !known.counted.contains(*id))
                .cloned()
                .collect();
            if new.is_empty() {
                return true;
            }
            let more = u64::try_from(new.len()).unwrap_or(u64::MAX);
            known.counted.extend(new);
            // The number is one a file gave: never past what fits.
            if let Some(horizon) = known.horizon.as_mut() {
                horizon.entries = horizon.entries.saturating_add(more);
            }
            // While it is withdrawn it comes back with everything that is
            // owed, or not at all.
            known.horizon.filter(|_| !known.withdrawn)
        };
        let Some(horizon) = horizon else {
            return true;
        };
        let put = store.put(KIND, HORIZON_ID, &horizon).is_ok();
        if !put {
            self.withdraw(store);
        }
        put
    }

    /// Whether the record says that it is whole exactly if it is: takes that
    /// word away while anything is owed, and gives it back once nothing is.
    /// `false` while it is taken away.
    fn settle(&self, store: &Store) -> bool {
        let (owes, withdrawn, horizon) = {
            let known = self.known();
            (!known.owed.is_empty(), known.withdrawn, known.horizon)
        };
        if owes {
            self.withdraw(store);
            return false;
        }
        if !withdrawn {
            return true;
        }
        let back = horizon.is_some_and(|horizon| store.put(KIND, HORIZON_ID, &horizon).is_ok());
        if back {
            self.known().withdrawn = false;
        } else {
            self.withdraw(store);
        }
        back
    }

    /// Takes away the entry that says since when the record is whole. Tried
    /// again with every write while something is owed.
    fn withdraw(&self, store: &Store) {
        self.known().withdrawn = true;
        let _ = store.withdraw(KIND, HORIZON_ID);
    }
}

#[cfg(test)]
#[path = "writing_tests.rs"]
mod tests;
