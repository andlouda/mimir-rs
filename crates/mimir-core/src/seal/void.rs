//! The seal of a yes that is none after all, where the vault does not take its
//! end (`docs/SPEC.md`, "Ein Ja schreibt nie an Ort und Stelle"; finding M2 of
//! the review of 29 December 2026).
//!
//! Such a seal counts for nothing in this run: every copy of the index this run
//! reads goes without it. It is dropped with the next read of the index that
//! the vault lets change, and whoever asks is told that it is still there.

use std::collections::BTreeSet;

use super::{lock, Inner, Opened, Pending, Reading, Seals};

/// Kind and id of each.
pub(super) type Void = BTreeSet<(String, String)>;

impl Inner {
    /// Leaves the seals out that are none.
    pub(super) fn without_void(&self, opened: &mut Opened) {
        for place in lock(&self.void).iter() {
            opened.index.seals.remove(place);
        }
    }

    /// The vault took what was pending: these seals are gone from it.
    pub(super) fn void_is_gone(&self, pending: &[Pending]) {
        let mut void = lock(&self.void);
        for item in pending {
            if let Pending::Drop { kind, id, .. } = item {
                void.remove(&(kind.clone(), id.clone()));
            }
        }
    }

    /// The user's word for this entry has its seal now: the end of an older
    /// one is not to be made up for any more.
    pub(super) fn is_sealed_anew(&self, kind: &str, id: &str) {
        lock(&self.void).remove(&(kind.to_owned(), id.to_owned()));
        lock(&self.pending).retain(|item| {
            !matches!(item, Pending::Drop { kind: of, id: known, .. } if of == kind && known == id)
        });
    }
}

impl Seals {
    /// Takes the seal of a yes back that came to nothing. `false` if it is
    /// still there: then it counts for nothing in this run, and is tried again.
    pub(crate) fn take_back(&self, kind: &str, id: &str) -> bool {
        let Some(inner) = self.inner.as_ref() else {
            return true;
        };
        if self.unseal(kind, id) {
            return true;
        }
        // Without a vault there is a note and no seal.
        if matches!(self.reading(), Reading::Unsealed | Reading::Held(_)) {
            return false;
        }
        lock(&inner.void).insert((kind.to_owned(), id.to_owned()));
        lock(&inner.pending).push(Pending::Drop {
            kind: kind.to_owned(),
            id: id.to_owned(),
            said: None,
        });
        // The copy this run has still knows it.
        *lock(&inner.cache) = None;
        false
    }

    /// Whether such a seal is still in the vault.
    pub(crate) fn has_void(&self) -> bool {
        self.inner
            .as_ref()
            .is_some_and(|inner| !lock(&inner.void).is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use serde_json::json;

    const RULE: &str = crate::access::RULE_KIND;
    const ID: &str = "aa11aa11aa11aa11aa11aa11aa11aa11";

    /// Fails if a seal the vault did not let go counts in this run, if it is
    /// not dropped once the vault takes writes again, or if the user's next yes
    /// to the same entry is taken back with it.
    #[test]
    fn a_seal_that_cannot_be_taken_back_counts_for_nothing_in_this_run() {
        let place = MemorySeals::open();
        let seals = Seals::new(place.clone());
        let rule = json!({"tool": "focus_pane"});
        let counts = |seals: &Seals| {
            matches!(seals.reading(), Reading::Open(opened) if opened.holds(RULE, ID, &rule))
        };
        assert!(seals.seal_written(RULE, ID, &rule));
        place.set_refuse_writes(true);
        assert!(!seals.take_back(RULE, ID));
        assert!(!counts(&seals) && seals.has_void());
        seals.read_again();
        assert!(!counts(&seals), "read again");
        assert!(counts(&Seals::new(place.clone())), "still in the vault");

        place.set_refuse_writes(false);
        seals.read_again();
        assert!(!counts(&seals) && !seals.has_void());
        assert!(!counts(&Seals::new(place.clone())), "gone from the vault");

        assert!(seals.seal_written(RULE, ID, &rule));
        place.set_refuse_writes(true);
        assert!(!seals.take_back(RULE, ID));
        place.set_refuse_writes(false);
        assert!(seals.seal_written(RULE, ID, &rule), "the next yes");
        seals.read_again();
        assert!(counts(&seals) && !seals.has_void());
    }
}
