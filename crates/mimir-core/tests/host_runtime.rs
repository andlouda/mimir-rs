//! What a program is started in, where no box can be made (`docs/SPEC.md`,
//! "Laufzeit eines Panes"). The boxes themselves are tested with the built
//! program (`crates/mimir-ui/tests/pane_box.rs`, `pane_box_tmux.rs`).

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use mimir_core::host::{Host, HostError, LocalHost, SessionSpec, Wanted};
use mimir_core::pane_box::Boxes;
use mimir_core::pty::{PtyEvent, PtySize};
use mimir_core::{Core, CoreOptions, TmuxServer};
use mimir_proto::{Exit, PaneRunsIn, PaneRuntime, PlainWhy, Request, Response, WhyNoBox};
use tokio::time::timeout;

/// This machine with a program for its boxes that is not there: it can make
/// none in this run.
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
        Some(HostError::NoBox(WhyNoBox::NoProgram))
    ));
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!marker.exists(), "it ran without a box");
}

/// Findings A5 and A11. Fails if anything but the machine's own no makes the
/// default open a pane without a box: here the program of the boxes is a file
/// that cannot be started, as a program of the user could have left it.
#[tokio::test(flavor = "multi_thread")]
async fn a_box_that_fails_for_another_reason_starts_nothing_by_default_either() {
    let place = tempfile::tempdir().expect("a directory");
    let marker = place.path().join("ran");
    let program = place.path().join("mimir");
    std::fs::write(&program, "no program").expect("written");
    let boxes = Arc::new(Boxes::new(program, |_| None));
    let host =
        LocalHost::new("/bin/sh".into(), TmuxServer::default(), Vec::new()).boxes(boxes);
    let refused = host.open_in(touches(&marker), None, Wanted::AsSet(PaneRuntime::Box));
    match refused.err() {
        Some(HostError::NoBox(why)) => assert!(!why.is_machines(), "{why:?}"),
        other => panic!("{other:?}"),
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!marker.exists(), "it ran without a box");
    // The user's own wish still opens one.
    let wanted = Wanted::Exactly(PaneRuntime::Plain);
    assert!(host.open_in(touches(&marker), None, wanted).is_ok());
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
    assert_eq!(session.runs_in().why_no_box, Some(WhyNoBox::NoProgram));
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
    assert_eq!(host.can_box().await, Err(WhyNoBox::NoProgram));
}

/// The same through the core. Fails if a box that was asked for opens as
/// anything else, if the answer does not say why, if a pane without a box is
/// left out of the list or listed without its reason, or if a wish for one
/// pane changes what the next one gets.
#[tokio::test(flavor = "multi_thread")]
async fn the_core_says_which_panes_have_no_box_and_why() {
    let options = CoreOptions {
        boxes: Some(Arc::new(Boxes::new(
            "/nonexistent/bin/mimir".into(),
            |_| None,
        ))),
        ..CoreOptions::default()
    };
    let (core, mut events) = Core::start(options);
    // Whoever holds the events keeps reading.
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    let sleeps = || Some(vec!["sleep".to_owned(), "60".to_owned()]);
    let open_in = |runtime| Request::OpenPaneIn {
        runtime,
        command: sleeps(),
        directory: None,
        session: None,
        columns: 80,
        rows: 24,
    };
    let why = WhyNoBox::NoProgram;
    assert_eq!(
        core.request(open_in(PaneRuntime::Box)).await,
        Response::NoBox { why }
    );
    let opened = |response: Response| match response {
        Response::PaneOpened { pane } => pane,
        other => panic!("{other:?}"),
    };
    let chosen = opened(core.request(open_in(PaneRuntime::Plain)).await);
    let as_set = opened(
        core.request(Request::OpenPane {
            command: sleeps(),
            directory: None,
            session: None,
            columns: 80,
            rows: 24,
        })
        .await,
    );
    let expected = Response::PaneRuntimes {
        set: PaneRuntime::Box,
        no_box: Some(why),
        panes: vec![
            PaneRunsIn::plain(chosen, PlainWhy::Chosen),
            PaneRunsIn::plain(as_set, PlainWhy::NoBox(why)),
        ],
    };
    assert_eq!(core.request(Request::PaneRuntimes {}).await, expected);

    // What is set changes for panes to come, and not for these.
    let runtime = PaneRuntime::Plain;
    let set = core.request(Request::SetPaneRuntime { runtime }).await;
    assert_eq!(set, Response::Done);
    let Response::PaneRuntimes { set, panes, .. } = core.request(Request::PaneRuntimes {}).await
    else {
        panic!("no answer");
    };
    assert_eq!(set, PaneRuntime::Plain);
    assert_eq!(panes[1], PaneRunsIn::plain(as_set, PlainWhy::NoBox(why)));
    for pane in [chosen, as_set] {
        core.request(Request::ClosePane { pane }).await;
    }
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
