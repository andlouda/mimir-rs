//! No state stays that only a lost line could end.

use mimir_proto::{AgentState, WaitsFor};

use super::{
    against_file, line_lost, seen_at, FileSays, QUIET_MS, QUIET_ROUNDS, SUBAGENTS_QUIET_MS,
};
use crate::hooks::told_by_claude::{apply, apply_remote, HookEvent, HookEventName};
use crate::hooks::HookState;

fn remote(name: HookEventName) -> HookEvent {
    HookEvent {
        name,
        session_id: None,
        transcript_path: None,
        tool_name: None,
        tool_use_id: None,
        agent_id: None,
        notification_type: None,
        source: None,
        reason: None,
    }
}

fn idle() -> HookEvent {
    HookEvent {
        notification_type: Some("idle_prompt".to_owned()),
        ..remote(HookEventName::Notification)
    }
}

/// What is kept after these events of an SSH host, each with its time.
fn after(events: &[(HookEvent, u64)]) -> HookState {
    events
        .iter()
        .fold(None, |kept, (event, at_ms)| {
            apply_remote(kept, event, *at_ms)
        })
        .expect("something is kept")
}

fn told(kept: &HookState) -> (Option<AgentState>, u32, Option<WaitsFor>) {
    (kept.state, kept.subagent_count(), kept.waits_for)
}

// Finding M4 of the hooks. Fails without the `UserPromptSubmit` arm of
// `heal`: one lost `SubagentStop` left the pane "waiting for subagents"
// for the rest of its session.
#[test]
fn a_lost_stop_of_a_subagent_is_healed_by_the_next_prompt() {
    use HookEventName as E;
    let mut events = vec![
        (remote(E::UserPromptSubmit), 1_000),
        (remote(E::SubagentStart), 2_000),
        // Its `SubagentStop` is lost in a burst.
        (remote(E::Stop), 3_000),
    ];
    assert_eq!(
        told(&after(&events)),
        (Some(AgentState::Working), 1, Some(WaitsFor::Subagents))
    );
    // The next turn: the count starts anew, and its end is "done".
    events.push((remote(E::UserPromptSubmit), 60_000));
    assert_eq!(told(&after(&events)), (Some(AgentState::Working), 0, None));
    events.push((remote(E::Stop), 90_000));
    assert_eq!(told(&after(&events)), (Some(AgentState::Done), 0, None));
    // A stop that comes late counts nothing below 0.
    events.push((remote(E::SubagentStop), 91_000));
    assert_eq!(told(&after(&events)).1, 0);
}

// Fails without the `idle_prompt` arm of `heal`.
#[test]
fn idle_after_a_long_silence_ends_what_is_counted_as_running() {
    use HookEventName as E;
    let waits = vec![
        (remote(E::UserPromptSubmit), 1_000),
        (remote(E::SubagentStart), 2_000),
        (remote(E::Stop), 3_000),
    ];
    // Idle soon after: its subagent may well run.
    let mut soon = waits.clone();
    soon.push((idle(), 3_000 + QUIET_MS - 1));
    assert_eq!(
        told(&after(&soon)),
        (Some(AgentState::Working), 1, Some(WaitsFor::Subagents))
    );
    // Idle after ten minutes without any event of the pane: done.
    let mut late = waits;
    late.push((idle(), 3_000 + QUIET_MS));
    assert_eq!(told(&after(&late)), (Some(AgentState::Done), 0, None));
    // With ids as well (this machine).
    let local = |name: E, agent: Option<&str>| HookEvent {
        session_id: Some("0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10".to_owned()),
        agent_id: agent.map(str::to_owned),
        ..remote(name)
    };
    let mut kept = None;
    for (event, at_ms) in [
        (local(E::UserPromptSubmit, None), 1_000),
        (local(E::SubagentStart, Some("s1")), 2_000),
        (local(E::Stop, None), 3_000),
        (
            HookEvent {
                notification_type: Some("idle_prompt".to_owned()),
                ..local(E::Notification, None)
            },
            3_000 + QUIET_MS,
        ),
    ] {
        kept = apply(kept, &event, at_ms, None);
    }
    assert_eq!(told(&kept.unwrap()), (Some(AgentState::Done), 0, None));
}

// Fails without the quiet rule of `seen_at`.
#[test]
fn a_wait_for_subagents_that_nothing_touches_is_told_as_unknown() {
    use HookEventName as E;
    let kept = after(&[
        (remote(E::UserPromptSubmit), 1_000),
        (remote(E::SubagentStart), 2_000),
        (remote(E::Stop), 3_000),
    ]);
    let soon = seen_at(&kept, 3_000 + SUBAGENTS_QUIET_MS - 1).unwrap();
    assert_eq!(
        (soon.state, soon.waits_for),
        (AgentState::Working, Some(WaitsFor::Subagents))
    );
    let late = seen_at(&kept, 3_000 + SUBAGENTS_QUIET_MS).unwrap();
    assert_eq!((late.state, late.waits_for), (AgentState::Unknown, None));
    // A wait for the user never goes by time.
    let asks = after(&[
        (remote(E::UserPromptSubmit), 1_000),
        (remote(E::PermissionRequest), 2_000),
    ]);
    let late = seen_at(&asks, 2_000 + 10 * SUBAGENTS_QUIET_MS).unwrap();
    assert_eq!(
        (late.state, late.waits_for),
        (AgentState::Waiting, Some(WaitsFor::Permission))
    );
}

// Finding A3, scenario 2. Fails without `against_file` (or if it took a
// wait for the user away).
#[test]
fn hooks_that_say_working_are_checked_against_a_file_that_has_ended() {
    use HookEventName as E;
    let over = FileSays {
        state: AgentState::Done,
        quiet_rounds: QUIET_ROUNDS,
    };
    // The `Stop` was lost: the hooks say "working" for ever.
    let works = after(&[(remote(E::UserPromptSubmit), 1_000)]);
    let hooked = works.seen().unwrap();
    assert_eq!(
        against_file(&hooked, Some(over)),
        (AgentState::Unknown, None)
    );
    // Not while the file still changes, says something else, or was not
    // read.
    let changes = FileSays {
        quiet_rounds: QUIET_ROUNDS - 1,
        ..over
    };
    let busy = FileSays {
        state: AgentState::Working,
        ..over
    };
    for file in [Some(changes), Some(busy), None] {
        assert_eq!(
            against_file(&hooked, file),
            (AgentState::Working, None),
            "{file:?}"
        );
    }
    // A wait for subagents stands against the file, unless a line of the
    // pane was lost.
    let mut waits = after(&[
        (remote(E::UserPromptSubmit), 1_000),
        (remote(E::SubagentStart), 2_000),
        (remote(E::Stop), 3_000),
    ]);
    assert_eq!(
        against_file(&waits.seen().unwrap(), Some(over)),
        (AgentState::Working, Some(WaitsFor::Subagents))
    );
    line_lost(&mut waits);
    assert!(waits.seen().unwrap().doubt);
    assert_eq!(
        against_file(&waits.seen().unwrap(), Some(over)),
        (AgentState::Unknown, None)
    );
    // The next prompt ends the doubt.
    let healed = apply_remote(Some(waits), &remote(E::UserPromptSubmit), 9_000).unwrap();
    assert!(!healed.seen().unwrap().doubt);
    // A wait for the user stands whatever the file says: in doubt the
    // pane says that someone waits.
    let mut asks = after(&[
        (remote(E::UserPromptSubmit), 1_000),
        (remote(E::PermissionRequest), 2_000),
    ]);
    line_lost(&mut asks);
    assert_eq!(
        against_file(&asks.seen().unwrap(), Some(over)),
        (AgentState::Waiting, Some(WaitsFor::Permission))
    );
}

// Review finding AS-3. Fails if `heal` clears the counts at `idle_prompt`
// while a question is open (without `kept.calls.asking().is_none()`), or
// if the idle notice ends a question in `Calls::take`: the wait would
// vanish for the user who was away longest.
#[test]
fn idle_after_a_long_silence_never_ends_an_open_question() {
    use HookEventName as E;
    // The turn of the manager ended; its subagent asks; the user is away.
    let kept = after(&[
        (remote(E::UserPromptSubmit), 1_000),
        (remote(E::SubagentStart), 2_000),
        (remote(E::Stop), 3_000),
        (remote(E::PreToolUse), 4_000),
        (remote(E::PermissionRequest), 4_001),
        (idle(), 4_001 + QUIET_MS),
    ]);
    assert_eq!(
        told(&kept),
        (Some(AgentState::Waiting), 1, Some(WaitsFor::Permission))
    );
    // The same for an agent without subagents: idle says "done" beneath,
    // and the question stands over it.
    let kept = after(&[
        (remote(E::UserPromptSubmit), 1_000),
        (remote(E::PreToolUse), 2_000),
        (remote(E::PermissionRequest), 2_001),
        (idle(), 2_001 + QUIET_MS),
    ]);
    assert_eq!(
        (kept.state, kept.waits_for),
        (Some(AgentState::Waiting), Some(WaitsFor::Permission))
    );
}

// Review finding AS-1. Fails if the core tells what the answer of a host
// says of the hooks as it is (without `tell_now` in `State::round_found`):
// a host that needs eight seconds was asked while the hooks said
// "working"; the question to the user came meanwhile, and the old answer
// put the lamp out while the dialog was open.
#[test]
fn an_old_answer_of_a_slow_host_does_not_overwrite_what_the_hooks_say_now() {
    use super::tell_now;
    use crate::agent::Remembered;
    use mimir_proto::{AgentKind, AgentStamp, PaneAgent, PaneId};
    use HookEventName as E;

    // What the answer says: asked at t=0, the hooks said "working".
    let answered = |state: AgentState, waits_for: Option<WaitsFor>| PaneAgent {
        pane: PaneId(1),
        kind: AgentKind::ClaudeCode,
        directory: None,
        state,
        running: None,
        from_hooks: true,
        subagents: 0,
        waits_for,
    };
    // t=3: the agent asks for a permission.
    let asks = after(&[
        (remote(E::UserPromptSubmit), 1_000),
        (remote(E::PreToolUse), 2_000),
        (remote(E::PermissionRequest), 3_000),
    ]);
    // t=8: the answer to the question of t=0 comes.
    let mut agent = answered(AgentState::Working, None);
    tell_now(&mut agent, seen_at(&asks, 8_000), None);
    assert_eq!(
        (agent.state, agent.waits_for),
        (AgentState::Waiting, Some(WaitsFor::Permission))
    );
    // The other way round: asked while it waited, answered since.
    let works = after(&[(remote(E::UserPromptSubmit), 1_000)]);
    let mut agent = answered(AgentState::Waiting, Some(WaitsFor::Permission));
    tell_now(&mut agent, seen_at(&works, 8_000), None);
    assert_eq!((agent.state, agent.waits_for), (AgentState::Working, None));
    // The hooks say nothing any more (the session ended since): the
    // answer tells what it read of the file, or that nothing is known.
    let file = Remembered {
        stamp: AgentStamp {
            file: "s.jsonl".to_owned(),
            size: 1,
            modified_ms: 1,
        },
        state: AgentState::Done,
        running: None,
        subagents: 0,
        unsettled: false,
        quiet: 0,
    };
    let mut agent = answered(AgentState::Waiting, Some(WaitsFor::Permission));
    tell_now(&mut agent, None, Some(&file));
    assert_eq!(
        (agent.state, agent.waits_for, agent.from_hooks),
        (AgentState::Done, None, false)
    );
    let mut agent = answered(AgentState::Working, None);
    tell_now(&mut agent, None, None);
    assert_eq!(
        (agent.state, agent.from_hooks),
        (AgentState::Unknown, false)
    );
    // An agent of another kind has no hooks: nothing of it changes.
    let mut other = PaneAgent {
        kind: AgentKind::OpenCode,
        from_hooks: false,
        ..answered(AgentState::Working, None)
    };
    tell_now(&mut other, seen_at(&asks, 8_000), None);
    assert_eq!(other.state, AgentState::Working);
}
