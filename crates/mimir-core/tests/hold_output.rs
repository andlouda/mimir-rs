//! A client that keeps a grid of its own for a pane can hold the output
//! of that pane back while more waits for its grid than it takes in time
//! (docs/SPEC.md, "Das Fenster bleibt bedienbar"; finding TB-8 of the
//! review of 25 December 2026). The core then does not read the program
//! of this pane; other panes go on; and the hold ends by itself. The
//! programs in the panes are real ones.

use std::time::Duration;

use mimir_core::{Core, CoreOptions};
use mimir_proto::{Event, PaneId, Request, Response};
use tokio::sync::mpsc::Receiver;
use tokio::time::{timeout, Instant};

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

/// How many bytes of output each of the two panes sent within `time`.
async fn output_within(
    events: &mut Receiver<Event>,
    panes: (PaneId, PaneId),
    time: Duration,
) -> (usize, usize) {
    let end = Instant::now() + time;
    let mut bytes = (0, 0);
    while let Ok(Some(event)) = tokio::time::timeout_at(end, events.recv()).await {
        if let Event::Output { pane, bytes: sent } = event {
            if pane == panes.0 {
                bytes.0 += sent.len();
            } else if pane == panes.1 {
                bytes.1 += sent.len();
            }
        }
    }
    bytes
}

/// Fails without `held.is_none()` in the arm of `Pane::run` that reads the
/// program, and if a hold lasted for good.
#[tokio::test]
async fn a_held_pane_is_not_read_while_others_go_on_and_the_hold_ends_by_itself() {
    let (core, mut events) = start();
    let script = "while :; do echo 0123456789; sleep 0.01; done";
    let held = open(&core, script).await;
    let other = open(&core, script).await;
    let both = output_within(&mut events, (held, other), Duration::from_millis(300)).await;
    assert!(both.0 > 0 && both.1 > 0, "{both:?}");

    let answer = timeout(
        PATIENCE,
        core.request(Request::HoldOutput {
            pane: held,
            held: true,
        }),
    )
    .await
    .expect("an answer in time");
    assert_eq!(answer, Response::Done);
    // What was on its way still comes.
    output_within(&mut events, (held, other), Duration::from_millis(300)).await;

    let during = output_within(&mut events, (held, other), Duration::from_millis(500)).await;
    assert_eq!(during.0, 0, "the held pane is not read");
    assert!(during.1 > 0, "the other pane goes on");

    // Nobody lets it flow again: after a few seconds it does by itself.
    let after = output_within(&mut events, (held, other), Duration::from_secs(4)).await;
    assert!(after.0 > 0, "the hold ended");

    // And it can be let go at once.
    core.request(Request::HoldOutput {
        pane: held,
        held: true,
    })
    .await;
    core.request(Request::HoldOutput {
        pane: held,
        held: false,
    })
    .await;
    let released = output_within(&mut events, (held, other), Duration::from_millis(500)).await;
    assert!(released.0 > 0, "let go");
}
