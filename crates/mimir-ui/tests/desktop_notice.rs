//! The rules of desktop notices as plain functions: when an agent gets one
//! and what it says. The tests run in English.

use std::collections::{HashMap, HashSet};

use mimir_proto::AgentState::{Done, Unknown, Waiting, Working};
use mimir_proto::{AgentKind, AgentState, PaneAgent, PaneId, WaitsFor};
use mimir_ui::desktop_notice::{
    escaped, notice_for, notices, question_notice, DesktopNotice, NoticeState,
};

fn agents(states: &[(u64, AgentState)]) -> HashMap<PaneId, PaneAgent> {
    states
        .iter()
        .map(|&(pane, state)| {
            (
                PaneId(pane),
                PaneAgent {
                    pane: PaneId(pane),
                    kind: AgentKind::ClaudeCode,
                    directory: Some("/home/u/proj".to_owned()),
                    state,
                    running: None,
                    from_hooks: false,
                    subagents: 0,
                    waits_for: None,
                },
            )
        })
        .collect()
}

fn none_isolated() -> HashSet<PaneId> {
    HashSet::new()
}

/// The panes that get a notice, with nothing in front and nothing
/// isolated, after the first answer.
fn noticed(before: &[(u64, AgentState)], now: &[(u64, AgentState)]) -> Vec<u64> {
    notices(&agents(before), &agents(now), None, &none_isolated(), false)
        .into_iter()
        .map(|pane| pane.0)
        .collect()
}

#[test]
fn a_change_into_waiting_or_done_gets_a_notice() {
    assert_eq!(noticed(&[(1, Working)], &[(1, Waiting)]), [1]);
    assert_eq!(noticed(&[(1, Working)], &[(1, Done)]), [1]);
    assert_eq!(noticed(&[(1, Waiting)], &[(1, Done)]), [1]);
    assert_eq!(noticed(&[(1, Done)], &[(1, Waiting)]), [1]);
    assert_eq!(noticed(&[(1, Unknown)], &[(1, Waiting)]), [1]);
}

#[test]
fn no_change_and_a_change_into_working_get_none() {
    assert_eq!(noticed(&[(1, Waiting)], &[(1, Waiting)]), Vec::<u64>::new());
    assert_eq!(noticed(&[(1, Done)], &[(1, Done)]), Vec::<u64>::new());
    assert_eq!(noticed(&[(1, Waiting)], &[(1, Working)]), Vec::<u64>::new());
    assert_eq!(noticed(&[(1, Working)], &[(1, Unknown)]), Vec::<u64>::new());
    // An agent that is gone gets nothing either.
    assert_eq!(noticed(&[(1, Working)], &[]), Vec::<u64>::new());
}

#[test]
fn a_new_agent_that_waits_gets_a_notice_and_one_that_is_done_does_not() {
    assert_eq!(noticed(&[], &[(1, Waiting)]), [1]);
    assert_eq!(noticed(&[], &[(1, Done)]), Vec::<u64>::new());
}

#[test]
fn the_first_answer_gets_none() {
    let now = agents(&[(1, Waiting), (2, Done)]);
    assert!(notices(&HashMap::new(), &now, None, &none_isolated(), true).is_empty());
}

#[test]
fn the_pane_in_front_and_an_isolated_pane_get_none() {
    let before = agents(&[(1, Working), (2, Working), (3, Working)]);
    let now = agents(&[(1, Waiting), (2, Waiting), (3, Done)]);
    let isolated: HashSet<PaneId> = [PaneId(3)].into_iter().collect();
    assert_eq!(
        notices(&before, &now, Some(PaneId(2)), &isolated, false),
        [PaneId(1)]
    );
}

#[test]
fn notices_come_in_the_order_of_the_panes() {
    let before = agents(&[(5, Working), (2, Working), (9, Working)]);
    let now = agents(&[(5, Waiting), (2, Done), (9, Waiting)]);
    assert_eq!(
        notices(&before, &now, None, &none_isolated(), false),
        [PaneId(2), PaneId(5), PaneId(9)]
    );
}

#[test]
fn a_notice_says_which_agent_what_it_does_where_and_in_which_pane() {
    assert_eq!(
        notice_for(AgentKind::ClaudeCode, NoticeState::Waiting, None, 3),
        DesktopNotice {
            summary: "Claude Code waits for you".to_owned(),
            body: "this machine, pane 3 in the sidebar".to_owned(),
        }
    );
    assert_eq!(
        notice_for(
            AgentKind::OpenCode,
            NoticeState::Done,
            Some("Build box"),
            12
        ),
        DesktopNotice {
            summary: "OpenCode is done".to_owned(),
            body: "Build box, pane 12 in the sidebar".to_owned(),
        }
    );
}

#[test]
fn a_notice_has_its_words_in_german_and_english() {
    for key in [
        "desktop_notice.waits",
        "desktop_notice.done",
        "desktop_notice.body",
        "desktop_notice.this_machine",
    ] {
        for locale in ["de", "en"] {
            let text = mimir_ui::text(key, locale);
            assert!(!text.is_empty() && text != key, "{locale}: {key}");
        }
    }
    assert_eq!(
        mimir_ui::text("desktop_notice.this_machine", "de"),
        "dieser Rechner"
    );
}

#[test]
fn a_question_of_an_ai_client_is_said_by_the_tool_and_the_number_of_the_pane() {
    // Metadata alone: never who asks by the name it gave itself, never the
    // text, command or name it wants to send.
    assert_eq!(
        question_notice("name_pane", Some(3)),
        DesktopNotice {
            summary: "An AI client asks".to_owned(),
            body: "name_pane \u{b7} pane 3".to_owned(),
        }
    );
    assert_eq!(
        question_notice("open_link", None),
        DesktopNotice {
            summary: "An AI client asks".to_owned(),
            body: "open_link".to_owned(),
        }
    );
    for key in ["desktop_notice.question", "desktop_notice.question_body"] {
        for locale in ["de", "en"] {
            let text = mimir_ui::text(key, locale);
            assert!(!text.is_empty() && text != key, "{locale}: {key}");
        }
    }
    assert_eq!(
        mimir_ui::text("desktop_notice.question", "de"),
        "Ein KI-Client fragt"
    );
}

#[test]
fn the_body_goes_to_the_service_as_text_and_never_as_markup() {
    assert_eq!(
        escaped("Pane 2 on <b>box</b> & co"),
        "Pane 2 on &lt;b&gt;box&lt;/b&gt; &amp; co"
    );
    assert_eq!(escaped("Pane 1 on this machine"), "Pane 1 on this machine");
}

/// A manager whose turn is over while this many subagents run.
fn manager_waiting(subagents: u32) -> HashMap<PaneId, PaneAgent> {
    let mut agents = agents(&[(1, Working)]);
    for agent in agents.values_mut() {
        agent.subagents = subagents;
        agent.waits_for = Some(WaitsFor::Subagents);
        agent.from_hooks = true;
    }
    agents
}

#[test]
fn a_manager_that_waits_for_its_subagents_gets_no_notice_until_they_are_over() {
    let notified = |before: &HashMap<PaneId, PaneAgent>, now: &HashMap<PaneId, PaneAgent>| {
        notices(before, now, None, &none_isolated(), false)
    };
    let working = agents(&[(1, Working)]);
    // Its turn ends while three subagents run: not done, not waiting.
    assert!(notified(&working, &manager_waiting(3)).is_empty());
    // One after the other they end: still nothing.
    assert!(notified(&manager_waiting(3), &manager_waiting(1)).is_empty());
    // Also not for a manager that is new and already waits for them.
    assert!(notified(&HashMap::new(), &manager_waiting(2)).is_empty());
    // The last one is over: now it is done, and that is said once.
    let done = agents(&[(1, Done)]);
    assert_eq!(notified(&manager_waiting(1), &done), [PaneId(1)]);
    assert!(notified(&done, &done).is_empty());
}
