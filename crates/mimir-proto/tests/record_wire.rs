//! The record of the agents on the wire ("Aufzeichnung der Agenten" in
//! docs/SPEC.md): the levels, the requests of the window, the tool of a
//! client and its answer.

use mimir_proto::control::{
    Level, RecordInfo, ServerMessage, Tool, DEFAULT_RECORD_ENTRIES, MAX_RECORD_ENTRIES,
};
use mimir_proto::{PaneId, RecordEntry, RecordLevel, RecordScope, Request};
use serde_json::json;

#[test]
fn the_levels_have_their_words_and_what_was_done_is_the_default() {
    assert_eq!(RecordLevel::default(), RecordLevel::Actions);
    for (level, word) in [
        (RecordLevel::Off, "off"),
        (RecordLevel::Actions, "actions"),
        (RecordLevel::Prompts, "prompts"),
    ] {
        assert_eq!(level.word(), word);
        assert_eq!(RecordLevel::from_word(word), Some(level));
        assert_eq!(serde_json::to_value(level).unwrap(), json!(word));
    }
    assert_eq!(RecordLevel::from_word("all"), None);
}

#[test]
fn the_requests_of_the_window_have_one_form() {
    let read = Request::ReadRecord {
        scope: RecordScope::Pane { pane: PaneId(3) },
        most: 100,
        for_client: false,
    };
    assert_eq!(
        serde_json::to_value(&read).unwrap(),
        json!({"type": "read_record", "scope": {"of": "pane", "pane": 3}, "most": 100})
    );
    let host = Request::DeleteRecord {
        scope: RecordScope::Host { profile: None },
    };
    assert_eq!(
        serde_json::to_value(&host).unwrap(),
        json!({"type": "delete_record", "scope": {"of": "host"}})
    );
    let all = Request::DeleteRecord {
        scope: RecordScope::All {},
    };
    assert_eq!(
        serde_json::to_value(&all).unwrap(),
        json!({"type": "delete_record", "scope": {"of": "all"}})
    );
    let seal = Request::SealRecord {
        pane: PaneId(4),
        isolated: true,
        how: mimir_proto::IsolatedHow::User,
    };
    let wire = serde_json::to_value(&seal).unwrap();
    assert_eq!(
        wire,
        json!({"type": "seal_record", "pane": 4, "isolated": true, "how": "user"})
    );
    assert_eq!(serde_json::from_value::<Request>(wire).unwrap(), seal);
    // Nothing beside the fields.
    assert!(serde_json::from_value::<Request>(json!({
        "type": "read_record", "scope": {"of": "pane", "pane": 1}, "most": 1, "level": "prompts"
    }))
    .is_err());
}

#[test]
fn the_tool_of_a_client_reads_one_pane_on_the_level_of_reading() {
    let tool = Tool::ReadRecord {
        pane: 2,
        limit: None,
    };
    assert_eq!(tool.name(), "read_record");
    assert_eq!(tool.level(), Level::Read);
    assert_eq!(tool.pane(), Some(2));
    assert!(!tool.may_ask());
    assert!(Tool::NAMES.contains(&"read_record"));
    assert_eq!(
        Tool::plain("read_record"),
        Some(Tool::ReadRecord {
            pane: 0,
            limit: None
        })
    );
    assert_eq!(
        serde_json::to_value(&tool).unwrap(),
        json!({"type": "read_record", "pane": 2})
    );
    let limited: Tool =
        serde_json::from_value(json!({"type": "read_record", "pane": 2, "limit": 20})).unwrap();
    assert_eq!(
        limited,
        Tool::ReadRecord {
            pane: 2,
            limit: Some(20)
        }
    );
    // No field names a host, a level or a time to read from.
    for extra in [
        json!({"type": "read_record", "pane": 2, "profile": "x"}),
        json!({"type": "read_record", "pane": 2, "level": "prompts"}),
        json!({"type": "read_record", "pane": 2, "for_client": false}),
        json!({"type": "read_record"}),
    ] {
        assert!(
            serde_json::from_value::<Tool>(extra.clone()).is_err(),
            "{extra}"
        );
    }
    const { assert!(DEFAULT_RECORD_ENTRIES <= MAX_RECORD_ENTRIES) };
}

#[test]
fn a_client_gets_no_ids_of_sessions_or_calls_and_no_profile() {
    let entry = RecordEntry {
        time: 5,
        pane: 2,
        profile: Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned()),
        event: "PostToolUse".to_owned(),
        tool: Some("Bash".to_owned()),
        subject: Some("ls".to_owned()),
        ok: Some(true),
        session_id: Some("0b7d1c9e".to_owned()),
        tool_use_id: Some("toolu_1".to_owned()),
        agent_id: Some("agent_1".to_owned()),
        from_host: true,
        ..RecordEntry::default()
    };
    let told = serde_json::to_value(RecordInfo::from(entry)).unwrap();
    assert_eq!(
        told,
        json!({
            "time": 5,
            "event": "PostToolUse",
            "tool": "Bash",
            "subject": "ls",
            "ok": true,
            "from_host": true,
        })
    );
    let answer = ServerMessage::Record {
        id: 7,
        pane: 2,
        entries: Vec::new(),
        complete: true,
    };
    assert_eq!(
        serde_json::to_value(&answer).unwrap(),
        json!({"type": "record", "id": 7, "pane": 2, "entries": [], "complete": true})
    );
    // What it says of itself in a debug line names no command.
    let shown = format!(
        "{:?}",
        RecordInfo {
            subject: Some("secret-command".to_owned()),
            ..serde_json::from_value(told).unwrap()
        }
    );
    assert!(!shown.contains("secret-command"), "{shown}");
}
