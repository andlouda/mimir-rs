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

fn host_with(boxes: Arc<Boxes>) -> LocalHost {
    LocalHost::new("/bin/sh".into(), TmuxServer::default(), Vec::new()).boxes(boxes)
}

/// This machine with a program for its boxes that is not there.
fn machine() -> LocalHost {
    let boxes = Boxes::new("/nonexistent/bin/mimir".into(), |_| None);
    host_with(Arc::new(boxes))
}

/// The boxes of a machine that makes none. In the place of Mimir's program
/// lies a script that says what a box says that was tried by root. Another
/// process writes it: a file this one had open for writing could not be
/// started while a test beside it starts a program (`ETXTBSY`).
fn made_by_nobody(place: &Path) -> Arc<Boxes> {
    let program = place.join("mimir");
    let writes = "printf '#!/bin/sh\\necho root 0\\nexit 125\\n' > \"$0\" && chmod 700 \"$0\"";
    let written = std::process::Command::new("/bin/sh")
        .args(["-c", writes])
        .arg(&program)
        .status()
        .expect("a shell");
    assert!(written.success());
    Arc::new(Boxes::new(program, |_| None))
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
    let host = host_with(Arc::new(Boxes::new(program, |_| None)));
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

/// Finding N8. Fails if a program of Mimir's that was gone when it started, or
/// a host that was given nothing to make boxes with, makes the default open
/// panes without one: count `NoProgram` among the machine's own reasons again.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_is_not_there_never_makes_the_default_plain() {
    let place = tempfile::tempdir().expect("a directory");
    let marker = place.path().join("ran");
    let without = LocalHost::new("/bin/sh".into(), TmuxServer::default(), Vec::new());
    for host in [machine(), without] {
        let refused = host.open_in(touches(&marker), None, Wanted::AsSet(PaneRuntime::Box));
        assert!(matches!(
            refused.err(),
            Some(HostError::NoBox(WhyNoBox::NoProgram))
        ));
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!marker.exists(), "it ran without a box");
}

/// Fails if the default does not fall back, or falls back without saying so.
#[tokio::test(flavor = "multi_thread")]
async fn the_default_runs_without_a_box_where_there_is_none_and_says_why() {
    let place = tempfile::tempdir().expect("a directory");
    let marker = place.path().join("ran");
    let host = host_with(made_by_nobody(place.path()));
    let why = host.can_box().await.expect_err("no box");
    assert!(why.is_machines(), "{why:?}");
    let wanted = Wanted::AsSet(PaneRuntime::Box);
    let mut session = host
        .open_in(touches(&marker), None, wanted)
        .expect("a program");
    assert_eq!(session.runs_in().runtime, PaneRuntime::Plain);
    assert_eq!(session.runs_in().why_no_box, Some(why));
    let end = async {
        loop {
            match session.events.recv().await {
                Some(PtyEvent::Exited(exit)) => return exit,
                Some(_) => {}
                None => panic!("no end"),
            }
        }
    };
    let end = timeout(Duration::from_secs(20), end)
        .await
        .expect("in time");
    assert_eq!(end, Exit::Code(0));
    assert!(marker.exists());
}

/// The same through the core. Fails if a box that was asked for opens as
/// anything else, if the answer does not say why, if a pane without a box is
/// left out of the list or listed without its reason, or if a wish for one
/// pane changes what the next one gets.
#[tokio::test(flavor = "multi_thread")]
async fn the_core_says_which_panes_have_no_box_and_why() {
    let place = tempfile::tempdir().expect("a directory");
    let boxes = made_by_nobody(place.path());
    let why = boxes.can().expect_err("no box");
    let options = CoreOptions {
        boxes: Some(boxes),
        // As the user set it: it is not what holds from the start.
        pane_runtime: PaneRuntime::Box,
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
    assert_eq!(
        core.request(open_in(PaneRuntime::Box)).await,
        Response::NoBox { why, link: None }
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
        link: None,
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

/// Finding N6, through the core. Fails if a link of the user's on the way to
/// Mimir's directories opens a pane without a box, or if the answers do not
/// say which link it is. The program of the boxes says that it made one.
#[tokio::test(flavor = "multi_thread")]
async fn a_link_on_the_way_is_refused_and_named() {
    let place = tempfile::tempdir().expect("a directory");
    let place = std::fs::canonicalize(place.path()).expect("a path");
    let home = place.join("home");
    std::fs::create_dir_all(home.join("elsewhere")).expect("made");
    let link = home.join(".local");
    std::os::unix::fs::symlink("elsewhere", &link).expect("a link");
    let home = home.to_str().expect("a text").to_owned();
    let variable = |name: &str| (name == "HOME").then(|| home.clone());
    let options = CoreOptions {
        boxes: Some(Arc::new(Boxes::new("/bin/true".into(), variable))),
        pane_runtime: PaneRuntime::Box,
        ..CoreOptions::default()
    };
    let (core, mut events) = Core::start(options);
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    let why = WhyNoBox::LinkOnTheWay;
    let named = link.to_str().map(str::to_owned);
    let opens = Request::OpenPane {
        command: Some(vec!["sleep".to_owned(), "60".to_owned()]),
        directory: None,
        session: None,
        columns: 80,
        rows: 24,
    };
    let refused = Response::NoBox {
        why,
        link: named.clone(),
    };
    assert_eq!(core.request(opens).await, refused);
    let expected = Response::PaneRuntimes {
        set: PaneRuntime::Box,
        no_box: Some(why),
        link: named,
        panes: Vec::new(),
    };
    assert_eq!(core.request(Request::PaneRuntimes {}).await, expected);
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
