//! The calls of checked tools that the agent of a pane has open, and what is
//! known of each: may Claude Code ask its user because of Mimir's hook there?
//! (`docs/SPEC.md`, "Der Agent fragt gerade selbst etwas"; finding M2 of the
//! review of `43d38de9..c481c9e0`).
//!
//! Claude Code waits for every hook of `PreToolUse`, then shows its dialog,
//! and tells of it while the dialog stands already. From the beginning of a
//! call until something shows that no question of Mimir's hook stands for it,
//! the core cannot know. This is the one book of calls the rule goes by; the
//! one beside it ([`crate::hooks::calls`]) is for what the window shows, and a
//! prompt empties it. What ends a call here:
//!
//! - the end of that very call, by its id, or of the subagent that made it;
//! - on this machine the last word of the hook: it asks nothing about this
//!   call ([`CheckedCalls::settled`]). The scripts on a host say no such
//!   word;
//! - the agent at rest, after a prompt of the user's that is younger than the
//!   call ([`super::question_doubt`]).
//!
//! Never the time that passed, nor the end of a call that is not named, nor a
//! prompt: the line goes in beside a dialog that stands on (seen with 2.1.358
//! on 1 January 2027, the agent's own dialog as well as that of a subagent).
//! What cannot be told apart stays open: Mimir then asks once more.

use std::collections::VecDeque;
use std::time::Instant;

/// The most calls, and the most words of the hook, that are kept of a pane.
const MOST: usize = 64;

#[derive(Debug)]
struct Call {
    /// `None` where the line named none: nothing can name its end.
    id: Option<String>,
    /// The subagent that made it; `None` for the agent itself.
    agent: Option<String>,
    /// The hook of this machine said that it asks nothing about it.
    settled: bool,
    /// A dialog that may be about it was told.
    told: bool,
    /// When the core heard of it.
    since: Instant,
}

/// See the module.
#[derive(Debug, Default)]
pub(super) struct CheckedCalls {
    calls: Vec<Call>,
    /// Calls the hook said it asks nothing about before their beginning was
    /// told: both hooks run at once.
    words: VecDeque<String>,
    /// More began than are kept, last at this moment.
    more: Option<Instant>,
}

impl CheckedCalls {
    /// A call of a checked tool began.
    pub(super) fn began(&mut self, id: Option<&str>, agent: Option<&str>) {
        if id.is_some() && self.calls.iter().any(|call| call.id.as_deref() == id) {
            return;
        }
        if self.calls.len() >= MOST {
            self.more = Some(Instant::now());
            return;
        }
        let word = self
            .words
            .iter()
            .position(|word| Some(word.as_str()) == id)
            .and_then(|at| self.words.remove(at));
        self.calls.push(Call {
            id: id.map(str::to_owned),
            agent: agent.map(str::to_owned),
            settled: word.is_some(),
            told: false,
            since: Instant::now(),
        });
    }

    /// The hook of this machine said its last word on this call, and it is no
    /// question.
    pub(super) fn settled(&mut self, id: &str) {
        let known = self
            .calls
            .iter_mut()
            .find(|call| call.id.as_deref() == Some(id));
        if let Some(call) = known {
            call.settled = true;
            return;
        }
        if self.words.len() >= MOST {
            self.words.pop_front();
        }
        self.words.push_back(id.to_owned());
    }

    /// A call ended. One that is not named ends none that is kept.
    pub(super) fn ended(&mut self, id: Option<&str>) {
        if id.is_some() {
            self.calls.retain(|call| call.id.as_deref() != id);
        }
    }

    /// A subagent ended, and with it its calls.
    pub(super) fn agent_ended(&mut self, agent: Option<&str>) {
        if agent.is_some() {
            self.calls.retain(|call| call.agent.as_deref() != agent);
        }
    }

    /// Whether a dialog the core hears of now can only be the agent's own:
    /// the hook said of every open call it may be about that it asks nothing,
    /// and one of them had no dialog yet, which this one is. `whose`: the
    /// agent that asks (`None`: a notice, which does not say).
    pub(super) fn dialog_is_the_agents_own(&mut self, whose: Option<Option<&str>>) -> bool {
        let may_be = |call: &Call| whose.is_none_or(|agent| call.agent.as_deref() == agent);
        if self.more.is_some() || self.calls.iter().any(|call| may_be(call) && !call.settled) {
            return false;
        }
        let fresh = self
            .calls
            .iter_mut()
            .find(|call| may_be(call) && !call.told);
        match fresh {
            Some(call) => {
                call.told = true;
                true
            }
            None => false,
        }
    }

    /// A dialog of this agent was told, and it is not the agent's own. A call
    /// has to be open for it: where none is, its beginning never came, and no
    /// end can name it.
    pub(super) fn dialog_told(&mut self, agent: Option<&str>) {
        if !self.calls.iter().any(|call| call.agent.as_deref() == agent) {
            self.began(None, agent);
        }
    }

    /// Nothing of the agent runs that could ask: what began before this
    /// moment is over, whether or not its end was told.
    pub(super) fn at_rest(&mut self, before: Instant) {
        self.calls.retain(|call| call.since >= before);
        self.more = self.more.filter(|since| *since >= before);
    }

    /// The ids of the calls a question of the hook may stand for or come
    /// ([`CheckedCalls::may_ask`]), for the key the core presses itself
    /// (`super::terminal_key`). `None` where they cannot all be named: one of
    /// them has no id, or more began than are kept.
    pub(super) fn unsettled_ids(&self) -> Option<Vec<&str>> {
        if self.more.is_some() {
            return None;
        }
        let open = self.calls.iter().filter(|call| !call.settled);
        open.map(|call| call.id.as_deref()).collect()
    }

    /// Whether a question of the hook may stand for one of them, or come.
    pub(super) fn may_ask(&self) -> bool {
        self.more.is_some() || self.calls.iter().any(|call| !call.settled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(calls: &[(&str, Option<&str>)]) -> CheckedCalls {
        let mut open = CheckedCalls::default();
        for (id, agent) in calls {
            open.began(Some(id), *agent);
        }
        open
    }

    /// The production change this fails for: an end that names no call, or
    /// another one, counting for the call that is open.
    #[test]
    fn a_call_is_over_by_its_own_end_alone() {
        let mut calls = open(&[("t1", None)]);
        calls.ended(None);
        calls.ended(Some("t0"));
        calls.agent_ended(None);
        calls.agent_ended(Some("a1"));
        assert!(calls.may_ask());
        calls.ended(Some("t1"));
        assert!(!calls.may_ask());
        // One without an id: no end can name it.
        calls.began(None, None);
        calls.ended(None);
        assert!(calls.may_ask());
        calls.at_rest(Instant::now());
        assert!(!calls.may_ask());
    }

    /// The production change this fails for: the word about one call counting
    /// for another, or only where it comes after the beginning of its call.
    #[test]
    fn the_word_of_the_hook_is_about_one_call() {
        let mut calls = open(&[("t1", None), ("t2", None)]);
        calls.settled("t1");
        assert!(calls.may_ask());
        calls.settled("t2");
        assert!(!calls.may_ask());
        calls.settled("t3");
        calls.began(Some("t3"), None);
        assert!(!calls.may_ask());
        calls.began(Some("t4"), None);
        assert!(calls.may_ask());
    }

    /// The production change this fails for: a dialog taken for the agent's
    /// own beside a call the hook said nothing of, a second time for one
    /// word, or by the word about a call of another agent.
    #[test]
    fn a_dialog_is_the_agents_own_only_where_every_call_of_it_was_let_be() {
        let mut calls = open(&[("t1", None), ("t2", Some("a1"))]);
        let own = Some(None);
        assert!(!calls.dialog_is_the_agents_own(own), "no word");
        calls.settled("t2");
        assert!(!calls.dialog_is_the_agents_own(own), "of another agent");
        assert!(!calls.dialog_is_the_agents_own(None), "whose is not said");
        calls.settled("t1");
        assert!(calls.dialog_is_the_agents_own(own));
        assert!(!calls.dialog_is_the_agents_own(own), "one word, one dialog");
        assert!(calls.dialog_is_the_agents_own(None), "that of the subagent");
        calls.began(Some("t3"), None);
        assert!(!calls.dialog_is_the_agents_own(own));
        assert!(!calls.dialog_is_the_agents_own(Some(Some("a2"))), "no call");
    }

    /// The production change this fails for: a dialog that was told ending its
    /// call while it stands, or one of an agent without a call leaving nothing
    /// that is open.
    #[test]
    fn a_dialog_that_was_told_ends_no_call() {
        let mut calls = open(&[("t1", None)]);
        calls.dialog_told(None);
        assert!(calls.may_ask());
        calls.ended(Some("t1"));
        assert!(!calls.may_ask(), "one call, one end");
        calls.began(Some("t2"), None);
        calls.dialog_told(Some("a1"));
        calls.ended(Some("t2"));
        assert!(calls.may_ask(), "nobody told of its call");
        calls.agent_ended(Some("a1"));
        assert!(!calls.may_ask());
    }

    /// The production change this fails for: an agent at rest leaving a call
    /// open from before the user's prompt, or ending one that is younger.
    #[test]
    fn rest_ends_what_is_older_than_the_prompt_alone() {
        let mut calls = open(&[("t1", None), ("t2", Some("a1"))]);
        let prompt = Instant::now();
        calls.began(Some("t3"), Some("a1"));
        calls.at_rest(prompt);
        assert!(calls.may_ask());
        calls.ended(Some("t3"));
        assert!(!calls.may_ask());
    }

    /// The production change this fails for: a call beyond the bound being
    /// forgotten in silence.
    #[test]
    fn more_calls_than_are_kept_leave_it_open() {
        let mut calls = CheckedCalls::default();
        for number in 0..=MOST {
            calls.began(Some(&format!("t{number}")), None);
        }
        for number in 0..=MOST {
            calls.ended(Some(&format!("t{number}")));
        }
        assert!(calls.may_ask());
        let prompt = Instant::now();
        calls.at_rest(prompt - std::time::Duration::from_secs(1));
        assert!(calls.may_ask());
        calls.at_rest(prompt);
        assert!(!calls.may_ask());
    }
}
