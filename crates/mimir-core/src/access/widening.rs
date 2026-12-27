//! The ticket for what gives an AI more (`docs/SPEC.md`, "Aufheben braucht
//! eine Bestätigung"; finding T2 of the threat model and GF-M4 of the
//! review of its first fix, 24 December 2026).
//!
//! Some things the user does in the window widen what AI clients reach:
//! ending the isolation of a pane, letting simple commands run unasked in
//! one, switching access or a level on, raising the highest level of a
//! pane, switching a set of approvals on in a pane, the developer mode and
//! its switch SSH, making a client of the control interface, raising its
//! level and letting go of the program it is pinned to. None of them happens at one key press or click: the
//! window asks first. The first form of that kept the asking in the window
//! alone, and the gate took the widening from whoever called it; the log
//! entry and the change were two things.
//!
//! Now the gate holds it. The window tells the gate that it asks
//! ([`Gate::ask_to_widen`], a [`Ticket`]). When the user has said yes, the
//! window presents the ticket with the way the yes came
//! ([`Gate::confirm_widening`]). The gate checks that the ticket is its
//! own, that it has stood for [`WIDENING_REST`] and not longer than
//! [`WIDENING_PATIENCE`], writes the entry of the user's that says what
//! was confirmed and how, and only then grants the widening: once, for
//! exactly what was asked, for a short while. A widening that arrives on
//! the ticketed way in ([`Gate::begin_ticketed`],
//! [`Gate::set_settings_ticketed`]) without such a grant is refused. No
//! entry, no widening.
//!
//! What may issue the yes is the caller's to say: today a press of the
//! pointer on the bar (`AnswerWay::Click`). A touch of the hardware key
//! presents the same ticket with `AnswerWay::HardwareKey`; nothing here
//! has to change for it, and a gate that takes no other way for a widening
//! is one comparison in `confirm_widening`.
//!
//! [`Gate::begin`] and the plain setters refuse a widening. An isolation
//! the window made itself, before it knew whose pane it is, is none.
//! `super::unticketed` has the ways without a ticket, for tests and for the
//! test interface.

use std::collections::{BTreeMap, BTreeSet};

use mimir_proto::control::Level;

use super::{AccessSettings, AnswerWay, Begun, Clicked, Gate, UserChange, USER_ROLE, WINDOW};
use crate::audit::{AuditEntry, AuditOutcome};

/// For how long a ticket has to have stood before its yes counts, by the
/// gate's clock: the rest of every question.
pub const WIDENING_REST_MS: u64 = 700;
/// For how long a ticket can be confirmed at all.
pub const WIDENING_PATIENCE_MS: u64 = 60_000;
/// For how long a confirmed widening waits for its change.
const GRANT_MS: u64 = 10_000;
/// How many tickets stand at once at most; the oldest goes.
const MOST_TICKETS: usize = 16;

/// Something that gives an AI more than it has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Widening {
    /// The isolation of the pane ends: AI clients reach it again.
    IsolationLifted { pane: u64 },
    /// Simple commands of AI clients run in the pane without a question.
    SimpleCommandsUnasked { pane: u64 },
    /// Access for AI clients is switched on.
    AccessOn,
    /// A level is switched on.
    LevelOn(Level),
    /// The pane gets a higher highest level.
    PaneLevelRaised { pane: u64, highest: Level },
    /// A set of approvals is switched on in the pane.
    PaneSetOn { pane: u64, set: String },
    /// The developer mode is switched on.
    DeveloperOn,
    /// The switch SSH of the developer mode is switched on.
    DeveloperSshOn,
    /// The developer mode no longer goes off at every start.
    DeveloperStays,
    /// A client of the control interface is made: whoever has its key is let
    /// in, up to this level. The name is the user's word.
    ClientMade { name: String, highest: Level },
    /// The client with this id gets a higher highest level.
    ClientLevelRaised { client: String, highest: Level },
    /// The client with this id is let in from any program again.
    ClientUnpinned { client: String },
    /// The user has looked at the list of clients, after it could not be told
    /// which they had removed: those on it are let in again.
    ClientsChecked,
}

impl Widening {
    /// The pane it is about, if it is about one.
    pub fn pane(&self) -> Option<u64> {
        match self {
            Widening::IsolationLifted { pane }
            | Widening::SimpleCommandsUnasked { pane }
            | Widening::PaneLevelRaised { pane, .. }
            | Widening::PaneSetOn { pane, .. } => Some(*pane),
            Widening::AccessOn
            | Widening::LevelOn(_)
            | Widening::DeveloperOn
            | Widening::DeveloperSshOn
            | Widening::DeveloperStays
            | Widening::ClientMade { .. }
            | Widening::ClientLevelRaised { .. }
            | Widening::ClientUnpinned { .. }
            | Widening::ClientsChecked => None,
        }
    }

    /// The word of the entry that says the user confirmed it: one of
    /// `crate::audit::PANE_ACTIONS` for what is about a pane, one of
    /// `crate::audit::USER_ACTIONS` for the rest.
    pub fn word(&self) -> &'static str {
        match self {
            Widening::IsolationLifted { .. } => "isolation_lifted",
            Widening::SimpleCommandsUnasked { .. } => "simple_commands_confirmed",
            Widening::PaneLevelRaised { .. } => "pane_level_confirmed",
            Widening::PaneSetOn { .. } => "pane_set_confirmed",
            Widening::AccessOn => "access_confirmed",
            Widening::LevelOn(_) => "level_confirmed",
            Widening::DeveloperOn => "developer_mode_confirmed",
            Widening::DeveloperSshOn => "developer_ssh_confirmed",
            Widening::DeveloperStays => "developer_stays_confirmed",
            Widening::ClientMade { .. } => "ai_client_make_confirmed",
            Widening::ClientLevelRaised { .. } => "ai_client_level_confirmed",
            Widening::ClientUnpinned { .. } => "ai_client_unpin_confirmed",
            Widening::ClientsChecked => "ai_clients_checked_confirmed",
        }
    }

    /// The level it names, for its entry.
    fn level(&self) -> Option<u8> {
        match self {
            Widening::LevelOn(level)
            | Widening::PaneLevelRaised { highest: level, .. }
            | Widening::ClientMade { highest: level, .. }
            | Widening::ClientLevelRaised { highest: level, .. } => Some(level.number()),
            _ => None,
        }
    }
}

/// The name of one asking, given by whoever asks (the window numbers its
/// bars): never used twice in a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Ticket(pub u64);

/// Why a ticket was not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WideningRefused {
    /// The gate has no such ticket: never asked, withdrawn, used, or gone
    /// with its time.
    NoSuchTicket,
    /// It has not stood for [`WIDENING_REST_MS`] yet. It stands on.
    TooEarly,
    /// The audit log did not take the entry: nothing is granted.
    NotLogged,
}

/// What the gate keeps of tickets.
#[derive(Debug, Default)]
pub(super) struct Widenings {
    /// The highest ticket that was ever asked with.
    last: u64,
    /// The tickets that stand: what each is for and when it was asked.
    asked: BTreeMap<u64, (Widening, u64)>,
    /// What was confirmed and logged and has not been used: until when.
    granted: Vec<(Widening, u64)>,
    /// The panes whose isolation the window made itself, before it knew
    /// whose pane it is: letting such a one go needs no ticket.
    unclaimed: BTreeSet<u64>,
}

impl Widenings {
    /// Uses up the grant for this widening, if there is one that still
    /// counts at `now`.
    fn take(&mut self, what: &Widening, now: u64) -> bool {
        self.granted.retain(|(_, until)| *until >= now);
        match self.granted.iter().position(|(granted, _)| granted == what) {
            Some(place) => {
                self.granted.remove(place);
                true
            }
            None => false,
        }
    }
}

impl Gate {
    /// The window asks the user whether to widen: the ticket stands from
    /// now, by the gate's clock. `false` if a ticket of this number or a
    /// higher one was asked with before: a ticket is never used twice.
    pub fn ask_to_widen(&self, ticket: Ticket, what: Widening) -> bool {
        let now = (self.clock)();
        let mut state = self.state();
        let kept = &mut state.widenings;
        if ticket.0 <= kept.last {
            return false;
        }
        kept.last = ticket.0;
        kept.asked
            .retain(|_, (_, asked)| now.saturating_sub(*asked) <= WIDENING_PATIENCE_MS);
        while kept.asked.len() >= MOST_TICKETS {
            kept.asked.pop_first();
        }
        kept.asked.insert(ticket.0, (what, now));
        true
    }

    /// The window no longer asks: the user said no, the bar went with its
    /// time or its pane, or another asking took its place. A no is a taking
    /// like every other: a yes from before that still waits for the log is
    /// void with it. The gate cannot tell a no from the rest, and a right
    /// that is not given is the smaller mistake.
    pub fn withdraw_widening(&self, ticket: Ticket) {
        let mut state = self.state();
        state.widenings.asked.remove(&ticket.0);
        state.took_away();
    }

    /// The user said yes to what this ticket asked, and the yes came this
    /// way. Checks the ticket, writes the entry of the user's that says
    /// what was confirmed and how, and grants the widening once. May wait
    /// for the log: not for the window's own thread.
    pub fn confirm_widening(
        &self,
        ticket: Ticket,
        way: AnswerWay,
    ) -> Result<Widening, WideningRefused> {
        let now = (self.clock)();
        let what = {
            let mut state = self.state();
            let kept = &mut state.widenings;
            let Some((_, asked)) = kept.asked.get(&ticket.0) else {
                return Err(WideningRefused::NoSuchTicket);
            };
            let stood = now.saturating_sub(*asked);
            if stood > WIDENING_PATIENCE_MS {
                kept.asked.remove(&ticket.0);
                return Err(WideningRefused::NoSuchTicket);
            }
            if stood < WIDENING_REST_MS {
                return Err(WideningRefused::TooEarly);
            }
            // Used from here on, whatever the log says.
            match kept.asked.remove(&ticket.0) {
                Some((what, _)) => what,
                None => return Err(WideningRefused::NoSuchTicket),
            }
        };
        let entry = AuditEntry {
            time: now,
            role: USER_ROLE,
            client: WINDOW.to_owned(),
            tool: what.word(),
            level: what.level(),
            pane: what.pane(),
            profile: None,
            key: None,
            size: None,
            address: None,
            allowed_by: Some(way.word().to_owned()),
            named: false,
            outcome: AuditOutcome::Done,
            local_port: None,
            remote_port: None,
            ssh_key: None,
        };
        // No entry, no widening.
        if self.audit.record(&entry).is_err() {
            return Err(WideningRefused::NotLogged);
        }
        let until = (self.clock)().saturating_add(GRANT_MS);
        self.state().widenings.granted.push((what.clone(), until));
        Ok(what)
    }

    /// Says whether the isolation of a pane is one the window made itself
    /// before it knew whose pane it is (`own`), or the user's or a
    /// server's. The window says it when it isolates. Letting the
    /// window's own go needs no ticket; the user's does.
    pub fn isolation_is_the_windows_own(&self, pane: u64, own: bool) {
        let mut state = self.state();
        if own {
            state.widenings.unclaimed.insert(pane);
        } else {
            state.widenings.unclaimed.remove(&pane);
        }
    }

    /// What a change of the user's would give an AI that it does not have
    /// as things stand; empty for a change that gives nothing more. The
    /// developer mode can give several at once.
    pub fn widenings_of(&self, change: &UserChange) -> Vec<Widening> {
        if let UserChange::Developer(_) | UserChange::DeveloperSwitch(..) = change {
            let now = self.developer_switches();
            let then = match change {
                UserChange::DeveloperSwitch(switch, on) => now.with(*switch, *on),
                UserChange::Developer(mode) => *mode,
                _ => now,
            };
            return [
                (then.on && !now.on, Widening::DeveloperOn),
                (then.ssh && !now.ssh, Widening::DeveloperSshOn),
                (
                    now.off_at_start && !then.off_at_start,
                    Widening::DeveloperStays,
                ),
            ]
            .into_iter()
            .filter_map(|(given, what)| given.then_some(what))
            .collect();
        }
        self.one_widening(change).into_iter().collect()
    }

    /// The first of [`Gate::widenings_of`].
    pub fn widening_of(&self, change: &UserChange) -> Option<Widening> {
        self.widenings_of(change).into_iter().next()
    }

    /// [`Gate::widenings_of`] for a change that gives one thing at most.
    fn one_widening(&self, change: &UserChange) -> Option<Widening> {
        match change {
            UserChange::Isolated {
                pane,
                isolated: false,
            } => {
                let state = self.state();
                (state.isolated.contains(pane) && !state.widenings.unclaimed.contains(pane))
                    .then_some(Widening::IsolationLifted { pane: *pane })
            }
            UserChange::SimpleCommands { pane, on: true, .. } => (!self
                .simple_commands_unasked(*pane))
            .then_some(Widening::SimpleCommandsUnasked { pane: *pane }),
            UserChange::PaneLevel { pane, highest } => {
                let now = self.pane_levels().get(pane).copied().unwrap_or(Level::Run);
                (*highest > now).then_some(Widening::PaneLevelRaised {
                    pane: *pane,
                    highest: *highest,
                })
            }
            UserChange::PaneSet {
                pane,
                set,
                on: true,
            } => {
                let is_on = (self.pane_sets().get(pane)).is_some_and(|sets| sets.on.contains(set));
                (!is_on).then(|| Widening::PaneSetOn {
                    pane: *pane,
                    set: set.clone(),
                })
            }
            UserChange::ClientLevel { client, highest } => {
                // One that does not count is not known to have any level.
                let now = self.client_to_change(client);
                let now = now.map_or(Level::Read, |now| now.highest);
                (*highest > now).then(|| Widening::ClientLevelRaised {
                    client: client.clone(),
                    highest: *highest,
                })
            }
            // Nothing to let go of only where an entry that counts says so.
            UserChange::ClientUnpinned(client) => self
                .client_to_change(client)
                .is_none_or(|now| now.program.is_some())
                .then(|| Widening::ClientUnpinned {
                    client: client.clone(),
                }),
            _ => None,
        }
    }

    /// Whether a change of the user's needs a ticket as things stand.
    pub fn widens(&self, change: &UserChange) -> bool {
        !self.widenings_of(change).is_empty()
    }

    /// [`Gate::begin`] for what the user does in the running program: a
    /// change that widens is begun only if the user confirmed exactly that
    /// widening a moment ago ([`Gate::confirm_widening`]), and uses that
    /// up. `None` for a widening nobody confirmed: nothing changes.
    ///
    /// `clicked` is the moment of the yes, taken on the window's thread. If
    /// the user took anything away since, that is the later word: nothing
    /// changes, and the grant is used up all the same (finding M1 of the
    /// review of 25 December 2026, for changes that wait for their ticket).
    pub fn begin_ticketed(&self, change: UserChange, clicked: Clicked) -> Option<Begun> {
        if !self.use_grants(&self.widenings_of(&change)) {
            return None;
        }
        // The question and the change are one step against a click.
        let turn = self.kept_turn();
        if self.state().seen() != clicked.seen {
            return None;
        }
        // An isolation that is let go is nobody's any more, and one that
        // the user makes is the user's.
        if let UserChange::Isolated { pane, isolated } = &change {
            if !*isolated {
                self.state().widenings.unclaimed.remove(pane);
            }
        }
        Some(self.begin_in_turn(change, turn))
    }

    /// Uses up the grants for all of these, or for none of them if one is
    /// missing.
    pub(super) fn use_grants(&self, wanted: &[Widening]) -> bool {
        let now = (self.clock)();
        let mut state = self.state();
        let kept = &mut state.widenings;
        kept.granted.retain(|(_, until)| *until >= now);
        let all_there = wanted
            .iter()
            .all(|what| kept.granted.iter().any(|(granted, _)| granted == what));
        if all_there {
            for what in wanted {
                kept.take(what, now);
            }
        }
        all_there
    }

    /// [`Gate::set_settings`] for what the user switches in the running
    /// program: switching access or a level on needs the widening
    /// confirmed, each of them; switching off needs nothing. `false`, and
    /// nothing changes, if a confirmation is missing or the user took
    /// anything away since `clicked` ([`Gate::begin_ticketed`]).
    pub fn set_settings_ticketed(&self, settings: AccessSettings, clicked: Clicked) -> bool {
        let before = self.settings();
        let mut wanted = Vec::new();
        if settings.enabled && !before.enabled {
            wanted.push(Widening::AccessOn);
        }
        for level in Level::ALL {
            if settings.levels.allows(level) && !before.levels.allows(level) {
                wanted.push(Widening::LevelOn(level));
            }
        }
        if !self.use_grants(&wanted) {
            return false;
        }
        let turn = self.kept_turn();
        if self.state().seen() != clicked.seen {
            return false;
        }
        self.set_settings_in_turn(settings, &turn);
        true
    }
}
