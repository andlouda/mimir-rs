//! The setters of the gate that take a widening without its ticket
//! (`docs/SPEC.md`, "Aufheben braucht eine Bestätigung"; GF-M4 of the review
//! of 24 December 2026). For tests that need a gate with rights given, and
//! for the test interface, which only a program built with test mode has.
//!
//! Everything else calls [`Gate::begin`], [`Gate::set_settings`] and their
//! siblings, which refuse a widening, or the ticketed ways of
//! `super::widening`. A test (`tests/widening.rs`) reads the sources and
//! keeps these names out of the rest of the program.

use mimir_proto::control::Level;

use super::{AccessSettings, Begun, Clicked, DeveloperMode, Gate, PaneSite, UserChange};
use crate::limits::MachineItem;

impl Gate {
    /// Gives back what was taken on this machine as a whole
    /// (`super::machine`), clicked at that moment.
    pub fn give_on_machine_unticketed(&self, items: &[MachineItem], clicked: Clicked) -> bool {
        self.give_on_machine(items, clicked)
    }

    /// [`Gate::begin`], also for a change that gives an AI more.
    pub fn begin_unticketed(&self, change: UserChange) -> Begun {
        let turn = self.kept_turn();
        self.begin_in_turn(change, turn)
    }

    /// [`Gate::set_settings`], also for what switches something on.
    pub fn set_settings_unticketed(&self, settings: AccessSettings) {
        let turn = self.kept_turn();
        self.set_settings_in_turn(settings, &turn);
    }

    /// [`Gate::set_isolated`], also for letting the user's isolation go.
    pub fn set_isolated_unticketed(&self, pane: u64, isolated: bool) {
        self.finish(self.begin_unticketed(UserChange::Isolated { pane, isolated }));
    }

    /// [`Gate::set_simple_commands`], also for switching them on.
    pub fn set_simple_commands_unticketed(&self, pane: u64, site: PaneSite, on: bool) -> bool {
        self.finish(self.begin_unticketed(UserChange::SimpleCommands { pane, site, on }))
    }

    /// [`Gate::set_pane_level`], also for raising it.
    pub fn set_pane_level_unticketed(&self, pane: u64, highest: Level) -> bool {
        self.finish(self.begin_unticketed(UserChange::PaneLevel { pane, highest }))
    }

    /// [`Gate::set_pane_set`], also for switching one on.
    pub fn set_pane_set_unticketed(&self, pane: u64, set: &str, on: bool) -> bool {
        let set = set.to_owned();
        self.finish(self.begin_unticketed(UserChange::PaneSet { pane, set, on }))
    }

    /// [`Gate::set_developer`], also for switching something on.
    pub fn set_developer_unticketed(&self, mode: DeveloperMode) -> bool {
        self.finish(self.begin_unticketed(UserChange::Developer(mode)))
    }
}
