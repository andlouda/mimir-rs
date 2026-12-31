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
//! A settings preset opens several things with one yes (`docs/SPEC.md`,
//! "Einstellungsvorlagen"): [`Gate::ask_to_widen_all`] asks for a list under
//! one ticket. Its yes writes one entry for each, and grants all of them
//! once the last one is written, or none.
//!
//! [`Gate::begin`] and the plain setters refuse a widening. An isolation
//! the window made itself, before it knew whose pane it is, is none.
//! `super::unticketed` has the ways without a ticket, for tests and for the
//! test interface.

use std::collections::{BTreeMap, BTreeSet};

use mimir_proto::control::Level;

use super::at_click::Seen;
use super::why_void::{Void, VoidReason};
use super::{
    AccessSettings, AnswerWay, Begun, Clicked, Gate, StandingList, UserChange, USER_ROLE, WINDOW,
};
use crate::audit::{AuditEntry, AuditError, AuditOutcome};
use crate::limits::MachineItem;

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
    /// The pane goes into auto mode: every command of AI clients runs
    /// there without a question, all but the judge's hard list.
    AutoMode { pane: u64 },
    /// The user's one switch, "AI may work": every pane that is not isolated
    /// goes into auto mode, those that are there and those that come, on
    /// this machine and on SSH hosts, and text and Enter go to an agent that
    /// is proven to read the terminal (`auto_mode::open`).
    Open,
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
    /// What the user allowed for good counts again: this, and nothing else.
    /// Only a settings preset asks for it.
    StandingCounts(StandingList),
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
            | Widening::AutoMode { pane }
            | Widening::PaneLevelRaised { pane, .. }
            | Widening::PaneSetOn { pane, .. } => Some(*pane),
            Widening::AccessOn
            | Widening::Open
            | Widening::LevelOn(_)
            | Widening::DeveloperOn
            | Widening::DeveloperSshOn
            | Widening::DeveloperStays
            | Widening::StandingCounts(_)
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
            Widening::AutoMode { .. } => "auto_mode_confirmed",
            Widening::Open => "open_mode_confirmed",
            Widening::PaneLevelRaised { .. } => "pane_level_confirmed",
            Widening::PaneSetOn { .. } => "pane_set_confirmed",
            Widening::AccessOn => "access_confirmed",
            Widening::LevelOn(_) => "level_confirmed",
            Widening::DeveloperOn => "developer_mode_confirmed",
            Widening::DeveloperSshOn => "developer_ssh_confirmed",
            Widening::DeveloperStays => "developer_stays_confirmed",
            Widening::StandingCounts(_) => "standing_counts_confirmed",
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
    /// The gate has no such ticket: never asked, withdrawn, used, gone with
    /// its time, or one for a list and the user took something away since.
    NoSuchTicket,
    /// It has not stood for [`WIDENING_REST_MS`] yet. It stands on.
    TooEarly,
    /// The audit log did not take the entry: nothing is granted.
    NotLogged,
}

/// What was asked under one ticket.
#[derive(Debug)]
struct Asked {
    /// Never empty, and nothing twice. Each with the level the user saw then,
    /// where it raises one ([`Gate::level_seen`]).
    list: Vec<(Widening, Option<Level>)>,
    /// When it was asked, by the gate's clock.
    at: u64,
    /// What the user had taken away by then.
    seen: Seen,
    /// Asked with [`Gate::ask_to_widen_all`]: the list was made from what held
    /// at that moment, so whatever was taken since ends the question. That
    /// about one thing ends with what another window took.
    is_list: bool,
}

impl Asked {
    /// What was taken away since that ends the question, if anything was.
    fn overtaken_by(&self, now: Seen) -> Option<Void> {
        let is_ended = if self.is_list {
            self.seen != now
        } else {
            self.seen.differs_elsewhere(&now)
        };
        // A "no" of this window does not end one that is no list.
        let takes = if self.is_list {
            self.seen.takes
        } else {
            now.takes
        };
        let seen = Seen { takes, ..self.seen };
        let void = is_ended.then(|| Void::between(seen, now));
        void.map(|void| void.unwrap_or(VoidReason::Unknown.into()))
    }

    fn widenings(&self) -> Vec<Widening> {
        self.list.iter().map(|(what, _)| what.clone()).collect()
    }
}

/// One widening the user confirmed.
#[derive(Debug)]
struct Granted {
    what: Widening,
    /// The last moment it can be used.
    until: u64,
    /// As in [`Asked::list`].
    from: Option<Level>,
}

/// A yes the gate did not take. The change it was for finds no grant, and this
/// is why.
#[derive(Debug)]
struct RefusedYes {
    /// What it was to; empty where the gate knows no such question.
    list: Vec<Widening>,
    void: Void,
}

/// What the gate keeps of tickets.
#[derive(Debug, Default)]
pub(super) struct Widenings {
    /// The highest ticket that was ever asked with.
    last: u64,
    /// The tickets that stand, by their number.
    asked: BTreeMap<u64, Asked>,
    /// What was confirmed and logged and has not been used.
    granted: Vec<Granted>,
    /// The yeses that were refused and whose change did not come yet, the
    /// oldest first: for the words the user is told, and nothing else.
    refused: Vec<RefusedYes>,
    /// The panes whose isolation the window made itself, before it knew
    /// whose pane it is: letting such a one go needs no ticket.
    unclaimed: BTreeSet<u64>,
}

impl Widenings {
    /// Whether the window isolated this pane itself.
    pub(super) fn is_the_windows_own(&self, pane: u64) -> bool {
        self.unclaimed.contains(&pane)
    }

    /// Uses up the grant for this widening, if there is one that still
    /// counts at `now`.
    fn take(&mut self, what: &Widening, now: u64) -> Option<Granted> {
        self.granted.retain(|granted| granted.until >= now);
        let place = self.granted.iter().position(|kept| kept.what == *what)?;
        Some(self.granted.remove(place))
    }

    /// Uses up the grants for all of these, or none of them and says why.
    fn take_all(&mut self, wanted: &[Widening], now: u64) -> Result<Vec<Granted>, Void> {
        let is_granted = |what: &Widening| {
            let mut granted = self.granted.iter();
            granted.any(|kept| kept.what == *what && kept.until >= now)
        };
        if let Some(missing) = wanted.iter().find(|what| !is_granted(what)) {
            let void = self.why_not_granted(missing, now);
            self.granted.retain(|granted| granted.until >= now);
            return Err(void);
        }
        let taken = wanted.iter().filter_map(|what| self.take(what, now));
        Ok(taken.collect())
    }

    /// Keeps why a yes was not taken, for the change that follows it.
    fn refuse(&mut self, list: Vec<Widening>, void: Void) {
        if self.refused.len() >= MOST_TICKETS {
            self.refused.remove(0);
        }
        self.refused.push(RefusedYes { list, void });
    }

    /// The question about these was asked anew, or its yes was taken: what was
    /// refused before is not why one of them is missing.
    fn forget_refused(&mut self, list: &[(Widening, Option<Level>)]) {
        self.refused.retain(|refused| {
            let is_about = |what: &Widening| list.iter().any(|(asked, _)| asked == what);
            !refused.list.is_empty() && !refused.list.iter().any(is_about)
        });
    }

    /// Why there is no grant for this: its yes was refused, or none was given,
    /// or it is too long ago.
    fn why_not_granted(&mut self, what: &Widening, now: u64) -> Void {
        let last = |is_it: &dyn Fn(&RefusedYes) -> bool| self.refused.iter().rposition(is_it);
        let place = last(&|refused| refused.list.contains(what))
            .or_else(|| last(&|refused| refused.list.is_empty()));
        if let Some(place) = place {
            return self.refused.remove(place).void;
        }
        let ran_out = self.granted.iter().find(|granted| granted.what == *what);
        match ran_out {
            Some(granted) => {
                Void::from(VoidReason::ConfirmedTooLongAgo).counted(granted.until, now)
            }
            None => VoidReason::NotConfirmed.into(),
        }
    }
}

impl Gate {
    /// The window asks the user whether to widen: the ticket stands from
    /// now, by the gate's clock. `false` if a ticket of this number or a
    /// higher one was asked with before: a ticket is never used twice.
    pub fn ask_to_widen(&self, ticket: Ticket, what: Widening) -> bool {
        self.ask(ticket, vec![what], false)
    }

    /// The same for several widenings the user is asked about at once, each
    /// on a line of its own: one yes, for all of them or for none. `false`
    /// as well for an empty list and for one that names something twice.
    ///
    /// What the user takes away while the question stands ends it, whatever
    /// it is about: the list says what opens as things stood when it was
    /// asked ([`Gate::confirm_widenings`]).
    pub fn ask_to_widen_all(&self, ticket: Ticket, list: Vec<Widening>) -> bool {
        self.ask(ticket, list, true)
    }

    fn ask(&self, ticket: Ticket, list: Vec<Widening>, is_list: bool) -> bool {
        let twice = (list.iter().enumerate()).any(|(at, what)| list[..at].contains(what));
        if list.is_empty() || twice {
            return false;
        }
        let now = (self.clock)();
        let seen = self.clicked().seen;
        let list = list.into_iter().map(|what| {
            let from = self.level_seen(&what);
            (what, from)
        });
        let list: Vec<_> = list.collect();
        let mut state = self.state();
        let kept = &mut state.widenings;
        if ticket.0 <= kept.last {
            return false;
        }
        kept.last = ticket.0;
        kept.forget_refused(&list);
        kept.asked
            .retain(|_, asked| now.saturating_sub(asked.at) <= WIDENING_PATIENCE_MS);
        while kept.asked.len() >= MOST_TICKETS {
            kept.asked.pop_first();
        }
        let asked = Asked {
            list,
            at: now,
            seen,
            is_list,
        };
        kept.asked.insert(ticket.0, asked);
        true
    }

    /// The window no longer asks: the user said no, the bar went with its
    /// time or its pane, or another asking took its place. A no is a taking
    /// like every other: a yes from before that still waits for the log is
    /// void with it. The gate cannot tell a no from the rest, and a right
    /// that is not given is the smaller mistake.
    pub fn withdraw_widening(&self, ticket: Ticket) {
        self.state().widenings.asked.remove(&ticket.0);
        self.say_no();
    }

    /// The user said yes to what this ticket asked, and the yes came this
    /// way. Checks the ticket, writes the entry of the user's that says
    /// what was confirmed and how, and grants the widening once. May wait
    /// for the log: not for the window's own thread. Of a list
    /// ([`Gate::ask_to_widen_all`]) it names the first.
    pub fn confirm_widening(
        &self,
        ticket: Ticket,
        way: AnswerWay,
    ) -> Result<Widening, WideningRefused> {
        let list = self.confirm_widenings(ticket, way)?;
        list.into_iter().next().ok_or(WideningRefused::NoSuchTicket)
    }

    /// The same, with everything the ticket asked: an entry for each, in the
    /// order of the list, and all of them granted after the last one.
    ///
    /// If the log does not take one of them nothing is granted. Those before
    /// it stand in the log then, and say no more than the entry of a single
    /// widening does: that the user said yes, not what came of it.
    ///
    /// Why it was refused is kept for the change that follows: that one finds no
    /// grant, and the user is told the first cause ([`Gate::take_void`]).
    pub fn confirm_widenings(
        &self,
        ticket: Ticket,
        way: AnswerWay,
    ) -> Result<Vec<Widening>, WideningRefused> {
        // What another window took away is known only once it was read. Not with
        // the state locked: this may ask the vault.
        self.seals().limits_look();
        self.hear_of_others();
        let now = (self.clock)();
        let list = {
            let mut state = self.state();
            let seen_now = state.seen();
            let kept = &mut state.widenings;
            // One that is too early stands on; any other is used from here on,
            // whatever the log says.
            let Some(asked) = kept.asked.remove(&ticket.0) else {
                let reason = if ticket.0 > kept.last {
                    VoidReason::QuestionUnknown
                } else {
                    VoidReason::QuestionGone
                };
                kept.refuse(Vec::new(), reason.into());
                return Err(WideningRefused::NoSuchTicket);
            };
            let stood = now.saturating_sub(asked.at);
            let too_old = (stood > WIDENING_PATIENCE_MS).then(|| {
                Void::from(VoidReason::QuestionTooOld).counted(WIDENING_PATIENCE_MS, stood)
            });
            if let Some(void) = too_old.or_else(|| asked.overtaken_by(seen_now)) {
                kept.refuse(asked.widenings(), void);
                return Err(WideningRefused::NoSuchTicket);
            }
            if stood < WIDENING_REST_MS {
                let void = Void::from(VoidReason::TooEarly).counted(WIDENING_REST_MS, stood);
                kept.refuse(asked.widenings(), void);
                kept.asked.insert(ticket.0, asked);
                return Err(WideningRefused::TooEarly);
            }
            kept.forget_refused(&asked.list);
            asked.list
        };
        for (what, _) in &list {
            // No entry, no widening.
            if let Err(why) = self.note_confirmed(what, way, now) {
                let list = list.iter().map(|(what, _)| what.clone()).collect();
                let void = Void::of_log(&why);
                self.state().widenings.refuse(list, void);
                return Err(WideningRefused::NotLogged);
            }
        }
        let until = (self.clock)().saturating_add(GRANT_MS);
        let granted = list.iter().map(|(what, from)| Granted {
            what: what.clone(),
            until,
            from: *from,
        });
        let granted: Vec<Granted> = granted.collect();
        let list: Vec<Widening> = list.into_iter().map(|(what, _)| what).collect();
        // Before anything of it goes on: the end of the user's one switch
        // puts back what was off.
        self.note_what_was_off(&list);
        self.state().widenings.granted.extend(granted);
        Ok(list)
    }

    /// The level the page shows right now of what this would raise; `None` for
    /// whatever raises none.
    fn level_seen(&self, what: &Widening) -> Option<Level> {
        match what {
            Widening::PaneLevelRaised { pane, .. } => {
                Some(self.pane_levels().get(pane).copied().unwrap_or(Level::Run))
            }
            Widening::ClientLevelRaised { client, .. } => {
                self.client_to_change(client).map(|now| now.highest)
            }
            _ => None,
        }
    }

    /// Writes the entry that says the user confirmed this widening, and how.
    fn note_confirmed(&self, what: &Widening, way: AnswerWay, now: u64) -> Result<(), AuditError> {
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
        self.audit.record(&entry)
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
            // By what is switched, not by what counts at the moment.
            UserChange::AutoMode { pane, on: true, .. } => {
                (!self.state().has_auto(*pane)).then_some(Widening::AutoMode { pane: *pane })
            }
            // The same: by the switch, whatever counts at the moment.
            UserChange::Open { on: true } => (!self.state().is_open()).then_some(Widening::Open),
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
    /// review of 25 December 2026, for changes that wait for their ticket). The
    /// same where another program holds the turn of all windows
    /// ([`Gate::take_void`] says which it was).
    ///
    /// A level is raised only from where it stood when the user was asked:
    /// another window may have raised it since, and of two raises the smaller
    /// one holds ([`Gate::lowers_after_all`]).
    pub fn begin_ticketed(&self, change: UserChange, clicked: Clicked) -> Option<Begun> {
        let opens = matches!(change, UserChange::Open { on: true });
        let begun = self.begin_with_grants(change, clicked);
        // All of its list or nothing: also what went on before this step.
        if opens && begun.is_none() {
            self.open_came_to_nothing();
        }
        begun
    }

    fn begin_with_grants(&self, change: UserChange, clicked: Clicked) -> Option<Begun> {
        self.a_yes_begins();
        let grants = self.take_grants(&self.widenings_of(&change))?;
        // A change raises one level at most.
        let asked_from = grants.iter().find_map(|granted| granted.from);
        // The question and the change are one step against a click.
        let turn = self.kept_turn();
        let begun = self.yes_in_turn(clicked.seen, |yes| {
            let change = self.as_meant(change);
            // Asked in the turn: the level may be another one since the bar.
            let raises = self.is_a_raise(&change);
            let mut state = self.state();
            // An isolation that came in this very moment is not lifted by an
            // older yes: one look with the mark.
            if !yes.is_last_in(&state) {
                drop(state);
                self.yes_is_overtaken_here(yes);
                return None;
            }
            // An isolation that is let go is nobody's any more, and one that
            // the user makes is the user's.
            if let UserChange::Isolated { pane, isolated } = &change {
                if !*isolated {
                    state.widenings.unclaimed.remove(pane);
                }
            }
            let mut begun = self.to_disk(self.mark(change, raises, state));
            begun.click.asked_from = asked_from;
            Some(begun)
        });
        let begun = begun.flatten();
        drop(turn);
        self.log_of_yeses();
        if let Some(begun) = &begun {
            self.has_begun(begun);
        }
        begun
    }

    /// Uses up the grants for all of these, or for none of them if one is
    /// missing.
    pub(super) fn use_grants(&self, wanted: &[Widening]) -> bool {
        self.take_grants(wanted).is_some()
    }

    /// The same, with what was confirmed. `None` if one is missing.
    fn take_grants(&self, wanted: &[Widening]) -> Option<Vec<Granted>> {
        let now = (self.clock)();
        let taken = self.state().widenings.take_all(wanted, now);
        taken.map_err(|void| self.yes_is_void(void)).ok()
    }

    /// The yes to a list was refused ([`Gate::confirm_widenings`]), and no change
    /// follows that would say why.
    pub(super) fn list_was_refused(&self) {
        let last = self.state().widenings.refused.pop();
        self.yes_is_void(last.map_or(VoidReason::NotConfirmed.into(), |refused| refused.void));
    }

    /// [`Gate::set_settings`] for what the user switches in the running
    /// program: switching access or a level on needs the widening
    /// confirmed, each of them; switching off needs nothing. `false`, and
    /// nothing changes, if a confirmation is missing or the user took
    /// anything away since `clicked` ([`Gate::begin_ticketed`]).
    pub fn set_settings_ticketed(&self, settings: AccessSettings, clicked: Clicked) -> bool {
        self.a_yes_begins();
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
        // Without a place for data nothing can give the level back, and nothing
        // says so either: it would stay off, and the user would hear nothing.
        let is_held = |level: Level| {
            wanted.contains(&Widening::LevelOn(level))
                && self.machine_in_force().is_taken(MachineItem::Level(level))
        };
        if self.data_unusable() && Level::ALL.into_iter().any(is_held) {
            return self.no_yes(VoidReason::NoPlace);
        }
        let turn = self.kept_turn();
        let done = self.yes_in_turn(clicked.seen, |yes| {
            self.set_settings_in_turn(settings, &turn, Some(yes))
        });
        drop(turn);
        self.log_of_yeses();
        let Some(done) = done else {
            return false;
        };
        if done {
            self.misses.is_written();
        }
        self.log_machine_takings();
        done
    }
}
