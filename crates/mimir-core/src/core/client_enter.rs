//! The one exception to the rule that only the user answers a question of
//! Mimir's own checking hook that stands in a terminal (`docs/SPEC.md`, "Wer
//! am Socket antwortet", point 4; the owner's decision of 1 January 2027:
//! "Ja, dann fragt Claude Code noch einmal").
//!
//! Where the hook cannot prove who listens at its socket (a pane in a
//! session of tmux) it holds nothing: Claude Code asks in the terminal, as
//! it always did, and the rule of [`super::question_doubt`] keeps every
//! Enter of an AI client away from that question. This file is the whole of
//! what lets one through, and everything it does not know leaves the rule
//! as it is.
//!
//! # What the core knows
//!
//! A hook that does not hold tells the core of its call before it asks
//! (`crate::hook_server::hold`, a line that says `asks`). The core judges
//! that call itself and notes here the id Claude Code gave it and whether
//! its question is kept for the user ([`AskedCalls`]). The scripts on SSH
//! hosts say no such line: nothing is ever noted for a pane on a host, and
//! nothing here holds there.
//!
//! # When an Enter of a client goes ([`State::enter_answers`])
//!
//! All of it, looked at when the client asks, once more when the entries
//! are written, and once more where the Enter is written:
//!
//! - the pane is there and not isolated, and no vault waits to be opened;
//! - a question of Mimir's hook is known to stand in it;
//! - the pane is not in doubt and its hooks are heard
//!   ([`super::question_doubt`]): no line was lost, it did not come back to
//!   an older session, nothing of a question became unknown;
//! - every call of the pane that is open and that the hook did not say it
//!   asks nothing about has an id, and is noted here under that id;
//! - none of those is kept for the user;
//! - whoever sends the Enter was proven to run in another pane. That, and
//!   that the user's switch is on and the pane open by it, is the gate's to
//!   say (`crate::access::held`); the core hears the pane of the sender.
//!
//! # The log first
//!
//! Then one entry [`YES_WORD`] is written for each of those calls, and only
//! once every one of them is in the log the calls are marked as answered
//! with a yes: no entry, no Enter. The entry names the pane; nothing of a
//! call stands in a log. The yes holds for one Enter and for
//! [`YES_HOLDS`], and only while the open calls are the very same.
//!
//! What is left: within that time the Enter of any client that a gate let
//! through for this pane is the one that goes, not only the Enter of the
//! client that was proven. It answers the very dialog the proven client
//! said yes to, and nothing else: the calls are held against the yes once
//! more where the Enter is written.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use mimir_proto::{HeldOutcome, PaneId, Request, Response};
use tokio::sync::oneshot;

use super::checked_calls::CheckedCalls;
use super::{held_calls, CoreLink, Envelope, State};
use crate::audit::AuditLog;

/// The word of the entry in the log of hooks for a call whose question in
/// the terminal an AI client answers with its Enter
/// (`crate::audit::HELD_EVENTS`).
pub(crate) const YES_WORD: &str = "hook_asked_yes_client";
/// For how long a yes that is in the log lets an Enter through.
pub(crate) const YES_HOLDS: Duration = Duration::from_secs(10);
/// The most calls that are noted of one pane. An older one is forgotten,
/// and is unknown from then on.
const MOST: usize = 64;

/// A call the hook has Claude Code ask about in the terminal.
struct Asked {
    /// What Claude Code calls it.
    id: String,
    /// Its question is kept for the user, as the core judged the call.
    only_user: bool,
    /// When the entry of a client's yes for it was written.
    yes: Option<Instant>,
}

/// The calls the hooks of the panes ask about in the terminal, as the core
/// judged them, and the log their answers are written to.
#[derive(Default)]
pub(crate) struct AskedCalls {
    /// The log of the hooks; `None` where the core hears no hooks.
    log: Option<Arc<AuditLog>>,
    of: HashMap<PaneId, Vec<Asked>>,
}

impl AskedCalls {
    /// The book of a core that writes what hooks do into this log.
    pub(crate) fn with_log(log: Option<Arc<AuditLog>>) -> Self {
        Self {
            log,
            of: HashMap::new(),
        }
    }

    /// The hook of this pane asks about this call. A second word on one call
    /// only ever makes it stricter, and ends a yes.
    pub(super) fn note(&mut self, pane: PaneId, id: String, only_user: bool) {
        let calls = self.of.entry(pane).or_default();
        if let Some(call) = calls.iter_mut().find(|call| call.id == id) {
            call.only_user |= only_user;
            call.yes = None;
            return;
        }
        if calls.len() >= MOST {
            calls.remove(0);
        }
        calls.push(Asked {
            id,
            only_user,
            yes: None,
        });
    }

    fn get(&self, pane: PaneId, id: &str) -> Option<&Asked> {
        self.of.get(&pane)?.iter().find(|call| call.id == id)
    }

    /// Whether there is at least one id, and every one of them is a noted
    /// call whose question a client may answer.
    fn are_for_clients(&self, pane: PaneId, ids: &[String]) -> bool {
        !ids.is_empty()
            && ids
                .iter()
                .all(|id| self.get(pane, id).is_some_and(|call| !call.only_user))
    }

    /// Whether every one of them has a yes in the log that still holds.
    fn have_a_yes(&self, pane: PaneId, ids: &[String], now: Instant) -> bool {
        let holds = |at: Instant| now.saturating_duration_since(at) < YES_HOLDS;
        !ids.is_empty()
            && ids
                .iter()
                .all(|id| self.get(pane, id).is_some_and(|call| call.yes.is_some_and(holds)))
    }

    /// The entries of a yes for these calls are in the log.
    fn yes_is_written(&mut self, pane: PaneId, ids: &[String], now: Instant) {
        for call in self.of.entry(pane).or_default() {
            if ids.contains(&call.id) {
                call.yes = Some(now);
            }
        }
    }

    /// One Enter went: no yes of this pane lets a second one through.
    fn yes_is_used(&mut self, pane: PaneId) {
        for call in self.of.entry(pane).or_default() {
            call.yes = None;
        }
    }

    /// The pane is gone.
    pub(super) fn forget(&mut self, pane: PaneId) {
        self.of.remove(&pane);
    }
}

/// Whether a write is an Enter and nothing else.
fn is_enter_alone(request: &Request) -> bool {
    matches!(request, Request::Input { bytes, .. } if bytes.as_slice() == b"\r")
}

impl CoreLink {
    /// Tells the core of a call the hook of a pane has Claude Code ask about
    /// in the terminal. Back once the core has it in its queue.
    pub(crate) async fn note_asked(&self, pane: PaneId, call: String, only_user: bool) {
        if let Some(core) = self.0.upgrade() {
            let noted = Envelope::NoteAsked {
                pane,
                call,
                only_user,
            };
            let _ = core.send(noted).await;
        }
    }
}

impl State {
    /// The calls whose question in the terminal of this pane an Enter of an
    /// AI client from another pane may answer, or why none may (see the top
    /// of this file). **The one place that says it.** Everything that is not
    /// known is a refusal, and the rule for an Enter stays as it is.
    pub(super) fn enter_answers(&self, pane: PaneId) -> Result<Vec<String>, HeldOutcome> {
        if !self.panes.contains_key(&pane) || self.typed_into.is_isolated(pane) {
            return Err(HeldOutcome::PaneClosed);
        }
        if held_calls::vault_waits(crate::seal::for_process().state()) {
            return Err(HeldOutcome::VaultLocked);
        }
        if !self.own_question_stands(pane) {
            return Err(HeldOutcome::Gone);
        }
        // Not unheard, and not in doubt: every reason of `question_doubt`
        // but the open call itself, which is what is asked about.
        let unheard = match self.pane_hosts.get(&pane) {
            Some(host) => host.checks_unheard(),
            None => self.hook_socket.is_none(),
        };
        if unheard || self.doubted_since(pane).is_some() {
            return Err(HeldOutcome::OnlyUser);
        }
        // Every call a question of the hook may stand for, by its id.
        let open = self.agent_more.calls.get(&pane);
        let ids: Vec<String> = open
            .and_then(CheckedCalls::unsettled_ids)
            .ok_or(HeldOutcome::OnlyUser)?
            .into_iter()
            .map(str::to_owned)
            .collect();
        if !self.asked.are_for_clients(pane, &ids) {
            return Err(HeldOutcome::OnlyUser);
        }
        Ok(ids)
    }

    /// `Request::AdmitEnter`: an AI client that the gate let through wants
    /// to answer the question in the terminal of `pane` with an Enter.
    /// `client_pane`: the pane that client runs in, as the system proved it.
    /// `bind`: write the entries and let one Enter through; without it only
    /// whether that would be done.
    pub(super) fn admit_enter(
        &mut self,
        pane: PaneId,
        client_pane: Option<PaneId>,
        bind: bool,
        reply: oneshot::Sender<Response>,
    ) {
        let said = |outcome| Response::HeldAnswered { outcome };
        // Whoever cannot be placed may be the agent itself.
        let looked = match client_pane {
            None => Err(HeldOutcome::ClientNotPlaced),
            Some(own) if own == pane => Err(HeldOutcome::OwnCall),
            Some(_) => self.enter_answers(pane),
        };
        let calls = match looked {
            Ok(calls) => calls,
            Err(refused) => {
                let _ = reply.send(said(refused));
                return;
            }
        };
        // A yes that is in the log and holds needs no second entry.
        if !bind || self.asked.have_a_yes(pane, &calls, Instant::now()) {
            let _ = reply.send(said(HeldOutcome::Answered));
            return;
        }
        let Some(log) = self.asked.log.clone() else {
            let _ = reply.send(said(HeldOutcome::NotWritten));
            return;
        };
        let back = self.back.clone();
        tokio::spawn(async move {
            // The log first: one entry for each call, and no Enter without
            // every one of them.
            for _ in &calls {
                if !crate::hook_server::record(&log, YES_WORD, Some(pane), None, None).await {
                    let _ = reply.send(said(HeldOutcome::NotWritten));
                    return;
                }
            }
            let (done, heard) = oneshot::channel();
            let written = Envelope::EnterYes {
                pane,
                calls,
                reply: done,
            };
            // The core marks the yes, if the very same calls still stand.
            let sent = match back.upgrade() {
                Some(core) => core.send(written).await.is_ok(),
                None => false,
            };
            let outcome = if sent {
                heard.await.unwrap_or(HeldOutcome::Gone)
            } else {
                HeldOutcome::Gone
            };
            let _ = reply.send(said(outcome));
        });
    }

    /// `Envelope::EnterYes`: the entries for these calls are in the log.
    /// Looked at once more, for the log took its time: only if the very
    /// same calls still stand to be answered does the yes count.
    pub(super) fn enter_yes(&mut self, pane: PaneId, calls: &[String]) -> HeldOutcome {
        match self.enter_answers(pane) {
            Ok(now) if now == calls => {
                self.asked.yes_is_written(pane, calls, Instant::now());
                HeldOutcome::Answered
            }
            Ok(_) => HeldOutcome::OnlyUser,
            Err(refused) => refused,
        }
    }

    /// Whether the question of Mimir's hook that stands in this pane has a
    /// client's yes in the log for every call it may be about, right now.
    pub(super) fn client_yes_stands(&self, pane: PaneId) -> bool {
        self.enter_answers(pane)
            .is_ok_and(|calls| self.asked.have_a_yes(pane, &calls, Instant::now()))
    }

    /// Whether this write of a client is the one Enter a yes in the log
    /// lets through; the yes is used up by it.
    pub(super) fn takes_the_client_enter(&mut self, pane: PaneId, request: &Request) -> bool {
        let goes = is_enter_alone(request) && self.client_yes_stands(pane);
        if goes {
            self.asked.yes_is_used(pane);
        }
        goes
    }
}

// Its tests are in `client_enter_tests.rs`, beside those of the rule it is
// the exception to (`talk_to_tests.rs`), with the panes of those tests.
