//! The core as its clients see it: requests, responses and events. The
//! programs in the panes are real ones.

use std::time::Duration;

use mimir_core::command::KEY_HIDDEN;
use mimir_core::{Core, CoreOptions};
use mimir_proto::{ErrorCode, Event, Exit, PaneId, ReadScope, Request, Response};
use tokio::sync::mpsc::Receiver;
use tokio::time::timeout;

#[path = "core/agent_in_front.rs"]
mod agent_in_front;
#[path = "core/input.rs"]
mod input;
#[path = "core/life_of_a_pane.rs"]
mod life_of_a_pane;
#[path = "core/reading.rs"]
mod reading;
#[path = "core/shell_and_machine.rs"]
mod shell_and_machine;
#[path = "core/talk_to.rs"]
mod talk_to;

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
