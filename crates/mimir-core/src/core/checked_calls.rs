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
//!   word. **Unless any hook asked about it**: two may check the same call
//!   and not agree (two Mimirs, two versions, one too slow), and Claude Code
//!   takes the stricter word. In whichever order the two come, "asked" wins
//!   ([`CheckedCalls::asked`]; finding M1 of the review of
//!   `9d07e04f..0f95595d`). Where a question came that names no call, every
//!   call may be the one, and no such word counts. Nor while fewer last words
//!   came than calls were judged: one of the hooks may have been ended;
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
    /// Its beginning was told, and with it who made it. Not yet, where the
    /// word of a hook was quicker.
    begun: bool,
    /// Mimir's hook was known to check, or may have, when it began: what the
    /// settings say later takes no dialog away that stands.
    checked: bool,
    /// A hook of this machine said that it asks nothing about it.
    settled: bool,
    /// A hook of Mimir's asks the user about it, or may be the one that does.
    /// Nothing takes that back but the end of the call.
    asked: bool,
    /// A dialog that may be about it was told.
    told: bool,
    /// When the core heard of it.
    since: Instant,
}

impl Call {
    /// Whether nothing says yet that no question of the hook comes of it.
    fn is_open(&self) -> bool {
        self.asked || !self.settled
    }

    /// Whether this agent may have made it.
    fn may_be_of(&self, agent: Option<&str>) -> bool {
        !self.begun || self.agent.as_deref() == agent
    }
}

/// See the module.
#[derive(Debug, Default)]
pub(super) struct CheckedCalls {
    calls: Vec<Call>,
    /// Calls the hook said it asks nothing about before their beginning was
    /// told: both hooks run at once.
    words: VecDeque<String>,
    /// More began than are kept, last at this moment; and whether Mimir's hook
    /// was known to check then, or may have.
    more: Option<(Instant, bool)>,
    /// Questions of the hook that named no call.
    unnamed: Unnamed,
}

/// Questions of Mimir's hook of which nobody said which call they are about.
#[derive(Debug, Default)]
struct Unnamed {
    /// The core judged "ask", and the last word of that hook, which names the
    /// call, has not come yet.
    judged: u32,
    /// The same where it judged anything else. The hook may have been ended
    /// before that word, and then the shell around it has Claude Code ask. Over
    /// with the calls: none ends before every hook of it is done.
    awaited: u32,
    /// A hook said "asked" and no call: one of before, or one that could not
    /// read its input.
    said: u32,
    /// When the last of them came.
    since: Option<Instant>,
}

impl Unnamed {
    fn any(&self) -> bool {
        self.asks() || self.awaited > 0
    }

    /// Whether one of them is a question for sure.
    fn asks(&self) -> bool {
        self.judged > 0 || self.said > 0
    }

    /// A last word came. Whose judgement it was is not said; how many are
    /// still to come is known all the same.
    fn word_came(&mut self, asks: bool) {
        if asks && self.judged > 0 {
            self.judged -= 1;
        } else {
            self.awaited = self.awaited.saturating_sub(1);
        }
    }
}

impl CheckedCalls {
    /// A call of a checked tool began. `checked`: Mimir's hook checks there,
    /// as far as anybody knows.
    pub(super) fn began(&mut self, id: Option<&str>, agent: Option<&str>, checked: bool) {
        if let Some(known) = self.named(id) {
            if !known.begun {
                known.begun = true;
                known.agent = agent.map(str::to_owned);
            }
            known.checked |= checked;
            return;
        }
        if self.calls.len() >= MOST {
            self.is_full(checked);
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
            begun: true,
            checked,
            settled: word.is_some(),
            asked: false,
            told: false,
            since: Instant::now(),
        });
    }

    fn is_full(&mut self, checked: bool) {
        let was_checked = self.more.is_some_and(|(_, was_checked)| was_checked);
        self.more = Some((Instant::now(), checked || was_checked));
    }

    /// The call of this id, if it has one and is kept.
    fn named(&mut self, id: Option<&str>) -> Option<&mut Call> {
        let id = id?;
        self.calls
            .iter_mut()
            .find(|call| call.id.as_deref() == Some(id))
    }

    /// The core judged that the user is to be asked. The last word of that
    /// hook, which names the call, comes behind it, or never.
    pub(super) fn judged_ask(&mut self) {
        self.unnamed.judged = self.unnamed.judged.saturating_add(1);
        self.unnamed.since = Some(Instant::now());
    }

    /// The core judged anything else. A last word comes behind that too.
    pub(super) fn judged_no_ask(&mut self) {
        self.unnamed.awaited = self.unnamed.awaited.saturating_add(1);
        self.unnamed.since = Some(Instant::now());
    }

    /// A hook said its last word on this call, and it is a question: from here
    /// on no word of another hook settles that call. `None`: it did not say
    /// which call.
    pub(super) fn asked(&mut self, id: Option<&str>) {
        self.unnamed.word_came(true);
        let Some(named) = id else {
            self.unnamed.said = self.unnamed.said.saturating_add(1);
            self.unnamed.since = Some(Instant::now());
            return;
        };
        if let Some(call) = self.named(id) {
            call.asked = true;
            return;
        }
        if self.calls.len() >= MOST {
            self.is_full(true);
            return;
        }
        self.calls.push(Call {
            id: Some(named.to_owned()),
            agent: None,
            begun: false,
            checked: true,
            settled: false,
            asked: true,
            told: false,
            since: Instant::now(),
        });
    }

    /// Whether a question came that named no call.
    pub(super) fn has_unnamed(&self) -> bool {
        self.unnamed.asks()
    }

    /// The question that was known is over, by evidence: so are those that
    /// named no call.
    pub(super) fn question_is_over(&mut self) {
        self.unnamed = Unnamed::default();
    }

    /// A hook of this machine said its last word on this call, and it is no
    /// question of that hook. What another one asked stands
    /// ([`CheckedCalls::asked`]).
    pub(super) fn settled(&mut self, id: &str) {
        self.unnamed.word_came(false);
        if let Some(call) = self.named(Some(id)) {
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
            self.none_is_awaited_without_a_call();
        }
    }

    /// A subagent ended, and with it its calls.
    pub(super) fn agent_ended(&mut self, agent: Option<&str>) {
        if agent.is_some() {
            self.calls
                .retain(|call| !call.begun || call.agent.as_deref() != agent);
            self.none_is_awaited_without_a_call();
        }
    }

    fn none_is_awaited_without_a_call(&mut self) {
        if self.calls.is_empty() {
            self.unnamed.awaited = 0;
        }
    }

    /// Whether a dialog the core hears of now can only be the agent's own:
    /// the hook said of every open call it may be about that it asks nothing,
    /// and one of them had no dialog yet, which this one is. `whose`: the
    /// agent that asks (`None`: a notice, which does not say).
    pub(super) fn dialog_is_the_agents_own(&mut self, whose: Option<Option<&str>>) -> bool {
        let may_be = |call: &Call| whose.is_none_or(|agent| call.may_be_of(agent));
        let is_open = self.calls.iter().any(|call| may_be(call) && call.is_open());
        if self.more.is_some() || self.unnamed.any() || is_open {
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
    /// has to be open for it, whatever a hook said of it: one that is settled
    /// is none. Where the agent has only such, each of them may be the one;
    /// where it has none at all, the beginning never came, and no end can name
    /// it.
    pub(super) fn dialog_told(&mut self, agent: Option<&str>) {
        let is_unnamed = self.unnamed.any();
        let (mut has_any, mut has_open) = (false, false);
        for call in self.calls.iter().filter(|call| call.may_be_of(agent)) {
            has_any = true;
            has_open |= call.is_open();
        }
        if !has_any {
            self.began(None, agent, true);
        } else if is_unnamed || !has_open {
            let its = self.calls.iter_mut().filter(|call| call.may_be_of(agent));
            its.for_each(|call| call.asked = true);
        }
    }

    /// Nothing of the agent runs that could ask: what began before this
    /// moment is over, whether or not its end was told.
    pub(super) fn at_rest(&mut self, before: Instant) {
        self.calls.retain(|call| call.since >= before);
        self.more = self.more.filter(|(since, _)| *since >= before);
        if self.unnamed.since.is_some_and(|since| since < before) {
            self.unnamed = Unnamed::default();
        }
    }

    /// The ids of the calls a question of the hook may stand for or come
    /// ([`CheckedCalls::may_ask`]), for the key the core presses itself
    /// (`super::terminal_key`). `None` where they cannot all be named: one of
    /// them has no id, or more began than are kept. A call a hook asked about
    /// is one whatever another hook said of it, and where a question came that
    /// names no call every call may be the one.
    pub(super) fn unsettled_ids(&self) -> Option<Vec<&str>> {
        if self.more.is_some() {
            return None;
        }
        let is_unnamed = self.unnamed.any();
        let may = |call: &&Call| call.is_open() || is_unnamed;
        let open = self.calls.iter().filter(may);
        open.map(|call| call.id.as_deref()).collect()
    }

    /// Whether a question of the hook may stand for one of them, or come.
    /// `checks`: Mimir's hook checks there now, or may. A call that began while
    /// it did, or that was asked about, counts without that.
    pub(super) fn may_ask(&self, checks: bool) -> bool {
        let is_unnamed = self.unnamed.any();
        let may =
            |call: &Call| (call.is_open() || is_unnamed) && (checks || call.checked || call.asked);
        let more = self.more.is_some_and(|(_, checked)| checks || checked);
        more || self.calls.iter().any(may)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(calls: &[(&str, Option<&str>)]) -> CheckedCalls {
        let mut open = CheckedCalls::default();
        for (id, agent) in calls {
            open.began(Some(id), *agent, true);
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
        assert!(calls.may_ask(true));
        calls.ended(Some("t1"));
        assert!(!calls.may_ask(true));
        // One without an id: no end can name it.
        calls.began(None, None, true);
        calls.ended(None);
        assert!(calls.may_ask(true));
        calls.at_rest(Instant::now());
        assert!(!calls.may_ask(true));
    }

    /// The production change this fails for: the word about one call counting
    /// for another, or only where it comes after the beginning of its call.
    #[test]
    fn the_word_of_the_hook_is_about_one_call() {
        let mut calls = open(&[("t1", None), ("t2", None)]);
        calls.settled("t1");
        assert!(calls.may_ask(true));
        calls.settled("t2");
        assert!(!calls.may_ask(true));
        calls.settled("t3");
        calls.began(Some("t3"), None, true);
        assert!(!calls.may_ask(true));
        calls.began(Some("t4"), None, true);
        assert!(calls.may_ask(true));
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
        calls.began(Some("t3"), None, true);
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
        assert!(calls.may_ask(true));
        calls.ended(Some("t1"));
        assert!(!calls.may_ask(true), "one call, one end");
        calls.began(Some("t2"), None, true);
        calls.dialog_told(Some("a1"));
        calls.ended(Some("t2"));
        assert!(calls.may_ask(true), "nobody told of its call");
        calls.agent_ended(Some("a1"));
        assert!(!calls.may_ask(true));
    }

    /// The production change this fails for: an agent at rest leaving a call
    /// open from before the user's prompt, or ending one that is younger.
    #[test]
    fn rest_ends_what_is_older_than_the_prompt_alone() {
        let mut calls = open(&[("t1", None), ("t2", Some("a1"))]);
        let prompt = Instant::now();
        calls.began(Some("t3"), Some("a1"), true);
        calls.at_rest(prompt);
        assert!(calls.may_ask(true));
        calls.ended(Some("t3"));
        assert!(!calls.may_ask(true));
    }

    /// The production change this fails for: a call beyond the bound being
    /// forgotten in silence.
    #[test]
    fn more_calls_than_are_kept_leave_it_open() {
        let mut calls = CheckedCalls::default();
        for number in 0..=MOST {
            calls.began(Some(&format!("t{number}")), None, true);
        }
        for number in 0..=MOST {
            calls.ended(Some(&format!("t{number}")));
        }
        assert!(calls.may_ask(true));
        let prompt = Instant::now();
        calls.at_rest(prompt - std::time::Duration::from_secs(1));
        assert!(calls.may_ask(true));
        calls.at_rest(prompt);
        assert!(!calls.may_ask(true));
    }

    /// The production change this fails for: the core pressing its key beside
    /// a call that two hooks judged differently, or that a question without a
    /// name may be about.
    #[test]
    fn a_key_counts_every_call_a_question_may_stand_for() {
        let mut calls = open(&[("t1", None), ("t2", None)]);
        calls.settled("t2");
        assert_eq!(calls.unsettled_ids(), Some(vec!["t1"]));
        // Another hook asks about the call the first one let be.
        calls.asked(Some("t2"));
        assert_eq!(calls.unsettled_ids(), Some(vec!["t1", "t2"]));
        calls.ended(Some("t2"));
        calls.began(Some("t3"), None, true);
        calls.settled("t3");
        calls.asked(None);
        assert_eq!(calls.unsettled_ids(), Some(vec!["t1", "t3"]));
        calls.began(None, None, true);
        assert_eq!(calls.unsettled_ids(), None);
    }

    /// Finding M1 of the review of `9d07e04f..0f95595d`: two hooks judge one
    /// call. The production change this fails for: the word of the one that
    /// asks nothing counting against the one that asks, in any order.
    #[test]
    fn what_any_hook_asked_about_nothing_settles_but_its_end() {
        for order in ["bsa", "bas", "sab", "asb", "sba", "abs"] {
            let mut calls = CheckedCalls::default();
            for step in order.chars() {
                match step {
                    'b' => calls.began(Some("t1"), Some("a1"), true),
                    's' => calls.settled("t1"),
                    _ => calls.asked(Some("t1")),
                }
            }
            calls.settled("t1");
            assert!(calls.may_ask(true), "{order}");
            assert!(!calls.dialog_is_the_agents_own(Some(Some("a1"))), "{order}");
            calls.agent_ended(Some("a2"));
            assert!(calls.may_ask(true), "{order}: another agent");
            calls.agent_ended(Some("a1"));
            assert!(!calls.may_ask(true), "{order}: its agent ended");
        }
    }

    /// The same where the question names no call. The production change this
    /// fails for: a settled call passing for over beside it; the word that
    /// names the call, which comes behind the judgement of the core, not
    /// taking its place; or the question never ending.
    #[test]
    fn a_question_that_names_no_call_may_be_about_any() {
        let mut calls = open(&[("t1", None)]);
        calls.settled("t1");
        calls.asked(None);
        assert!(calls.may_ask(true));
        assert!(!calls.dialog_is_the_agents_own(Some(None)));
        calls.ended(Some("t1"));
        assert!(!calls.may_ask(true), "no call is open");
        assert!(calls.has_unnamed(), "and the next one may be it");
        calls.question_is_over();
        assert!(!calls.has_unnamed());

        let mut calls = open(&[("t1", None), ("t2", None)]);
        calls.settled("t2");
        calls.judged_ask();
        calls.asked(Some("t1"));
        calls.ended(Some("t1"));
        assert!(!calls.may_ask(true), "it was about the other one");
        calls.judged_ask();
        assert!(calls.may_ask(true) && calls.has_unnamed());
        calls.at_rest(Instant::now());
        assert!(!calls.may_ask(true) && !calls.has_unnamed());
    }

    /// A question stands, its dialog is told, and the agent has settled calls
    /// alone. The production change this fails for: one of them counting for an
    /// open call ("one is there").
    #[test]
    fn a_settled_call_is_none_that_a_known_dialog_may_be_about() {
        let mut calls = open(&[("t1", None), ("t2", Some("a1"))]);
        calls.settled("t1");
        calls.settled("t2");
        calls.dialog_told(None);
        assert!(calls.may_ask(true));
        calls.ended(Some("t1"));
        assert!(!calls.may_ask(true), "not that of the subagent");
    }

    /// Finding L4. The production change this fails for: the settings of this
    /// moment taking a call away that began under a checking hook; or a call
    /// counting where none ever checked.
    #[test]
    fn a_call_that_began_under_a_checking_hook_counts_when_it_checks_no_more() {
        for checked in [false, true] {
            let mut calls = CheckedCalls::default();
            calls.began(Some("t1"), None, checked);
            assert_eq!(calls.may_ask(false), checked);
            assert!(calls.may_ask(true));
            let mut calls = CheckedCalls::default();
            for number in 0..=MOST {
                calls.began(Some(&format!("t{number}")), None, checked);
            }
            for number in 0..=MOST {
                calls.ended(Some(&format!("t{number}")));
            }
            assert_eq!(calls.may_ask(false), checked, "beyond the bound");
        }
    }
}
