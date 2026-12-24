//! One grid decides when a synchronized update ends (docs/SPEC.md, "Was
//! Ausgabe kosten darf"; finding T-5 of the audit of the terminal of 24
//! December 2026): the core ends an update that a program left open and
//! says so in the output of the pane, so that the window's copy of the
//! grid ends it at the same place and shows what the core and its clients
//! see. The program in the pane is a real one.

use std::time::Duration;

use mimir_core::{Core, CoreOptions};
use mimir_proto::{Event, PaneId, ReadScope, Request, Response};
use mimir_term::{Terminal, UPDATE_ENDS};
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

/// Collects the output of `pane` until it ends with `end`.
async fn output_until(events: &mut Receiver<Event>, pane: PaneId, end: &[u8]) -> Vec<u8> {
    let mut output = Vec::new();
    while !output.ends_with(end) {
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(Event::Output { pane: from, bytes })) if from == pane => {
                output.extend_from_slice(&bytes)
            }
            Ok(Some(Event::PaneExited { .. })) | Ok(None) | Err(_) => {
                panic!("output so far: {:?}", output.escape_ascii().to_string())
            }
            Ok(Some(_)) => {}
        }
    }
    output
}

async fn screen(core: &Core, pane: PaneId) -> String {
    let request = Request::ReadPane {
        pane,
        scope: ReadScope::Screen,
        lines: None,
        since: None,
    };
    match core.request(request).await {
        Response::PaneContent { text, .. } => text,
        other => panic!("no content: {other:?}"),
    }
}

/// Fails without the mark in `Pane::run` (pane.rs, the arm of
/// `sync_timeout`): the output of the pane never ends with it, and a grid
/// that is fed the output shows nothing of the update.
#[tokio::test]
async fn the_core_says_in_the_output_where_it_ended_an_open_update() {
    let (core, mut events) = start();
    let pane = open(&core, r"printf 'before\r\n\033[?2026hstuck'; sleep 60").await;

    let output = output_until(&mut events, pane, UPDATE_ENDS).await;

    // The window's copy of the grid: the same bytes, nothing else.
    let mut copy = Terminal::new(80, 24, 100);
    copy.feed(&output);
    assert!(!copy.sync_update_pending(), "the copy is not left frozen");
    assert_eq!(copy.all_text(), "before\nstuck");
    assert_eq!(screen(&core, pane).await, copy.all_text());
}
