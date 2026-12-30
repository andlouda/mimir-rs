//! What a yes left that broke off (`docs/SPEC.md`, "Ein Ja schreibt nie an Ort
//! und Stelle"): the power went, or the program was ended, between two of its
//! steps ([`Gate::put_yes`]).
//!
//! Its draft holds nowhere, and the entry of before stands. Only one moment
//! needs more: the seal is made, or the note that stands for it, and the draft
//! is not in its place yet. Then the entry of before does not fit its seal any
//! more and counts for nothing, although nobody took it away.
//!
//! Such a draft is put in its place now. That gives nothing a "no" could have
//! taken: a yes makes its seal only after it looked at the mark with its draft
//! in place, every "no" since removes every draft, and the draft goes only over
//! the entry it was made for. So one that is there with its seal is a yes the
//! user gave and nobody took back. Whoever writes a file of that name has no
//! seal for it.

use super::lowered::GONE_WITH_ENTRY;
use super::Gate;
use crate::seal::Reading;
use crate::sets::PANE_SETS_KIND;
use crate::store::{Prepared, Store};

impl Gate {
    /// Settles the drafts of yeses that broke off: every one is gone
    /// afterwards. And where one broke off after its last draft, a second choice
    /// of sets for one session, and every word about the hook of this machine
    /// where they do not say the same: it asks then, and the log says so. Only in
    /// the turn of all windows,
    /// for then nobody is in the middle of a yes; and not while the vault is
    /// locked, for then nobody can tell. Part of [`Gate::settle_seals`].
    pub(super) fn settle_drafts(&self, store: &Store) {
        // The opening that makes the register leaves every entry of before as it
        // stands, and takes from two that nothing is on (`Gate::settle_limits`).
        // Were one ended first, the other would count.
        let taken_over =
            !matches!(self.seals().reading(), Reading::Open(_)) || self.seals().limits_marked();
        let are_single =
            || self.second_choices(store).is_empty() && self.second_local_modes(store).0.is_empty();
        if store.prepared().is_empty() && (!taken_over || are_single()) {
            return;
        }
        let turn = self.kept_turn();
        let takes = self.state().takes;
        let of_the_hook = self.all_windows_unless_a_no(takes, |alone| {
            let reading = self.seals().read_again();
            if alone.is_none() || matches!(reading, Reading::Withheld(_)) {
                return false;
            }
            for ready in store.prepared() {
                self.settle_draft(store, &reading, &ready);
                store.forget_prepared(&ready);
            }
            if !taken_over {
                return false;
            }
            let second = self.second_choices(store);
            if !second.is_empty() {
                self.end_pane_sets(store, |id, _| second.contains(id));
            }
            self.settle_local_modes(store)
        });
        // The log may keep a writer waiting, and a "no" must not wait with it.
        drop(turn);
        if of_the_hook {
            self.note_local_mode_settled();
        }
    }

    fn settle_draft(&self, store: &Store, reading: &Reading, ready: &Prepared) {
        let (kind, id) = (ready.kind(), ready.id());
        // Where entries count as stored nothing says how far it came.
        let has_its_seal = !matches!(reading, Reading::Unsealed)
            && ready
                .value()
                .is_some_and(|value| reading.vouches_for(kind, id, value));
        // What a seal holds back is held back by the entry and the seal
        // together, and the page "AI" lists it: nothing is done to those.
        let gives_with_entry = GONE_WITH_ENTRY.contains(&kind);
        if !has_its_seal || !(gives_with_entry || kind == PANE_SETS_KIND) {
            return;
        }
        match reading.entry(store, kind, id) {
            // There was none before: there is none now.
            Ok(None) => {
                let _ = self.seals().take_back(kind, id);
            }
            Ok(Some(there)) if gives_with_entry && !there.counts() => {
                let _ = store.put_in_place(ready);
            }
            Ok(Some(_)) | Err(_) => {}
        }
    }
}
