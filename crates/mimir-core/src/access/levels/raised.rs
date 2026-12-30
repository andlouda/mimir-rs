//! A higher level for a session, as the user clicked it, and what is put back
//! where nothing comes of that yes.

use std::sync::Arc;

use mimir_proto::control::Level;
use serde_json::Value;

use super::super::limits::says_once_given;
use super::super::{live_value, Gate, VoidReason, PANE_LEVEL_KIND};
use super::{read_levels, LevelValue, Raise, SessionPlace};
use crate::seal::limits::InForce;
use crate::seal::Reading;
use crate::store::Store;

/// How often an entry is tried to be put back: each time a "no" came right
/// between its draft and the last step.
const TRIES: u32 = 5;

/// What a raise may have changed, as it stood before.
struct Were {
    /// The entries, and what each said.
    entries: Vec<(String, Value)>,
    /// What a seal kept of an entry that was gone already.
    sealed_alone: Vec<(String, Value)>,
}

impl Gate {
    /// The entries that name this session while their seal was made for another
    /// one: whoever raises the level of this session takes them away, and what
    /// the seal keeps for the other holds on.
    pub(in crate::access) fn levels_sealed_for_others(
        &self,
        store: &Store,
        place: &SessionPlace,
    ) -> Vec<String> {
        let Reading::Open(opened) = self.seals().reading() else {
            return Vec::new();
        };
        let Ok(listing) = store.list::<Value>(PANE_LEVEL_KIND) else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for entry in listing.live() {
            let of_other = entry.value.as_ref().is_some_and(|value| {
                LevelValue::read(value).is_some_and(|level| level.is_for(place))
                    && opened.seals_other_session(PANE_LEVEL_KIND, &entry.id, value)
            });
            if of_other {
                found.push(entry.id.clone());
            }
        }
        found
    }

    /// Gives a session a higher level than it had, as the user clicked it:
    /// every entry and seal of before that says less goes, or says the new
    /// level where there is no vault, and the register is lifted. `false` if it
    /// is not so afterwards, also because the user took something away since
    /// ([`Gate::gives`]) or the level is not the one they saw any more; then
    /// what held holds on. Called with the turn at the switches.
    ///
    /// The register comes last: until then it holds the session down, also if
    /// the run breaks off. Every entry that ends was read before the first
    /// write: one that is there since is a "no".
    pub(super) fn raise_level(&self, store: &Arc<Store>, raise: &Raise<'_>) -> bool {
        let Raise { place, highest, .. } = *raise;
        self.gives_whole(raise.seen, |yes| {
            if self.level_as_written(raise.pane) != raise.from {
                return self.no_yes(VoidReason::Changed);
            }
            let before = read_levels(store, &self.seals()).known_for(place);
            let ids = self.level_ids(store, place);
            let were = self.levels_as_they_are(store, &ids);
            let of_others = self.levels_sealed_for_others(store, place);
            // The entry that says it, where there is no register or no room.
            let by_register = self.register_would_say(place, highest);
            let own = if highest == Level::Run || by_register {
                None
            } else {
                let id = ids.first().cloned().map_or_else(Store::new_id, Ok);
                let raised = serde_json::to_value(LevelValue::of(place, highest));
                match (id, raised) {
                    (Ok(id), Ok(raised)) => Some((id, raised)),
                    _ => return self.no_yes(VoidReason::EntryNotWritten),
                }
            };
            let entries_say_it = || {
                let written = own.as_ref().is_none_or(|(id, raised)| {
                    if self.kept_by_entries() {
                        self.put_yes(yes, store, PANE_LEVEL_KIND, id, raised)
                    } else {
                        self.place_yes(yes, store, PANE_LEVEL_KIND, id, raised)
                    }
                });
                let own = own.as_ref().map(|(id, _)| id);
                let mut others = ids.iter().filter(|id| Some(*id) != own);
                written && others.all(|id| self.is_gone_with_seal(yes, store, PANE_LEVEL_KIND, id))
            };
            let done = entries_say_it()
                && self.lift_level(place, highest, yes)
                && (!by_register || highest == Level::Run || self.register_has(place, highest));
            if done {
                for id in &of_others {
                    let _ = store.delete(PANE_LEVEL_KIND, id);
                }
                return true;
            }
            let is_back = self.put_levels_back(store, &were, own.as_ref());
            // The registers as well, so that nobody lifts it by taking a file.
            if let Some(before) = before.filter(|_| !ids.is_empty() || own.is_some()) {
                if is_back {
                    self.restrict_level(place, before);
                } else {
                    self.restrict_level_alone(place, before);
                }
            }
            false
        })
    }

    /// Whether the register of an open vault will say `highest` of this session
    /// once that is given: not where it has no room for one more.
    fn register_would_say(&self, place: &SessionPlace, highest: Level) -> bool {
        let seals = self.seals();
        let InForce::Is(kept) = seals.limits() else {
            return false;
        };
        matches!(seals.reading(), Reading::Open(_)) && says_once_given(&kept, place, highest)
    }

    fn levels_as_they_are(&self, store: &Store, ids: &[String]) -> Were {
        let reading = self.seals().reading();
        let mut were = Were {
            entries: Vec::new(),
            sealed_alone: Vec::new(),
        };
        for id in ids {
            let kept = || match &reading {
                Reading::Open(opened) => opened.kept_of(PANE_LEVEL_KIND, id),
                _ => None,
            };
            if let Some(value) = live_value(store, PANE_LEVEL_KIND, id) {
                were.entries.push((id.clone(), value));
            } else if let Some(value) = kept() {
                were.sealed_alone.push((id.clone(), value));
            }
        }
        were
    }

    /// A raise was not done after all: the entries it changed are there again as
    /// they were, and the one it made (`own`, with what it wrote) goes. One that
    /// says something else is a "no" since, or was never changed, and stays.
    /// `false` if one that says more could not be written over.
    fn put_levels_back(
        &self,
        store: &Arc<Store>,
        were: &Were,
        own: Option<&(String, Value)>,
    ) -> bool {
        let is_new = |(own, _): &&(String, Value)| were.entries.iter().all(|(id, _)| id != own);
        if let Some((own, raised)) = own.filter(is_new) {
            let there = live_value(store, PANE_LEVEL_KIND, own);
            if there.is_none_or(|there| there == *raised) {
                self.end_level(store, own);
            }
        }
        for (id, value) in &were.sealed_alone {
            let _ = self.kept_by_entries() && self.seal_no(PANE_LEVEL_KIND, id, value);
        }
        let mut all = true;
        for (id, value) in &were.entries {
            let raised = own.filter(|(own, _)| own == id).map(|(_, raised)| raised);
            match self.level_back_in_place(store, id, value, raised) {
                Some(true) if self.kept_by_entries() => {
                    let _ = self.seal_no(PANE_LEVEL_KIND, id, value);
                }
                Some(_) => {}
                None => all = false,
            }
        }
        all
    }

    /// Puts one entry back where it is gone or says what the raise wrote
    /// (`raised`). Written as a draft like the yes itself, for a "no" without the
    /// turn may be writing less into this very entry (finding B2 of the review of
    /// `w-gv4`): looked at once the draft is there, and put only over what was
    /// seen then. No look at the mark: this gives nothing, and a "no" about
    /// something else must not leave the higher level there, so it is tried again
    /// then. `Some(false)` if it says something else and stays, `None` if it
    /// could not be written.
    ///
    /// No test comes between the look and the rename: the clock of a store, with
    /// which the tests of two windows step in, is asked before a file is written,
    /// and between those two nothing is. That a draft goes only over what stood
    /// there is tested at `Store::put_in_place`.
    fn level_back_in_place(
        &self,
        store: &Store,
        id: &str,
        value: &Value,
        raised: Option<&Value>,
    ) -> Option<bool> {
        for _ in 0..TRIES {
            let ready = store.prepare(PANE_LEVEL_KIND, id, Some(value)).ok()?;
            let there = live_value(store, PANE_LEVEL_KIND, id);
            if there.is_some() && there.as_ref() != raised {
                store.forget_prepared(&ready);
                return Some(false);
            }
            if store.put_in_place(&ready).ok()? {
                return Some(true);
            }
        }
        None
    }
}
