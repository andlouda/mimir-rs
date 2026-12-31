//! The panes AI clients open while some pane is in auto mode (`docs/SPEC.md`,
//! "Automodus eines Panes", "Panes, die ein KI-Client öffnet"): which take it
//! over, about which the user is asked once, and where a new pane begins.

use std::time::Duration;

use mimir_proto::control::{Tool, THIS_MACHINE};
use tokio::time::{sleep_until, timeout, Instant};

use super::super::{Gate, PaneSession, PaneSite, Record, State};
use super::{Auto, AutoEnd, Start, AUTO_INHERITED, FROM_PANE};
use crate::audit::AuditEntry;
use crate::command;

/// How long the answer to a client that opened a pane waits for the pane to
/// take auto mode over.
const BIRTH_PATIENCE: Duration = Duration::from_secs(2);

/// How a pane a client opened came to be, until it is settled.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::access) struct Born {
    /// The pane it takes auto mode over from: one that was in auto mode at
    /// the opening and runs on this machine, as this one does.
    from: Option<u64>,
    /// It runs on this machine.
    local: bool,
    /// The directory it begins in: that of the pane it comes from, as the
    /// system said it at the opening.
    pub(in crate::access) opens_in: Option<String>,
}

impl Born {
    /// Auto mode of this pane ended: nothing is taken over from it.
    pub(super) fn gives_up(&mut self, pane: u64) {
        self.from = self.from.filter(|from| *from != pane);
    }

    /// Whether it runs on this machine.
    pub(super) fn is_local(&self) -> bool {
        self.local
    }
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
    /// For these a yes could come to nothing: a pane on an SSH host without
    /// the switch SSH. The window says so once and asks nothing.
    pub barred: Vec<u64>,
}

impl State {
    /// A client opened this pane: kept until the window settled what
    /// becomes of it, or the pane is closed. It takes nothing over from a
    /// pane whose auto mode ended while it was opened.
    pub(in crate::access) fn born(&mut self, pane: u64, born: Born) {
        if !self.closed.contains(&pane) && !self.auto.on.contains_key(&pane) {
            let from = born.from.filter(|from| self.auto.on.contains_key(from));
            self.auto.births.insert(pane, Born { from, ..born });
        }
    }
}

impl Gate {
    /// What a pane this call opens takes over and where it begins, asked
    /// before it is opened.
    ///
    /// Auto mode comes from one pane, if that is in auto mode at this moment
    /// and both run on this machine: the one the client itself runs in, as
    /// the system says it of the process at the other end of the connection.
    /// Only where the system names none is it the pane the call names. On an
    /// SSH host nothing says in which pane a client runs, so nothing is taken
    /// over there.
    pub(in crate::access) async fn born_from(&self, record: &Record, tool: &Tool) -> Born {
        let beside = match tool {
            Tool::OpenPane { beside, .. } => *beside,
            Tool::OpenHostSession { profile, .. } => {
                return Born {
                    local: profile == THIS_MACHINE,
                    ..Born::default()
                }
            }
            _ => return Born::default(),
        };
        let (peer, patience) = {
            let state = self.state();
            let peer = state.clients.number_of(record.connection);
            (peer, state.remotes_patience)
        };
        let own = match peer {
            Some(number) => timeout(patience, self.executor.pane_of_process(number))
                .await
                .ok()
                .flatten(),
            None => None,
        };
        let on = self.auto_mode_panes();
        let from = own.or(beside).filter(|pane| {
            // Its session may be one another window isolated.
            let state = self.state();
            on.contains(pane) && state.has_auto_here(*pane) && !state.is_in_doubt(*pane)
        });
        let opens_in = match from.or(beside).or(own) {
            Some(near) => self.directory_beside(near).await,
            None => None,
        };
        Born {
            from,
            local: true,
            opens_in,
        }
    }

    /// The directory a pane beside this one begins in: where the shell of
    /// that pane stands, as the system says it and never the program in it.
    /// `None`, and the new pane begins at home, for a pane on a host (its
    /// paths are the host's), one that is kept from clients, a directory that
    /// is SSH's or Mimir's, and one that is not there for a pane outside: a
    /// box can have directories of its own.
    async fn directory_beside(&self, pane: u64) -> Option<String> {
        let is_here = {
            let state = self.state();
            let of_session = state.sessions.get(&pane).map(PaneSession::site);
            !state.pane_profiles.contains_key(&pane)
                && of_session.is_none_or(|site| site == PaneSite::Local)
        };
        if !is_here || self.is_isolated(pane) {
            return None;
        }
        let stands = self.where_stands(pane).await;
        let directory = stands.directory?;
        let homes: Vec<&str> = stands.homes.iter().map(String::as_str).collect();
        if command::directory_is_protected(&command::at_home(&directory, &homes)) {
            return None;
        }
        let there = timeout(BIRTH_PATIENCE, tokio::fs::metadata(&directory)).await;
        matches!(there, Ok(Ok(found)) if found.is_dir()).then_some(directory)
    }

    /// The panes clients opened that are not settled yet: which take auto
    /// mode over, about which the user is asked, and for which no yes could
    /// come to anything. With no pane in auto mode nothing is offered and
    /// the births are forgotten.
    pub fn auto_births(&self) -> AutoBirths {
        let on = self.auto_mode_panes();
        let ssh_free = self.developer().ssh_free();
        let mut state = self.state();
        if on.is_empty() {
            state.auto.births.clear();
            return AutoBirths::default();
        }
        let mut births = AutoBirths::default();
        let hidden = state.hidden();
        for (pane, born) in &state.auto.births {
            if hidden.contains(pane) {
                continue;
            }
            let of_session = state.sessions.get(pane).map(PaneSession::site);
            let is_local = of_session.map_or(born.local, |site| site == PaneSite::Local);
            if is_local && born.from.is_some_and(|from| on.contains(&from)) {
                births.inherit.push(*pane);
            // While the user's one switch is on a yes to a pane on an SSH
            // host comes to something without the developer mode.
            } else if is_local || ssh_free || state.auto.open {
                births.offer.push(*pane);
            } else {
                births.barred.push(*pane);
            }
        }
        births
    }

    /// The window asked the user about this pane, or said why it does not:
    /// it is not offered again.
    pub fn auto_offer_settled(&self, pane: u64) {
        self.state().auto.births.remove(&pane);
    }

    /// Lets a pane a client opened take auto mode over from the pane it came
    /// from. The window says when; whether it may, and from which pane, is
    /// what the gate itself recorded at the opening ([`Gate::born_from`]).
    /// The entry in the log names that pane, and comes first. `true` if the
    /// pane is in auto mode afterwards.
    ///
    /// Its floor is the directory auto mode of that other pane began in,
    /// wherever its own shell stands (finding M2 of the second review: it
    /// took the first directory it was seen in, which was the home).
    pub fn inherit_auto_mode(&self, pane: u64) -> bool {
        let _turn = self.switching();
        if !self.auto_births().inherit.contains(&pane) {
            return false;
        }
        let (from, start, seen) = {
            let state = self.state();
            let from = state.auto.births.get(&pane).and_then(|born| born.from);
            let origin = from.and_then(|from| state.auto.on.get(&from));
            let start = match origin.map(|origin| &origin.start) {
                Some(Start::At(directory)) => Start::At(directory.clone()),
                // Nobody looked, or could: not the first place this one is
                // seen in instead.
                Some(Start::NotLooked | Start::Unknown) | None => Start::Unknown,
            };
            (from, start, state.seen())
        };
        let Some(from) = from else {
            return false;
        };
        if !self.may_have_auto(pane, PaneSite::Local, false, None) {
            return false;
        }
        let entry = AuditEntry {
            allowed_by: Some(format!("{FROM_PANE}{from}")),
            ..self.pane_entry(pane, AUTO_INHERITED)
        };
        if !self.is_logged(self.audit.record(&entry)) {
            return false;
        }
        // The pane it comes from is looked at once more, in the same turn
        // that sets it: its auto mode may have ended meanwhile.
        let auto = Auto {
            site: PaneSite::Local,
            from: Some(from),
            start,
            // Taken over from a pane, with its floor: it ends with that
            // pane, whatever the user's one switch says.
            open: false,
        };
        let set = self.gives(seen, |_| {
            self.auto_births().inherit.contains(&pane)
                && self.may_have_auto(pane, PaneSite::Local, false, Some(auto))
        });
        // And once more behind it: an end that came in between did not find
        // this pane among those that took it over.
        if set == Some(true) && !self.state().has_auto_here(from) {
            self.state().end_auto(pane, AutoEnd::Origin(from));
            self.log_auto_ends();
            return false;
        }
        if set != Some(true) {
            let end = self.end_entry_of(pane, AutoEnd::Origin(from));
            self.audit.record_or_count(&end);
            return false;
        }
        self.ring();
        self.auto_mode(pane)
    }

    /// Whether a pane a client has just opened is in auto mode, for the
    /// answer: one that takes it over is waited for, for a moment.
    pub(in crate::access) async fn is_born_auto(&self, pane: u64) -> bool {
        let mut bell = self.agents.subscribe();
        let deadline = Instant::now() + BIRTH_PATIENCE;
        loop {
            drop(bell.borrow_and_update());
            let is_awaited = self
                .state()
                .auto
                .births
                .get(&pane)
                .is_some_and(|born| born.from.is_some());
            if !is_awaited {
                break;
            }
            tokio::select! {
                rung = bell.changed() => {
                    if rung.is_err() {
                        break;
                    }
                }
                () = sleep_until(deadline) => break,
            }
        }
        self.auto_for_clients().contains(&pane)
    }
}
