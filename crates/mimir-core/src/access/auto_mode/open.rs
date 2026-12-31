//! The user's one switch, "AI may work" (`docs/SPEC.md`, "Zwei Arten von
//! Panes: offen und geschlossen"; the owner's word of 31 December 2026: "die
//! App soll nicht verkompliziert werden. Es soll einen sehr isolierten /
//! geschlossenen Modus / panes geben und der REst sollte recht offen
//! sein").
//!
//! With it every pane that is not isolated is an open one: auto mode, as
//! `super` has it, in each of them, those that are there and those that
//! come, on this machine and on SSH hosts, and text and Enter for an agent
//! that is proven to read the terminal ([`super::talking`]). An isolated
//! pane is a closed one, and nothing here reaches it.
//!
//! It is one more way into the same state, and nothing beside it:
//!
//! - Only the window switches it on, as the user, with a ticket the user
//!   confirmed ([`Widening::Open`]) and after its entry in the log
//!   ([`OPEN_ON`]). There is no tool for it and there must never be one.
//!   The window asks for the levels and for access under the same ticket,
//!   where they are off; the switch itself raises none, and goes on only
//!   where all of them did.
//! - It lives in memory, for this run. It is off after every start.
//! - It ends with the user's "off" and "all off", where access or a level is
//!   taken away, where the vault is locked or found locked, and with the
//!   run. Every pane that was open by it leaves auto mode with it, each with
//!   its entry, and what its yes switched on beside it goes off
//!   ([`super::given`]).
//! - A pane becomes open when the window says it is there
//!   ([`Gate::open_takes`]): the gate decides whether it may, as for every
//!   auto mode, and writes [`AUTO_ON`](super::AUTO_ON) with [`BY_OPEN`]
//!   first. A pane on an SSH host needs no developer mode for it: the user's
//!   yes to the switch names those panes. One an AI client opened is taken
//!   like every other, also on an SSH host, with no question of its own (the
//!   owner's word of 31 December 2026: "Ein Schalter für alles"; that
//!   replaces the question about each such pane). Whether the client may
//!   connect there at all is asked as ever.
//! - A pane in which a client or the user ended auto mode stays out until
//!   the switch is switched anew: a no is not taken back by the next look.
//!
//! [`Widening::Open`]: super::super::Widening::Open

use super::super::at_click::Seen;
use super::super::{Gate, PaneSite, State, UserChange, USER_ROLE, WINDOW};
use super::{Auto, AutoEnd, Start, AUTO_OFF, AUTO_ON};
use crate::audit::{AuditEntry, AuditOutcome};

/// The words of the entries for the switch going on and off. `allowed_by`
/// of the second says why, as for auto mode ([`AutoEnd`]); nothing where the
/// user switched it off.
pub const OPEN_ON: &str = "open_mode_on";
pub const OPEN_OFF: &str = "open_mode_off";
/// What `allowed_by` of [`AUTO_ON`](super::AUTO_ON) says for a pane that is
/// open because of the switch.
pub const BY_OPEN: &str = "open_mode";

impl State {
    /// Whether the user's one switch is on.
    pub(in crate::access) fn is_open(&self) -> bool {
        self.auto.open
    }

    /// Ends the switch: in memory, at once, with the entries owed to the
    /// log. Every pane that was open by it leaves auto mode, nothing is
    /// taken any more, what was kept of typing goes, texts on their way get
    /// no further, and what the same yes had switched on is off again
    /// ([`super::given`]).
    pub(in crate::access) fn end_open(&mut self, why: AutoEnd) {
        if !std::mem::take(&mut self.auto.open) {
            return;
        }
        self.end_talks(|_| true);
        let given = std::mem::take(&mut self.auto.given);
        self.take_back(given);
        self.auto.open_unlogged.push(why);
        self.auto.typing.clear();
        self.auto.declined.clear();
        self.end_auto_where(why, |auto| auto.open);
    }

    /// Auto mode of this pane was ended by a no of its own: the switch does
    /// not take the pane again.
    pub(in crate::access) fn declines_open(&mut self, pane: u64) {
        if self.auto.open {
            self.auto.declined.insert(pane);
        }
    }
}

impl Gate {
    /// Switches the user's one switch, as the user did in the window.
    /// Returns whether it is on afterwards.
    ///
    /// On only with the user's confirmation ([`Gate::begin_ticketed`]; this
    /// plain way in refuses it), while no vault waits to be opened, and only
    /// after its entry in the log. Off always holds, at once, whatever the
    /// vault says.
    pub fn set_open(&self, on: bool) -> bool {
        self.finish(self.begin(UserChange::Open { on }))
    }

    /// Switches it on, for a change that was begun when `seen` takings had
    /// been. Where that comes to nothing, so does what the same yes had
    /// switched on before it.
    pub(in crate::access) fn switch_open_on(&self, seen: Seen) -> bool {
        let is_on = self.try_open(seen);
        if !is_on {
            self.open_came_to_nothing();
        }
        is_on
    }

    fn try_open(&self, seen: Seen) -> bool {
        let _turn = self.switching();
        if self.yes_waits_for_vault() {
            return false;
        }
        if self.open_mode() {
            return true;
        }
        // Access or a level came to nothing: then nothing could work, and
        // the switch does not say that it does (finding L3 of the review of
        // `w-open`).
        if !self.is_whole() {
            return false;
        }
        // No switch without its entry in the log; the state is not locked
        // while the log is waited for.
        if !self.is_logged(self.audit.record(&self.open_entry(OPEN_ON, None))) {
            return false;
        }
        // Set only if the user took nothing away since, and the vault did
        // not close meanwhile.
        let set = self.gives(seen, |_| {
            let locked = self.rights_wait_for_vault();
            let mut state = self.state();
            if !locked {
                state.auto.open = true;
                state.auto.given = state.auto.beside.take().unwrap_or_default();
            }
            !locked
        });
        if set != Some(true) {
            self.audit
                .record_or_count(&self.open_entry(OPEN_OFF, None));
            return false;
        }
        self.ring();
        self.open_mode()
    }

    /// Whether the user's one switch is on right now. Where the vault is
    /// there and not open, or access or a level is off by now (also taken in
    /// another window), it ends here, if nothing ended it before.
    pub fn open_mode(&self) -> bool {
        if !self.state().auto.open {
            return false;
        }
        let why = if self.rights_wait_for_vault() {
            AutoEnd::Vault
        } else if self.is_whole() {
            return true;
        } else {
            AutoEnd::User
        };
        self.state().end_open(why);
        false
    }

    /// The window says that this pane is there and not isolated: while the
    /// switch is on it becomes an open one. `site` says where it runs.
    /// Returns whether the pane is in auto mode afterwards. Never for a pane
    /// that said no since the switch. Whoever opened the pane makes no
    /// difference: the one yes was to every pane that is not isolated.
    pub fn open_takes(&self, pane: u64, site: PaneSite) -> bool {
        let _turn = self.switching();
        if !self.open_mode() {
            return false;
        }
        let seen = {
            let state = self.state();
            if state.auto.on.contains_key(&pane) {
                drop(state);
                return self.auto_mode(pane);
            }
            if state.auto.declined.contains(&pane) {
                return false;
            }
            state.seen()
        };
        if !self.may_have_auto(pane, site, true, None) {
            return false;
        }
        let entry = AuditEntry {
            allowed_by: Some(BY_OPEN.to_owned()),
            ..self.pane_entry(pane, AUTO_ON)
        };
        if !self.is_logged(self.audit.record(&entry)) {
            return false;
        }
        // Looked at again and set in the same look: an isolation or the end
        // of the switch may have come in between.
        let auto = Auto {
            site,
            from: None,
            start: Start::NotLooked,
            open: true,
        };
        let set = self.gives(seen, |_| {
            // Not in one expression: the state is not locked twice.
            let is_open = self.state().auto.open;
            is_open && self.may_have_auto(pane, site, true, Some(auto))
        });
        if set != Some(true) {
            self.audit.record_or_count(&self.pane_entry(pane, AUTO_OFF));
            return false;
        }
        self.ring();
        self.auto_mode(pane)
    }

    /// The entries for the switch that ended since this was last asked.
    pub(super) fn open_ends(&self) -> Vec<AuditEntry> {
        let ends = std::mem::take(&mut self.state().auto.open_unlogged);
        ends.into_iter()
            .map(|why| self.open_entry(OPEN_OFF, why.said()))
            .collect()
    }

    fn open_entry(&self, tool: &'static str, allowed_by: Option<String>) -> AuditEntry {
        AuditEntry {
            time: (self.clock)(),
            role: USER_ROLE,
            client: WINDOW.to_owned(),
            tool,
            level: None,
            pane: None,
            profile: None,
            key: None,
            size: None,
            address: None,
            allowed_by,
            named: false,
            outcome: AuditOutcome::Done,
            local_port: None,
            remote_port: None,
            ssh_key: None,
        }
    }
}
