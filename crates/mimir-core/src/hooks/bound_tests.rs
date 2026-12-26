//! Whose hooks a line is from: the agent of the pane or a Claude Code it
//! started itself.

use mimir_proto::{AgentKind, AgentState};

use super::{above, at_round, Above, SeenAgent};
use crate::hooks::told_by_claude::{apply, apply_from, apply_remote, HookEvent, HookEventName};
use crate::hooks::HookState;

const OUTER: &str = "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10";
const INNER: &str = "11111111-2222-4333-8444-555555555555";

fn event(name: HookEventName, session: Option<&str>) -> HookEvent {
    HookEvent {
        name,
        session_id: session.map(str::to_owned),
        transcript_path: None,
        tool_name: None,
        tool_use_id: None,
        agent_id: None,
        notification_type: None,
        source: None,
        reason: None,
    }
}

fn remote(name: HookEventName) -> HookEvent {
    event(name, None)
}

/// The command lines of a made-up machine.
fn commands(of: &'static [(u32, &'static str)]) -> impl Fn(u32) -> Option<String> {
    move |process| {
        of.iter()
            .find(|(number, _)| *number == process)
            .map(|(_, command)| (*command).to_owned())
    }
}

// Fails if `above` counts every agent process (a start script and its
// program would be "apart"), or none (`Above::One` always: the scenario of
// finding A2 would pass again).
#[test]
fn the_ancestry_tells_an_inner_claude_code_from_the_agent_of_the_pane() {
    // The pane's shell (10) runs Claude Code (20). Its hook is 30.
    let plain = commands(&[
        (30, "mimir-hook"),
        (20, "claude"),
        (10, "-bash"),
        (1, "init"),
    ]);
    assert_eq!(
        above(&[30, 20, 10, 1], 10, AgentKind::ClaudeCode, plain),
        Above::One
    );
    // Claude Code (20) runs `claude -p` (40) through its shell (35).
    let nested = commands(&[
        (50, "mimir-hook"),
        (40, "claude -p hello"),
        (35, "/bin/bash -c claude -p hello"),
        (20, "claude"),
        (10, "-bash"),
    ]);
    assert_eq!(
        above(&[50, 40, 35, 20, 10, 1], 10, AgentKind::ClaudeCode, nested),
        Above::Apart
    );
    // A start script and the program it runs are one agent; the session
    // decides.
    let script = commands(&[
        (30, "mimir-hook"),
        (
            21,
            "node /usr/lib/node_modules/@anthropic-ai/claude-code/cli.js",
        ),
        (20, "bash /usr/local/bin/claude"),
        (10, "-bash"),
    ]);
    assert_eq!(
        above(&[30, 21, 20, 10, 1], 10, AgentKind::ClaudeCode, script),
        Above::Close
    );
    // What stands above the first process of the pane is not looked at:
    // Mimir itself may have been started from a Claude Code.
    let outside = commands(&[
        (30, "mimir-hook"),
        (20, "claude"),
        (10, "-bash"),
        (5, "claude"),
    ]);
    assert_eq!(
        above(&[30, 20, 10, 5, 1], 10, AgentKind::ClaudeCode, outside),
        Above::One
    );
    // A process that cannot be read is no agent.
    assert_eq!(
        above(&[30, 20, 10], 10, AgentKind::ClaudeCode, |_| None),
        Above::One
    );
}

// Review finding AS-7. Fails if `is_inner` decides by "in its turn" where
// the processes are known (the old `kept.session_id != session &&
// in_turn(kept)`): sequence a let the inner session take the place of an
// agent at its prompt and then hid the agent's own question; sequence b
// locked the agent out after `/resume`.
#[test]
fn the_process_decides_whose_session_an_event_is() {
    use HookEventName as E;
    const AGENT: Option<u32> = Some(20);
    const ITS_CHILD: Option<u32> = Some(40);
    let from = |kept, name: E, session: &str, sender| {
        apply_from(kept, &event(name, Some(session)), 2, None, sender)
    };
    // Sequence a: the agent sits at its prompt, done.
    let mut kept = from(None, E::UserPromptSubmit, OUTER, AGENT);
    kept = from(kept, E::Stop, OUTER, AGENT);
    let done = kept.clone();
    // A Claude Code it started in the background begins and works.
    for name in [E::SessionStart, E::UserPromptSubmit, E::PreToolUse] {
        kept = from(kept, name, INNER, ITS_CHILD);
        assert_eq!(kept, done, "{name:?}");
    }
    // The user prompts the agent, and it asks: the pane waits.
    kept = from(kept, E::UserPromptSubmit, OUTER, AGENT);
    kept = from(kept, E::PermissionRequest, OUTER, AGENT);
    assert_eq!(kept.as_ref().unwrap().state, Some(AgentState::Waiting));
    // The inner one stops and ends: nothing of the pane changes.
    for name in [E::Stop, E::SessionEnd] {
        kept = from(kept, name, INNER, ITS_CHILD);
        assert_eq!(kept.as_ref().unwrap().state, Some(AgentState::Waiting));
    }
    // A question of the inner one is never hidden either.
    let asked = from(done.clone(), E::PermissionRequest, INNER, ITS_CHILD).unwrap();
    assert_eq!(
        (asked.state, asked.session_id.as_str()),
        (Some(AgentState::Waiting), OUTER)
    );

    // Sequence b: interrupted (no `Stop`), then `/resume` to another
    // session without a `SessionEnd`: the same process, so the agent.
    let working = from(None, E::UserPromptSubmit, OUTER, AGENT);
    let resumed = from(working.clone(), E::SessionStart, INNER, AGENT).unwrap();
    assert_eq!(resumed.session_id, INNER);
    let prompted = from(Some(resumed), E::UserPromptSubmit, INNER, AGENT).unwrap();
    assert_eq!(prompted.state, Some(AgentState::Working));

    // Where no process is known, the turn decides as before.
    let unknown = from(working.clone(), E::Stop, INNER, None);
    assert_eq!(unknown, working);
    let at_prompt = from(done, E::SessionStart, INNER, None).unwrap();
    assert_eq!(at_prompt.session_id, INNER);
}

// Fails without `bound::is_compaction` in `apply_from`: the start after a
// compaction would say "done" in the middle of a turn.
#[test]
fn the_start_after_a_compaction_leaves_the_turn_as_it_is() {
    use HookEventName as E;
    let works = apply(None, &event(E::UserPromptSubmit, Some(OUTER)), 1, None);
    let compacted = HookEvent {
        source: Some("compact".to_owned()),
        ..event(E::SessionStart, Some(OUTER))
    };
    let kept = apply(works, &compacted, 2, None).unwrap();
    assert_eq!(kept.state, Some(AgentState::Working));
    // Any other start is a start.
    let resumed = HookEvent {
        source: Some("resume".to_owned()),
        ..event(E::SessionStart, Some(OUTER))
    };
    let kept = apply(Some(kept), &resumed, 3, None).unwrap();
    assert_eq!(kept.state, Some(AgentState::Done));
}

/// What is kept of a pane on an SSH host after these events, bound to the
/// process 77 by a round after the first of them.
fn bound_remote(events: &[HookEvent]) -> Option<HookState> {
    let mut kept = None;
    for (at, event) in events.iter().enumerate() {
        kept = apply_remote(kept, event, 1000 + at as u64);
        if at == 0 {
            let seen = SeenAgent {
                process: 77,
                alone: true,
            };
            assert!(at_round(kept.as_mut().expect("kept"), seen, 1000));
        }
    }
    kept
}

// The scenario of finding A2 over SSH. Fails without `bound::inner_event`
// in `apply_remote`: the inner start replaced the state, and its `Stop`
// was told as "done".
#[test]
fn over_ssh_a_session_that_starts_inside_a_turn_does_not_end_or_replace_it() {
    use HookEventName as E;
    let mut events = vec![
        remote(E::UserPromptSubmit),
        remote(E::SubagentStart),
        remote(E::PreToolUse),
    ];
    let before = bound_remote(&events).unwrap();
    assert_eq!(before.state, Some(AgentState::Working));
    // `claude -p` inside the tool call: start, prompt, stop, end.
    for name in [E::SessionStart, E::UserPromptSubmit, E::Stop, E::SessionEnd] {
        events.push(remote(name));
        let kept = bound_remote(&events).expect("the state of the pane stays");
        assert_eq!(kept.state, Some(AgentState::Working), "{name:?}");
        assert_eq!(kept.subagent_count(), 1, "{name:?}");
    }
    assert_eq!(bound_remote(&events).unwrap().inner, 0);
    // The pane's own stop counts again.
    events.push(remote(E::PostToolUse));
    events.push(remote(E::SubagentStop));
    events.push(remote(E::Stop));
    assert_eq!(bound_remote(&events).unwrap().state, Some(AgentState::Done));
    // And its own end keeps nothing.
    events.push(remote(E::SessionEnd));
    assert_eq!(bound_remote(&events), None);
}

// Fails without the two steps of `at_round`.
#[test]
fn a_round_binds_the_state_to_the_agent_process_and_heals_the_count_of_inner_sessions() {
    use HookEventName as E;
    let seen = |process: u32, alone: bool| SeenAgent { process, alone };
    let mut kept = apply_remote(None, &remote(E::UserPromptSubmit), 1000).unwrap();
    assert_eq!(kept.bound, None);
    // The answer to a question from before the state says nothing of it
    // (review finding AS-1): the process it names may be the agent before
    // this one. Fails without `asked_ms < kept.born_ms` in `at_round`.
    assert!(at_round(&mut kept, seen(66, true), 900));
    assert_eq!(kept.bound, None);
    assert!(at_round(&mut kept, seen(77, true), 1000));
    assert_eq!(kept.bound, Some(77));
    // A session made shorter starts again without having ended: counted
    // as an inner one at first.
    let mut kept = apply_remote(Some(kept), &remote(E::SessionStart), 2000).unwrap();
    assert_eq!((kept.inner, kept.state), (1, Some(AgentState::Working)));
    // A round that began before that start says nothing of it.
    assert!(at_round(&mut kept, seen(77, true), 1500));
    assert_eq!(kept.inner, 1);
    // A round that sees two agents leaves the count.
    assert!(at_round(&mut kept, seen(77, false), 2500));
    assert_eq!(kept.inner, 1);
    // A later round that sees the agent alone takes it back, and the stop
    // of the agent is its own again.
    assert!(at_round(&mut kept, seen(77, true), 2500));
    assert_eq!(kept.inner, 0);
    let done = apply_remote(Some(kept.clone()), &remote(E::Stop), 3000).unwrap();
    assert_eq!(done.state, Some(AgentState::Done));
    // Another process is the agent of the pane now: the state is not its.
    assert!(!at_round(&mut kept, seen(78, true), 4000));
    // Without a round nothing is counted: everything is as it was before
    // finding A2, and a start is a start.
    let unbound = apply_remote(None, &remote(E::UserPromptSubmit), 1).unwrap();
    let restarted = apply_remote(Some(unbound), &remote(E::SessionStart), 2).unwrap();
    assert_eq!(
        (restarted.inner, restarted.state),
        (0, Some(AgentState::Done))
    );
}

// With the session in the line of the host (branch `w-agent-ids`). Fails
// without `bound::named_session` in `apply_remote`: the inner session's
// `Stop` was the pane's.
#[test]
fn over_ssh_a_named_session_inside_a_turn_changes_nothing_but_a_question_is_never_hidden() {
    use HookEventName as E;
    let works = apply_remote(None, &event(E::UserPromptSubmit, Some(OUTER)), 1_000);
    let mut kept = works.clone();
    for name in [E::SessionStart, E::UserPromptSubmit, E::Stop, E::SessionEnd] {
        kept = apply_remote(kept, &event(name, Some(INNER)), 2_000);
        assert_eq!(
            kept.as_ref().map(|kept| kept.state),
            Some(Some(AgentState::Working)),
            "{name:?}"
        );
    }
    // Whoever asks in the pane, the pane waits.
    let asked = apply_remote(
        kept.clone(),
        &event(E::PermissionRequest, Some(INNER)),
        2_500,
    );
    assert_eq!(asked.unwrap().state, Some(AgentState::Waiting));
    // The pane's own stop is its own.
    let done = apply_remote(kept, &event(E::Stop, Some(OUTER)), 3_000).unwrap();
    assert_eq!(done.state, Some(AgentState::Done));
    // At its prompt another session takes the place; its end alone ends
    // nothing.
    let ended = apply_remote(
        Some(done.clone()),
        &event(E::SessionEnd, Some(INNER)),
        3_500,
    );
    assert_eq!(
        ended.as_ref().map(|kept| kept.state),
        Some(Some(AgentState::Done))
    );
    let next = apply_remote(Some(done), &event(E::UserPromptSubmit, Some(INNER)), 4_000).unwrap();
    assert_eq!(next.host_session.as_deref(), Some(INNER));
    // A session that was left without a word (interrupted, then
    // `/resume`) keeps its place for five minutes, not for ever.
    let left = apply_remote(None, &event(E::UserPromptSubmit, Some(OUTER)), 1_000);
    let soon = apply_remote(
        left.clone(),
        &event(E::Stop, Some(INNER)),
        1_000 + super::UNHEARD_MS - 1,
    );
    assert_eq!(soon.unwrap().state, Some(AgentState::Working));
    let late = apply_remote(
        left,
        &event(E::Stop, Some(INNER)),
        1_000 + super::UNHEARD_MS,
    );
    let late = late.unwrap();
    assert_eq!(
        (late.state, late.host_session.as_deref()),
        (Some(AgentState::Done), Some(INNER))
    );
}

// Review finding AS-6. Fails without the ageing in `inner_event`: after a
// compaction in the middle of a turn that no round healed, every later
// `Stop` of the agent was taken for an inner session's, for good.
#[test]
fn a_count_of_inner_sessions_that_no_round_heals_does_not_swallow_stops_for_good() {
    use HookEventName as E;
    let seen = SeenAgent {
        process: 77,
        alone: true,
    };
    let mut kept = apply_remote(None, &remote(E::UserPromptSubmit), 1_000).unwrap();
    assert!(at_round(&mut kept, seen, 1_500));
    // The session is made shorter in the middle of the turn; the host is
    // too slow for any round from here on.
    let counted = apply_remote(Some(kept), &remote(E::SessionStart), 2_000).unwrap();
    assert_eq!(counted.inner, 1);
    // A stop soon after may be an inner session's.
    let soon = apply_remote(Some(counted.clone()), &remote(E::Stop), 3_000).unwrap();
    assert_eq!(soon.state, Some(AgentState::Working));
    // Five minutes later the count is over: the stop is the agent's.
    let at = 2_000 + super::UNHEARD_MS;
    let late = apply_remote(Some(counted.clone()), &remote(E::Stop), at).unwrap();
    assert_eq!((late.state, late.inner), (Some(AgentState::Done), 0));
    // And a prompt is the agent's again as well.
    let prompted = apply_remote(Some(counted), &remote(E::UserPromptSubmit), at).unwrap();
    assert_eq!(prompted.inner, 0);

    // Where the host says that the start follows a compaction, nothing is
    // counted at all. Fails without `is_remote_compaction`.
    let mut kept = apply_remote(None, &remote(E::UserPromptSubmit), 1_000).unwrap();
    assert!(at_round(&mut kept, seen, 1_500));
    let compacted = HookEvent {
        source: Some("compact".to_owned()),
        ..remote(E::SessionStart)
    };
    let after = apply_remote(Some(kept), &compacted, 2_000).unwrap();
    assert_eq!((after.inner, after.state), (0, Some(AgentState::Working)));
    let done = apply_remote(Some(after), &remote(E::Stop), 2_500).unwrap();
    assert_eq!(done.state, Some(AgentState::Done));
}

/// What is kept after these lines of an SSH host, each with its time;
/// bound to the process 77 after the first if `bound`.
fn at_times(events: &[(HookEvent, u64)], bound: bool) -> Option<HookState> {
    let mut kept = None;
    for (at, (event, at_ms)) in events.iter().enumerate() {
        kept = apply_remote(kept, event, *at_ms);
        if at == 0 && bound {
            let seen = SeenAgent {
                process: 77,
                alone: false,
            };
            assert!(at_round(kept.as_mut().expect("kept"), seen, *at_ms));
        }
    }
    kept
}

// Review finding AS2-1, sequence a. Fails without
// `kept.calls.asking().is_some()` in `named_session`: after five silent
// minutes any line of another session under the mark took the place of
// the session that waits, and its question with it.
#[test]
fn a_session_that_waits_for_the_user_keeps_its_place_however_long() {
    use HookEventName as E;
    let minute = 60_000;
    let mut events = vec![
        (event(E::UserPromptSubmit, Some(OUTER)), 1_000),
        (event(E::PermissionRequest, Some(OUTER)), 2_000),
    ];
    // The user is away for an hour. A second session under the same mark
    // works meanwhile.
    for (at, name) in [E::SessionStart, E::PreToolUse, E::PostToolUse, E::Stop]
        .into_iter()
        .enumerate()
    {
        events.push((event(name, Some(INNER)), 60 * minute + at as u64));
        let kept = at_times(&events, false).expect("the state stays");
        assert_eq!(kept.state, Some(AgentState::Waiting), "{name:?}");
        assert_eq!(kept.host_session.as_deref(), Some(OUTER), "{name:?}");
    }
    // Without a question, and with five minutes in which no session said
    // anything, the other one takes the place; a Claude Code of the
    // agent's own that works all the while does not.
    let busy = [
        (event(E::UserPromptSubmit, Some(OUTER)), 1_000),
        (event(E::PreToolUse, Some(INNER)), 4 * minute),
        (event(E::PreToolUse, Some(INNER)), 8 * minute),
        (event(E::Stop, Some(INNER)), 12 * minute),
    ];
    let kept = at_times(&busy, false).unwrap();
    assert_eq!(
        (kept.state, kept.host_session.as_deref()),
        (Some(AgentState::Working), Some(OUTER))
    );
}

// Review finding AS2-1, sequence b. Fails if `inner_event` ages the count
// while a question is open, if `Calls::turn_ended` clears a counted
// question at a `Stop`, or if an unnamed `SessionEnd` removes a state
// whose question is open (`bound::spares_the_question`): the `Stop` and
// the end of the agent's own background `claude -p` said "done" and then
// took the state away while the dialog was open.
#[test]
fn over_ssh_without_ids_the_end_of_an_inner_session_never_ends_a_question() {
    use HookEventName as E;
    let minute = 60_000;
    let mut events = vec![
        (remote(E::UserPromptSubmit), 1_000),
        // The agent starts `claude -p` in the background.
        (remote(E::SessionStart), 2_000),
        // More than five minutes later the agent itself asks.
        (remote(E::PreToolUse), 7 * minute),
        (remote(E::PermissionRequest), 7 * minute + 1),
    ];
    assert_eq!(
        at_times(&events, true).unwrap().state,
        Some(AgentState::Waiting)
    );
    // The inner one stops and ends, whenever.
    for (name, at_ms) in [(E::Stop, 8 * minute), (E::SessionEnd, 20 * minute)] {
        events.push((remote(name), at_ms));
        let kept = at_times(&events, true).expect("the state stays");
        assert_eq!(kept.state, Some(AgentState::Waiting), "{name:?}");
    }
    // The same for a state no round has bound.
    assert_eq!(
        at_times(&events, false).map(|kept| kept.state),
        Some(Some(AgentState::Waiting))
    );
}

// Review finding AS2-7. Fails without the `host_session.is_some()` arm of
// `bound::spares_the_question`: once the lines of a host name their
// session, a line without one (any process of the user there can send it)
// cleared a real question.
#[test]
fn once_a_host_names_its_sessions_a_line_without_one_ends_no_question() {
    use HookEventName as E;
    let asks = vec![
        (event(E::UserPromptSubmit, Some(OUTER)), 1_000),
        (event(E::PermissionRequest, Some(OUTER)), 2_000),
    ];
    for forged in [E::UserPromptSubmit, E::Stop, E::SessionStart, E::SessionEnd] {
        let mut events = asks.clone();
        events.push((remote(forged), 3_000));
        let kept = at_times(&events, false).expect("the state stays");
        assert_eq!(kept.state, Some(AgentState::Waiting), "{forged:?}");
    }
    // The agent's own prompt, with its session, ends it.
    let mut events = asks;
    events.push((event(E::UserPromptSubmit, Some(OUTER)), 3_000));
    assert_eq!(
        at_times(&events, false).unwrap().state,
        Some(AgentState::Working)
    );
    // What remains on a host that sends no ids: a prompt ends the
    // questions of its pane, whoever sent it.
    let plain = [
        (remote(E::UserPromptSubmit), 1_000),
        (remote(E::PermissionRequest), 2_000),
        (remote(E::UserPromptSubmit), 3_000),
    ];
    assert_eq!(
        at_times(&plain, false).unwrap().state,
        Some(AgentState::Working)
    );
}

// Review finding AS2-3. Fails without `born_after` (and its use in
// `State::agents_found`): the host was asked while no agent ran in the
// pane; the agent started and asked for a permission; the old answer
// ("no Claude Code there") then took the state away, and the pane was
// told from the file: working, dialog open. Not walked through the core
// itself: that needs a host that answers late.
#[test]
fn an_answer_that_found_no_agent_says_nothing_of_a_state_that_began_after_its_question() {
    use std::collections::HashMap;

    use mimir_proto::PaneId;
    use HookEventName as E;

    // t=1000: the user starts Claude Code, and it asks.
    let mut states = HashMap::new();
    let asks = at_times(
        &[
            (remote(E::SessionStart), 1_000),
            (remote(E::UserPromptSubmit), 1_100),
            (remote(E::PreToolUse), 1_200),
            (remote(E::PermissionRequest), 1_300),
        ],
        false,
    )
    .unwrap();
    states.insert(PaneId(1), asks.clone());
    // An older state in another pane, of an agent that has ended since.
    states.insert(PaneId(2), asks);
    // The answers come: pane 1 was asked about at t=0, pane 2 at t=5000,
    // pane 3 has no state at all.
    let answered = [(PaneId(1), 0), (PaneId(2), 5_000), (PaneId(3), 0)];
    assert_eq!(super::born_after(&states, &answered), [PaneId(1)]);
    // What is kept for pane 1 is what its hooks say: it waits.
    let before = mimir_proto::PaneAgent {
        pane: PaneId(1),
        kind: mimir_proto::AgentKind::ClaudeCode,
        directory: None,
        state: AgentState::Unknown,
        running: None,
        from_hooks: true,
        subagents: 0,
        waits_for: None,
    };
    let listed = crate::hooks::told_agent(&before, &states[&PaneId(1)]).unwrap();
    assert_eq!(listed.state, AgentState::Waiting);
}
