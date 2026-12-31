//! The wait of a pane, call by call: the streams of events here have more
//! than one call under way, as an agent with subagents has them.

use mimir_proto::{AgentState, WaitsFor};

use crate::hooks::told_by_claude::{apply, apply_remote, HookEvent, HookEventName};
use crate::hooks::HookState;
use mimir_agents::{adapter, AgentKind, AnswerKeys};

const SESSION: &str = "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10";

/// What these bytes, typed into a pane of Claude Code, answer.
fn keys(bytes: &[u8]) -> AnswerKeys {
    adapter(AgentKind::ClaudeCode).answer_keys(bytes)
}

fn event(name: HookEventName) -> HookEvent {
    HookEvent {
        name,
        session_id: Some(SESSION.to_owned()),
        transcript_path: None,
        tool_name: None,
        tool_use_id: None,
        agent_id: None,
        notification_type: None,
        source: None,
        reason: None,
    }
}

/// A tool event of the call `id`, of the subagent `agent` if one is named.
fn call(name: HookEventName, id: &str, agent: Option<&str>) -> HookEvent {
    HookEvent {
        tool_name: Some("Bash".to_owned()),
        tool_use_id: Some(id.to_owned()),
        agent_id: agent.map(str::to_owned),
        ..event(name)
    }
}

fn notice(kind: &str) -> HookEvent {
    HookEvent {
        notification_type: Some(kind.to_owned()),
        ..event(HookEventName::Notification)
    }
}

/// An event as an SSH host sends it: the name alone.
fn remote(name: HookEventName) -> HookEvent {
    HookEvent {
        session_id: None,
        ..event(name)
    }
}

fn after(events: &[HookEvent]) -> HookState {
    events
        .iter()
        .enumerate()
        .fold(None, |kept, (at, event)| {
            apply(kept, event, 1000 + at as u64, None)
        })
        .expect("something is kept")
}

fn after_remote(events: &[HookEvent]) -> HookState {
    events
        .iter()
        .enumerate()
        .fold(None, |kept, (at, event)| {
            apply_remote(kept, event, 1000 + at as u64)
        })
        .expect("something is kept")
}

fn told(kept: &HookState) -> (Option<AgentState>, Option<WaitsFor>) {
    (kept.state, kept.waits_for)
}

const WAITS: (Option<AgentState>, Option<WaitsFor>) =
    (Some(AgentState::Waiting), Some(WaitsFor::Permission));
const WORKS: (Option<AgentState>, Option<WaitsFor>) = (Some(AgentState::Working), None);

// Finding M2 of the review of `w-auto6`: while this says so, the core
// proves no agent to anybody who would write to it. Fails if an open dialog
// does not count, or if an agent that sits idle at its prompt does (then
// every text for it would ask).
#[test]
fn an_open_question_is_one_for_the_user_and_an_idle_prompt_is_none() {
    use HookEventName as E;
    let asked = [
        event(E::SessionStart),
        event(E::UserPromptSubmit),
        call(E::PreToolUse, "t1", None),
        call(E::PermissionRequest, "t1", None),
    ];
    assert!(after(&asked).asks_the_user());
    assert!(!after(&asked[..3]).asks_the_user());
    let idle = [event(E::SessionStart), notice("idle_prompt")];
    assert!(!after(&idle).asks_the_user());
}

// The scenario of finding A1. Fails if `change` in `hooks.rs` lets a tool
// event end the wait again (remove `kept.cover()` at its end), or if
// `Calls::closed` ends a question whose call it was not.
#[test]
fn the_tool_events_of_another_subagent_do_not_end_the_wait_for_a_permission() {
    use HookEventName as E;
    let mut events = vec![
        event(E::SessionStart),
        event(E::UserPromptSubmit),
        call(E::PreToolUse, "t1", None),
        call(E::PreToolUse, "t2", None),
        // Subagent 1 wants to run a command and asks.
        call(E::PreToolUse, "b1", Some("s1")),
        HookEvent {
            agent_id: Some("s1".to_owned()),
            tool_use_id: Some("b1".to_owned()),
            ..event(E::PermissionRequest)
        },
    ];
    assert_eq!(told(&after(&events)), WAITS);
    // Subagent 2 reads a file 200 ms later, and goes on reading.
    for id in ["r1", "r2", "r3"] {
        events.push(call(E::PreToolUse, id, Some("s2")));
        assert_eq!(told(&after(&events)), WAITS, "{id} began");
        events.push(call(E::PostToolUse, id, Some("s2")));
        assert_eq!(told(&after(&events)), WAITS, "{id} ended");
    }
    // The notice of the same question adds no second one.
    events.push(notice("permission_prompt"));
    assert_eq!(told(&after(&events)), WAITS);
    // The call that asked ends: the user has answered.
    events.push(call(E::PostToolUse, "b1", Some("s1")));
    assert_eq!(told(&after(&events)), WORKS);
}

// Fails if `Calls::asked` binds a request without an id to nothing (so
// that it never ends) or to all calls of all agents.
#[test]
fn a_request_without_an_id_is_bound_to_the_open_calls_of_its_agent() {
    use HookEventName as E;
    let mut events = vec![
        event(E::UserPromptSubmit),
        call(E::PreToolUse, "m1", None),
        call(E::PreToolUse, "s1-a", Some("s1")),
        // The request names its agent, not its call.
        event(E::PermissionRequest),
    ];
    assert_eq!(told(&after(&events)), WAITS);
    // The call of the subagent is not the one that asks.
    events.push(call(E::PostToolUse, "s1-a", Some("s1")));
    assert_eq!(told(&after(&events)), WAITS);
    // The call of the agent itself is.
    events.push(call(E::PostToolUseFailure, "m1", None));
    assert_eq!(told(&after(&events)), WORKS);
}

// Fails without `Calls::agent_ended`, and without `Calls::turn_ended`.
#[test]
fn a_question_ends_with_its_subagent_and_with_the_turn() {
    use HookEventName as E;
    let asks = vec![
        event(E::UserPromptSubmit),
        HookEvent {
            agent_id: Some("s1".to_owned()),
            ..event(E::SubagentStart)
        },
        call(E::PreToolUse, "b1", Some("s1")),
        HookEvent {
            agent_id: Some("s1".to_owned()),
            ..event(E::PermissionRequest)
        },
    ];
    assert_eq!(told(&after(&asks)), WAITS);
    // The user said no: the call has no result, the subagent gives up.
    let mut gave_up = asks.clone();
    gave_up.push(HookEvent {
        agent_id: Some("s1".to_owned()),
        ..event(E::SubagentStop)
    });
    assert_eq!(told(&after(&gave_up)), WORKS);
    // The turn of the agent ends while its subagent still asks: the pane
    // waits for the user, not for the subagent.
    let mut ended = asks.clone();
    ended.push(event(E::Stop));
    assert_eq!(told(&after(&ended)), WAITS);
    // A question of the agent itself is over with its turn.
    let own = [
        event(E::UserPromptSubmit),
        call(E::PreToolUse, "b1", None),
        event(E::PermissionRequest),
        event(E::Stop),
    ];
    assert_eq!(told(&after(&own)), (Some(AgentState::Done), None));
}

// Finding A3, scenario 1. Fails without `HookState::answer_seen` (or if
// `Calls::answered` took arrow keys for an answer).
#[test]
fn the_answer_of_the_user_ends_the_wait_and_moving_in_the_dialog_does_not() {
    use HookEventName as E;
    let mut kept = after(&[
        event(E::UserPromptSubmit),
        call(E::PreToolUse, "b1", None),
        HookEvent {
            tool_use_id: Some("b1".to_owned()),
            ..event(E::PermissionRequest)
        },
    ]);
    // Arrow down, Tab, a letter, digits (one that is no choice of the
    // dialog would hide the wait; review finding AS-5): the dialog is
    // still open.
    for moving in [&b"\x1b[B"[..], b"\t", b"x", b"12", b"7", b"1"] {
        assert!(!kept.answer_seen(keys(moving)), "{moving:?}");
        assert_eq!(told(&kept), WAITS, "{moving:?}");
    }
    // Enter: answered. The command now runs for ten minutes without an
    // event, and the pane does not say "waits for you" all that time.
    assert!(kept.answer_seen(keys(b"\r")));
    assert_eq!(told(&kept), WORKS);
    // Escape alone answers a permission as well.
    let mut permission = after(&[event(E::UserPromptSubmit), event(E::PermissionRequest)]);
    assert!(permission.answer_seen(keys(b"\x1b")));
    assert_eq!(told(&permission), WORKS);
    // No key ends a wait for an input: the dialog may have several steps,
    // and Enter ends only the first (review finding AS-5). Fails if
    // `AnswerKeys::answers` takes Enter for `WaitsFor::Input`.
    let asks = [
        event(E::UserPromptSubmit),
        call(E::PreToolUse, "q1", None),
        notice("elicitation_dialog"),
    ];
    let mut input = after(&asks);
    for key in [&b"\r"[..], b"yes\r", b"\x1b", b"2"] {
        assert!(!input.answer_seen(keys(key)), "{key:?}");
        assert_eq!(input.waits_for, Some(WaitsFor::Input), "{key:?}");
    }
    // It ends with its call.
    let mut events = asks.to_vec();
    events.push(call(E::PostToolUse, "q1", None));
    assert_eq!(told(&after(&events)), WORKS);
    // Keys that answer nothing are not even watched.
    assert!(!keys(b"abc").any() && !keys(b"3").any());
    assert!(keys(b"\r").any());
    // Two questions: one answer ends one of them.
    let mut two = after(&[
        event(E::UserPromptSubmit),
        call(E::PreToolUse, "b1", Some("s1")),
        call(E::PreToolUse, "b2", Some("s2")),
        call(E::PermissionRequest, "b1", Some("s1")),
        call(E::PermissionRequest, "b2", Some("s2")),
    ]);
    assert!(two.answer_seen(keys(b"\r")));
    assert_eq!(told(&two), WAITS);
    assert!(two.answer_seen(keys(b"\r")));
    assert_eq!(told(&two), WORKS);
}

// Over SSH no event carries an id. Fails if `Calls::closed_counted` ends
// a question with any call that ends (the old rule).
#[test]
fn without_ids_a_wait_ends_only_when_fewer_calls_are_open_than_questions() {
    use HookEventName as E;
    let mut events = vec![
        remote(E::UserPromptSubmit),
        // Two calls are under way, one of them asks.
        remote(E::PreToolUse),
        remote(E::PreToolUse),
        remote(E::PermissionRequest),
        // The notice of the same question.
        HookEvent {
            notification_type: Some("permission_prompt".to_owned()),
            ..remote(E::Notification)
        },
    ];
    assert_eq!(told(&after_remote(&events)), WAITS);
    // A third call comes and goes, and one of the two ends: which one is
    // not told, so the pane keeps saying that someone waits.
    events.push(remote(E::PreToolUse));
    events.push(remote(E::PostToolUse));
    assert_eq!(told(&after_remote(&events)), WAITS);
    events.push(remote(E::PostToolUse));
    assert_eq!(told(&after_remote(&events)), WAITS);
    // The last one ends: nobody can ask any more.
    events.push(remote(E::PostToolUseFailure));
    assert_eq!(told(&after_remote(&events)), WORKS);
    // The answer of the user is seen here, too.
    let mut kept = after_remote(&[
        remote(E::UserPromptSubmit),
        remote(E::PreToolUse),
        remote(E::PreToolUse),
        remote(E::PermissionRequest),
    ]);
    assert!(kept.answer_seen(keys(b"\r")));
    assert_eq!(told(&kept), WORKS);
}

// Fails without the clearing in `Calls::turn_ended`: on this machine a
// question whose call is not known (its `PreToolUse` was lost, and so was
// its end) would outlive the turn of an agent that runs nothing else.
// (Over SSH without ids a counted question is kept at a `Stop` since
// review finding AS2-1: the `Stop` may be another's.)
#[test]
fn nothing_asks_once_the_agent_sits_at_its_prompt() {
    use HookEventName as E;
    let kept = after(&[
        event(E::UserPromptSubmit),
        event(E::PermissionRequest),
        event(E::Stop),
    ]);
    assert_eq!(told(&kept), (Some(AgentState::Done), None));
    assert_eq!(kept.calls, super::Calls::default());
}

// Review finding AS-4. Fails if `Calls::asked` takes two requests without
// an id for one (`twice` without `id.is_some()`): the answer to the first
// then shows the pane as working while the dialog of the second is open.
#[test]
fn two_requests_that_name_no_call_are_two_questions() {
    use HookEventName as E;
    let mut kept = after(&[
        event(E::UserPromptSubmit),
        call(E::PreToolUse, "a", None),
        call(E::PreToolUse, "b", None),
        // One message, two calls, both ask; neither request names its call.
        event(E::PermissionRequest),
        event(E::PermissionRequest),
    ]);
    assert_eq!(told(&kept), WAITS);
    // The user answers the first dialog: the second one is open.
    assert!(kept.answer_seen(keys(b"\r")));
    assert_eq!(told(&kept), WAITS);
    // A request told twice with its id stays one question.
    let mut twice = after(&[
        event(E::UserPromptSubmit),
        call(E::PreToolUse, "a", None),
        call(E::PermissionRequest, "a", None),
        call(E::PermissionRequest, "a", None),
    ]);
    assert!(twice.answer_seen(keys(b"\r")));
    assert_eq!(told(&twice), WORKS);
}

// Review finding AS-2, sequence a. Fails without `reset_open` in
// `Calls::closed_counted`: the end of a call that began before the prompt
// took the question of another call away.
#[test]
fn over_ssh_a_call_from_before_the_prompt_does_not_end_a_wait() {
    use HookEventName as E;
    let mut events = vec![
        remote(E::UserPromptSubmit),
        remote(E::SubagentStart),
        remote(E::SubagentStart),
        remote(E::Stop),
        // Subagent A starts a long tool in the background.
        remote(E::PreToolUse),
        // The user sends a new prompt: the counts start at 0.
        remote(E::UserPromptSubmit),
        // Subagent B wants to run a command and asks.
        remote(E::PreToolUse),
        remote(E::PermissionRequest),
    ];
    assert_eq!(told(&after_remote(&events)), WAITS);
    // The tool of A ends. The dialog of B is open.
    events.push(remote(E::PostToolUse));
    assert_eq!(told(&after_remote(&events)), WAITS);
    events.push(remote(E::PostToolUse));
    assert_eq!(told(&after_remote(&events)), WAITS);
    // The answer of the user ends it, and so does the next prompt.
    let mut kept = after_remote(&events);
    assert!(kept.answer_seen(keys(b"\r")));
    assert_eq!(told(&kept), WORKS);
    events.push(remote(E::UserPromptSubmit));
    assert_eq!(told(&after_remote(&events)), WORKS);
}

// Review finding AS-2, sequence b. Fails without `self.reset_open ||
// self.counted > 0` in `Calls::turn_ended`: the `Stop` of the manager said
// "done" while the dialog of its subagent was open.
#[test]
fn over_ssh_the_stop_of_the_manager_does_not_end_the_wait_of_a_subagent_it_no_longer_counts() {
    use HookEventName as E;
    let mut events = vec![
        remote(E::UserPromptSubmit),
        remote(E::SubagentStart),
        remote(E::Stop),
        // A new prompt: the subagent in the background is not counted any
        // more (finding M4).
        remote(E::UserPromptSubmit),
        remote(E::PreToolUse),
        remote(E::PermissionRequest),
    ];
    assert_eq!(told(&after_remote(&events)), WAITS);
    events.push(remote(E::Stop));
    assert_eq!(told(&after_remote(&events)), WAITS);
    // Also when the start of the subagent was lost and no prompt reset
    // anything: its call is still counted at the manager's `Stop`.
    let lost_start = [
        remote(E::UserPromptSubmit),
        remote(E::PreToolUse),
        remote(E::PermissionRequest),
        remote(E::Stop),
    ];
    assert_eq!(told(&after_remote(&lost_start)), WAITS);
    // A session that ends or starts without a name while the question is
    // open is not the agent's (review finding AS2-1): the question stays.
    events.push(remote(E::SessionEnd));
    events.push(remote(E::SessionStart));
    assert_eq!(told(&after_remote(&events)), WAITS);
    // The next prompt ends it.
    events.push(remote(E::UserPromptSubmit));
    assert_eq!(told(&after_remote(&events)), WORKS);
}

/// A tool event of an SSH host whose command passes the ids on.
fn remote_call(name: HookEventName, id: &str, agent: Option<&str>) -> HookEvent {
    HookEvent {
        tool_name: None,
        ..call(name, id, agent)
    }
}

// The real fix of review finding AS-2: with ids in the line of the host
// the calls are told apart over SSH as on this machine. Fails if
// `apply_remote` counted every call again (e.g. `Calls::take` ignoring
// `tool_use_id` when `counting`), and if `change_beneath` took every tool
// event after the turn for a subagent's.
#[test]
fn over_ssh_with_ids_a_wait_ends_with_its_own_call_and_no_other() {
    use HookEventName as E;
    let session = |name: E| event(name);
    let mut events = vec![
        session(E::UserPromptSubmit),
        remote_call(E::SubagentStart, "x", Some("A")),
        remote_call(E::SubagentStart, "x", Some("B")),
        session(E::Stop),
        // A starts a long tool, the user sends a new prompt, B asks.
        remote_call(E::PreToolUse, "a1", Some("A")),
        session(E::UserPromptSubmit),
        remote_call(E::PreToolUse, "b1", Some("B")),
        remote_call(E::PermissionRequest, "b1", Some("B")),
    ];
    let kept = after_remote(&events);
    assert!(kept.is_remote());
    assert_eq!(told(&kept), WAITS);
    // The tool of A ends: the dialog of B is open.
    events.push(remote_call(E::PostToolUse, "a1", Some("A")));
    assert_eq!(told(&after_remote(&events)), WAITS);
    // The manager ends its turn: still open.
    events.push(session(E::Stop));
    assert_eq!(told(&after_remote(&events)), WAITS);
    // The call of B ends: answered. The manager waits for its subagents.
    events.push(remote_call(E::PostToolUse, "b1", Some("B")));
    assert_eq!(
        told(&after_remote(&events)),
        (Some(AgentState::Working), Some(WaitsFor::Subagents))
    );
}

// A host may send the id with the start of a call and not with its end
// (an input too large to read, an interpreter without JSON): read to the
// safe side. Fails if an end without an id closed a call that has one.
#[test]
fn over_ssh_an_end_without_its_id_does_not_end_the_wait_of_a_call_that_has_one() {
    use HookEventName as E;
    let mut events = vec![
        event(E::UserPromptSubmit),
        remote_call(E::PreToolUse, "b1", None),
        remote_call(E::PermissionRequest, "b1", None),
    ];
    assert_eq!(told(&after_remote(&events)), WAITS);
    // Some call ended; which one is not said.
    events.push(HookEvent {
        tool_use_id: None,
        tool_name: None,
        ..event(E::PostToolUse)
    });
    assert_eq!(told(&after_remote(&events)), WAITS);
    // The end of the turn ends it.
    events.push(event(E::Stop));
    assert_eq!(told(&after_remote(&events)), (Some(AgentState::Done), None));
}

// Review finding AS2-2. Fails without `counting && self.counted > 0` in
// `Calls::asked` and `Calls::noticed`: one message with a small call (its
// lines carry ids) and a large one (its input is too large for the host
// to read, so its lines carry none); the request of the large one was
// bound to the id of the small one and ended with it.
#[test]
fn over_ssh_a_request_without_an_id_is_not_bound_to_the_id_of_another_call() {
    use HookEventName as E;
    let no_id = |name: E| HookEvent {
        tool_use_id: None,
        tool_name: None,
        ..event(name)
    };
    for asking in [
        no_id(E::PermissionRequest),
        HookEvent {
            notification_type: Some("permission_prompt".to_owned()),
            ..no_id(E::Notification)
        },
    ] {
        let mut events = vec![
            event(E::UserPromptSubmit),
            remote_call(E::PreToolUse, "a", None),
            // The large call: no id comes with any of its lines.
            no_id(E::PreToolUse),
            asking.clone(),
        ];
        assert_eq!(told(&after_remote(&events)), WAITS, "{asking:?}");
        // The small call ends: the dialog of the large one is open.
        events.push(remote_call(E::PostToolUse, "a", None));
        assert_eq!(told(&after_remote(&events)), WAITS, "{asking:?}");
        // The large one ends.
        events.push(no_id(E::PostToolUse));
        assert_eq!(told(&after_remote(&events)), WORKS, "{asking:?}");
    }
}
