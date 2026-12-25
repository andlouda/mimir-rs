//! Pasting into a session.

use super::*;

/// A script that says `ready`, then takes exactly `count` bytes as they
/// come, puts them into `file` and says `taken`. With `marks` it asks for
/// pasted text to be marked first.
fn taker(file: &std::path::Path, count: usize, marks: bool) -> String {
    let ask = if marks { r"printf '\033[?2004h'; " } else { "" };
    format!(
        "{ask}stty raw -echo; printf ready; dd bs=1 count={count} of='{}' 2>/dev/null; \
         printf taken; sleep 600",
        file.display()
    )
}

async fn paste(core: &Core, pane: PaneId, text: &str, confirmed: bool) -> Response {
    core.request(Request::Paste {
        pane,
        text: text.into(),
        confirmed,
    })
    .await
}

#[tokio::test]
async fn a_paste_into_a_session_has_the_marks_the_program_asked_for() {
    let Some(server) = Server::start() else {
        return;
    };
    let file = server.directory.path().join("taken");
    let expected = b"\x1b[200~one\rtwo\x1b[201~";
    let (core, events) = server.core();
    drain(events);
    let pane = open(&core, "pane-1", &taker(&file, expected.len(), true)).await;
    screen_shows(&core, pane, "ready").await;

    // The program was seen asking for the marks: no question.
    assert_eq!(paste(&core, pane, "one\ntwo", false).await, Response::Done);

    screen_shows(&core, pane, "taken").await;
    assert_eq!(std::fs::read(&file).unwrap(), expected);
}

#[tokio::test]
async fn after_coming_back_to_a_session_a_paste_of_lines_asks_first_and_still_has_the_marks() {
    let Some(server) = Server::start() else {
        return;
    };
    let file = server.directory.path().join("taken");
    let expected = b"\x1b[200~one\rtwo\x1b[201~";
    let (core, events) = server.core();
    drain(events);
    let pane = open(&core, "pane-1", &taker(&file, expected.len(), true)).await;
    screen_shows(&core, pane, "ready").await;
    timeout(PATIENCE, core.stop()).await.expect("stops in time");

    let (core, events) = server.core();
    drain(events);
    let pane = open(&core, "pane-1", "true").await;
    screen_shows(&core, pane, "ready").await;

    // This core never saw the program ask for the marks, and tmux does not
    // say. So it asks before it pastes lines.
    assert_eq!(
        paste(&core, pane, "one\ntwo", false).await,
        Response::PasteNeedsConfirmation
    );
    assert!(!file.exists() || std::fs::read(&file).unwrap().is_empty());

    // tmux knows what the program asked for, and marks the text.
    assert_eq!(paste(&core, pane, "one\ntwo", true).await, Response::Done);
    screen_shows(&core, pane, "taken").await;
    assert_eq!(std::fs::read(&file).unwrap(), expected);
}

#[tokio::test]
async fn a_paste_into_a_session_whose_program_wants_no_marks_has_none() {
    let Some(server) = Server::start() else {
        return;
    };
    let file = server.directory.path().join("taken");
    let expected = b"one\rtwo\tthree";
    let (core, events) = server.core();
    drain(events);
    let pane = open(&core, "pane-1", &taker(&file, expected.len(), false)).await;
    screen_shows(&core, pane, "ready").await;

    assert_eq!(
        paste(&core, pane, "one\ntwo\tthree", false).await,
        Response::PasteNeedsConfirmation
    );
    // Control characters never reach the program, with or without tmux.
    assert_eq!(
        paste(&core, pane, "one\r\ntwo\x1b\tthree\x03", true).await,
        Response::Done
    );

    screen_shows(&core, pane, "taken").await;
    assert_eq!(std::fs::read(&file).unwrap(), expected);
}

#[tokio::test]
async fn a_paste_of_nothing_into_a_session_is_done_at_once() {
    let Some(server) = Server::start() else {
        return;
    };
    let (core, events) = server.core();
    drain(events);
    let pane = open(&core, "pane-1", "printf ready; sleep 600").await;
    screen_shows(&core, pane, "ready").await;

    assert_eq!(paste(&core, pane, "", false).await, Response::Done);
    assert_eq!(paste(&core, pane, "\x1b\x07", false).await, Response::Done);
}
