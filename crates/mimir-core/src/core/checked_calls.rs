//! The calls of checked tools that the agent of a pane has open, and what is
//! known of each: may Claude Code ask its user because of Mimir's hook there?
//! (`docs/SPEC.md`, "Der Agent fragt gerade selbst etwas"; finding M2 of the
//! review of `43d38de9..c481c9e0`).
//!
//! Claude Code waits for every hook of `PreToolUse`, then shows its dialog,
//! and tells of it while the dialog stands already. From the beginning of a
//! call until something shows that no question of Mimir's hook stands for it,
//! the core cannot know. What shows it:
//!
//! - the end of that very call, by its id, or of the subagent that made it;
//! - on this machine the last word of the hook: it asks nothing about this
//!   call ([`CheckedCalls::settled`]). The scripts on a host say no such
//!   word;
//! - its dialog was told: the mark of the question stands from then on
//!   (`State::own_question_stands`). The event of a dialog names no call, so
//!   this counts only where one call alone can be meant;
//! - a prompt of the user's, for the calls of the agent itself, and for those
//!   of a subagent whose dialog was told.
//!
//! Never the time that passed, nor the end of a call that is not named. What
//! cannot be told apart stays open: Mimir then asks once more.

use std::collections::VecDeque;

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
}

/// See the module.
#[derive(Debug, Default)]
pub(super) struct CheckedCalls {
    calls: Vec<Call>,
    /// Calls the hook said it asks nothing about before their beginning was
    /// told: both hooks run at once.
    words: VecDeque<String>,
    /// More began than are kept.
    more: bool,
}

impl CheckedCalls {
    /// A call of a checked tool began.
    pub(super) fn began(&mut self, id: Option<&str>, agent: Option<&str>) {
        if id.is_some() && self.calls.iter().any(|call| call.id.as_deref() == id) {
            return;
        }
        if self.calls.len() >= MOST {
            self.more = true;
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
        if self.more || self.calls.iter().any(|call| may_be(call) && !call.settled) {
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

    /// A dialog of this agent was told, and its mark stands. Where one open
    /// call alone can be meant, nothing is unknown about that one any more.
    pub(super) fn dialog_told(&mut self, agent: Option<&str>) {
        let its = |call: &Call| call.agent.as_deref() == agent && !call.settled;
        let is_named = |call: &Call| call.id.is_some();
        let mut meant = self.calls.iter().filter(|call| its(call));
        let one_alone = meant.next().is_some_and(is_named) && meant.next().is_none();
        if one_alone {
            self.calls.retain(|call| !its(call));
        }
        for call in self.calls.iter_mut().filter(|call| its(call)) {
            call.told = true;
        }
    }

    /// The agent took a prompt of the user's: no dialog stood in front of
    /// its input line then. A subagent may have begun a call all the same
    /// whose dialog is still to come.
    pub(super) fn prompted(&mut self) {
        self.calls.retain(|call| call.agent.is_some() && !call.told);
        self.more &= !self.calls.is_empty();
    }

    /// Whether a question of the hook may stand for one of them, or come.
    pub(super) fn may_ask(&self) -> bool {
        self.more || self.calls.iter().any(|call| !call.settled)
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
        calls.prompted();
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

    /// The production change this fails for: a dialog that was told settling
    /// a second call beside it, whose own dialog is still to come.
    #[test]
    fn a_dialog_that_was_told_speaks_for_one_call_alone() {
        let mut calls = open(&[("t1", None), ("t2", Some("a1"))]);
        calls.dialog_told(Some("a1"));
        assert!(calls.may_ask(), "the agent's own call");
        calls.dialog_told(None);
        assert!(!calls.may_ask());
        let mut calls = open(&[("t1", None), ("t2", None)]);
        calls.dialog_told(None);
        calls.ended(Some("t1"));
        assert!(calls.may_ask(), "the second of two");
        let mut calls = CheckedCalls::default();
        calls.began(None, None);
        calls.dialog_told(None);
        assert!(calls.may_ask(), "which call it is was not said");
    }

    /// The production change this fails for: a prompt ending what a subagent
    /// began beside it and nobody heard a dialog of, or leaving one whose
    /// dialog was told and cannot stand any more.
    #[test]
    fn a_prompt_leaves_the_call_of_a_subagent_whose_dialog_may_still_come() {
        let mut calls = open(&[("t1", None), ("t2", Some("a1"))]);
        calls.prompted();
        assert!(calls.may_ask());
        calls.agent_ended(Some("a1"));
        assert!(!calls.may_ask());
        let mut calls = open(&[("t1", Some("a1")), ("t2", Some("a1"))]);
        calls.dialog_told(Some("a1"));
        calls.prompted();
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
        calls.prompted();
        assert!(!calls.may_ask());
    }
}
