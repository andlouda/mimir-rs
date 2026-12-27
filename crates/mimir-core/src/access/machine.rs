//! What the user takes away on this machine as a whole (`docs/SPEC.md`, "Der
//! ganze Rechner im Register"; [`crate::limits::MachineItem`]): the way into
//! the register, and the one reading of it.
//!
//! The checks of a call do not ask it yet, and the program calls nothing of
//! this: that comes with the settings presets (steps V2 and V3 of
//! `docs/VORLAGEN-BAUPLAN.md`). Whoever calls it writes the entry of the
//! user's into the log: for what gives, before. What gives has no way in here
//! without a ticket but the one for tests (`super::unticketed`).
//!
//! There is no tool for any of it, and there must never be one.

use super::{Clicked, Gate};
use crate::limits::register::Word;
use crate::limits::{MachineInForce, MachineItem, Take};
use crate::seal::HowKept;

impl Gate {
    /// What is taken on this machine right now, and how often each item was.
    pub fn machine_in_force(&self) -> MachineInForce {
        self.seals().machine()
    }

    /// The user takes these away: at the click, whatever the vault says. It is
    /// a taking like every other, so a yes that still waits is void. The
    /// answer says how long it holds.
    pub fn take_on_machine(&self, items: &[MachineItem]) -> HowKept {
        let _turn = self.kept_turn();
        self.state().took_away();
        let takes: Vec<Take> = items.iter().map(|item| item.take()).collect();
        self.seals().limits_take(&takes)
    }

    /// The user confirmed that these are given back. Not while the vault has to
    /// be opened first, and not if anything was taken away since the click, in
    /// this window or another one ([`Gate::gives`]). `false` then, and if it
    /// could not be written.
    pub(super) fn give_on_machine(&self, items: &[MachineItem], clicked: Clicked) -> bool {
        if self.rights_wait_for_vault() {
            return false;
        }
        let words: Vec<Word> = items.iter().map(|item| Word::Give(item.give())).collect();
        let give = || self.seals().limits_say(&words, clicked.seen.elsewhere);
        self.gives(clicked.seen, give) == Some(true)
    }

    /// Whether something the user took away is written nowhere and ends with
    /// this run. It is tried again every minute until it is written.
    pub fn limits_not_kept(&self) -> bool {
        self.seals().limits_not_kept()
    }
}
