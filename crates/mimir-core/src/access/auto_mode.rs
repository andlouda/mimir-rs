//! Auto mode of a pane (`docs/SPEC.md`, "Automodus eines Panes"): the user
//! lets the commands of AI clients run in one pane without a question,
//! all but the hard list of the judge
//! (`mimir_judge::command::Judgment::hard_limits`).
//!
//! It goes the way of the switch for simple commands, and holds less long:
//!
//! - Only the window switches it on, as the user, with a ticket the user
//!   confirmed ([`Widening::AutoMode`]) and after its entry in the log
//!   ([`AUTO_ON`]). There is no tool for it and there must never be one.
//! - It lives in memory, for this run: no entry, no seal, nothing a restart
//!   or another window finds. While a vault is there and not open it does
//!   not count, as no switch of a pane does; it counts again when the vault
//!   is opened.
//! - It ends at once when the user switches it off, isolates or closes the
//!   pane, and for a pane on an SSH host when the developer mode or its
//!   switch SSH goes off. Every end the gate sees is in the log
//!   ([`AUTO_OFF`]).
//! - It raises no level, counts only while the standing approvals count,
//!   and lifts nothing for an isolated pane: all of that is asked before
//!   it is.
//! - It covers `run_command` alone. Enter, keys, text and opening a pane
//!   ask as they did.
//!
//! A pane a client opens with `open_pane` beside a pane on this machine
//! that is in auto mode inherits it, once, at its birth
//! ([`Gate::inherit_auto_mode`], [`AUTO_INHERITED`]): both run on this
//! machine as the same user, so the new pane reaches nothing the old one
//! did not. Every other pane a client opens while some pane is in auto mode
//! is offered to the user once ([`Gate::auto_births`]); until the user
//! says yes it is an ordinary pane.

use std::collections::{BTreeMap, BTreeSet};

use super::at_click::Seen;
use super::{Gate, PaneSession, PaneSite, State, Taken, UserChange};
use crate::audit::AuditEntry;

/// What the audit entry says of a command that ran without a question
/// because its pane is in auto mode.
pub const PANE_AUTO: &str = "pane_auto";
/// The words of the entries for auto mode switched on and off, and for a
/// pane that took it over from the pane it was opened beside.
pub const AUTO_ON: &str = "auto_mode_on";
pub const AUTO_OFF: &str = "auto_mode_off";
pub const AUTO_INHERITED: &str = "auto_mode_inherited";

/// Whether a pane on this machine has auto mode only if its program runs
/// in a box (`docs/SPEC.md`, "Automodus eines Panes", "Die Box"). Off until
/// the box is checked and on by default: the owner's decision of 30
/// December 2026. A pane on an SSH host has no box of Mimir's, and this
/// never asks for one there.
///
/// Switching it on is this line and [`Gate::box_suffices`], which has to
/// ask the runtime of the pane then; as it stands it would refuse every
/// pane on this machine, which fails closed.
pub const AUTO_NEEDS_BOX: bool = false;

/// How a pane a client opened came to be, until it is settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Born {
    /// The pane `open_pane` named as the one to open it beside.
    pub(super) beside: Option<u64>,
    /// Opened with `open_pane`, which opens on this machine.
    pub(super) local: bool,
}

/// What the window does about the panes clients opened
/// ([`Gate::auto_births`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutoBirths {
    /// These take auto mode over: the window calls
    /// [`Gate::inherit_auto_mode`] for each.
    pub inherit: Vec<u64>,
    /// For these the user is asked once.
    pub offer: Vec<u64>,
}

impl State {
    /// The user has just switched auto mode off in this pane.
    pub(super) fn takes_auto(&self, pane: u64) -> bool {
        self.taken.values().any(|taken| *taken == Taken::Auto(pane))
    }

    /// A client opened this pane: kept until the window settled what
    /// becomes of it, or the pane is closed.
    pub(super) fn born(&mut self, pane: u64, born: Born) {
        if !self.closed.contains(&pane) {
            self.auto_births.insert(pane, born);
        }
    }
}

impl Gate {
    /// Switches auto mode in a pane, as the user did in the window. `site`
    /// says where the pane runs. Returns whether the pane is in auto mode
    /// afterwards.
    ///
    /// On only with the user's confirmation ([`Gate::begin_ticketed`]; this
    /// plain way in refuses it), for a pane that is not isolated, not kept
    /// back and not closed, on an SSH host only while the developer mode
    /// with its switch SSH is on, and only after its entry in the log. Off
    /// always holds, at once.
    pub fn set_auto_mode(&self, pane: u64, site: PaneSite, on: bool) -> bool {
        self.finish(self.begin(UserChange::AutoMode { pane, site, on }))
    }

    /// Switches auto mode on, for a change that was begun when `seen`
    /// takings had been.
    pub(super) fn switch_auto_on(&self, pane: u64, site: PaneSite, seen: Seen) -> bool {
        let _turn = self.switching();
        if self.yes_waits_for_vault() {
            return false;
        }
        if self.state().auto.contains_key(&pane) {
            return self.auto_mode(pane);
        }
        if !self.may_have_auto(pane, site, false) {
            self.pane_refuses(pane, site);
            return false;
        }
        // No auto mode without its entry in the log; the state is not
        // locked while the log is waited for.
        if !self.is_logged(self.audit.record(&self.pane_entry(pane, AUTO_ON))) {
            return false;
        }
        // Looked at again and set in the same look: an isolation or the end
        // of the developer mode may have come in between, and nothing goes
        // on if the user took anything away since.
        let set = self.gives(seen, |_| self.may_have_auto(pane, site, true));
        if set != Some(true) {
            self.pane_refuses(pane, site);
            self.note_auto(pane, false);
            return false;
        }
        self.state().auto_births.remove(&pane);
        self.auto_mode(pane)
    }

    /// Whether a pane may be in auto mode as things stand. With `set` it is
    /// when this returns `true`.
    fn may_have_auto(&self, pane: u64, site: PaneSite, set: bool) -> bool {
        // Read before the state is looked at, never with it locked.
        let ssh_free = self.developer().ssh_free();
        let withheld = self.withheld_panes();
        let boxed = self.box_suffices(pane);
        let mut state = self.state();
        // A session that is known says itself where it runs.
        let site = state.sessions.get(&pane).map_or(site, PaneSession::site);
        let may = !state.isolated.contains(&pane)
            && !state.lacks(pane)
            && !withheld.contains(&pane)
            && !state.closed.contains(&pane)
            && (site == PaneSite::Local || ssh_free)
            && (site != PaneSite::Local || boxed);
        if may && set {
            state.auto.insert(pane, site);
        }
        may
    }

    /// Whether the runtime of a pane on this machine is enough for auto
    /// mode ([`AUTO_NEEDS_BOX`]).
    fn box_suffices(&self, _pane: u64) -> bool {
        !AUTO_NEEDS_BOX
    }

    /// Takes auto mode away from a pane. `true` if it had it.
    pub(super) fn take_auto(&self, pane: u64) -> bool {
        let mut state = self.state();
        state.auto_births.remove(&pane);
        state.auto.remove(&pane).is_some()
    }

    /// Takes it away and writes that it ended, if the pane had it.
    pub(super) fn end_auto(&self, pane: u64) {
        if self.take_auto(pane) {
            self.note_auto(pane, false);
        }
    }

    /// Writes that auto mode of a pane ended (or, with `on`, began). An end
    /// holds whether the entry can be written or not.
    pub(super) fn note_auto(&self, pane: u64, on: bool) {
        let word = if on { AUTO_ON } else { AUTO_OFF };
        self.audit.record_or_count(&self.pane_entry(pane, word));
    }

    /// Ends auto mode of every pane on an SSH host: the developer mode or
    /// its switch SSH went off. It does not come back with the mode.
    pub(super) fn end_ssh_auto(&self) {
        let dropped = Self::drop_ssh_auto(&mut self.state());
        for pane in dropped {
            self.note_auto(pane, false);
        }
    }

    /// The same in the state alone, for whoever holds it.
    pub(super) fn drop_ssh_auto(state: &mut State) -> Vec<u64> {
        let mut dropped = Vec::new();
        state.auto.retain(|pane, site| {
            let keep = *site == PaneSite::Local;
            if !keep {
                dropped.push(*pane);
            }
            keep
        });
        dropped
    }

    /// Ends auto mode in every pane at once, as the user asked on the page
    /// "AI". How many panes had it.
    pub fn end_all_auto(&self) -> usize {
        let panes: Vec<u64> = self.state().auto.keys().copied().collect();
        for pane in &panes {
            self.set_auto_mode(*pane, PaneSite::Local, false);
        }
        panes.len()
    }

    /// Whether this pane is in auto mode right now.
    pub fn auto_mode(&self, pane: u64) -> bool {
        self.auto_mode_panes().contains(&pane)
    }

    /// The panes in auto mode right now; never one that is kept from
    /// clients, none while the vault is there and not open, and on an SSH
    /// host only while the developer mode with its switch SSH holds.
    /// Looked at again on every call, although isolating and the developer
    /// mode drop it already.
    pub fn auto_mode_panes(&self) -> BTreeSet<u64> {
        let on: BTreeMap<u64, PaneSite> = self.state().auto.clone();
        if on.is_empty() || self.rights_wait_for_vault() {
            return BTreeSet::new();
        }
        let ssh_free = self.developer().ssh_free();
        let withheld = self.hidden_panes();
        let state = self.state();
        on.into_iter()
            .filter(|(pane, site)| {
                !state.takes_auto(*pane)
                    && Self::unasked_in(&state, *pane, *site, ssh_free, &withheld)
            })
            .map(|(pane, _)| pane)
            .collect()
    }

    /// The same as a client is told it: none while the approvals rest.
    pub(super) fn auto_for_clients(&self) -> BTreeSet<u64> {
        if self.standing_counts() {
            self.auto_mode_panes()
        } else {
            BTreeSet::new()
        }
    }

    /// What lets a command through in a pane in auto mode: [`PANE_AUTO`],
    /// if the judge found nothing of its hard list in it (`free`) and the
    /// pane is in auto mode now.
    pub(super) fn auto_lets(&self, pane: u64, free: bool) -> Option<String> {
        (free && self.auto_mode(pane)).then(|| PANE_AUTO.to_owned())
    }

    /// The panes clients opened that are not settled yet: which take auto
    /// mode over from the pane they were opened beside, and which the user
    /// is asked about. A pane inherits only if `open_pane` named a pane
    /// beside it that is in auto mode now and runs on this machine. Any
    /// other is offered while some pane is in auto mode; with none in auto
    /// mode nothing is offered and the birth is forgotten.
    pub fn auto_births(&self) -> AutoBirths {
        let on = self.auto_mode_panes();
        let mut state = self.state();
        if on.is_empty() {
            state.auto_births.clear();
            return AutoBirths::default();
        }
        let mut births = AutoBirths::default();
        let hidden = state.hidden();
        for (pane, born) in &state.auto_births {
            if hidden.contains(pane) || state.auto.contains_key(pane) {
                continue;
            }
            let from_local = born.beside.is_some_and(|beside| {
                on.contains(&beside) && state.auto.get(&beside) == Some(&PaneSite::Local)
            });
            if born.local && from_local {
                births.inherit.push(*pane);
            } else {
                births.offer.push(*pane);
            }
        }
        births
    }

    /// The window asked the user about this pane, or the user said no: it
    /// is not offered again.
    pub fn auto_offer_settled(&self, pane: u64) {
        self.state().auto_births.remove(&pane);
    }

    /// Lets a pane a client opened take auto mode over from the pane it
    /// was opened beside. The window says when; whether it may is looked up
    /// here, from what the gate itself recorded when the pane was opened:
    /// the pane is one a client opened with `open_pane`, the pane it named
    /// beside it is in auto mode now, and both run on this machine. The
    /// entry in the log names the pane it came from, and comes first.
    /// `true` if the pane is in auto mode afterwards.
    pub fn inherit_auto_mode(&self, pane: u64) -> bool {
        let _turn = self.switching();
        if !self.auto_births().inherit.contains(&pane) {
            return false;
        }
        let Some(beside) = self
            .state()
            .auto_births
            .get(&pane)
            .and_then(|born| born.beside)
        else {
            return false;
        };
        let seen = self.state().seen();
        if !self.may_have_auto(pane, PaneSite::Local, false) {
            return false;
        }
        let entry = AuditEntry {
            allowed_by: Some(format!("{FROM_PANE}{beside}")),
            ..self.pane_entry(pane, AUTO_INHERITED)
        };
        if !self.is_logged(self.audit.record(&entry)) {
            return false;
        }
        // The pane it comes from is looked at once more, in the same look
        // that sets it: its auto mode may have ended meanwhile.
        let set = self.gives(seen, |_| {
            self.auto_mode(beside) && self.may_have_auto(pane, PaneSite::Local, true)
        });
        if set != Some(true) {
            self.note_auto(pane, false);
            return false;
        }
        self.state().auto_births.remove(&pane);
        self.ring();
        self.auto_mode(pane)
    }
}

/// How `allowed_by` names the pane an auto mode was taken over from.
pub const FROM_PANE: &str = "from_pane:";

/// Whether `allowed_by` names a pane so.
pub fn names_from_pane(by: &str) -> bool {
    by.strip_prefix(FROM_PANE)
        .is_some_and(|pane| !pane.is_empty() && pane.parse::<u64>().is_ok())
}
