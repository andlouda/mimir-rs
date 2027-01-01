//! Tests of the one book of calls ([`super`]), without a core.

use super::*;

/// Where one entry stands, and nobody says whose hook it was.
const BY: Speaker = Speaker {
    agent: None,
    entries: Some(1),
};

fn open(calls: &[(&str, Option<&str>)]) -> CheckedCalls {
    let mut open = CheckedCalls::default();
    for (id, agent) in calls {
        open.began(Some(id), *agent, true, None);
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
    calls.began(None, None, true, None);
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
    calls.settled("t1", BY);
    assert!(calls.may_ask(true));
    calls.settled("t2", BY);
    assert!(!calls.may_ask(true));
    calls.settled("t3", BY);
    calls.began(Some("t3"), None, true, None);
    assert!(!calls.may_ask(true));
    calls.began(Some("t4"), None, true, None);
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
    calls.settled("t2", BY);
    assert!(!calls.dialog_is_the_agents_own(own), "of another agent");
    assert!(!calls.dialog_is_the_agents_own(None), "whose is not said");
    calls.settled("t1", BY);
    assert!(calls.dialog_is_the_agents_own(own));
    assert!(!calls.dialog_is_the_agents_own(own), "one word, one dialog");
    assert!(calls.dialog_is_the_agents_own(None), "that of the subagent");
    calls.began(Some("t3"), None, true, None);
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
    calls.began(Some("t2"), None, true, None);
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
    calls.began(Some("t3"), Some("a1"), true, None);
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
        calls.began(Some(&format!("t{number}")), None, true, None);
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
    calls.settled("t2", BY);
    assert_eq!(calls.unsettled_ids(), Some(vec!["t1"]));
    // Another hook asks about the call the first one let be.
    calls.asked(Some("t2"), BY);
    assert_eq!(calls.unsettled_ids(), Some(vec!["t1", "t2"]));
    calls.ended(Some("t2"));
    calls.began(Some("t3"), None, true, None);
    calls.settled("t3", BY);
    calls.asked(None, BY);
    assert_eq!(calls.unsettled_ids(), Some(vec!["t1", "t3"]));
    calls.began(None, None, true, None);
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
                'b' => calls.began(Some("t1"), Some("a1"), true, None),
                's' => calls.settled("t1", BY),
                _ => calls.asked(Some("t1"), BY),
            }
        }
        calls.settled("t1", BY);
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
    calls.settled("t1", BY);
    calls.asked(None, BY);
    assert!(calls.may_ask(true));
    assert!(!calls.dialog_is_the_agents_own(Some(None)));
    calls.ended(Some("t1"));
    assert!(!calls.may_ask(true), "no call is open");
    assert!(calls.has_unnamed(), "and the next one may be it");
    calls.question_is_over();
    assert!(!calls.has_unnamed());

    let mut calls = open(&[("t1", None), ("t2", None)]);
    calls.settled("t2", BY);
    calls.judged(true, None, BY);
    calls.asked(Some("t1"), BY);
    calls.ended(Some("t1"));
    assert!(!calls.may_ask(true), "it was about the other one");
    calls.judged(true, None, BY);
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
    calls.settled("t1", BY);
    calls.settled("t2", BY);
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
        calls.began(Some("t1"), None, checked, None);
        assert_eq!(calls.may_ask(false), checked);
        assert!(calls.may_ask(true));
        let mut calls = CheckedCalls::default();
        for number in 0..=MOST {
            calls.began(Some(&format!("t{number}")), None, checked, None);
        }
        for number in 0..=MOST {
            calls.ended(Some(&format!("t{number}")));
        }
        assert_eq!(calls.may_ask(false), checked, "beyond the bound");
    }
}

fn by(entries: Option<u32>) -> Speaker {
    Speaker {
        agent: None,
        entries,
    }
}

/// Finding M1 of the review of `0f95595d..bd596304`: two entries stand, and
/// the program of one is gone, so that the shell around it asks and nobody
/// tells. The production change this fails for: the word of the other one
/// being taken for the word of both; or for that of all where nobody can
/// say how many there are.
#[test]
fn a_call_is_settled_by_as_many_words_as_entries_stand() {
    for entries in [Some(2), Some(3), None] {
        let mut calls = open(&[("t1", None)]);
        calls.judged(false, Some("t1"), by(entries));
        calls.settled("t1", by(entries));
        assert!(calls.may_ask(true), "{entries:?}");
        assert!(!calls.dialog_is_the_agents_own(Some(None)), "{entries:?}");
        calls.settled("t1", by(entries));
        assert_eq!(calls.may_ask(true), entries != Some(2), "{entries:?}");
        calls.ended(Some("t1"));
        assert!(!calls.may_ask(true), "{entries:?}: its end");
    }
    // An entry that was taken out between the two words was there.
    let mut calls = open(&[("t1", None)]);
    calls.judged(false, Some("t1"), by(Some(2)));
    calls.settled("t1", by(Some(1)));
    assert!(calls.may_ask(true));
}

/// Finding L1 of the same review. The production change this fails for: a
/// word about one call standing for the one that is missing about another:
/// without a judgement, or once the other calls are over.
#[test]
fn a_missing_word_is_missing_about_its_own_call() {
    // Two judged t1, and one of them was ended.
    let missing = || {
        let mut calls = CheckedCalls::default();
        calls.began(Some("t0"), None, true, None);
        calls.judged(false, Some("t1"), BY);
        calls.judged(false, Some("t1"), BY);
        calls
    };
    // A word about another call that the core was never asked about.
    let mut calls = missing();
    calls.began(Some("t1"), None, true, None);
    calls.settled("t2", BY);
    calls.settled("t0", BY);
    calls.settled("t1", BY);
    assert!(!calls.dialog_is_the_agents_own(Some(None)));
    assert_eq!(calls.unsettled_ids(), Some(vec!["t1"]));
    // The last other call ends before the beginning of t1 is told.
    let mut calls = missing();
    calls.ended(Some("t0"));
    calls.began(Some("t1"), None, true, None);
    calls.settled("t1", BY);
    assert!(!calls.dialog_is_the_agents_own(Some(None)));
    // And what is missing of one is not missing of the next.
    calls.began(Some("t3"), Some("a1"), true, None);
    calls.settled("t3", BY);
    assert!(calls.dialog_is_the_agents_own(Some(Some("a1"))));
}

/// Finding L5 of the same review. The production change this fails for: the
/// call of a Claude Code that is gone holding the pane, or one being
/// dropped of which another process, or an unknown one, said something.
#[test]
fn a_call_goes_with_the_process_that_made_it() {
    let (inner, outer) = (ProcessId::made(40, 1), ProcessId::made(50, 2));
    let of = |agent| Speaker {
        agent,
        entries: Some(1),
    };
    let gone = |process: ProcessId| process != inner;
    let mut calls = CheckedCalls::default();
    calls.asked(Some("t9"), of(Some(inner)));
    calls.makers_are_gone(|_| true);
    assert!(calls.may_ask(true), "it runs");
    calls.makers_are_gone(gone);
    assert!(!calls.may_ask(true));
    for other in [Some(outer), None] {
        let mut calls = CheckedCalls::default();
        calls.judged(true, Some("t1"), of(Some(inner)));
        calls.began(Some("t1"), None, true, other);
        calls.makers_are_gone(gone);
        assert!(calls.may_ask(true), "{other:?}");
    }
}

/// The production change this fails for: a call that was held passing for
/// one without a question while another hook has not spoken, or any call
/// for one that was held.
#[test]
fn a_held_call_is_over_once_every_hook_has_spoken() {
    let mut calls = open(&[("t1", None)]);
    calls.judged(true, Some("t1"), BY);
    calls.settled("t1", BY);
    assert!(!calls.was_held_and_all_are_settled("t1"), "it was not");
    calls.held("t1");
    assert!(calls.was_held_and_all_are_settled("t1"));
    calls.began(Some("t2"), None, true, None);
    assert!(!calls.was_held_and_all_are_settled("t1"), "t2 is open");
    calls.settled("t2", BY);
    assert!(calls.was_held_and_all_are_settled("t1"));
    calls.asked(Some("t1"), BY);
    assert!(!calls.was_held_and_all_are_settled("t1"), "another asks");
}

/// The production change this fails for: calls nobody tells the end of (the
/// hook denied them) filling the book for a question.
#[test]
fn a_settled_call_makes_room() {
    let mut calls = CheckedCalls::default();
    for number in 0..3 * MOST {
        let id = format!("t{number}");
        calls.began(Some(&id), None, true, None);
        calls.settled(&id, BY);
    }
    assert!(!calls.may_ask(true));
    calls.began(Some("t"), None, true, None);
    assert!(calls.may_ask(true));
}
