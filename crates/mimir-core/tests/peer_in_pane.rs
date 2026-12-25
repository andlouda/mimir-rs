//! A program that runs inside an isolated pane is no client: the look at
//! the process at the other end of a connection, as the program gives it
//! to the server of the control interface, against real panes
//! (`mimir_core::peer_lineage::LineageCheck`; `docs/SPEC.md`, "Isolation:
//! was über ein Terminal hinaus gilt", T10; finding IK-6 of the review).
//!
//! A pane of its own terminal, and one in a session of tmux (a real tmux
//! on a socket of its own in a temporary directory; without tmux on the
//! machine that part says so and does nothing). In each a child runs
//! inside the pane, and one beside it.
//!
//! Fails if `State::from_isolated_pane` answers "not inside" for a child
//! of the pane's shell, turns a program beside the pane away, or says
//! nothing to the window and the log.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mimir_core::audit::AuditLog;
use mimir_core::peer_lineage::{IsolationSeen, LineageCheck, PeerCheck};
use mimir_core::{Core, CoreOptions, TmuxServer, TmuxSocket};
use mimir_proto::{Event, IsolatedHow, PaneId, ReadScope, Request, Response};
use tokio::sync::mpsc::Receiver;
use tokio::time::timeout;

const PATIENCE: Duration = Duration::from_secs(20);
/// Starts a child, says its number, and stays. Ends itself and the child
/// after ten minutes, in case a test run is interrupted.
const SCRIPT: &str = "(sleep 600; kill -HUP 0) >/dev/null 2>&1 & \
     sleep 500 & printf 'child:%s.\\n' \"$!\"; wait";

/// Takes the events so that the panes never wait for their client, and
/// keeps them, without the output.
fn kept(mut events: Receiver<Event>) -> Arc<Mutex<Vec<Event>>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let keeping = Arc::clone(&seen);
    tokio::spawn(async move {
        while let Some(event) = events.recv().await {
            if !matches!(event, Event::Output { .. }) {
                keeping.lock().unwrap().push(event);
            }
        }
    });
    seen
}

/// Opens a pane with the script, in a session if one is named, and gives
/// the number of the child that runs inside it.
async fn pane_with_a_child(core: &Core, session: Option<&str>) -> (PaneId, u32) {
    let request = Request::OpenPane {
        command: Some(vec!["/bin/sh".into(), "-c".into(), SCRIPT.into()]),
        directory: None,
        session: session.map(str::to_owned),
        columns: 80,
        rows: 24,
    };
    let pane = match timeout(PATIENCE, core.request(request)).await {
        Ok(Response::PaneOpened { pane }) => pane,
        other => panic!("the pane did not open: {other:?}"),
    };
    for _ in 0..400 {
        let read = Request::ReadPane {
            pane,
            scope: ReadScope::Screen,
            lines: None,
            since: None,
        };
        if let Response::PaneContent { text, .. } = core.request(read).await {
            let said = text
                .split("child:")
                .nth(1)
                .and_then(|rest| rest.split('.').next());
            if let Some(child) = said.and_then(|number| number.trim().parse().ok()) {
                return (pane, child);
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the pane never said the number of its child");
}

async fn isolation(core: &Core, pane: PaneId, isolated: bool) {
    let request = Request::SealRecord {
        pane,
        isolated,
        how: IsolatedHow::User,
    };
    assert_eq!(core.request(request).await, Response::Done);
}

/// Everything the log of a test holds, as text.
fn logged(directory: &Path) -> String {
    let mut all = String::new();
    for file in std::fs::read_dir(directory).unwrap() {
        let path = file.unwrap().path();
        if path.is_file() {
            all.push_str(&String::from_utf8_lossy(&std::fs::read(path).unwrap()));
        }
    }
    all
}

/// The whole look, for one pane of a core.
async fn looked_at(core: Core, events: Receiver<Event>, session: Option<&str>) {
    let seen_events = kept(events);
    let log_place = tempfile::tempdir().unwrap();
    let log = Arc::new(AuditLog::open(log_place.path()).expect("a log"));
    let seen = Arc::new(IsolationSeen::default());
    let check = LineageCheck::new(core.clone(), Arc::clone(&seen), log);
    let (pane, inside) = pane_with_a_child(&core, session).await;
    // A program beside the pane: a child of this test, as an agent in
    // another terminal would be.
    let mut beside = std::process::Command::new("sleep")
        .arg("500")
        .spawn()
        .expect("sleep starts");

    // Nothing is isolated: nobody is turned away, and nobody is asked.
    assert!(!check.turns_away(Some(inside)).await);

    isolation(&core, pane, true).await;
    seen.isolated();
    assert!(check.turns_away(Some(inside)).await, "inside the pane");
    assert!(
        !check.turns_away(Some(beside.id())).await,
        "beside the pane"
    );
    assert!(!check.turns_away(Some(std::process::id())).await);
    // A process the system does not name, and one that is not there.
    assert!(check.turns_away(None).await);
    assert!(check.turns_away(Some(0)).await);

    // The window was told of each, and the log has their lines; nothing
    // was said of the two that stayed.
    {
        let told: Vec<bool> = seen_events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|event| match event {
                Event::ClientTurnedAway { placed } => Some(*placed),
                _ => None,
            })
            .collect();
        assert_eq!(told, [true, false, false]);
    }
    let logged = logged(log_place.path());
    assert_eq!(
        logged.matches("peer_in_isolated_pane").count(),
        1,
        "{logged}"
    );
    assert_eq!(logged.matches("peer_not_placed").count(), 2, "{logged}");

    // Lifted: the program inside is a client like any other again.
    isolation(&core, pane, false).await;
    assert!(!check.turns_away(Some(inside)).await);

    let _ = beside.kill();
    let _ = beside.wait();
    let closed = timeout(PATIENCE, core.request(Request::ClosePane { pane })).await;
    assert_eq!(closed.expect("closes in time"), Response::Done);
}

#[tokio::test]
async fn a_child_of_an_isolated_pane_is_turned_away_and_one_beside_it_is_not() {
    let (core, events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        ..CoreOptions::default()
    });
    looked_at(core, events, None).await;
}

#[tokio::test]
async fn the_same_for_a_pane_that_is_held_in_a_session_of_tmux() {
    if std::process::Command::new("tmux")
        .arg("-V")
        .output()
        .is_err()
    {
        eprintln!("skipped: tmux is not installed");
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("tmux.socket");
    let (core, events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        tmux: TmuxServer {
            socket: TmuxSocket::Path(socket.clone()),
            ..TmuxServer::default()
        },
        ..CoreOptions::default()
    });
    looked_at(core, events, Some("pane-7")).await;
    let _ = std::process::Command::new("tmux")
        .arg("-S")
        .arg(&socket)
        .args(["-f", "/dev/null", "kill-server"])
        .output();
}
