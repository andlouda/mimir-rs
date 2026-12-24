//! The line that resumes a session is bound to the line that was shown
//! (`docs/SPEC.md`, "Seite Sitzungen", "Den Befehl tippt und schickt der
//! Kern"; finding R3-M1 of the review of 25 December 2026): the asker names
//! the line it showed, the core builds its own from the session file as it
//! is at that moment, and sends it only if the two are the same.
//!
//! Above each test stands the line of the program to revert to see it
//! fail. The host and the helpers are those of `tests/past_sessions.rs`.
//! No test here waits for a clock.

#![allow(dead_code, unused_imports)]

include!("support/past_sessions.rs");

fn a_session_in(home: &Path, directory: &str) {
    write_session(
        home,
        PROJECT,
        &format!("{ID}.jsonl"),
        typed(directory, "hello").as_bytes(),
        100,
    );
}

/// The line the page shows for the one session of this machine.
async fn line_on_the_page(core: &Core) -> String {
    let (_, _, sessions, _) = sessions_of(core, None).await;
    assert_eq!(sessions.len(), 1, "{sessions:?}");
    let line = sessions[0].resume_line.as_ref().expect("a line to show");
    line.as_str().to_owned()
}

// Fails if `State::type_resume` in `src/core/past_sessions.rs` no longer
// compares the line it built with the one that was shown (take the check
// with `LINE_DIFFERS` out): the yes to one line would run another.
#[tokio::test]
async fn a_session_file_that_changed_since_its_line_was_shown_starts_nothing() {
    let home = tempfile::tempdir().unwrap();
    a_session_in(home.path(), "/home/u/proj");
    let host = Scripted::at(home.path());
    let core = core_on(&host);
    let pane = open_pane_with(&core, "cat").await;
    let shown = line_on_the_page(&core).await;
    assert_eq!(shown, line_of(ID));

    // Between the look and the yes the file names another directory, one
    // that Claude Code keeps under the same project name: by the rules for
    // a directory alone it would be taken.
    a_session_in(home.path(), "/home/u.proj");
    let answer = core.request(resuming(pane, PROJECT, ID, Some(&shown))).await;

    assert_eq!(code_of(&answer), Some(ErrorCode::Invalid), "{answer:?}");
    // The words are fixed: neither line, no directory, no id.
    let said = format!("{answer:?}");
    assert!(!said.contains("/home/u") && !said.contains(ID), "{said}");
    // Nothing was sent, and the pane is as fresh as it was: the line that
    // is shown now can still be sent into it.
    assert_eq!(screen_of(&core, pane).await.trim_end(), "");
    let now = line_on_the_page(&core).await;
    assert_eq!(now, format!("cd '/home/u.proj' && claude --resume {ID}"));
    let again = core.request(resuming(pane, PROJECT, ID, Some(&now))).await;
    assert_eq!(again, Response::Done);
    screen_shows(&core, pane, &now).await;
    core.stop().await;
}

// Fails if the line the page shows and the line that is sent are built in
// two places (`past_sessions::line_for` is the one), or if the comparison
// is not byte for byte.
#[tokio::test]
async fn the_line_that_was_shown_is_the_line_that_is_sent() {
    let home = tempfile::tempdir().unwrap();
    a_session_in(home.path(), "/home/u/proj");
    let host = Scripted::at(home.path());
    let core = core_on(&host);
    let pane = open_pane_with(&core, "cat").await;
    let shown = line_on_the_page(&core).await;

    // Nearly the line: a blank more, another case, a switch behind it.
    for near in [
        format!("{shown} "),
        format!(" {shown}"),
        shown.replace("claude", "Claude"),
        format!("{shown} --dangerously-skip-permissions"),
        String::new(),
    ] {
        let answer = core.request(resuming(pane, PROJECT, ID, Some(&near))).await;
        assert_eq!(code_of(&answer), Some(ErrorCode::Invalid), "{near:?}: {answer:?}");
    }
    assert_eq!(screen_of(&core, pane).await.trim_end(), "");

    let answer = core.request(resuming(pane, PROJECT, ID, Some(&shown))).await;
    assert_eq!(answer, Response::Done);
    // Once as the terminal shows what was typed, once from the program
    // that got the line when Enter came.
    let screen = screen_shows(&core, pane, &format!("{shown}\n{shown}")).await;
    assert_eq!(screen.matches("claude --resume").count(), 2, "{screen}");
    core.stop().await;
}

// Fails if `State::type_resume` takes a client's request that names no
// line (drop the check with `NO_LINE_SHOWN`): its user's yes would be a
// yes to nothing.
#[tokio::test]
async fn a_client_that_names_no_line_gets_nothing_typed() {
    let home = tempfile::tempdir().unwrap();
    a_session_in(home.path(), "/home/u/proj");
    let host = Scripted::at(home.path());
    let core = core_on(&host);
    let pane = open_pane_with(&core, "cat").await;
    // The reading of the session file would say that it began: it never
    // does, the request is refused before any host is asked.
    let (mut reading, go_on) = host.hold_next_read();

    let answer = core
        .send_for_client(resuming(pane, PROJECT, ID, None))
        .await;

    assert_eq!(code_of(&answer), Some(ErrorCode::Invalid), "{answer:?}");
    assert!(reading.try_recv().is_err());
    assert_eq!(screen_of(&core, pane).await.trim_end(), "");
    // The user's own request may leave the line out: the window asked
    // them about a row that showed none.
    drop((reading, go_on));
    let own = type_resume(&core, pane, PROJECT, ID).await;
    assert_eq!(own, Response::Done);
    core.stop().await;
}
