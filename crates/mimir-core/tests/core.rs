//! The core as its clients see it: requests, responses and events. The
//! programs in the panes are real ones.

use std::time::Duration;

use mimir_core::command::KEY_HIDDEN;
use mimir_core::{Core, CoreOptions};
use mimir_proto::{ErrorCode, Event, Exit, PaneId, ReadScope, Request, Response};
use tokio::sync::mpsc::Receiver;
use tokio::time::timeout;

const PATIENCE: Duration = Duration::from_secs(20);

fn start() -> (Core, Receiver<Event>) {
    Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        ..CoreOptions::default()
    })
}

async fn open(core: &Core, script: &str) -> PaneId {
    let request = Request::OpenPane {
        command: Some(vec!["/bin/sh".into(), "-c".into(), script.into()]),
        directory: None,
        session: None,
        columns: 80,
        rows: 24,
    };
    match core.request(request).await {
        Response::PaneOpened { pane } => pane,
        other => panic!("the pane did not open: {other:?}"),
    }
}

async fn next(events: &mut Receiver<Event>) -> Event {
    timeout(PATIENCE, events.recv())
        .await
        .expect("an event in time")
        .expect("the core is still running")
}

/// Collects the output of `pane` until it contains `needle`.
async fn output_until(events: &mut Receiver<Event>, pane: PaneId, needle: &str) -> String {
    let mut output = Vec::new();
    loop {
        let text = String::from_utf8_lossy(&output).into_owned();
        if text.contains(needle) {
            return text;
        }
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(Event::Output { pane: from, bytes })) if from == pane => {
                output.extend_from_slice(&bytes)
            }
            Ok(Some(Event::PaneExited { .. })) | Ok(None) | Err(_) => {
                panic!("waiting for {needle:?}, output so far: {text:?}")
            }
            Ok(Some(_)) => {}
        }
    }
}

/// Collects the output of `pane` until its program ends.
async fn output_until_exit(events: &mut Receiver<Event>, pane: PaneId) -> (String, Exit) {
    let mut output = Vec::new();
    loop {
        match next(events).await {
            Event::Output { pane: from, bytes } if from == pane => output.extend_from_slice(&bytes),
            Event::PaneExited { pane: from, exit } if from == pane => {
                return (String::from_utf8_lossy(&output).into_owned(), exit)
            }
            _ => {}
        }
    }
}

async fn read(core: &Core, pane: PaneId, scope: ReadScope) -> String {
    piece(core, pane, scope, None, None).await.0
}

/// Reads a piece of a pane: its text, whether it is complete, its marker.
async fn piece(
    core: &Core,
    pane: PaneId,
    scope: ReadScope,
    lines: Option<u32>,
    since: Option<u64>,
) -> (String, bool, Option<u64>) {
    let request = Request::ReadPane {
        pane,
        scope,
        lines,
        since,
    };
    match core.request(request).await {
        Response::PaneContent {
            text,
            complete,
            marker,
            ..
        } => (text, complete, marker),
        other => panic!("no content: {other:?}"),
    }
}

/// Presses Enter in a pane.
async fn enter(core: &Core, pane: PaneId) {
    let response = core
        .request(Request::Input {
            pane,
            bytes: b"\n".to_vec(),
        })
        .await;
    assert_eq!(response, Response::Done);
}

fn is_error(response: &Response, expected: ErrorCode) -> bool {
    matches!(response, Response::Error { code, .. } if *code == expected)
}

#[tokio::test]
async fn a_pane_reports_that_it_opened_then_its_output_then_its_exit() {
    let (core, mut events) = start();

    let pane = open(&core, "printf hello").await;

    assert_eq!(
        next(&mut events).await,
        Event::PaneOpened {
            pane,
            columns: 80,
            rows: 24
        }
    );
    let (output, exit) = output_until_exit(&mut events, pane).await;
    assert_eq!(output, "hello");
    assert_eq!(exit, Exit::Code(0));
}

#[tokio::test]
async fn panes_get_different_ids() {
    let (core, _events) = start();

    let first = open(&core, "sleep 60").await;
    let second = open(&core, "sleep 60").await;

    assert_ne!(first, second);
}

#[tokio::test]
async fn the_content_of_a_pane_can_be_read() {
    let (core, mut events) = start();
    let pane = open(&core, "seq 1 30; printf 'last line'; read x").await;
    output_until(&mut events, pane, "last line").await;

    let screen = read(&core, pane, ReadScope::Screen).await;
    let all = read(&core, pane, ReadScope::All).await;

    let expected_screen: Vec<String> = (8..=30).map(|n| n.to_string()).collect();
    assert_eq!(screen, format!("{}\nlast line", expected_screen.join("\n")));
    let expected_all: Vec<String> = (1..=30).map(|n| n.to_string()).collect();
    assert_eq!(all, format!("{}\nlast line", expected_all.join("\n")));
}

#[tokio::test]
async fn the_last_lines_of_a_pane_are_read_and_said_to_be_cut() {
    let (core, mut events) = start();
    let pane = open(&core, "seq 1 30; printf 'last line'; read x").await;
    output_until(&mut events, pane, "last line").await;

    let (text, complete, marker) = piece(&core, pane, ReadScope::All, Some(3), None).await;
    assert_eq!(text, "29\n30\nlast line");
    assert!(!complete);
    assert!(marker.is_some());
    let (text, complete, _) = piece(&core, pane, ReadScope::Screen, Some(2), None).await;
    assert_eq!(text, "30\nlast line");
    assert!(!complete);

    // More lines than there are: all of it, complete.
    let all = read(&core, pane, ReadScope::All).await;
    let (text, complete, _) = piece(&core, pane, ReadScope::All, Some(2000), None).await;
    assert_eq!(text, all);
    assert!(complete);
}

#[tokio::test]
async fn a_marker_gives_what_scrolled_in_after_it_and_the_screen_again() {
    let (core, mut events) = start();
    let script = "seq 1 30; echo mark; read x; seq 100 140; printf end; read y";
    let pane = open(&core, script).await;
    output_until(&mut events, pane, "mark\r\n").await;
    let (screen, _, _) = piece(&core, pane, ReadScope::Screen, None, None).await;
    let (_, _, marker) = piece(&core, pane, ReadScope::All, None, None).await;
    assert!(marker.is_some());

    enter(&core, pane).await;
    output_until(&mut events, pane, "end").await;
    let (text, complete, next) = piece(&core, pane, ReadScope::All, None, marker).await;

    // From the screen of the first read on, which a program could have
    // redrawn; nothing of what was above it.
    assert!(text.starts_with(&format!("{screen}\n")), "{text}");
    assert!(!screen.lines().any(|line| line == "1"), "{screen}");
    assert!(text.lines().any(|line| line == "100"), "{text}");
    assert!(text.ends_with("140\nend"), "{text}");
    assert!(complete);
    assert_ne!(next, marker);
    // Nothing new since then: the screen again.
    let (again, complete, _) = piece(&core, pane, ReadScope::All, None, next).await;
    let (screen, _, _) = piece(&core, pane, ReadScope::Screen, None, None).await;
    assert_eq!(again, screen);
    assert!(complete);
}

#[tokio::test]
async fn rows_that_left_the_scrollback_after_the_marker_make_the_read_incomplete() {
    let (core, mut events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        scrollback: 10,
        ..CoreOptions::default()
    });
    let pane = open(&core, "echo first; read x; seq 1 100; printf end; read y").await;
    output_until(&mut events, pane, "first\r\n").await;
    let (_, _, marker) = piece(&core, pane, ReadScope::All, None, None).await;

    enter(&core, pane).await;
    output_until(&mut events, pane, "end").await;
    let (text, complete, _) = piece(&core, pane, ReadScope::All, None, marker).await;

    assert!(!complete);
    assert!(!text.contains("first"), "{text}");
    assert!(text.ends_with("100\nend"), "{text}");
}

#[tokio::test]
async fn a_marker_of_another_pane_or_from_the_future_yields_what_there_is() {
    let (core, mut events) = start();
    let small = open(&core, "printf 'in small'; read x").await;
    output_until(&mut events, small, "in small").await;
    let large = open(&core, "seq 1 60; printf 'in large'; read x").await;
    output_until(&mut events, large, "in large").await;
    let (_, _, of_large) = piece(&core, large, ReadScope::All, None, None).await;

    for foreign in [of_large, Some(u64::MAX), Some(1 << 40)] {
        let (text, complete, marker) = piece(&core, small, ReadScope::All, None, foreign).await;
        assert_eq!(text, "in small", "{foreign:?}");
        assert!(!complete, "{foreign:?}");
        assert!(marker.is_some());
    }
}

#[tokio::test]
async fn no_piece_of_a_pane_shows_a_line_of_a_private_key() {
    // A fake key: the body is obviously no key at all. The end line comes
    // only after Enter, so that first the screen lies wholly inside it.
    let script = "echo '$ cat key'; echo '-----BEGIN OPENSSH PRIVATE KEY-----'; \
                  seq 1 40 | sed 's/^/AAAAFAKEBODY/'; read x; \
                  echo '-----END OPENSSH PRIVATE KEY-----'; echo after-key; read y";
    let (core, mut events) = start();
    let pane = open(&core, script).await;
    output_until(&mut events, pane, "AAAAFAKEBODY40\r\n").await;

    let unseen = |text: &str| !text.contains("FAKEBODY") && !text.contains("PRIVATE KEY");
    // The screen shows neither the beginning nor the end of the key.
    let (screen, _, inside) = piece(&core, pane, ReadScope::Screen, None, None).await;
    assert!(unseen(&screen), "{screen}");
    assert_eq!(screen, KEY_HIDDEN);
    for lines in 1..=45 {
        for scope in [ReadScope::All, ReadScope::Screen] {
            let (text, _, _) = piece(&core, pane, scope, Some(lines), None).await;
            assert!(unseen(&text), "{scope:?} {lines}: {text}");
        }
    }

    enter(&core, pane).await;
    output_until(&mut events, pane, "after-key").await;
    // From inside the key to after it.
    let (text, complete, _) = piece(&core, pane, ReadScope::All, None, inside).await;
    assert!(unseen(&text), "{text}");
    assert_eq!(text, format!("{KEY_HIDDEN}\nafter-key"));
    assert!(complete);
    for lines in 1..=48 {
        for since in [None, inside] {
            let (text, _, _) = piece(&core, pane, ReadScope::All, Some(lines), since).await;
            assert!(unseen(&text), "{lines} {since:?}: {text}");
        }
    }
    assert_eq!(
        read(&core, pane, ReadScope::All).await,
        format!("$ cat key\n{KEY_HIDDEN}\nafter-key")
    );
}

#[tokio::test]
async fn the_content_stays_readable_after_the_program_ended() {
    let (core, mut events) = start();
    let pane = open(&core, "printf 'left behind'").await;
    output_until_exit(&mut events, pane).await;

    assert_eq!(read(&core, pane, ReadScope::Screen).await, "left behind");
}

#[tokio::test]
async fn input_reaches_the_program() {
    let (core, mut events) = start();
    let script = r#"stty -echo; printf ready; read line; printf 'got:%s.' "$line""#;
    let pane = open(&core, script).await;
    output_until(&mut events, pane, "ready").await;

    let response = core
        .request(Request::Input {
            pane,
            bytes: b"abc\n".to_vec(),
        })
        .await;

    assert_eq!(response, Response::Done);
    output_until(&mut events, pane, "got:abc.").await;
}

#[tokio::test]
async fn requests_sent_without_waiting_keep_their_order() {
    let (core, mut events) = start();
    let script = r#"stty -echo; printf ready; read line; printf 'got:%s.' "$line""#;
    let pane = open(&core, script).await;
    output_until(&mut events, pane, "ready").await;

    // A client that cannot wait, like a user interface, sends and goes on.
    let mut responses = Vec::new();
    for byte in b"abcdefghijklmnopqrstuvwxyz\n" {
        responses.push(core.send(Request::Input {
            pane,
            bytes: vec![*byte],
        }));
    }

    output_until(&mut events, pane, "got:abcdefghijklmnopqrstuvwxyz.").await;
    for response in responses {
        assert_eq!(response.await, Response::Done);
    }
}

#[tokio::test]
async fn a_request_sent_after_the_core_stopped_is_answered_with_an_error() {
    let (core, _events) = start();
    let other = core.clone();
    core.stop().await;

    let response = other.send(Request::ClosePane { pane: PaneId(1) }).await;

    assert!(is_error(&response, ErrorCode::Stopped), "{response:?}");
}

#[tokio::test]
async fn a_query_of_the_program_is_answered() {
    let (core, mut events) = start();
    // Asks for the cursor position and prints the six bytes of the answer.
    let script = r"stty -echo raw; printf 'ab\033[6n'; head -c 6 | od -An -c";
    let pane = open(&core, script).await;

    let (output, _) = output_until_exit(&mut events, pane).await;

    let answer: String = output.split_whitespace().collect();
    assert!(answer.ends_with("033[1;3R"), "output: {output:?}");
}

#[tokio::test]
async fn pasted_text_goes_in_brackets_when_the_program_asked_for_them() {
    let (core, mut events) = start();
    let script = r"stty -echo raw; printf '\033[?2004hready'; head -c 20 | od -An -c";
    let pane = open(&core, script).await;
    output_until(&mut events, pane, "ready").await;

    let response = core
        .request(Request::Paste {
            pane,
            text: "one\ntwo\n".into(),
            confirmed: false,
        })
        .await;

    assert_eq!(response, Response::Done);
    let (output, _) = output_until_exit(&mut events, pane).await;
    let received: String = output.split_whitespace().collect();
    assert_eq!(received, r"033[200~one\rtwo\r033[201~");
}

/// Text a client writes where the gate let it through because the program
/// takes pasted text (owner's decision D5): between the marks, or not at
/// all. A program that has not asked for the marks gets nothing, never the
/// text as keys.
#[tokio::test]
async fn text_that_may_only_be_pasted_goes_in_brackets_or_not_at_all() {
    let (core, mut events) = start();
    let script = r"stty -echo raw; printf '\033[?2004hready'; head -c 15 | od -An -c";
    let pane = open(&core, script).await;
    output_until(&mut events, pane, "ready").await;
    let response = core
        .request(Request::PasteAsText {
            pane,
            text: "yes".into(),
        })
        .await;
    assert_eq!(response, Response::Done);
    let (output, _) = output_until_exit(&mut events, pane).await;
    let received: String = output.split_whitespace().collect();
    assert_eq!(received, r"033[200~yes033[201~");

    // Without the marks asked for: refused, and nothing reaches the
    // program but what is typed after.
    let script = "stty -echo raw; printf ready; head -c 3 | od -An -c";
    let pane = open(&core, script).await;
    output_until(&mut events, pane, "ready").await;
    let refused = core
        .request(Request::PasteAsText {
            pane,
            text: "1".into(),
        })
        .await;
    assert!(is_error(&refused, ErrorCode::Invalid), "{refused:?}");
    let typed = core
        .request(Request::Input {
            pane,
            bytes: b"xyz".to_vec(),
        })
        .await;
    assert_eq!(typed, Response::Done);
    let (output, _) = output_until_exit(&mut events, pane).await;
    let received: String = output.split_whitespace().collect();
    assert_eq!(received, "xyz", "only the typed text arrived");
}

/// Finding N8 of the fourth review: a program on the alternate screen
/// (an editor, a full-screen dialog) that asked for the marks gets no text
/// that may only be pasted either. The gate lets none through there; the
/// core refuses as well where the program switched since the gate looked.
/// Before, the text went in between the marks.
#[tokio::test]
async fn text_that_may_only_be_pasted_is_refused_on_the_alternate_screen() {
    let (core, mut events) = start();
    let script = r"stty -echo raw; printf '\033[?1049h\033[?2004hready'; head -c 3 | od -An -c";
    let pane = open(&core, script).await;
    output_until(&mut events, pane, "ready").await;
    let refused = core
        .request(Request::PasteAsText {
            pane,
            text: "1".into(),
        })
        .await;
    assert!(is_error(&refused, ErrorCode::Invalid), "{refused:?}");
    let typed = core
        .request(Request::Input {
            pane,
            bytes: b"xyz".to_vec(),
        })
        .await;
    assert_eq!(typed, Response::Done);
    let (output, _) = output_until_exit(&mut events, pane).await;
    let received: String = output.split_whitespace().collect();
    assert_eq!(received, "xyz", "only the typed text arrived");
}

#[tokio::test]
async fn pasted_lines_wait_for_a_yes_when_the_program_has_no_brackets() {
    let (core, mut events) = start();
    let script = "stty -echo raw; printf ready; head -c 7 | od -An -c";
    let pane = open(&core, script).await;
    output_until(&mut events, pane, "ready").await;

    let held_back = core
        .request(Request::Paste {
            pane,
            text: "AAA\nBBB".into(),
            confirmed: false,
        })
        .await;
    let confirmed = core
        .request(Request::Paste {
            pane,
            text: "one\ntwo".into(),
            confirmed: true,
        })
        .await;

    assert_eq!(held_back, Response::PasteNeedsConfirmation);
    assert_eq!(confirmed, Response::Done);
    let (output, _) = output_until_exit(&mut events, pane).await;
    let received: String = output.split_whitespace().collect();
    assert_eq!(received, r"one\rtwo", "only the confirmed text arrived");
}

#[tokio::test]
async fn one_pasted_line_goes_directly_to_a_program_without_brackets() {
    let (core, mut events) = start();
    let script = "stty -echo raw; printf ready; head -c 3 | od -An -c";
    let pane = open(&core, script).await;
    output_until(&mut events, pane, "ready").await;

    let response = core
        .request(Request::Paste {
            pane,
            text: "abc".into(),
            confirmed: false,
        })
        .await;

    assert_eq!(response, Response::Done);
    output_until_exit(&mut events, pane).await;
}

#[tokio::test]
async fn a_resize_reaches_the_program_the_grid_and_the_clients() {
    let (core, mut events) = start();
    let script = "stty -echo; printf ready; read line; stty size; read line";
    let pane = open(&core, script).await;
    output_until(&mut events, pane, "ready").await;

    let response = core
        .request(Request::Resize {
            pane,
            columns: 100,
            rows: 30,
            cell_width: 9,
            cell_height: 18,
        })
        .await;
    assert_eq!(response, Response::Done);

    let mut resized = false;
    while !resized {
        resized = next(&mut events).await
            == Event::Resized {
                pane,
                columns: 100,
                rows: 30,
            };
    }
    core.request(Request::Input {
        pane,
        bytes: b"\n".to_vec(),
    })
    .await;
    output_until(&mut events, pane, "30 100").await;
    match core
        .request(Request::ReadPane {
            pane,
            scope: ReadScope::Screen,
            lines: None,
            since: None,
        })
        .await
    {
        Response::PaneContent { columns, rows, .. } => assert_eq!((columns, rows), (100, 30)),
        other => panic!("no content: {other:?}"),
    }
}

#[tokio::test]
async fn closing_a_pane_ends_its_program_and_forgets_the_pane() {
    let (core, mut events) = start();
    let pane = open(&core, "echo pid:$$.; exec sleep 600").await;
    let output = output_until(&mut events, pane, ".").await;
    let pid = output
        .trim()
        .trim_start_matches("pid:")
        .trim_end_matches('.')
        .to_owned();

    let response = core.request(Request::ClosePane { pane }).await;

    assert_eq!(response, Response::Done);
    loop {
        match next(&mut events).await {
            Event::PaneExited { pane: from, exit } if from == pane => {
                assert_eq!(exit, Exit::Signal(1))
            }
            Event::PaneClosed { pane: from } if from == pane => break,
            _ => {}
        }
    }
    assert!(!std::path::Path::new(&format!("/proc/{pid}")).exists());
    let again = core
        .request(Request::ReadPane {
            pane,
            scope: ReadScope::Screen,
            lines: None,
            since: None,
        })
        .await;
    assert!(is_error(&again, ErrorCode::UnknownPane), "{again:?}");
}

#[tokio::test]
async fn an_unknown_pane_is_an_error() {
    let (core, _events) = start();
    let pane = PaneId(4711);

    for request in [
        Request::ClosePane { pane },
        Request::Input {
            pane,
            bytes: vec![b'x'],
        },
        Request::Paste {
            pane,
            text: "x".into(),
            confirmed: false,
        },
        Request::Resize {
            pane,
            columns: 80,
            rows: 24,
            cell_width: 0,
            cell_height: 0,
        },
        Request::ReadPane {
            pane,
            scope: ReadScope::All,
            lines: None,
            since: None,
        },
    ] {
        let response = core.request(request.clone()).await;
        assert!(
            is_error(&response, ErrorCode::UnknownPane),
            "{request:?} got {response:?}"
        );
    }
}

#[tokio::test]
async fn input_for_an_ended_program_is_an_error() {
    let (core, mut events) = start();
    let pane = open(&core, "true").await;
    output_until_exit(&mut events, pane).await;

    let response = core
        .request(Request::Input {
            pane,
            bytes: vec![b'x'],
        })
        .await;

    assert!(is_error(&response, ErrorCode::Exited), "{response:?}");
}

/// Fails if a pane is told of before its program has started (`open_pane`
/// in `src/core.rs` starting the pane, which says `PaneOpened`, above the
/// spawn that can fail): the first event is then one of the pane that
/// never was.
///
/// That no event comes for it is not waited out with a clock (finding
/// TQ-4). A second pane is opened behind the failed one and read to its
/// end: the events of a core come in the order they were sent, so
/// everything the failed pane could have said by then stands before the
/// end of the second, and none of it may name another pane.
#[tokio::test]
async fn a_program_that_cannot_start_is_an_error_and_leaves_no_pane() {
    let (core, mut events) = start();

    let response = core
        .request(Request::OpenPane {
            command: Some(vec!["/nonexistent/mimir-test-program".into()]),
            directory: None,
            session: None,
            columns: 80,
            rows: 24,
        })
        .await;

    assert!(is_error(&response, ErrorCode::Spawn), "{response:?}");
    let second = open(&core, "echo behind-$((40 + 2))").await;
    let mut printed = Vec::new();
    loop {
        match next(&mut events).await {
            Event::PaneOpened { pane, .. } => {
                assert_eq!(pane, second, "a pane that never was is opened");
            }
            Event::Output { pane, bytes } => {
                assert_eq!(pane, second, "a pane that never was prints");
                printed.extend_from_slice(&bytes);
            }
            Event::PaneClosed { pane } => {
                assert_eq!(pane, second, "a pane that never was is closed");
            }
            Event::PaneExited { pane, .. } => {
                assert_eq!(pane, second, "a pane that never was ends");
                break;
            }
            // Every other event as well (finding TH-9 of the review): one
            // that names a pane names the second, whatever kind it is,
            // also a kind that does not exist yet. Told by the field
            // `pane` of its wire form.
            other => {
                let wire = serde_json::to_value(&other).expect("an event has a wire form");
                if let Some(pane) = wire.get("pane").filter(|pane| !pane.is_null()) {
                    assert_eq!(
                        pane.as_u64(),
                        Some(second.0),
                        "an event for a pane that never was: {other:?}"
                    );
                }
            }
        }
    }
    assert!(
        String::from_utf8_lossy(&printed).contains("behind-42"),
        "the second pane was read to its end"
    );
    assert_eq!(
        core.request(Request::ListPanes {}).await,
        Response::Panes {
            panes: vec![second]
        }
    );
}

#[tokio::test]
async fn sizes_out_of_range_are_refused() {
    let (core, _events) = start();
    let pane = open(&core, "sleep 60").await;

    for (columns, rows) in [(0, 24), (80, 0), (60000, 24), (80, 60000)] {
        let open = core
            .request(Request::OpenPane {
                command: None,
                directory: None,
                session: None,
                columns,
                rows,
            })
            .await;
        assert!(
            is_error(&open, ErrorCode::Invalid),
            "{columns}x{rows}: {open:?}"
        );
        let resize = core
            .request(Request::Resize {
                pane,
                columns,
                rows,
                cell_width: 0,
                cell_height: 0,
            })
            .await;
        assert!(
            is_error(&resize, ErrorCode::Invalid),
            "{columns}x{rows}: {resize:?}"
        );
    }
}

#[tokio::test]
async fn an_empty_command_is_refused() {
    let (core, _events) = start();

    let response = core
        .request(Request::OpenPane {
            command: Some(Vec::new()),
            directory: None,
            session: None,
            columns: 80,
            rows: 24,
        })
        .await;

    assert!(is_error(&response, ErrorCode::Invalid), "{response:?}");
}

#[tokio::test]
async fn without_a_command_the_shell_starts_in_the_given_directory() {
    let (core, mut events) = start();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().canonicalize().unwrap();
    let response = core
        .request(Request::OpenPane {
            command: None,
            directory: Some(path.to_str().unwrap().to_owned()),
            session: None,
            columns: 80,
            rows: 24,
        })
        .await;
    let Response::PaneOpened { pane } = response else {
        panic!("the pane did not open: {response:?}");
    };

    core.request(Request::Input {
        pane,
        bytes: b"printf '%s|%s.\\n' \"$(pwd -P)\" \"$TERM\"; exit\n".to_vec(),
    })
    .await;

    let (output, _) = output_until_exit(&mut events, pane).await;
    assert!(
        output.contains(&format!("{}|xterm-256color.", path.display())),
        "output: {output:?}"
    );
}

#[tokio::test]
async fn the_environment_of_the_panes_can_differ_from_the_one_of_the_core() {
    // The interface sets variables for itself that programs in the panes
    // must not inherit, such as the choice of the graphics driver.
    let (core, mut events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        environment: vec![
            ("MIMIR_TEST_SET".into(), Some("yes".into())),
            // Cargo sets this one for every test program.
            ("CARGO_MANIFEST_DIR".into(), None),
        ],
        ..CoreOptions::default()
    });
    assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
    let script = r#"printf '%s|%s|%s.' "$MIMIR_TEST_SET" "${CARGO_MANIFEST_DIR-unset}" "$TERM""#;
    let pane = open(&core, script).await;

    let (output, _) = output_until_exit(&mut events, pane).await;

    assert_eq!(output, "yes|unset|xterm-256color.");
}

#[tokio::test]
async fn a_synchronized_update_that_never_ends_is_shown_after_its_deadline() {
    let (core, mut events) = start();
    let pane = open(&core, r"printf '\033[?2026hstuck'; sleep 60").await;
    output_until(&mut events, pane, "stuck").await;

    tokio::time::sleep(Duration::from_millis(400)).await;

    assert_eq!(read(&core, pane, ReadScope::Screen).await, "stuck");
}

#[tokio::test]
async fn a_pane_stays_usable_while_nobody_takes_its_events() {
    let (core, _events) = start();
    // Far more output than the event queue holds; nobody reads `_events`.
    let pane = open(&core, "seq 1 2000000").await;
    tokio::time::sleep(Duration::from_millis(300)).await;

    let read = timeout(
        Duration::from_secs(5),
        core.request(Request::ReadPane {
            pane,
            scope: ReadScope::Screen,
            lines: None,
            since: None,
        }),
    )
    .await
    .expect("the pane still answers");
    assert!(matches!(read, Response::PaneContent { .. }), "{read:?}");

    let closed = timeout(
        Duration::from_secs(10),
        core.request(Request::ClosePane { pane }),
    )
    .await
    .expect("the pane can still be closed");
    assert_eq!(closed, Response::Done);
}

#[tokio::test]
async fn stopping_the_core_ends_all_programs() {
    let (core, mut events) = start();
    let mut pids = Vec::new();
    for _ in 0..3 {
        let pane = open(&core, "echo pid:$$.; exec sleep 600").await;
        let output = output_until(&mut events, pane, ".").await;
        pids.push(
            output
                .trim()
                .trim_start_matches("pid:")
                .trim_end_matches('.')
                .to_owned(),
        );
    }
    // Events must keep flowing while the core stops.
    let drain = tokio::spawn(async move { while events.recv().await.is_some() {} });

    timeout(PATIENCE, core.stop()).await.expect("stops in time");

    for pid in pids {
        assert!(!std::path::Path::new(&format!("/proc/{pid}")).exists());
    }
    timeout(PATIENCE, drain)
        .await
        .expect("the events end")
        .unwrap();
}

/// What the core says about the shell of a pane, asked until it says
/// `expected` or the time is up.
async fn shell_waits_becomes(core: &Core, pane: PaneId, expected: Option<bool>) {
    let mut last = None;
    for _ in 0..100 {
        match core.request(Request::ShellWaits { pane }).await {
            Response::ShellWaits { waits } if waits == expected => return,
            other => last = Some(other),
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the core did not say {expected:?} about the shell: {last:?}");
}

/// Opens a pane with bash in it, interactive, with readline and none of
/// the user's settings, and writing no history: `exec` keeps the number of
/// the first process, so the pane's first process is bash itself.
async fn open_bash(core: &Core, options: &str) -> PaneId {
    let script = format!("HISTFILE= INPUTRC=/dev/null exec bash --norc --noprofile {options} -i");
    let request = Request::OpenPane {
        command: Some(vec!["/bin/sh".into(), "-c".into(), script]),
        directory: None,
        session: None,
        columns: 80,
        rows: 24,
    };
    match core.request(request).await {
        Response::PaneOpened { pane } => pane,
        other => panic!("the pane did not open: {other:?}"),
    }
}

/// What the core says about the shell of a pane, once.
async fn shell_waits_now(core: &Core, pane: PaneId) -> Option<bool> {
    match core.request(Request::ShellWaits { pane }).await {
        Response::ShellWaits { waits } => waits,
        other => panic!("no answer about the shell: {other:?}"),
    }
}

/// The core says no about the shell of a pane, and keeps saying it for a
/// while: not a moment between two commands.
async fn shell_waits_not(core: &Core, pane: PaneId) {
    tokio::time::sleep(Duration::from_millis(500)).await;
    for _ in 0..5 {
        assert_eq!(shell_waits_now(core, pane).await, Some(false));
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn the_core_says_whether_the_shell_of_a_pane_waits_at_its_prompt() {
    let (core, mut events) = start();
    // An interactive shell with a line editor in the terminal of the pane.
    let pane = open_bash(&core, "").await;
    shell_waits_becomes(&core, pane, Some(true)).await;

    // A program it started holds the terminal.
    let input = Request::Input {
        pane,
        bytes: b"sleep 30\n".to_vec(),
    };
    assert_eq!(core.request(input).await, Response::Done);
    shell_waits_becomes(&core, pane, Some(false)).await;

    // A pane whose first process is no shell.
    let other = open(&core, "exec sleep 30").await;
    shell_waits_becomes(&core, other, Some(false)).await;

    // A pane that is not there.
    let unknown = core
        .request(Request::ShellWaits { pane: PaneId(9999) })
        .await;
    assert!(is_error(&unknown, ErrorCode::UnknownPane), "{unknown:?}");
    drop(events.try_recv());
    core.stop().await;
}

/// Finding N7 of the fourth review: the shell itself reads keys with its
/// builtin `read` (the y/n question of a script, a function or a sourced
/// file). It is the foreground process, with no child, as at its prompt;
/// before, the core said that it waits, and a "y" from a client went in
/// unasked. The terminal reads lines then, as no line editor at its prompt
/// leaves it.
#[tokio::test]
async fn a_shell_that_asks_with_its_builtin_read_does_not_wait_at_its_prompt() {
    let (core, mut events) = start();
    for script in [
        // sh, and bash, with a question of their own.
        "printf 'Continue? [y/n] '; read answer; echo \"answer-$answer\"; exec sleep 30",
        "exec bash --norc --noprofile -c 'printf \"Continue? [y/n] \"; read -r answer; \
         echo \"answer-$answer\"; exec sleep 30'",
    ] {
        let pane = open(&core, script).await;
        output_until(&mut events, pane, "Continue? [y/n]").await;
        shell_waits_not(&core, pane).await;
    }
    // bash without a line editor reads its commands as lines: what stands
    // at its prompt cannot be told from a `read`.
    let plain = open_bash(&core, "--noediting").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    shell_waits_not(&core, plain).await;
    drop(events.try_recv());
    core.stop().await;
}

/// Finding N7 of the fourth review: a process in the foreground group of
/// the terminal that is no child of the shell reads the terminal as well:
/// here one left behind by a subshell of a shell without job control.
/// Before, only the children of the shell were looked at.
#[tokio::test]
async fn a_process_left_in_the_foreground_group_holds_the_terminal_though_no_child() {
    let (core, mut events) = start();
    let pane = open_bash(&core, "").await;
    shell_waits_becomes(&core, pane, Some(true)).await;
    let place = tempfile::tempdir().unwrap();
    let number = place.path().join("reader.pid");
    let typed = format!(
        "set +m; (cat </dev/tty >/dev/null & echo $! >'{}'); echo left-$((40 + 2))\n",
        number.display()
    );
    let input = Request::Input {
        pane,
        bytes: typed.into_bytes(),
    };
    assert_eq!(core.request(input).await, Response::Done);
    output_until(&mut events, pane, "left-42").await;

    shell_waits_not(&core, pane).await;

    // Once it is gone, the shell waits again.
    let reader = std::fs::read_to_string(&number).expect("the reader's number");
    let ended = std::process::Command::new("kill")
        .arg("--")
        .arg(reader.trim())
        .status()
        .expect("kill runs");
    assert!(ended.success());
    shell_waits_becomes(&core, pane, Some(true)).await;
    drop(events.try_recv());
    core.stop().await;
}

#[tokio::test]
async fn a_program_on_this_machine_never_writes_to_the_clipboard() {
    let (core, mut events) = start();

    // OSC 52 with "hello" for the clipboard and the primary selection.
    let pane = open(
        &core,
        r"printf '\033]52;c;aGVsbG8=\007\033]52;p;aGVsbG8=\007'; printf done",
    )
    .await;

    loop {
        match next(&mut events).await {
            Event::ClipboardWrite { pane: from, .. } if from == pane => {
                panic!("a local pane wrote to the clipboard")
            }
            Event::PaneExited { pane: from, .. } if from == pane => break,
            _ => {}
        }
    }
}

#[tokio::test]
async fn the_load_of_this_machine_is_told_for_each_of_its_panes_and_none_without_panes() {
    let (core, _events) = start();
    // No pane: no host to ask.
    assert_eq!(
        timeout(PATIENCE, core.request(Request::PaneLoads {}))
            .await
            .expect("an answer in time"),
        Response::PaneLoads { loads: Vec::new() }
    );

    let first = open(&core, "sleep 30").await;
    let second = open(&core, "sleep 30").await;
    let answer = timeout(PATIENCE, core.request(Request::PaneLoads {}))
        .await
        .expect("an answer in time");

    let Response::PaneLoads { loads } = answer else {
        panic!("no answer about the load: {answer:?}");
    };
    // In the order of the panes; both on this machine, which was asked
    // once, so both have the same answer.
    let panes: Vec<PaneId> = loads.iter().map(|load| load.pane).collect();
    assert_eq!(panes, [first, second]);
    assert_eq!(loads[0].load, loads[1].load);
    let cpu = loads[0].load.cpu.expect("the load on the processors");
    assert!(cpu.cpus >= 1);
    assert!(loads[0]
        .load
        .memory_percent
        .is_some_and(|share| share <= 100));
}
