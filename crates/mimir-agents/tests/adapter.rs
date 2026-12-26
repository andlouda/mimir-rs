//! What the adapters answer, and that nothing is answered for an agent of
//! which it is not known.

use mimir_agents::claude::{HookEvent, HookEventName};
use mimir_agents::{adapter, adapters, Abilities, AgentKind, AnswerKeys};
use mimir_proto::AgentEventKind as K;
use serde_json::{json, Map, Value};

fn fields(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(fields) => fields,
        _ => unreachable!("an object"),
    }
}

// Fails if an adapter is listed for another agent than its own.
#[test]
fn every_agent_has_its_own_adapter() {
    assert_eq!(
        adapters().map(|adapter| adapter.kind()),
        AgentKind::ALL,
        "one for each, in the same order"
    );
    for kind in AgentKind::ALL {
        assert_eq!(adapter(kind).kind(), kind);
        assert_eq!(AgentKind::from_id(kind.id()), Some(kind));
    }
    assert_eq!(AgentKind::from_id("Claude"), None);
}

// Fails if OpenCode is said to do anything Mimir never tried: an agent that
// runs unchecked would look checked.
#[test]
fn nothing_is_claimed_of_opencode() {
    let opencode = adapter(AgentKind::OpenCode);
    assert_eq!(opencode.abilities(), Abilities::default());
    let stop = fields(json!({"hook_event_name": "Stop"}));
    assert_eq!(opencode.event(stop), None);
    assert_eq!(opencode.answer_keys(b"\r"), AnswerKeys::default());
}

// Fails if an event of Claude Code is told as another one, or a notice as
// the question of a call.
#[test]
fn every_event_of_claude_code_has_its_neutral_word() {
    let told = [
        (HookEventName::SessionStart, K::SessionBegan),
        (HookEventName::SessionEnd, K::SessionEnded),
        (HookEventName::UserPromptSubmit, K::Prompt),
        (HookEventName::PreToolUse, K::CallBegan),
        (HookEventName::PostToolUse, K::CallEnded),
        (HookEventName::PostToolUseFailure, K::CallFailed),
        (HookEventName::PermissionRequest, K::AsksPermission),
        (HookEventName::Notification, K::OtherNotice),
        (HookEventName::Stop, K::TurnEnded),
        (HookEventName::SubagentStart, K::SubagentBegan),
        (HookEventName::SubagentStop, K::SubagentEnded),
        (HookEventName::PreCompact, K::HistoryShortens),
    ];
    assert_eq!(told.map(|(name, _)| name), HookEventName::ALL);
    for (name, kind) in told {
        let event = HookEvent::named(name).neutral();
        assert_eq!(event.agent, AgentKind::ClaudeCode);
        assert_eq!(event.kind, kind, "{name:?}");
        assert_eq!(event.by_notice, name == HookEventName::Notification);
    }
    for (notice, kind) in [
        ("permission_prompt", K::AsksPermission),
        ("elicitation_dialog", K::AsksInput),
        ("agent_needs_input", K::AsksInput),
        ("idle_prompt", K::Idle),
        ("auth_success", K::OtherNotice),
    ] {
        let event = adapter(AgentKind::ClaudeCode)
            .event(fields(
                json!({"hook_event_name": "Notification", "notification_type": notice}),
            ))
            .expect("a notice");
        assert_eq!((event.kind, event.by_notice), (kind, true), "{notice}");
    }
    let went_on = HookEvent {
        source: Some("compact".to_owned()),
        ..HookEvent::named(HookEventName::SessionStart)
    };
    assert_eq!(went_on.neutral().kind, K::SessionWentOn);
    for (tool, starts) in [("Task", true), ("Agent", true), ("Bash", false)] {
        let call = HookEvent {
            tool_name: Some(tool.to_owned()),
            ..HookEvent::named(HookEventName::PreToolUse)
        };
        assert_eq!(call.neutral().starts_subagent, starts, "{tool}");
    }
}
