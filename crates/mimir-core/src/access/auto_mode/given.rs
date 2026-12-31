//! What the one yes to "AI may work" switched on beside the switch, and that
//! its end takes it back (`docs/SPEC.md`, "Der eine Schalter", "Aus nimmt
//! alles zurück, was das eine Ja gab"; finding M4 of the review of
//! `w-open`: "off" left access and all four levels on).
//!
//! The yes is to a list: access, the levels that are off, the switch. The
//! gate notes at the yes which of them were off, by its own state and not by
//! what the window thought ([`Gate::note_what_was_off`]). Whatever ends the
//! switch puts exactly those back, in the same step ([`State::end_open`]).
//! What the user had on before stays.
//!
//! The switch is on only as long as access and every level are: where the
//! user takes one of them away, here or in another window, it ends
//! ([`Gate::is_whole`]).
//!
//! It is memory of this run, like the switch. One thing outlives it: a level
//! the user had switched off for the machine was given back there by the yes,
//! so it is taken there again. That writes, so it is owed and done where
//! waiting keeps nobody ([`Gate::take_owed_levels`]). The debt itself is
//! written down at the yes, so that a run that ends without a word leaves it
//! to the next one ([`super::debt`]).

use mimir_proto::control::Level;

use super::super::machine::with_level;
use super::super::{Gate, State, Widening};
use super::AutoEnd;
use crate::limits::MachineItem;

/// What was off when the user said yes to the list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Given {
    access: bool,
    levels: Vec<Level>,
    /// Those of the levels the user had switched off for the machine.
    held: Vec<Level>,
}

impl Given {
    fn is_empty(&self) -> bool {
        !self.access && self.levels.is_empty()
    }
}

impl State {
    /// Puts back what the yes switched on. Holds at once; what the register
    /// has to say of it is owed.
    pub(super) fn take_back(&mut self, given: Given) {
        if given.access {
            self.settings.enabled = false;
        }
        for level in given.levels {
            self.settings.levels = with_level(self.settings.levels, level, false);
            self.levels_since.remove(&level);
        }
        self.auto.owed_levels.extend(given.held);
    }

    /// The user switched a level on again: nothing of it is owed any more.
    pub(in crate::access) fn level_is_given_anew(&mut self, level: Level) {
        self.auto.owed_levels.retain(|owed| *owed != level);
        self.debt_is_given_anew(level);
    }

    /// The levels the yes gave back on the machine, or is about to: those
    /// the register has to take again when the switch ends, also where this
    /// run does not see that end ([`super::debt`]).
    pub(super) fn held_by_the_switch(&self) -> Vec<Level> {
        let beside = self.auto.beside.iter().flat_map(|given| &given.held);
        beside.chain(&self.auto.given.held).copied().collect()
    }
}

impl Gate {
    /// The user said yes to this list. If the switch is on it, what of the
    /// rest is off right now is noted, for its end. Never with the state
    /// locked.
    pub(in crate::access) fn note_what_was_off(&self, list: &[Widening]) {
        if !list.contains(&Widening::Open) {
            return;
        }
        let look = self.look_at_machine();
        let before = self.settings_by(&look);
        let levels: Vec<Level> = Level::ALL
            .into_iter()
            .filter(|level| list.contains(&Widening::LevelOn(*level)))
            .filter(|level| !before.levels.allows(*level))
            .collect();
        let held = levels.iter().copied();
        let held = held.filter(|level| look.machine.is_taken(MachineItem::Level(*level)));
        let given = Given {
            access: list.contains(&Widening::AccessOn) && !before.enabled,
            held: held.collect(),
            levels,
        };
        self.state().auto.beside = Some(given);
        // Written down before the register gives any of them back: a run
        // that ends without a word leaves the debt behind (finding L4 of the
        // review of `d5067bfd..52146341`). Where that cannot be written the
        // debt holds for this run, as before.
        self.keep_debt();
    }

    /// The switch the yes was for did not go on: what went on beside it goes
    /// off again, for the user said yes to all of it or nothing. An entry
    /// says so, for those of the parts are in the log.
    pub(in crate::access) fn open_came_to_nothing(&self) {
        let mut state = self.state();
        let Some(given) = state.auto.beside.take() else {
            return;
        };
        if state.is_open() || given.is_empty() {
            return;
        }
        state.take_back(given);
        state.auto.open_unlogged.push(AutoEnd::User);
        drop(state);
        self.ring();
    }

    /// Whether access and every level are on: without them the switch is not.
    pub(super) fn is_whole(&self) -> bool {
        let settings = self.settings();
        settings.enabled
            && Level::ALL
                .into_iter()
                .all(|level| settings.levels.allows(level))
    }

    /// Takes on the machine again what the user had taken there before the
    /// yes. May wait. Not with a turn at the disk in hand.
    pub(in crate::access) fn take_owed_levels(&self) {
        // What a run before this one left owed is owed by this one.
        self.debt_from_before();
        let owed = std::mem::take(&mut self.state().auto.owed_levels);
        if !owed.is_empty() {
            let items: Vec<MachineItem> = owed.iter().copied().map(MachineItem::Level).collect();
            // Like every taking of the machine: kept at least for this run,
            // and tried again where it could not be written
            // (`limits_not_kept`).
            let kept = self.take_on_machine(&items);
            self.debt_was_taken(&owed, kept);
        }
        // What is written down of it goes once it stands on the machine.
        self.keep_debt();
    }
}
