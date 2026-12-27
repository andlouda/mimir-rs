//! The core itself holds "resumes isolated" (finding R5-M2 of the review
//! of the earlier sessions): the line that starts a session which resumes
//! isolated goes only into a pane the core was told is isolated, whoever
//! asks for it. While the records of the isolated panes cannot be read
//! that is every session (`docs/SPEC.md`, "Fortsetzen, isoliert").
//!
//! Above each test stands the line of the program to revert to see it
//! fail. The host and the helpers are those of `tests/past_sessions.rs`.

#![allow(dead_code, unused_imports)]

include!("support/past_sessions.rs");

fn a_session(home: &Path) {
    write_session(
        home,
        PROJECT,
        &format!("{ID}.jsonl"),
        typed("/home/u/proj", "hello").as_bytes(),
        100,
    );
}

// Fails if `State::type_resume` in `src/core/past_sessions.rs` no longer
// refuses where the rule says "isolated" and the pane is not isolated
// (drop `isolated && !typed_into.is_isolated(pane)`) AND the stamp of the
// line says `must_be_isolated: false`: a window with a mistake in it, or
// the test interface, would start the session in a pane clients read.
#[tokio::test]
async fn a_session_that_resumes_isolated_is_not_started_in_a_pane_that_is_not() {
    let home = tempfile::tempdir().unwrap();
    a_session(home.path());
    let host = Scripted::at(home.path());
    let core = core_on(&host);
    // Nobody told the core that this pane is isolated.
    let pane = open_plain_pane_with(&core, "cat").await;

    let answer = core
        .request(resuming(pane, PROJECT, ID, Some(&line_of(ID))))
        .await;

    assert_eq!(code_of(&answer), Some(ErrorCode::Invalid), "{answer:?}");
    // Fixed words: nothing of the session in them.
    let Response::Error { message, .. } = &answer else {
        panic!("{answer:?}");
    };
    assert!(
        !message.contains(ID) && !message.contains("/home/u/proj"),
        "{message}"
    );
    // Nothing was typed. (The screen is asked after the answer; nothing is
    // on its way that could still arrive.)
    assert_eq!(screen_of(&core, pane).await.trim(), "");
    // Leaving the line out does not get around it either.
    let unshown = type_resume(&core, pane, PROJECT, ID).await;
    assert_eq!(code_of(&unshown), Some(ErrorCode::Invalid), "{unshown:?}");
    assert_eq!(screen_of(&core, pane).await.trim(), "");
    core.stop().await;
}

// Fails if the core does not note what `Request::SealRecord` tells it
// (`Kind::Isolation(pane, true)` in `src/core/typed_into.rs`), or refuses
// the line although the pane is isolated: the user's own resume would
// never start anything.
#[tokio::test]
async fn told_that_the_pane_is_isolated_the_core_sends_the_line() {
    let home = tempfile::tempdir().unwrap();
    a_session(home.path());
    let host = Scripted::at(home.path());
    let core = core_on(&host);
    let pane = open_plain_pane_with(&core, "cat").await;
    isolate(&core, pane, true).await;

    let answer = core
        .request(resuming(pane, PROJECT, ID, Some(&line_of(ID))))
        .await;

    assert_eq!(answer, Response::Done);
    screen_shows(&core, pane, &line_of(ID)).await;
    core.stop().await;
}

// Fails if `State::type_resume` looks at the isolation only when the
// request comes in (move the look in front of the reads and drop the one
// behind them and `must_be_isolated`): an isolation the user lifts while
// the host is asked has been lifted, and the session is not started in the
// pane that clients read by then.
#[tokio::test]
async fn an_isolation_lifted_while_the_host_is_asked_keeps_the_line_out() {
    let home = tempfile::tempdir().unwrap();
    a_session(home.path());
    let host = Scripted::at(home.path());
    let core = core_on(&host);
    let pane = open_pane_with(&core, "cat").await;
    // No clock: the reading of the session file says when it has begun
    // and goes on at the test's word.
    let (reading, go_on) = host.hold_next_read();

    let asked = core.send(resuming(pane, PROJECT, ID, Some(&line_of(ID))));
    timeout(PATIENCE, reading)
        .await
        .expect("the host is asked")
        .unwrap();
    isolate(&core, pane, false).await;
    go_on.send(()).unwrap();
    let answer = timeout(PATIENCE, asked).await.expect("an answer");

    assert_eq!(code_of(&answer), Some(ErrorCode::Invalid), "{answer:?}");
    assert_eq!(screen_of(&core, pane).await.trim(), "");
    core.stop().await;
}

// Fails if the list and the line are judged by two rules
// (`State::type_resume` no longer asks `isolation_read::resume_isolated`,
// or `listed` does not): every row of the user's list says what the core
// will hold the line to.
#[tokio::test]
async fn every_row_says_isolated_while_the_records_cannot_be_read_and_the_line_is_held_to_it() {
    let home = tempfile::tempdir().unwrap();
    a_session(home.path());
    let host = Scripted::at(home.path());
    let core = core_on(&host);

    let (_, _, sessions, _) = sessions_of(&core, None).await;
    assert_eq!(sessions.len(), 1);
    assert!(sessions[0].resume_isolated);

    let pane = open_plain_pane_with(&core, "cat").await;
    let refused = type_resume(&core, pane, PROJECT, ID).await;
    assert_eq!(code_of(&refused), Some(ErrorCode::Invalid), "{refused:?}");
    core.stop().await;
}
