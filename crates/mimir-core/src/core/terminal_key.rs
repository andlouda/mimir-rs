//! The one key the core itself presses in the terminal of a pane, for a
//! question of Mimir's checking hook that stands there and in Mimir's window
//! (`docs/SPEC.md`, "Wer am Socket antwortet", point 4; the owner's word of
//! 1 January 2027: hooks on SSH hosts work as the local ones do).
//!
//! Where the hook cannot prove who listens at its socket (a pane in a
//! session of tmux, a pane on an SSH host) it never allows anything: Claude
//! Code asks in the terminal. The hook tells the core of its call first
//! (`crate::hook_server::hold`, a line that says `asks`), the core judges
//! the call and puts the same question into its window
//! ([`super::held_calls`], [`super::held_calls::Put::in_terminal`]), and
//! whoever may answer there does: the user, or an AI client through the tool
//! `held_call`, by the rules of [`super::held_calls::Source::admits`]. No
//! Enter of a client is let through for such a question: the rule of
//! [`super::question_doubt`] stands as it is.
//!
//! # The key
//!
//! Once the entry of an answer is in the log ([`State::terminal_answered`]),
//! the core presses the key the adapter of the agent names for it
//! (`mimir_agents::Adapter::permission_keys`), and only where **everything that
//! is known leaves one dialog that can stand there, that of the answered call**
//! ([`State::key_to_press`], the one place that says it):
//!
//! - the pane is there, no vault waits, its hooks are heard, and it is not in
//!   doubt ([`super::question_doubt`]);
//! - the agent told of one dialog, no other question of any kind is open, and
//!   **no other call of any tool is open in the pane**: Claude Code tells of a
//!   dialog without naming its call, and of a call before its dialog;
//! - of that call a hook told with its text, and nothing that was said of it
//!   does not fit ([`super::checked_calls::CheckedCalls::shown`]);
//! - nothing was typed into the pane since the last prompt the agent took
//!   ([`super::typed_into`]);
//! - the agent that told of the dialog is in front of the terminal
//!   ([`crate::agent_front`]), looked at right before;
//! - the call has its own answer here, not older than [`ANSWER_HOLDS`].
//!
//! Anything else: no key. The answer stays in the log, the question in the
//! terminal stands, and the window says with the question that it has to be
//! answered by hand, as soon as that is so. What is heard of the pane later is
//! looked at again ([`State::terminal_questions_heard`]).
//!
//! # What a forged line gains
//!
//! Whoever can write to the socket of the hooks (a process of the pane, on a host
//! every process of that user that reads the mark) can show a text that is not
//! that of the call. The hook of the call tells of it as well, or says that it
//! could not; the two then differ, and no key goes. An end of a call that no key
//! can have brought about stops every key until the agent was at rest. What is
//! left: a process that ends the real hook before it speaks, and one that forges
//! every line of the agent's reporting hook too (`docs/SPEC.md`, "Wer am Socket
//! antwortet", point 4).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use mimir_proto::control::RefusalCode;
use mimir_proto::{AgentInFront, InFront, PaneId, Request, Response};
use tokio::sync::oneshot;

use super::held_calls::Unanswered;
use super::{CoreLink, Envelope, State};
use crate::agent_front;
use crate::audit::AuditLog;
use crate::input_latch::Stamp;

/// The word of the entry in the log of hooks for a key the core pressed
/// (`crate::audit::HELD_EVENTS`).
pub(crate) const KEY_WORD: &str = "hook_key_sent";
/// For how long an answer that is in the log can still press its key.
pub(crate) const ANSWER_HOLDS: Duration = Duration::from_secs(30);
/// The most answers that are kept of one pane.
const MOST: usize = 64;

/// An answer given in Mimir to a question that also stands in a terminal.
struct Answer {
    /// What Claude Code calls the call.
    call: String,
    yes: bool,
    /// When its entry was in the log.
    at: Instant,
    /// The key for it was pressed.
    keyed: bool,
}

/// The answers to such questions, by pane, and the log a pressed key is
/// written to.
#[derive(Default)]
pub(crate) struct TerminalAnswers {
    log: Option<Arc<AuditLog>>,
    of: HashMap<PaneId, Vec<Answer>>,
}

impl TerminalAnswers {
    /// The answers of a core that writes what hooks do into this log.
    pub(crate) fn with_log(log: Option<Arc<AuditLog>>) -> Self {
        Self {
            log,
            of: HashMap::new(),
        }
    }

    /// An answer whose entry is in the log. A second one to the same call
    /// changes nothing: the first stands.
    pub(super) fn take(&mut self, pane: PaneId, call: String, yes: bool, now: Instant) {
        let answers = self.of.entry(pane).or_default();
        if answers.iter().any(|answer| answer.call == call) {
            return;
        }
        if answers.len() >= MOST {
            answers.remove(0);
        }
        answers.push(Answer {
            call,
            yes,
            at: now,
            keyed: false,
        });
    }

    /// The answer to this call that can still press its key.
    pub(super) fn fresh(&self, pane: PaneId, call: &str, now: Instant) -> Option<bool> {
        let answer = self
            .of
            .get(&pane)?
            .iter()
            .find(|answer| answer.call == call && !answer.keyed)?;
        (now.saturating_duration_since(answer.at) < ANSWER_HOLDS).then_some(answer.yes)
    }

    pub(super) fn keyed(&mut self, pane: PaneId, call: &str) {
        for answer in self.of.entry(pane).or_default() {
            if answer.call == call {
                answer.keyed = true;
            }
        }
    }

    /// Forgets what is about no open call any more. An answer that still
    /// waits for its key stays for its time: the beginning of its call may
    /// be told after it.
    fn keep_only(&mut self, pane: PaneId, open: &[&str], now: Instant) {
        if let Some(answers) = self.of.get_mut(&pane) {
            answers.retain(|answer| {
                let waits =
                    !answer.keyed && now.saturating_duration_since(answer.at) < ANSWER_HOLDS;
                waits || open.contains(&answer.call.as_str())
            });
        }
    }

    /// The pane is gone.
    pub(super) fn forget(&mut self, pane: PaneId) {
        self.of.remove(&pane);
    }
}

impl CoreLink {
    /// Tells the core that a question that also stands in a terminal was
    /// answered in Mimir, once the entry of that answer is in the log.
    pub(crate) async fn terminal_answered(&self, pane: PaneId, call: String, yes: bool) {
        if let Some(core) = self.0.upgrade() {
            let answered = Envelope::TerminalAnswer { pane, call, yes };
            let _ = core.send(answered).await;
        }
    }
}

impl CoreLink {
    /// Tells the core that a word of a hook on this call was not taken (it
    /// came faster than lines are read, or its entry could not be written):
    /// what else was said of the call is held against nothing.
    pub(crate) async fn terminal_distrusted(&self, pane: PaneId, call: String) {
        if let Some(core) = self.0.upgrade() {
            let _ = core.send(Envelope::TerminalDoubt { pane, call }).await;
        }
    }
}

impl State {
    /// `Envelope::TerminalDoubt`: a word of a hook on this call was not read. No
    /// key for it, and its question leaves the window.
    pub(super) fn terminal_distrusted(&mut self, pane: PaneId, call: &str) {
        if self.panes.contains_key(&pane) {
            let calls = self.agent_more.calls.entry(pane).or_default();
            calls.distrust(call);
            self.terminal_conflict(pane, call);
        }
    }

    /// What was said of this call does not fit together: its question leaves the
    /// window, which says so, and the terminal is answered by hand.
    pub(super) fn terminal_conflict(&mut self, pane: PaneId, call: &str) {
        let here = self.held.in_terminal_mut(pane);
        let standing: Vec<u64> = here
            .filter(|(_, there)| there.call == call)
            .map(|(question, _)| question)
            .collect();
        for question in standing {
            self.held_over(question, Unanswered::Conflict);
        }
    }

    /// Whether a key that goes into this pane now would reach a dialog, or the
    /// place where one comes, and nothing else: the pane is there, no vault
    /// waits, its hooks are heard, it is in no doubt, and nothing was typed
    /// into it that an Enter would send off or choose.
    fn takes_a_key(&self, pane: PaneId) -> bool {
        let unheard = match self.pane_hosts.get(&pane) {
            Some(host) => host.checks_unheard(),
            None => self.hook_socket.is_none(),
        };
        self.panes.contains_key(&pane)
            && !self.held_vault_waits()
            && !unheard
            && self.doubted_since(pane).is_none()
            && !self.typed_into.holds_a_line(pane)
    }

    /// Whether the only dialog that can stand in this pane is that of this call
    /// (finding H1 of the review of `bd596304..f0f1eb83`): by the book of the
    /// calls Mimir's hook checks, which holds the question against what was
    /// shown of it, and by the book of all calls of the agent, in which nothing
    /// else may be open. `asked`: the agent told of the dialog.
    fn is_the_only_one(&self, pane: PaneId, call: &str, asked: bool) -> bool {
        let question = match self.agent_more.calls.get(&pane) {
            Some(calls) => calls.the_one_question(),
            None => Ok(None),
        };
        let fits = match question {
            Ok(Some(one)) => one == call,
            Ok(None) => !asked,
            Err(()) => false,
        };
        let kept = self.hook_states.get(&pane);
        fits && kept.map_or(!asked, |kept| kept.calls.is_alone(call, asked))
    }

    /// Whether a key of the core's could answer the question about this
    /// call, as far as that can be said before anybody answered: no other
    /// call of the pane waits for one. For what the window says with the
    /// question.
    pub(super) fn key_could_go(&self, pane: PaneId, call: &str) -> bool {
        let has_keys = self.hook_states.get(&pane).is_none_or(|kept| {
            mimir_agents::adapter(kept.agent)
                .permission_keys()
                .is_some()
        });
        let told = self.permission_is_open(pane);
        has_keys && self.takes_a_key(pane) && self.is_the_only_one(pane, call, told)
    }

    /// The key to press in this pane right now, and the call it answers;
    /// `None` wherever anything is not as the top of this file says.
    fn key_to_press(&self, pane: PaneId) -> Option<(String, &'static [u8])> {
        let kept = self.hook_states.get(&pane)?;
        let keys = mimir_agents::adapter(kept.agent).permission_keys()?;
        let calls = self.agent_more.calls.get(&pane)?;
        let call = calls.the_one_question().ok()??;
        // The dialog stands, the agent said so, and it is the only one.
        if !self.takes_a_key(pane) || !self.is_the_only_one(pane, call, true) {
            return None;
        }
        let yes = self.terminal.fresh(pane, call, Instant::now())?;
        Some((call.to_owned(), if yes { keys.yes } else { keys.no }))
    }

    /// Presses the key for an answer that waits for it, if it may be
    /// pressed now, and has it written that it was.
    ///
    /// A pane in a session of tmux shows one window of it, and the agent may sit
    /// in another: who is in front of the terminal is asked first, and then
    /// everything once more ([`State::front_for_a_key`]).
    fn press_terminal_key(&mut self, pane: PaneId) {
        let Some((call, _)) = self.key_to_press(pane) else {
            return;
        };
        let Some((host, root)) = self.agent_root(pane) else {
            return;
        };
        let on_a_host = self.pane_hosts.contains_key(&pane);
        let back = self.back.clone();
        tokio::spawn(async move {
            let front = match on_a_host {
                true => agent_front::on_host::answer(host.as_ref(), root).await,
                false => agent_front::answer(host.as_ref(), root).await,
            };
            let Response::AgentInFront {
                front: InFront::Agent(agent),
            } = front
            else {
                return;
            };
            if let Some(back) = back.upgrade() {
                let told = Envelope::FrontForKey { pane, call, agent };
                let _ = back.send(told).await;
            }
        });
    }

    /// `Envelope::FrontForKey`: this agent is in front of the pane just now. The
    /// key goes if it is the one whose dialog stands and nothing changed
    /// meanwhile. On a host nobody names the process of a hook: there it has to
    /// be an agent of that kind.
    pub(super) fn front_for_a_key(&mut self, pane: PaneId, call: &str, agent: &AgentInFront) {
        let Some(kept) = self.hook_states.get(&pane) else {
            return;
        };
        let is_its = mimir_agents::adapter(kept.agent).program() == agent.program
            && (self.pane_hosts.contains_key(&pane) || kept.sender == Some(agent.process));
        let Some((call, key)) = self
            .key_to_press(pane)
            .filter(|(now, _)| is_its && now == call)
        else {
            return;
        };
        self.terminal.keyed(pane, &call);
        let typed = Request::Input {
            pane,
            bytes: key.to_vec(),
        };
        // On the word of whoever answered, which is in the log: it answers
        // the dialog as the user's own key would.
        let (reply, answer) = oneshot::channel();
        self.handle(typed, Stamp::agreed(), reply);
        // What happened is written once it is known (finding L4). A key the pane
        // did not take is not tried again: what stands there by then nobody has
        // looked at, and the dialog is answered by hand.
        if let Some(log) = self.terminal.log.clone() {
            tokio::spawn(async move {
                let taken = matches!(answer.await, Ok(response) if !matches!(response, Response::Error { .. }));
                let refused = (!taken).then_some(RefusalCode::Busy);
                crate::hook_server::record(&log, KEY_WORD, Some(pane), refused, None).await;
            });
        }
    }

    /// `Envelope::TerminalAnswer`: a question that also stands in the
    /// terminal of this pane was answered in Mimir, and the entry of the
    /// answer is in the log.
    pub(super) fn terminal_answered(&mut self, pane: PaneId, call: String, yes: bool) {
        self.terminal.take(pane, call, yes, Instant::now());
        self.press_terminal_key(pane);
    }

    /// Something was heard of the agent of this pane. A question in the
    /// window whose call is open no more was answered in the terminal by
    /// hand, and leaves the window; an answer that waited for its dialog
    /// may press its key now.
    pub(super) fn terminal_questions_heard(&mut self, pane: PaneId) {
        let open: Option<Vec<String>> = self.agent_more.calls.get(&pane).map_or_else(
            || Some(Vec::new()),
            |calls| {
                let ids = calls.unsettled_ids()?;
                Some(ids.into_iter().map(str::to_owned).collect())
            },
        );
        // Where the open calls cannot all be named nothing is ended.
        if let Some(open) = open {
            let mut over = Vec::new();
            for (question, there) in self.held.in_terminal_mut(pane) {
                if open.contains(&there.call) {
                    there.seen_open = true;
                } else if there.seen_open {
                    over.push(question);
                }
            }
            for question in over {
                self.held_over(question, Unanswered::ByHand);
            }
            let open: Vec<&str> = open.iter().map(String::as_str).collect();
            self.terminal.keep_only(pane, &open, Instant::now());
        }
        self.press_terminal_key(pane);
        self.keys_looked_at(pane);
    }
}
