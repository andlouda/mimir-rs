//! The line that resumes a session is sent with Enter, so it goes only
//! into a pane that has taken no text yet (`docs/SPEC.md`, "Seite
//! Sitzungen", "Nur in ein Pane, in das noch nichts getippt wurde").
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

// Fails if `State::handle` in `src/core.rs` no longer asks
// `typed_into.takes` first, or if `TypedInto::takes` in
// `src/core/typed_into.rs` lets the line through after text of the user:
// what the user typed and the line would run as one command.
#[tokio::test]
async fn the_line_is_not_sent_after_something_the_user_typed() {
    let home = tempfile::tempdir().unwrap();
    a_session(home.path());
    let host = Scripted::at(home.path());
    let core = core_on(&host);
    let pane = open_pane_with(&core, "cat").await;
    // Half a line, as the user left it.
    let typed_first = Request::Input {
        pane,
        bytes: b"rm -rf ".to_vec(),
    };
    assert_eq!(core.request(typed_first).await, Response::Done);
    screen_shows(&core, pane, "rm -rf").await;

    let answer = type_resume(&core, pane, PROJECT, ID).await;

    assert_eq!(code_of(&answer), Some(ErrorCode::Invalid), "{answer:?}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    let screen = screen_of(&core, pane).await;
    assert!(!screen.contains("claude"), "{screen}");
    // Nothing was sent: the half line stands as it stood, once.
    assert_eq!(screen.trim_end(), "rm -rf");
    core.stop().await;
}

// Fails if `State::type_resume` in `src/core/past_sessions.rs` sends its
// line with `Stamp::now(InputSource::OnBehalf)` in the place of
// `Stamp::first_line(first)`: text that reached the core while the host
// was asked would stand before the line.
#[tokio::test]
async fn text_that_comes_while_the_host_is_asked_keeps_the_line_out() {
    let home = tempfile::tempdir().unwrap();
    a_session(home.path());
    let host = Scripted::at(home.path());
    let core = core_on(&host);
    let pane = open_pane_with(&core, "cat").await;
    // No clock: the reading of the session file says when it has begun
    // and goes on at the test's word.
    let (reading, go_on) = host.hold_next_read();

    let asked = core.send(resuming(pane, PROJECT, ID, Some(&line_of(ID))));
    // The request waits for the host; the user starts to type.
    timeout(PATIENCE, reading)
        .await
        .expect("the host is asked")
        .unwrap();
    let typed_meanwhile = Request::Input {
        pane,
        bytes: b"rm -rf ".to_vec(),
    };
    assert_eq!(core.request(typed_meanwhile).await, Response::Done);
    go_on.send(()).unwrap();
    let answer = timeout(PATIENCE, asked).await.expect("an answer");

    assert_eq!(code_of(&answer), Some(ErrorCode::Invalid), "{answer:?}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(screen_of(&core, pane).await.trim_end(), "rm -rf");
    core.stop().await;
}

// Fails if `TypedInto::takes` no longer notes the core's own line as text
// of its pane: the same session, or another, would be started a second
// time on top of the first.
#[tokio::test]
async fn a_line_is_never_sent_into_the_same_pane_twice() {
    let home = tempfile::tempdir().unwrap();
    a_session(home.path());
    let host = Scripted::at(home.path());
    let core = core_on(&host);
    let pane = open_pane_with(&core, "cat").await;

    assert_eq!(type_resume(&core, pane, PROJECT, ID).await, Response::Done);
    let again = type_resume(&core, pane, PROJECT, ID).await;

    assert_eq!(code_of(&again), Some(ErrorCode::Invalid), "{again:?}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    let screen = screen_of(&core, pane).await;
    // Typed once and written back once by the program.
    assert_eq!(screen.matches("claude --resume").count(), 2, "{screen}");
    core.stop().await;
}
