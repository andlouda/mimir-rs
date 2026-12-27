//! A client of the control interface is told nothing of earlier sessions
//! by the core, and nothing is typed for one (`docs/SPEC.md`, "Isolierte
//! Panes: was festgehalten wird", KI-Clients): one fixed refusal for the
//! list, the line and the records of isolated panes, given when the
//! request comes in and before a host is asked. The gate holds both tools
//! back; this is the core's own second layer.
//!
//! Above each test stands the line of the program to revert to see it
//! fail. The host and the helpers are those of `tests/past_sessions.rs`.

#![allow(dead_code, unused_imports)]

include!("support/past_sessions.rs");

const UNKNOWN_PROFILE: &str = "0123456789abcdef0123456789abcdef";

fn sessions(home: &Path) {
    let said = typed("/home/u/proj", "a secret prompt");
    write_session(home, PROJECT, &format!("{ID}.jsonl"), said.as_bytes(), 200);
    write_session(
        home,
        PROJECT,
        &format!("{OLDER}.jsonl"),
        said.as_bytes(),
        100,
    );
}

fn words_of(response: &Response) -> &str {
    match response {
        Response::Error { message, .. } => message,
        other => panic!("no refusal: {other:?}"),
    }
}

// Fails if `State::agent_sessions` in `src/core/past_sessions.rs` no longer
// refuses a client's stamp first (drop the `if stamp.is_client()`), or
// refuses it after it has asked the host.
#[tokio::test]
async fn a_client_is_told_nothing_of_earlier_sessions_and_no_host_is_asked() {
    let home = tempfile::tempdir().unwrap();
    sessions(home.path());
    let host = Scripted::at(home.path());
    let core = core_on(&host);
    // The same words whatever is asked for and whatever is there.
    let empty_home = tempfile::tempdir().unwrap();
    let empty_host = Scripted::at(empty_home.path());
    let empty = core_on(&empty_host);

    let mut answers = Vec::new();
    for (core, profile) in [
        (&core, None),
        (&core, Some(UNKNOWN_PROFILE.to_owned())),
        (&empty, None),
    ] {
        let answer = core
            .send_for_client(Request::AgentSessions { profile })
            .await;
        assert_eq!(code_of(&answer), Some(ErrorCode::Invalid), "{answer:?}");
        answers.push(answer);
    }

    assert!(answers.iter().all(|answer| *answer == answers[0]));
    let words = words_of(&answers[0]);
    for told in [PROJECT, ID, OLDER, "proj", "secret", "2"] {
        assert!(!words.contains(told), "{words}");
    }
    // Neither host was asked for anything.
    assert_eq!(host.asked(), 0);
    assert_eq!(empty_host.asked(), 0);
    // The user's own list is whole.
    let (_, _, own, _) = sessions_of(&core, None).await;
    assert_eq!(own.len(), 2);
    assert!(host.asked() > 0);
    core.stop().await;
    empty.stop().await;
}

// Fails if `State::type_resume` no longer refuses a client's stamp before
// everything else, whatever it names: a pane that is there or not, a
// session that is there or not, with the line that was shown or without.
#[tokio::test]
async fn nothing_is_typed_for_a_client_and_no_host_is_asked() {
    let home = tempfile::tempdir().unwrap();
    sessions(home.path());
    let host = Scripted::at(home.path());
    let core = core_on(&host);
    let pane = open_pane_with(&core, "cat").await;
    let line = line_of(ID);

    let asked = [
        resuming(pane, PROJECT, ID, Some(&line)),
        resuming(pane, PROJECT, ID, None),
        resuming(
            pane,
            PROJECT,
            "99999999-2222-4333-8444-555555555555",
            Some(&line),
        ),
        resuming(pane, "../../etc", "x;reboot", None),
        resuming(PaneId(9999), PROJECT, ID, Some(&line)),
    ];
    let mut answers = Vec::new();
    for request in asked {
        let answer = core.send_for_client(request).await;
        assert_eq!(code_of(&answer), Some(ErrorCode::Invalid), "{answer:?}");
        answers.push(answer);
    }

    // One answer for all: a client cannot tell a pane or a session that
    // is there from one that is not.
    assert!(answers.iter().all(|answer| *answer == answers[0]));
    assert_eq!(host.asked(), 0);
    assert_eq!(screen_of(&core, pane).await.trim_end(), "");
    // The user's own request with the same names types and sends.
    let own = core.request(resuming(pane, PROJECT, ID, Some(&line))).await;
    assert_eq!(own, Response::Done);
    core.stop().await;
}

// Fails if `State::isolated_pane_records` answers a client (drop the
// `if stamp.is_client()`), or takes records that cannot be read for "no
// pane ever ran isolated" (`usable: true` with an empty list).
#[tokio::test]
async fn the_records_of_isolated_panes_are_the_users_and_say_when_they_cannot_be_read() {
    let home = tempfile::tempdir().unwrap();
    let host = Scripted::at(home.path());
    let core = core_on(&host);

    let for_client = core.send_for_client(Request::IsolatedPaneRecords {}).await;
    let list_for_client = core
        .send_for_client(Request::AgentSessions { profile: None })
        .await;

    // The same refusal as for the list.
    assert_eq!(
        code_of(&for_client),
        Some(ErrorCode::Invalid),
        "{for_client:?}"
    );
    assert_eq!(for_client, list_for_client);
    // The user: this core has no place for its data, so nothing was kept,
    // and the answer says that the records cannot be read.
    let own = core.request(Request::IsolatedPaneRecords {}).await;
    assert_eq!(
        own,
        Response::IsolatedPaneRecords {
            records: Vec::new(),
            more: false,
            usable: false,
            known_since_ms: None,
            unsealed: false,
        }
    );
    core.stop().await;
}
