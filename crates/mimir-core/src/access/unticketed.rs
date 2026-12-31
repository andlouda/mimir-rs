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
use mimir_proto::AgentInFront;

use super::{
    usable_client_name, AccessSettings, Begun, Clicked, DeveloperMode, Gate, MadeClient, PaneSite,
    UserChange,
};
use crate::limits::MachineItem;

impl Gate {
    /// Gives back what was taken on this machine as a whole
    /// (`super::machine`), clicked at that moment.
    pub fn give_on_machine_unticketed(&self, items: &[MachineItem], clicked: Clicked) -> bool {
        self.give_on_machine(items, clicked)
    }

    /// [`Gate::begin`], also for a change that gives an AI more.
    pub fn begin_unticketed(&self, change: UserChange) -> Begun {
        // As a click hears of the other windows ([`Gate::clicked`]).
        self.hear_of_others();
        let raises = self.is_a_raise(&change);
        self.begin_anyway(change, raises)
    }

    /// [`Gate::set_settings`], also for what switches something on.
    pub fn set_settings_unticketed(&self, settings: AccessSettings) {
        let turn = self.kept_turn();
        self.set_settings_in_turn(settings, &turn, None);
    }

    /// [`Gate::set_isolated`], also for letting the user's isolation go.
    pub fn set_isolated_unticketed(&self, pane: u64, isolated: bool) {
        self.finish(self.begin_unticketed(UserChange::Isolated { pane, isolated }));
    }

    /// [`Gate::set_simple_commands`], also for switching them on.
    pub fn set_simple_commands_unticketed(&self, pane: u64, site: PaneSite, on: bool) -> bool {
        self.finish(self.begin_unticketed(UserChange::SimpleCommands { pane, site, on }))
    }

    /// [`Gate::set_auto_mode`], also for switching it on.
    pub fn set_auto_mode_unticketed(&self, pane: u64, site: PaneSite, on: bool) -> bool {
        self.finish(self.begin_unticketed(UserChange::AutoMode { pane, site, on }))
    }

    /// [`Gate::set_talking`], also for switching it on.
    pub fn set_talking_unticketed(&self, pane: u64, with: Option<AgentInFront>) -> bool {
        self.finish(self.begin_unticketed(UserChange::Talking { pane, with }))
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

    /// [`Gate::make_client`] without the user's yes to the bar.
    pub fn make_client_unticketed(&self, name: &str, highest: Level) -> Option<MadeClient> {
        let name = usable_client_name(name)?;
        self.write_client(self.clicked(), name, highest).ok()
    }

    /// Lets the calls on this connection through without a hello and without
    /// a key, up to level 4: for tests of what the gate holds a connection
    /// to that has nothing to do with who is on it.
    pub fn let_in_unticketed(&self, connection: u64) {
        self.admit_unkeyed(connection);
    }
}
