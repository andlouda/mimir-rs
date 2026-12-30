//! What a click that takes away does with the sets of approvals, and what is
//! left for the thread that finishes it (`docs/SPEC.md`, "Was der Nutzer am
//! Zugang der KI ändert"; `crate::access::Gate::begin`).
//!
//! Three clicks reach here: a set switched off in a pane, a pane isolated
//! (every set of it goes), and a rule taken out of a set. Removing a whole
//! set deletes its entry, which needs nothing of this module but its log.
//!
//! None of them writes more than what stood there, and none seals anything
//! that was read without its seal unless it grants nothing: the seal of what
//! is written here is made by the rule of the window's writes
//! (`crate::seal::Seals::after_write`), which asks for the seal of what the
//! entry held before.

use std::collections::BTreeSet;
use std::sync::Arc;

use super::super::at_click::Click;
use super::super::{live_value, Gate};
use super::{PaneSetsValue, SET_OFF, SET_REMOVED, SET_SAVED};
use crate::audit::is_profile_id;
use crate::seal::Reading;
use crate::sets::{SetValue, PANE_SETS_KIND, REVIEW, SET_KIND};
use crate::store::Store;

impl Gate {
    /// What is left once a click switched a set off in a pane: what this
    /// run remembers of a pane whose session is not known, and the log.
    pub(in crate::access) fn finish_pane_set_off(
        &self,
        pane: u64,
        set: &str,
        click: &Click,
    ) -> bool {
        let _turn = self.switching();
        self.forget_pane_sets(pane, Some(set), click);
        for off in &click.sets_off {
            self.or_missing(self.note_set(SET_OFF, Some(pane), off));
        }
        false
    }

    /// What is left once a click took every set out of a pane that was
    /// isolated. Called with the turn at the switches.
    pub(in crate::access) fn sets_taken(&self, pane: u64, click: &Click) {
        self.forget_pane_sets(pane, None, click);
        for off in &click.sets_off {
            self.or_missing(self.note_set(SET_OFF, Some(pane), off));
        }
        // A pane whose session is not known, or whose choice could not be
        // written: for this run.
        if !click.chose {
            self.drop_sets_of(pane);
        }
    }

    /// Brings what this run remembers of the sets of a pane in line with a
    /// click that took one out (`set`) or all of them (`None`): where the
    /// click wrote the choice, the store says it from now on; else the set
    /// is off for this run.
    fn forget_pane_sets(&self, pane: u64, set: Option<&str>, click: &Click) {
        if click.chose {
            self.state().own_sets.remove(&pane);
            return;
        }
        let Some(set) = set else {
            return;
        };
        let mut chosen = self
            .pane_sets_as_written()
            .remove(&pane)
            .map(|sets| sets.on)
            .unwrap_or_default();
        if chosen.remove(set) {
            self.state().own_sets.insert(pane, chosen);
        }
    }

    /// The click that takes a set out of a pane (`set`), or every set (`None`:
    /// the pane was isolated): the choice kept for the session of the pane
    /// is written with less in it, and sealed by the rule of the window's
    /// writes ([`Gate::lower_entry`]). Called by [`Gate::begin`], with the
    /// turn at the disk.
    ///
    /// - **The session has a choice:** its entry is written without the set,
    ///   in place. What it held is read without its seal, and that is safe:
    ///   less than a content nobody sealed gets no seal either, unless it is
    ///   empty, and an empty choice grants nothing.
    /// - **It has none** and the seals can be checked: what the profile of
    ///   its host switches on, as it counts right now, without the set,
    ///   becomes the choice.
    /// - **It has none** and the seals cannot be checked: what the profile
    ///   would switch on cannot be told, so the choice is empty. That takes
    ///   more than was asked and never less; the user switches on again what
    ///   is wanted once the vault is open.
    /// - **It has two:** neither counts, and either could be gone tomorrow.
    ///   An empty choice takes the place of both (finding N4 of the second
    ///   review of 25 December 2026).
    ///
    /// A pane whose session is not known has nothing kept: for it the set is
    /// off for this run ([`Gate::forget_pane_sets`]).
    pub(in crate::access) fn lower_pane_sets(
        &self,
        store: &Arc<Store>,
        pane: u64,
        set: Option<&str>,
        click: &mut Click,
    ) {
        let Some(session) = self.state().sessions.get(&pane).cloned() else {
            return;
        };
        // Another window may have sealed a choice since this one looked.
        self.seals().look_again();
        let told = !matches!(self.seals().reading(), Reading::Withheld(_));
        let on = if told {
            self.pane_sets_as_written()
                .remove(&pane)
                .map(|sets| sets.on)
                .unwrap_or_default()
        } else {
            BTreeSet::new()
        };
        let without = |sets: &BTreeSet<String>| -> BTreeSet<String> {
            match set {
                Some(set) => sets
                    .iter()
                    .filter(|known| known.as_str() != set)
                    .cloned()
                    .collect(),
                None => BTreeSet::new(),
            }
        };
        let reading = self.seals().reading();
        let of_other = |read: &crate::seal::Verified| {
            matches!(&reading, Reading::Open(opened)
                if opened.seals_other_session(PANE_SETS_KIND, read.id(), read.shown_only()))
        };
        // One whose seal was made for another session is left alone: nothing
        // is on in either, and writing over it would end the other's choice.
        let mine: Vec<(String, PaneSetsValue, serde_json::Value)> = Reading::Unsealed
            .entries(store, PANE_SETS_KIND)
            .unwrap_or_default()
            .into_iter()
            .filter(|read| !of_other(read))
            .filter_map(|read| {
                let value = read.shown_as::<PaneSetsValue>()?;
                value
                    .is_for(&session)
                    .then(|| (read.id().to_owned(), value, read.shown_only().clone()))
            })
            .collect();
        // The register first: it bounds the session by what was on. While no
        // seal can be checked that is what the entry says, and nothing where
        // there is none, as with the entry that is written below.
        let bound = match mine.as_slice() {
            _ if told => Some(on.clone()),
            [(_, value, _)] => Some(value.sets.clone()),
            [] if !self.may_have_sets_when_open(pane) => None,
            _ => Some(BTreeSet::new()),
        };
        if let Some(bound) = bound {
            self.restrict_set(&session, set, &bound);
        }
        let mut between_two = BTreeSet::new();
        match mine.as_slice() {
            [(id, value, stored)] => {
                let sets = without(&value.sets);
                if sets != value.sets {
                    let grants = !sets.is_empty();
                    let after = PaneSetsValue {
                        sets,
                        ..value.clone()
                    };
                    click.chose = self.lower_choice(store, id, Some(stored), &after, grants, click);
                }
            }
            [] => {
                let chosen = if told {
                    let taken = match set {
                        Some(set) => on.contains(set),
                        None => !on.is_empty(),
                    };
                    if !taken {
                        return;
                    }
                    // What does not count is not carried on into a sealed
                    // choice.
                    let counting = self.counting_sets();
                    let mut left = without(&on);
                    left.retain(|id| counting.iter().any(|known| known.id == *id));
                    left
                } else if self.may_have_sets_when_open(pane) {
                    BTreeSet::new()
                } else {
                    return;
                };
                let value = PaneSetsValue::of(&session, &chosen);
                let Ok(id) = Store::new_id() else {
                    click.failed = true;
                    return;
                };
                if !value.is_sound() {
                    return;
                }
                let grants = !chosen.is_empty();
                click.chose = self.lower_choice(store, &id, None, &value, grants, click);
            }
            two => {
                let Ok(id) = Store::new_id() else {
                    click.failed = true;
                    return;
                };
                // Where all of them count, another window is in the middle of a
                // yes, or one broke off there: what it had before and what it
                // was given are off by this click, and nobody else says so.
                // Asked before they go: without a vault their notes go with them.
                let all_count = two.iter().all(|(old, _, stored)| {
                    let vouched = reading.vouches_for(PANE_SETS_KIND, old, stored);
                    told && vouched
                });
                let none = PaneSetsValue::of(&session, &BTreeSet::new());
                click.chose = self.lower_choice(store, &id, None, &none, false, click);
                // They stay where the empty one does not count: two keep
                // everything off as well.
                let counts = matches!(&reading, Reading::Withheld(_))
                    || self
                        .seals()
                        .reading()
                        .entry(store, PANE_SETS_KIND, &id)
                        .is_ok_and(|read| read.is_some_and(|read| read.counts()));
                if click.chose && counts {
                    self.end_pane_sets(store, |known, _| {
                        two.iter().any(|(old, _, _)| old == known)
                    });
                }
                if click.chose && all_count {
                    between_two.extend(two.iter().flat_map(|(_, value, _)| value.sets.clone()));
                }
            }
        }
        click.sets_off = match set {
            _ if !between_two.is_empty() => between_two.into_iter().collect(),
            Some(set) if on.contains(set) || (!told && click.chose) => vec![set.to_owned()],
            Some(_) => Vec::new(),
            None => on.into_iter().collect(),
        };
    }

    /// Writes a choice with less in it ([`Gate::lower_entry`]). Where the
    /// store does not take it, the vault gets the seal of an empty choice
    /// under its id: an entry that does not carry its seal, or is not there,
    /// keeps everything off in that session after the next start as well
    /// (finding M1 of the second review of 25 December 2026). Called with
    /// the turn at the disk. `true` if the entry was written.
    fn lower_choice(
        &self,
        store: &Arc<Store>,
        id: &str,
        before: Option<&serde_json::Value>,
        after: &PaneSetsValue,
        grants: bool,
        click: &mut Click,
    ) -> bool {
        if self.lower_entry(store, PANE_SETS_KIND, id, before, after, grants, click) {
            return true;
        }
        let none = PaneSetsValue {
            sets: BTreeSet::new(),
            ..after.clone()
        };
        if none.is_sound() {
            let _ = self.seal_no(PANE_SETS_KIND, id, &none);
        }
        false
    }

    /// The pane that showed this session is gone while the session may run
    /// on: what the user had switched on there ends, and what they had
    /// switched off stays (decision 18 of 25 December 2026; finding N1). A
    /// client lets a pane go without a question and can open its session
    /// again, so nothing the user restricted may end with the pane.
    ///
    /// Of the choice stays what the profile of the host switches on too.
    /// Where that cannot be told, or the choice does not count, nothing
    /// stays on; one whose seal was made for another session is left alone.
    /// On this machine nothing is on without a choice, so it goes whole.
    /// Called with the turn at the switches.
    pub(in crate::access) fn end_sets_given(
        &self,
        store: &Arc<Store>,
        profile: Option<&str>,
        session: &str,
    ) {
        let _kept = self.kept_turn();
        self.end_sets_kept(store, profile, session);
        self.let_go_of(profile, session);
    }

    fn end_sets_kept(&self, store: &Arc<Store>, profile: Option<&str>, session: &str) {
        let Some(host) = profile else {
            self.end_pane_sets(store, |_, sets| sets.names(None, session));
            return;
        };
        let reading = self.seals().reading();
        let by_profile = match &reading {
            Reading::Withheld(_) => BTreeSet::new(),
            _ => super::profile_sets(store, &reading, host),
        };
        for read in reading.entries(store, PANE_SETS_KIND).unwrap_or_default() {
            let Some(value) = read.shown_as::<PaneSetsValue>() else {
                continue;
            };
            let of_other = matches!(&reading, Reading::Open(opened)
                if opened.seals_other_session(PANE_SETS_KIND, read.id(), read.shown_only()));
            if of_other || !value.names(profile, session) {
                continue;
            }
            let sets: BTreeSet<String> = if read.counts() {
                value.sets.intersection(&by_profile).cloned().collect()
            } else {
                BTreeSet::new()
            };
            if sets == value.sets {
                continue;
            }
            let grants = !sets.is_empty();
            let after = PaneSetsValue { sets, ..value };
            let before = Some(read.shown_only());
            let mut click = Click::default();
            let _ = self.lower_choice(store, read.id(), before, &after, grants, &mut click);
        }
    }

    /// The click that takes a rule out of a set: the set is written without
    /// it, and sealed by the rule of the window's writes
    /// ([`Gate::lower_entry`]): only if what it held before carried its
    /// seal. A set that waits for the user's yes stays as its file had it.
    /// Called by [`Gate::begin`], with the turn at the disk.
    pub(in crate::access) fn lower_set(
        &self,
        store: &Arc<Store>,
        set: &str,
        rule: &str,
        click: &mut Click,
    ) {
        if set == REVIEW || !is_profile_id(set) {
            return;
        }
        let Some(stored) = live_value(store, SET_KIND, set) else {
            return;
        };
        let before = serde_json::from_value::<SetValue>(stored.clone())
            .ok()
            .filter(SetValue::is_sound);
        let Some(before) = before.filter(|set| !set.unconfirmed) else {
            return;
        };
        let mut after = before.clone();
        after.rules.retain(|known| known.id != rule);
        if after.rules.len() == before.rules.len() {
            return;
        }
        let _ = self.lower_entry(store, SET_KIND, set, Some(&stored), &after, true, click);
    }

    /// The log for a set the click removed.
    pub(in crate::access) fn finish_set_removed(&self, id: &str, click: &Click) -> bool {
        let removed = click.removed > 0;
        if removed {
            self.or_missing(self.note_set(SET_REMOVED, None, id));
        }
        removed && !click.failed && !click.seal_left
    }

    /// The log for a rule the click took out of a set.
    pub(in crate::access) fn finish_set_rule_removed(&self, set: &str, click: &Click) -> bool {
        if click.lowered {
            self.or_missing(self.note_set(SET_SAVED, None, set));
        }
        click.lowered && !click.failed
    }
}
