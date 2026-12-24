//! The earlier sessions of an agent on the wire (`docs/SPEC.md`, "Seite
//! Sitzungen: frühere Sitzungen fortsetzen" and "Werkzeuge für frühere
//! Sitzungen"): the two requests of the core, their answer, and the two
//! tools of the control interface with theirs.
//!
//! Above each test stands the line of the program to revert to see it fail.

use std::fmt::Debug;

use mimir_proto::control::{AgentSessionInfo, Level, Page, ServerMessage, Tool, THIS_MACHINE};
use mimir_proto::{
    is_agent_session_id, PaneId, PastSession, Request, Response, Said, MAX_SESSION_ID_CHARS,
    MIN_SESSION_ID_CHARS,
};
use serde::de::DeserializeOwned;
use serde::Serialize;

const PROFILE: &str = "0123456789abcdef0123456789abcdef";
const PROJECT: &str = "-home-u-proj";
const SESSION: &str = "0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e";

/// `message` is written as exactly `wire` and read back from it.
fn pinned<T>(message: &T, wire: &str)
where
    T: Serialize + DeserializeOwned + PartialEq + Debug,
{
    assert_eq!(serde_json::to_string(message).unwrap(), wire);
    assert_eq!(&serde_json::from_str::<T>(wire).unwrap(), message, "{wire}");
}

/// `wire` is not read as a `T`.
fn refused<T: DeserializeOwned + Debug>(wire: &str) {
    let read: Result<T, _> = serde_json::from_str(wire);
    assert!(read.is_err(), "{wire} was read as {read:?}");
}

// Fails if `is_agent_session_id` in `src/lib.rs` takes any character but
// ASCII letters, digits and `-` (drop `id.bytes().all(plain)`), takes an id
// that starts with a dash (drop the last line of it), or loses its bounds.
#[test]
fn an_id_of_a_session_is_a_word_no_shell_reads_as_more() {
    assert!(is_agent_session_id(SESSION));
    assert!(is_agent_session_id("0b7d1c9e"));
    assert!(is_agent_session_id(&"a".repeat(MAX_SESSION_ID_CHARS)));

    assert!(!is_agent_session_id(""));
    assert!(!is_agent_session_id(&"a".repeat(MIN_SESSION_ID_CHARS - 1)));
    assert!(!is_agent_session_id(&"a".repeat(MAX_SESSION_ID_CHARS + 1)));
    // An option of `claude`, not a session.
    assert!(!is_agent_session_id("--dangerously-skip-permissions"));
    assert!(!is_agent_session_id("-0b7d1c9e"));
    // What a shell would read as more than a word.
    for hostile in [
        "0b7d1c9e;reboot",
        "0b7d1c9e reboot",
        "0b7d1c9e\nreboot",
        "0b7d1c9e\rreboot",
        "0b7d1c9e$(id)",
        "0b7d1c9e`id`",
        "0b7d1c9e&&id",
        "0b7d1c9e|id",
        "0b7d1c9e'x'",
        "0b7d1c9e\"x\"",
        "0b7d1c9e\\x",
        "0b7d1c9e/../x",
        "0b7d1c9e.jsonl",
        "0b7d1c9e_x",
        "0b7d1c9e\u{0}",
        "0b7d1c9é-5a3f",
        "0b7d1c9e\u{202e}",
    ] {
        assert!(!is_agent_session_id(hostile), "{hostile:?}");
    }
}

// Fails if `Request::AgentSessions` or `Request::TypeResume` in `src/lib.rs`
// changes a name or a field, or if `profile` is written when it is `None`
// (drop its `skip_serializing_if`).
#[test]
fn the_two_requests_on_the_wire() {
    pinned(
        &Request::AgentSessions { profile: None },
        r#"{"type":"agent_sessions"}"#,
    );
    pinned(
        &Request::AgentSessions {
            profile: Some(PROFILE.to_owned()),
        },
        &format!(r#"{{"type":"agent_sessions","profile":"{PROFILE}"}}"#),
    );
    pinned(
        &Request::TypeResume {
            pane: PaneId(7),
            project: PROJECT.to_owned(),
            session: SESSION.to_owned(),
            expected: None,
        },
        &format!(r#"{{"type":"type_resume","pane":7,"project":"{PROJECT}","session":"{SESSION}"}}"#),
    );
    // With the line the asker was shown: it is compared, never run.
    let shown = Request::TypeResume {
        pane: PaneId(7),
        project: PROJECT.to_owned(),
        session: SESSION.to_owned(),
        expected: Some(Said::new(format!("cd '/home/u/proj' && claude --resume {SESSION}"))),
    };
    pinned(
        &shown,
        &format!(
            r#"{{"type":"type_resume","pane":7,"project":"{PROJECT}","session":"{SESSION}","expected":"cd '/home/u/proj' && claude --resume {SESSION}"}}"#
        ),
    );
    // Printing the request shows how long the line is, not what it says:
    // it holds a directory out of a session file.
    assert!(!format!("{shown:?}").contains("/home/u/proj"));
    // Nobody hands the core a directory or a command: it reads and builds
    // both itself.
    refused::<Request>(&format!(
        r#"{{"type":"type_resume","pane":7,"project":"{PROJECT}","session":"{SESSION}","directory":"/tmp"}}"#
    ));
    refused::<Request>(&format!(
        r#"{{"type":"type_resume","pane":7,"project":"{PROJECT}","session":"{SESSION}","command":"reboot"}}"#
    ));
    refused::<Request>(&format!(
        r#"{{"type":"type_resume","project":"{PROJECT}","session":"{SESSION}"}}"#
    ));
}

// Fails if `Request::pane` in `src/lib.rs` no longer names the pane of
// `TypeResume` (move it to the arm that answers `None`): then nobody would
// refuse the request for an isolated pane.
#[test]
fn typing_the_command_names_its_pane_and_the_list_names_none() {
    let typing = Request::TypeResume {
        pane: PaneId(7),
        project: PROJECT.to_owned(),
        session: SESSION.to_owned(),
        expected: None,
    };
    assert_eq!(typing.pane(), Some(PaneId(7)));
    assert_eq!(Request::AgentSessions { profile: None }.pane(), None);
}

fn listed() -> PastSession {
    PastSession {
        project: PROJECT.to_owned(),
        session: SESSION.to_owned(),
        modified_ms: 1_800_000_000_000,
        size: 4096,
        directory: Some("/home/u/proj".to_owned()),
        last_prompt: Some(Said::new("fix the failing test".to_owned())),
        pane: Some(PaneId(3)),
        resume_line: None,
        ran_isolated: false,
    }
}

// Fails if `Response::AgentSessions` or `PastSession` in `src/lib.rs`
// changes a field, or writes one of the three optional fields when it is
// `None`.
#[test]
fn the_answer_on_the_wire() {
    pinned(
        &Response::AgentSessions {
            connected: true,
            readable: true,
            sessions: vec![listed()],
            more: 12,
            marks_unknown: false,
        },
        &format!(
            r#"{{"type":"agent_sessions","connected":true,"readable":true,"sessions":[{{"project":"{PROJECT}","session":"{SESSION}","modified_ms":1800000000000,"size":4096,"directory":"/home/u/proj","last_prompt":"fix the failing test","pane":3}}],"more":12}}"#
        ),
    );
    // What was not read, and a session no pane shows.
    pinned(
        &PastSession {
            directory: None,
            last_prompt: None,
            pane: None,
            ..listed()
        },
        &format!(
            r#"{{"project":"{PROJECT}","session":"{SESSION}","modified_ms":1800000000000,"size":4096}}"#
        ),
    );
    refused::<PastSession>(&format!(
        r#"{{"project":"{PROJECT}","session":"{SESSION}","modified_ms":1,"size":1,"first_prompt":"x"}}"#
    ));
}

// Fails if `PastSession::last_prompt` in `src/lib.rs` becomes a `String`
// (it is a `Said`, which prints its length): what the user typed would
// reach every place a message is printed.
#[test]
fn printing_the_answer_shows_nothing_that_was_typed() {
    let printed = format!(
        "{:?}",
        Response::AgentSessions {
            connected: true,
            readable: true,
            sessions: vec![listed()],
            more: 0,
            marks_unknown: false,
        }
    );
    assert!(!printed.contains("fix the failing test"), "{printed}");
    assert!(printed.contains("Said(20 bytes)"), "{printed}");
}

// Fails if `Tool::ListAgentSessions` or `Tool::ResumeAgentSession` in
// `src/control.rs` changes a name or a field, loses `deny_unknown_fields`,
// or if `Tool::level` gives either another level.
#[test]
fn the_two_tools_on_the_wire() {
    let list = Tool::ListAgentSessions {
        profile: THIS_MACHINE.to_owned(),
    };
    pinned(&list, r#"{"type":"list_agent_sessions","profile":"local"}"#);
    assert_eq!(list.name(), "list_agent_sessions");
    assert_eq!(list.level(), Level::Read);
    assert_eq!(list.pane(), None);
    assert!(!list.may_ask());
    refused::<Tool>(r#"{"type":"list_agent_sessions"}"#);
    refused::<Tool>(r#"{"type":"list_agent_sessions","profile":"local","prompts":true}"#);

    let resume = Tool::ResumeAgentSession {
        profile: PROFILE.to_owned(),
        project: PROJECT.to_owned(),
        session: SESSION.to_owned(),
        name: Some("resumed".to_owned()),
    };
    pinned(
        &resume,
        &format!(
            r#"{{"type":"resume_agent_session","profile":"{PROFILE}","project":"{PROJECT}","session":"{SESSION}","name":"resumed"}}"#
        ),
    );
    assert_eq!(resume.name(), "resume_agent_session");
    assert_eq!(resume.level(), Level::Run);
    assert_eq!(resume.pane(), None);
    assert!(resume.may_ask());
    // A client names the session, never where it runs or what is typed.
    for more in [r#""directory":"/tmp""#, r#""command":"reboot""#, r#""enter":true"#] {
        refused::<Tool>(&format!(
            r#"{{"type":"resume_agent_session","profile":"{PROFILE}","project":"{PROJECT}","session":"{SESSION}",{more}}}"#
        ));
    }
    refused::<Tool>(&format!(
        r#"{{"type":"resume_agent_session","profile":"{PROFILE}","session":"{SESSION}"}}"#
    ));
    refused::<Tool>(&format!(
        r#"{{"type":"resume_agent_session","profile":"{PROFILE}","project":"{PROJECT}"}}"#
    ));

    // Both are among the names, each once, and have a plain form.
    for name in ["list_agent_sessions", "resume_agent_session"] {
        assert_eq!(
            Tool::NAMES.iter().filter(|known| **known == name).count(),
            1
        );
        assert_eq!(Tool::plain(name).unwrap().name(), name);
    }
}

// Fails if `AgentSessionInfo` in `src/control.rs` gets a field for the
// directory or for what was typed, or loses `deny_unknown_fields`: nothing
// out of a session file goes to a client.
#[test]
fn a_client_is_told_what_the_listing_says_and_nothing_out_of_the_file() {
    pinned(
        &ServerMessage::AgentSessions {
            id: 5,
            connected: true,
            readable: true,
            sessions: vec![
                AgentSessionInfo {
                    project: PROJECT.to_owned(),
                    session: SESSION.to_owned(),
                    modified_ms: 1_800_000_000_000,
                    pane: Some(3),
                },
                AgentSessionInfo {
                    project: PROJECT.to_owned(),
                    session: "1c8e2d0f".to_owned(),
                    modified_ms: 1_700_000_000_000,
                    pane: None,
                },
            ],
            more: true,
            marks_unknown: false,
        },
        &format!(
            r#"{{"type":"agent_sessions","id":5,"connected":true,"readable":true,"sessions":[{{"project":"{PROJECT}","session":"{SESSION}","modified_ms":1800000000000,"pane":3}},{{"project":"{PROJECT}","session":"1c8e2d0f","modified_ms":1700000000000}}],"more":true}}"#
        ),
    );
    for field in [
        r#""directory":"/home/u/proj""#,
        r#""last_prompt":"x""#,
        r#""size":1"#,
    ] {
        refused::<AgentSessionInfo>(&format!(
            r#"{{"project":"{PROJECT}","session":"{SESSION}","modified_ms":1,{field}}}"#
        ));
    }
}

// Fails if `ServerMessage::Resumed` in `src/control.rs` changes a field.
#[test]
fn the_answer_to_resuming_on_the_wire() {
    pinned(
        &ServerMessage::Resumed {
            id: 9,
            pane: 12,
            typed: true,
            was_open: false,
        },
        r#"{"type":"resumed","id":9,"pane":12,"typed":true,"was_open":false}"#,
    );
    refused::<ServerMessage>(r#"{"type":"resumed","id":9,"pane":12,"typed":true}"#);
}

// Fails if `Page::Sessions` in `src/control.rs` gets another word, or is
// left out of `Page::ALL`.
#[test]
fn the_page_of_sessions_is_one_a_client_may_bring_out() {
    assert_eq!(Page::Sessions.word(), "sessions");
    assert!(Page::ALL.contains(&Page::Sessions));
    pinned(
        &Tool::ShowPage {
            page: Page::Sessions,
        },
        r#"{"type":"show_page","page":"sessions"}"#,
    );
}

// Fails if `Request::LiftIsolatedMark` in `src/lib.rs` changes a name or a
// field, or if `PastSession::ran_isolated` in `src/past.rs` or
// `Response::AgentSessions::marks_unknown` is written when it is false or
// gets another name.
#[test]
fn the_mark_of_a_session_that_ran_isolated_on_the_wire() {
    pinned(
        &Request::LiftIsolatedMark {
            profile: None,
            project: PROJECT.to_owned(),
            session: SESSION.to_owned(),
        },
        &format!(r#"{{"type":"lift_isolated_mark","project":"{PROJECT}","session":"{SESSION}"}}"#),
    );
    let lifting = Request::LiftIsolatedMark {
        profile: Some(PROFILE.to_owned()),
        project: PROJECT.to_owned(),
        session: SESSION.to_owned(),
    };
    assert_eq!(lifting.pane(), None);
    pinned(
        &PastSession {
            directory: None,
            last_prompt: None,
            pane: None,
            ran_isolated: true,
            ..listed()
        },
        &format!(
            r#"{{"project":"{PROJECT}","session":"{SESSION}","modified_ms":1800000000000,"size":4096,"ran_isolated":true}}"#
        ),
    );
    pinned(
        &Response::AgentSessions {
            connected: true,
            readable: true,
            sessions: Vec::new(),
            more: 0,
            marks_unknown: true,
        },
        r#"{"type":"agent_sessions","connected":true,"readable":true,"sessions":[],"more":0,"marks_unknown":true}"#,
    );
    // A client is told nothing of the mark: its form has no field for it.
    refused::<AgentSessionInfo>(&format!(
        r#"{{"project":"{PROJECT}","session":"{SESSION}","modified_ms":1,"ran_isolated":true}}"#
    ));
}
