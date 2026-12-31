//! What the user's one switch owes the register, written down (`docs/SPEC.md`,
//! "Der eine Schalter", "Auch nach einem Absturz"; findings L4 and L5 of the
//! review of `d5067bfd..52146341`).
//!
//! A level the user had switched off for this machine is given back there by
//! the yes to the switch, and taken there again when the switch ends
//! ([`super::given`]). That it is to be taken again stood in memory alone: a
//! crash or a power cut while the switch was on, or in the minute after a
//! vault lock, and the level was on for good.
//!
//! So the debt is an entry of the store, of a kind of its own
//! ([`OWED_KIND`]), with the numbers of the levels and nothing else:
//!
//! - written at the yes, before the register gives anything back
//!   ([`Gate::keep_debt`], from `Gate::note_what_was_off`);
//! - gone once the levels stand in the register or beside it again
//!   ([`Gate::take_owed_levels`]); one the disk did not take
//!   ([`HowKept::ThisRunOnly`]) stays written down;
//! - read once by the next run, at its first look at what it owes, and
//!   taken on the machine like every taking: whatever the vault says.
//!
//! It is not sealed. Whoever writes it takes levels away and gives nothing;
//! whoever deletes it has what held before this entry existed. One that does
//! not read is none: nothing is known to be owed. Where it cannot be written
//! the debt holds for this run, as before.

use mimir_proto::control::Level;
use serde_json::{json, Value};

use super::super::{Gate, State};
use crate::seal::HowKept;
use crate::store::Store;

/// The kind of the entry that names the levels to be taken on this machine
/// again. One entry.
pub const OWED_KIND: &str = "open_switch_owed";

/// What this run knows of the entry.
#[derive(Debug, Default)]
pub(super) struct Debt {
    /// It was read in this run.
    read: bool,
    /// The levels it names, as far as this run knows.
    noted: Vec<Level>,
    /// Levels that were taken again and stand in this run alone: neither the
    /// vault nor the disk took them.
    unkept: Vec<Level>,
    /// Levels that are being taken on the machine right now: owed until they
    /// stand there, also for a look from beside (finding L3 of the review of
    /// `w-sec2`).
    being_taken: Vec<Level>,
}

/// These levels, each once, in the order of [`Level::ALL`].
fn in_order(levels: impl Fn(Level) -> bool) -> Vec<Level> {
    Level::ALL
        .into_iter()
        .filter(|level| levels(*level))
        .collect()
}

/// The levels a value of the entry names. Whatever else it says is not read.
fn levels_in(value: &Value) -> Vec<Level> {
    let numbers: Vec<u64> = value
        .get("levels")
        .and_then(Value::as_array)
        .map(|listed| listed.iter().filter_map(Value::as_u64).collect())
        .unwrap_or_default();
    in_order(|level| numbers.contains(&u64::from(level.number())))
}

/// What the entries on the disk name; `None` where they cannot be listed.
fn read(store: &Store) -> Option<Vec<Level>> {
    let listing = store.list::<Value>(OWED_KIND).ok()?;
    let mut owed = Vec::new();
    for entry in listing.live() {
        if let Some(value) = &entry.value {
            owed.extend(levels_in(value));
        }
    }
    Some(in_order(|level| owed.contains(&level)))
}

/// Has one entry name exactly these levels, and none where there are none.
fn write(store: &Store, levels: &[Level]) -> bool {
    let Ok(listing) = store.list::<Value>(OWED_KIND) else {
        return false;
    };
    let live: Vec<String> = listing.live().map(|entry| entry.id.clone()).collect();
    if levels.is_empty() {
        return live.iter().all(|id| store.delete(OWED_KIND, id).is_ok());
    }
    // The entry of before again, so that one file says it for good.
    let id = match listing.entries.first() {
        Some(entry) => entry.id.clone(),
        None => match Store::new_id() {
            Ok(id) => id,
            Err(_) => return false,
        },
    };
    let numbers: Vec<u8> = levels.iter().map(|level| level.number()).collect();
    let written = store
        .put(OWED_KIND, &id, &json!({ "levels": numbers }))
        .is_ok();
    for other in live.iter().filter(|other| **other != id) {
        let _ = store.delete(OWED_KIND, other);
    }
    written
}

impl State {
    /// What the entry has to name right now: what the switch holds of the
    /// register, what is owed to it, and what was taken for this run alone.
    fn debt_wanted(&self) -> Vec<Level> {
        let held = self.held_by_the_switch();
        in_order(|level| {
            held.contains(&level)
                || self.auto.owed_levels.contains(&level)
                || self.auto.debt.unkept.contains(&level)
                || self.auto.debt.being_taken.contains(&level)
        })
    }

    /// What is owed, to be taken now. It stays written down until
    /// [`Gate::debt_was_taken`].
    pub(super) fn debt_begins_to_be_paid(&mut self) -> Vec<Level> {
        let owed = std::mem::take(&mut self.auto.owed_levels);
        self.auto.debt.being_taken.extend(&owed);
        owed
    }

    /// The user switched a level on again: what was taken for this run alone
    /// is not to be taken by the next one.
    pub(super) fn debt_is_given_anew(&mut self, level: Level) {
        self.auto.debt.unkept.retain(|unkept| *unkept != level);
    }
}

impl Gate {
    /// Takes over what a run before this one left written down: owed from
    /// here on. Once per run, as soon as the store is there. Never with the
    /// state locked while the disk is read.
    pub(super) fn debt_from_before(&self) {
        if self.state().auto.debt.read {
            return;
        }
        let Some(store) = self.store() else {
            return;
        };
        // One that cannot be listed is asked again at the next look.
        let Some(owed) = read(&store) else {
            return;
        };
        let mut state = self.state();
        if state.auto.debt.read {
            return;
        }
        state.auto.debt.read = true;
        for level in &owed {
            if !state.auto.owed_levels.contains(level) {
                state.auto.owed_levels.push(*level);
            }
        }
        state.auto.debt.noted = owed;
    }

    /// Brings the entry in line with what is owed. `false` where it could
    /// not be: the debt holds for this run then. Writes only where something
    /// changed. May wait for the disk; never with the state locked.
    pub(in crate::access) fn keep_debt(&self) -> bool {
        self.debt_from_before();
        let Some(store) = self.store() else {
            return false;
        };
        let wanted = {
            let state = self.state();
            if !state.auto.debt.read {
                return false;
            }
            let wanted = state.debt_wanted();
            if wanted == state.auto.debt.noted {
                return true;
            }
            wanted
        };
        let written = write(&store, &wanted);
        if written {
            self.state().auto.debt.noted = wanted;
        }
        written
    }

    /// These levels were taken on the machine again, and this is how the
    /// taking stands: one that neither the vault nor the disk took stays
    /// written down, for the next run to take.
    pub(super) fn debt_was_taken(&self, levels: &[Level], kept: HowKept) {
        let mut state = self.state();
        state
            .auto
            .debt
            .being_taken
            .retain(|level| !levels.contains(level));
        if kept != HowKept::ThisRunOnly {
            return;
        }
        for level in levels {
            if !state.auto.debt.unkept.contains(level) {
                state.auto.debt.unkept.push(*level);
            }
        }
    }
}
