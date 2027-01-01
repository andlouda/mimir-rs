//! Two checking hooks for one call that do not say the same (`docs/SPEC.md`,
//! "Der Agent fragt gerade selbst etwas"; [`crate::core`], `checked_calls`):
//! finding M1 of the review of `9d07e04f..0f95595d`. A production Mimir and
//! one with `--instance dev` both set up is enough, one of them "only bar", of
//! another version, or too slow for its deadline. Claude Code takes the
//! stricter word and asks.

use super::*;
use crate::hook_server::Placed;

/// In which order the words about the call come.
#[derive(Debug, Clone, Copy)]
enum Order {
    SettledFirst,
    AskedFirst,
    /// Both before the beginning of the call was told.
    BeforeTheCall,
}

impl Setup {
    /// One hook asks about the call `t1`, the other says it asks nothing.
    /// `names_it`: the one that asks says about which call; one of before did
    /// not.
    async fn two_hooks_disagree(&self, agent: Option<&str>, order: Order, names_it: bool) {
        let asks = async {
            if names_it {
                self.hook_asked_about("t1").await;
            } else {
                self.hook_asked("rm").await;
            }
        };
        let begins = async {
            match agent {
                Some(agent) => self.of_a_subagent(agent, E::PreToolUse, Some("t1")).await,
                None => self.hook(E::PreToolUse, Some("t1")).await,
            }
        };
        match order {
            Order::SettledFirst => {
                begins.await;
                self.hook_settled("t1").await;
                asks.await;
            }
            Order::AskedFirst => {
                begins.await;
                asks.await;
                self.hook_settled("t1").await;
            }
            Order::BeforeTheCall => {
                self.hook_settled("t1").await;
                asks.await;
                begins.await;
            }
        }
    }
}

fn cases() -> impl Iterator<Item = (Order, bool)> {
    let orders = [Order::SettledFirst, Order::AskedFirst, Order::BeforeTheCall];
    orders
        .into_iter()
        .flat_map(|order| [(order, true), (order, false)])
}

/// A subagent in the background makes the call, and the agent ends its turn
/// before the line of the dialog comes. The production change this fails for:
/// "I ask nothing" of one hook counting against the question of the other, at
/// the end of the turn, for the dialog, or once the user typed a line beside
/// it.
#[tokio::test]
async fn asked_wins_over_settled_while_the_agent_ends_its_turn() {
    for (order, names_it) in cases() {
        let setup = Setup::new().await;
        setup.works().await;
        setup.of_a_subagent("a1", E::SubagentStart, None).await;
        setup.two_hooks_disagree(Some("a1"), order, names_it).await;
        setup.hook(E::Stop, None).await;
        assert!(
            setup.is_the_users().await,
            "{order:?}, {names_it}: before the dialog"
        );
        setup.of_a_subagent("a1", E::PermissionRequest, None).await;
        setup.hook(E::Stop, None).await;
        setup.enter_is_the_users("the dialog").await;
        // The user types a line beside it, which goes in.
        setup.user_prompts().await;
        setup.hook(E::Stop, None).await;
        assert!(
            setup.is_the_users().await,
            "{order:?}, {names_it}: a line beside it"
        );
        setup.of_a_subagent("a1", E::PostToolUse, Some("t1")).await;
        setup.of_a_subagent("a1", E::SubagentStop, None).await;
        setup.hook(E::Stop, None).await;
        assert!(
            !setup.is_the_users().await,
            "{order:?}, {names_it}: the end of its call"
        );
    }
}

/// The dialog was told, and a second call is open beside it: the user's line
/// takes the question out of the book of the window. The production change this
/// fails for: the end of the other call, or of the turn, ending the question
/// then.
#[tokio::test]
async fn asked_wins_over_settled_with_a_second_call_beside_it() {
    for (order, names_it) in cases() {
        for agent in [None, Some("a1")] {
            let what = format!("{order:?}, {agent:?}, {names_it}");
            let setup = Setup::new().await;
            setup.works().await;
            setup.of_a_subagent("a2", E::SubagentStart, None).await;
            setup.of_a_subagent("a2", E::PreToolUse, Some("t2")).await;
            setup.hook_settled("t2").await;
            setup.two_hooks_disagree(agent, order, names_it).await;
            match agent {
                Some(agent) => setup.of_a_subagent(agent, E::PermissionRequest, None).await,
                None => setup.hook(E::PermissionRequest, None).await,
            }
            setup.user_prompts().await;
            assert!(setup.is_the_users().await, "{what}: a line beside it");
            setup.of_a_subagent("a2", E::PostToolUse, Some("t2")).await;
            assert!(setup.is_the_users().await, "{what}: the other call ends");
            setup.of_a_subagent("a2", E::SubagentStop, None).await;
            setup.hook(E::Stop, None).await;
            assert!(setup.is_the_users().await, "{what}: the turn ends");
        }
    }
}

/// The way from the line of the hook into the book. The production change this
/// fails for: the id of the call being dropped on it, so that the word of the
/// other hook about that call, or the end of another one, counts again.
#[tokio::test]
async fn the_line_that_names_its_call_holds_that_call_alone() {
    let setup = Setup::new().await;
    let log = Arc::new(AuditLog::open(&setup._place.path().join("audit")).expect("a log"));
    let checker = Checker::of(&DataPlace::of_embedded(None));
    setup.works().await;
    for call in ["t1", "t2"] {
        setup.hook(E::PreToolUse, Some(call)).await;
        setup.hook_settled(call).await;
    }
    let line = guard::asked_line(mark().as_str(), "rm", Some("t1"));
    let line = line.strip_suffix(b"\n").expect("a line");
    let pane = setup.pane;
    let found = |_| async move {
        Placed {
            found: Found::Pane(pane),
            agent: agent(),
        }
    };
    let link = setup.link();
    let answer = hook_server::answer_check(line, found, &checker, None, &log, &link).await;
    assert_eq!(answer.expect("an answer").verdict, Some(Verdict::ask("rm")));
    setup.hook(E::PermissionRequest, None).await;
    setup.user_enters().await;
    setup.hook(E::Stop, None).await;
    assert!(setup.is_the_users().await, "the call it is about is open");
    setup.hook(E::PostToolUse, Some("t1")).await;
    setup.hook(E::Stop, None).await;
    assert!(!setup.is_the_users().await, "t2 is settled, and no more");
}

/// The user types a prompt while calls run: from then on the book of the window
/// does not know all that is open. The production change this fails for: a
/// known question ending by that book all the same.
#[tokio::test]
async fn a_known_question_does_not_end_while_a_book_is_incomplete() {
    let setup = Setup::new().await;
    setup.works().await;
    for call in ["t1", "t2"] {
        setup.hook(E::PreToolUse, Some(call)).await;
    }
    setup.hook_settled("t2").await;
    setup.hook_asked_about("t1").await;
    setup.hook(E::PermissionRequest, None).await;
    setup.user_prompts().await;
    setup.hook(E::PostToolUse, Some("t1")).await;
    setup.hook(E::Stop, None).await;
    assert!(setup.asking().await);
    setup.user_has_an_answer().await;
    assert!(!setup.is_the_users().await, "the agent is at rest");
}

/// The call of the question is over, and another one runs of which every hook
/// said that it asks nothing. The production change this fails for: that word
/// counting for the end of a known question, and not only for a dialog.
#[tokio::test]
async fn a_known_question_does_not_end_while_another_call_runs() {
    let setup = Setup::new().await;
    setup.works().await;
    for call in ["t1", "t2"] {
        setup.hook(E::PreToolUse, Some(call)).await;
    }
    setup.hook_settled("t2").await;
    setup.hook_asked_about("t1").await;
    setup.hook(E::PermissionRequest, None).await;
    // With two calls open nobody can tell which of them the key answered.
    setup.user_enters().await;
    setup.hook(E::PostToolUse, Some("t1")).await;
    assert!(setup.asking().await, "t2 runs");
    setup.hook(E::PostToolUse, Some("t2")).await;
    assert!(!setup.is_the_users().await, "both are over");
}

/// Two hooks were asked about the call, and one of them is ended before its last
/// word (too slow for its deadline, or killed): the shell around it has Claude
/// Code ask. The production change this fails for: the word of the other one
/// being taken for the word of both; or a hook that never spoke holding the
/// calls that come after its own.
#[tokio::test]
async fn a_hook_that_never_said_its_last_word_leaves_the_dialog_to_the_user() {
    for judged in [Verdict::NONE, Verdict::deny("ssh_files")] {
        let setup = Setup::new().await;
        setup.works().await;
        setup.verdict(Verdict::NONE).await;
        setup.verdict(judged).await;
        setup.hook(E::PreToolUse, Some("t1")).await;
        setup.hook_settled("t1").await;
        assert!(setup.is_the_users().await, "one of two has spoken");
        setup.hook(E::PermissionRequest, None).await;
        setup.enter_is_the_users("its dialog").await;
        setup.hook(E::PostToolUse, Some("t1")).await;
        assert_eq!(setup.front().await, claude(), "it is over");
        // Both speak the next time, and the dialog is the agent's own.
        setup.verdict(Verdict::NONE).await;
        setup.let_be("t2").await;
        setup.hook_settled("t2").await;
        setup.hook(E::PermissionRequest, None).await;
        assert_eq!(setup.front().await, claude(), "the agent's own");
    }
}

/// The question names no call, and the agent ends its turn before the beginning
/// of that call is told. The production change this fails for: the question
/// being over then, so that the word of the other hook counts again.
#[tokio::test]
async fn a_question_without_its_call_outlives_the_turn_it_came_in() {
    let setup = Setup::new().await;
    setup.works().await;
    setup.of_a_subagent("a1", E::SubagentStart, None).await;
    setup.hook_asked("rm").await;
    setup.hook(E::Stop, None).await;
    assert!(setup.is_the_users().await, "its call may still be told");
    setup.of_a_subagent("a1", E::PreToolUse, Some("t1")).await;
    setup.hook_settled("t1").await;
    setup.of_a_subagent("a1", E::PermissionRequest, None).await;
    setup.enter_is_the_users("the dialog").await;
}

/// The same where the core itself judged "ask" for the hook that was ended: the
/// question is known and its call is not. The production change this fails for:
/// the word of the other hook ending it with the turn.
#[tokio::test]
async fn a_judgement_whose_hook_never_spoke_is_settled_by_no_other() {
    let setup = Setup::new().await;
    setup.works().await;
    setup.of_a_subagent("a1", E::SubagentStart, None).await;
    setup.verdict(Verdict::ask("rm")).await;
    setup.hook(E::Stop, None).await;
    assert!(setup.is_the_users().await, "its call may still be told");
    setup.of_a_subagent("a1", E::PreToolUse, Some("t1")).await;
    setup.hook_settled("t1").await;
    setup.of_a_subagent("a1", E::PermissionRequest, None).await;
    setup.enter_is_the_users("the dialog").await;
}

/// A hook that was ended, and a call without a dialog that is over. The
/// production change this fails for: that hook being waited for beside the
/// calls that come after, so that no dialog is the agent's own any more.
#[tokio::test]
async fn a_hook_that_never_spoke_is_forgotten_with_its_call() {
    let setup = Setup::new().await;
    setup.works().await;
    setup.verdict(Verdict::NONE).await;
    setup.let_be("t1").await;
    assert!(setup.is_the_users().await, "one of two has spoken");
    setup.hook(E::PostToolUse, Some("t1")).await;
    setup.let_be("t2").await;
    setup.hook(E::PermissionRequest, None).await;
    assert_eq!(setup.front().await, claude(), "the agent's own");
}

/// A question of a hook of before, which named no call, is over with its call.
/// The production change this fails for: it still standing against the word of
/// the hook about the next one.
#[tokio::test]
async fn a_question_that_named_no_call_is_over_with_it() {
    let setup = Setup::new().await;
    setup.works().await;
    setup.hook(E::PreToolUse, Some("t1")).await;
    setup.hook_asked("rm").await;
    setup.hook(E::PermissionRequest, None).await;
    setup.hook(E::PostToolUse, Some("t1")).await;
    assert!(!setup.is_the_users().await, "it is over");
    setup.let_be("t2").await;
    setup.hook(E::PermissionRequest, None).await;
    assert_eq!(setup.front().await, claude(), "the agent's own");
}
