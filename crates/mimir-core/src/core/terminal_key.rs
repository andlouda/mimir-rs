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
//! (`mimir_agents::Adapter::permission_keys`), and only if all of this
//! holds at that moment ([`State::key_to_press`], **the one place that says
//! it**):
//!
//! - the pane is there, and no vault waits to be opened;
//! - its hooks are heard and it is not in doubt ([`super::question_doubt`]):
//!   no line was lost, it did not come back to an older session;
//! - the agent told that a dialog for a permission stands;
//! - of the calls of the pane that are open and that the hook did not say
//!   it asks nothing about, every one has an id, and **exactly one** has
//!   not had a key yet: which of two dialogs is in front nobody here can
//!   say, so with two no key is pressed;
//! - that one call has its own answer here, not older than
//!   [`ANSWER_HOLDS`].
//!
//! Anything else: no key. The answer stays in the log, the question in the
//! terminal stands, and the window said with the question that it may have
//! to be answered by hand. What is heard of the pane later is looked at
//! again ([`State::terminal_questions_heard`]): a dialog that is told after
//! the answer still gets its key, within that time.
//!
//! # What a forged line gains
//!
//! Nothing. A line that says `asks` puts a question into the window that
//! shows the call as the core judged it. A key is pressed only for a call
//! the hooks of the agent of that pane told the core to be open, by its id,
//! and only on an answer the core logged itself. Whoever answers the hook at
//! its socket on a host gets what the hook always did there: the question
//! in the terminal.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use mimir_proto::{PaneId, Request, WaitsFor};
use tokio::sync::oneshot;

use super::checked_calls::CheckedCalls;
use super::held_calls::Unanswered;
use super::{CoreLink, Envelope, State};
use crate::audit::AuditLog;
use crate::input_latch::Stamp;

/// The word of the entry in the log of hooks for a key the core pressed
/// (`crate::audit::HELD_EVENTS`).
pub(crate) const KEY_WORD: &str = "hook_key_sent";
/// Whether the core presses a key at all. Off since the review of
/// `bd596304..f0f1eb83` (finding H1, seen in the built program on 1 January
/// 2027: a yes to `rm` confirmed the agent's own dialog that stood in front),
/// until the core can say whose dialog that is.
const MAY_PRESS: bool = false;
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
    /// The calls of which two words of a hook said something else
    /// ([`TerminalAnswers::distrust`]).
    distrusted: HashMap<PaneId, Vec<String>>,
    /// What the first word of a hook showed of each call, as one number.
    shown: HashMap<PaneId, Vec<(String, u64)>>,
}

impl TerminalAnswers {
    /// The answers of a core that writes what hooks do into this log.
    pub(crate) fn with_log(log: Option<Arc<AuditLog>>) -> Self {
        Self {
            log,
            of: HashMap::new(),
            distrusted: HashMap::new(),
            shown: HashMap::new(),
        }
    }

    /// An answer whose entry is in the log. A second one to the same call
    /// changes nothing: the first stands.
    fn take(&mut self, pane: PaneId, call: String, yes: bool, now: Instant) {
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

    fn was_keyed(&self, pane: PaneId, call: &str) -> bool {
        let answers = self.of.get(&pane);
        answers.is_some_and(|answers| {
            answers
                .iter()
                .any(|answer| answer.call == call && answer.keyed)
        })
    }

    /// The answer to this call that can still press its key.
    fn fresh(&self, pane: PaneId, call: &str, now: Instant) -> Option<bool> {
        let answer = self
            .of
            .get(&pane)?
            .iter()
            .find(|answer| answer.call == call && !answer.keyed)?;
        (now.saturating_duration_since(answer.at) < ANSWER_HOLDS).then_some(answer.yes)
    }

    fn keyed(&mut self, pane: PaneId, call: &str) {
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

    /// Two words of a hook said something else of this call: no key is
    /// pressed in the pane while it is open.
    pub(super) fn distrust(&mut self, pane: PaneId, call: String) {
        let calls = self.distrusted.entry(pane).or_default();
        if calls.len() >= MOST {
            calls.remove(0);
        }
        calls.push(call);
    }

    /// Whether this is the first word of a hook on this call, or shows the
    /// same of it as the first one did (`print`,
    /// `super::held_calls::Put::print`). Whoever can write to the socket of
    /// the hooks can tell of a call with a text of its choice; the hook of
    /// the call tells of it too, and the two then differ.
    pub(super) fn is_as_first_shown(&mut self, pane: PaneId, call: &str, print: u64) -> bool {
        let shown = self.shown.entry(pane).or_default();
        if let Some((_, first)) = shown.iter().find(|(known, _)| known == call) {
            return *first == print;
        }
        if shown.len() >= MOST {
            shown.remove(0);
        }
        shown.push((call.to_owned(), print));
        true
    }

    pub(super) fn is_distrusted(&self, pane: PaneId, call: &str) -> bool {
        let calls = self.distrusted.get(&pane);
        calls.is_some_and(|calls| calls.iter().any(|known| known == call))
    }

    /// The pane is gone.
    pub(super) fn forget(&mut self, pane: PaneId) {
        self.of.remove(&pane);
        self.distrusted.remove(&pane);
        self.shown.remove(&pane);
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
    /// `Envelope::TerminalDoubt`: no key for this call, and its question
    /// leaves the window: the terminal is answered by hand.
    pub(super) fn terminal_distrusted(&mut self, pane: PaneId, call: String) {
        let standing: Vec<u64> = self
            .held
            .in_terminal_mut(pane)
            .filter(|(_, there)| there.call == call)
            .map(|(question, _)| question)
            .collect();
        for question in standing {
            self.held_over(question, Unanswered::ByHand);
        }
        self.terminal.distrust(pane, call);
    }

    /// The calls of a pane a question of the hook may stand for and that
    /// have not had a key of the core's yet, by their ids; `None` where the
    /// core cannot say that a key it presses would answer what it means to
    /// answer: the pane is gone, a vault waits, its hooks are not heard, it
    /// is in doubt, or one of its open calls has no id.
    fn waiting_for_a_key(&self, pane: PaneId) -> Option<Vec<&str>> {
        if !self.panes.contains_key(&pane) || self.held_vault_waits() {
            return None;
        }
        let unheard = match self.pane_hosts.get(&pane) {
            Some(host) => host.checks_unheard(),
            None => self.hook_socket.is_none(),
        };
        if unheard || self.doubted_since(pane).is_some() {
            return None;
        }
        // No book is one without a call: the hook may tell of its call before
        // anybody told that one began.
        let open = self.agent_more.calls.get(&pane);
        let mut ids = open.map_or_else(|| Some(Vec::new()), CheckedCalls::unsettled_ids)?;
        // A call of which two hooks said something else is open: what
        // stands in the terminal is not what anybody answered here.
        if ids.iter().any(|id| self.terminal.is_distrusted(pane, id)) {
            return None;
        }
        ids.retain(|id| !self.terminal.was_keyed(pane, id));
        Some(ids)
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
        MAY_PRESS
            && has_keys
            && self
                .waiting_for_a_key(pane)
                .is_some_and(|ids| ids.iter().all(|id| *id == call))
    }

    /// The key to press in this pane right now, and the call it answers;
    /// `None` wherever anything is not as the top of this file says.
    fn key_to_press(&self, pane: PaneId) -> Option<(String, &'static [u8])> {
        if !MAY_PRESS {
            return None;
        }
        let kept = self.hook_states.get(&pane)?;
        // The dialog stands: the agent said so.
        if kept.calls.asking() != Some(WaitsFor::Permission) {
            return None;
        }
        let keys = mimir_agents::adapter(kept.agent).permission_keys()?;
        // Exactly one call waits for a key, and it is the one answered.
        let [call] = self.waiting_for_a_key(pane)?[..] else {
            return None;
        };
        let yes = self.terminal.fresh(pane, call, Instant::now())?;
        Some((call.to_owned(), if yes { keys.yes } else { keys.no }))
    }

    /// Presses the key for an answer that waits for it, if it may be
    /// pressed now, and has it written that it was.
    fn press_terminal_key(&mut self, pane: PaneId) {
        let Some((call, key)) = self.key_to_press(pane) else {
            return;
        };
        self.terminal.keyed(pane, &call);
        let typed = Request::Input {
            pane,
            bytes: key.to_vec(),
        };
        // On the word of whoever answered, which is in the log: it answers
        // the dialog as the user's own key would.
        let (reply, _answer) = oneshot::channel();
        self.handle(typed, Stamp::agreed(), reply);
        if let Some(log) = self.terminal.log.clone() {
            tokio::spawn(async move {
                crate::hook_server::record(&log, KEY_WORD, Some(pane), None, None).await;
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
