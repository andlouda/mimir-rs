//! What a program is started in, where no box can be made (`docs/SPEC.md`,
//! "Laufzeit eines Panes"). The boxes themselves are tested with the built
//! program (`crates/mimir-ui/tests/pane_box.rs`, `pane_box_tmux.rs`).

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use mimir_core::host::{Host, HostError, LocalHost, SessionSpec, Wanted};
use mimir_core::pane_box::Boxes;
use mimir_core::pty::{PtyEvent, PtySize};
use mimir_core::TmuxServer;
use mimir_proto::{Exit, PaneRuntime, WhyNoBox};
use tokio::time::timeout;

/// This machine with a program for its boxes that is not there: it can make
/// none, and says so for a reason nobody knows.
fn machine() -> LocalHost {
    let boxes = Boxes::new("/nonexistent/bin/mimir".into(), |_| None);
    LocalHost::new("/bin/sh".into(), TmuxServer::default(), Vec::new()).boxes(Arc::new(boxes))
}

/// Makes a file and ends.
fn touches(marker: &Path) -> SessionSpec {
    SessionSpec {
        session: None,
        command: Some(vec![
            "touch".to_owned(),
            marker.to_str().expect("a text").to_owned(),
        ]),
        directory: None,
        size: PtySize {
            columns: 80,
            rows: 24,
        },
        scrollback: 100,
        isolated: false,
    }
}

/// Fails if a pane that was asked for in a box opens without one, or if the
/// refusal does not say why.
#[tokio::test(flavor = "multi_thread")]
async fn a_box_that_is_wanted_and_cannot_be_made_starts_nothing() {
    let place = tempfile::tempdir().expect("a directory");
    let marker = place.path().join("ran");
    let wanted = Wanted::Exactly(PaneRuntime::Box);
    let refused = machine().open_in(touches(&marker), None, wanted);
    assert!(matches!(
        refused.err(),
        Some(HostError::NoBox(WhyNoBox::Unknown))
    ));
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!marker.exists(), "it ran without a box");
}

/// Fails if the default does not fall back, or falls back without saying so.
#[tokio::test(flavor = "multi_thread")]
async fn the_default_runs_without_a_box_where_there_is_none_and_says_why() {
    let place = tempfile::tempdir().expect("a directory");
    let marker = place.path().join("ran");
    let host = machine();
    let wanted = Wanted::AsSet(PaneRuntime::Box);
    let mut session = host
        .open_in(touches(&marker), None, wanted)
        .expect("a program");
    assert_eq!(session.runs_in().runtime, PaneRuntime::Plain);
    assert_eq!(session.runs_in().why_no_box, Some(WhyNoBox::Unknown));
    let end = async {
        loop {
            match session.events.recv().await {
                Some(PtyEvent::Exited(exit)) => return exit,
                Some(_) => {}
                None => panic!("no end"),
            }
        }
    };
    let end = timeout(Duration::from_secs(20), end).await.expect("in time");
    assert_eq!(end, Exit::Code(0));
    assert!(marker.exists());
    assert_eq!(host.can_box().await, Err(WhyNoBox::Unknown));
}

/// Fails if a plain pane is said to miss something, or if the machine is
/// asked for a box nobody wants.
#[tokio::test(flavor = "multi_thread")]
async fn a_pane_that_is_wanted_without_a_box_has_no_reason_beside_it() {
    let place = tempfile::tempdir().expect("a directory");
    for wanted in [
        Wanted::Exactly(PaneRuntime::Plain),
        Wanted::AsSet(PaneRuntime::Plain),
    ] {
        let session = machine()
            .open_in(touches(&place.path().join("ran")), None, wanted)
            .expect("a program");
        assert_eq!(session.runs_in().runtime, PaneRuntime::Plain);
        assert_eq!(session.runs_in().why_no_box, None);
    }
}
