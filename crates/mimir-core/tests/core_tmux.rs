//! Panes whose program runs in a tmux session: the session outlives the
//! pane's core, and a later core shows it again. tmux is a real one, on a
//! socket of its own in a temporary directory; the user's tmux is never
//! touched. Without tmux on the machine the tests say so and do nothing.

use std::path::PathBuf;
use std::time::Duration;

use mimir_core::{Core, CoreOptions, TmuxServer, TmuxSocket};
use mimir_proto::{ErrorCode, Event, PaneId, ReadScope, Request, Response};
use tokio::sync::mpsc::Receiver;
use tokio::time::timeout;

const PATIENCE: Duration = Duration::from_secs(20);
/// Ends a script and everything it started after ten minutes, in case a
/// test run is interrupted and cannot end its tmux server.
const WATCHDOG: &str = "(sleep 600; kill -HUP 0) >/dev/null 2>&1 & ";

/// A tmux server for one test, ended when the test ends, also if it fails.
struct Server {
    directory: tempfile::TempDir,
}

impl Server {
    fn start() -> Option<Self> {
        match std::process::Command::new("tmux").arg("-V").output() {
            Ok(_) => Some(Self {
                directory: tempfile::tempdir().expect("a temporary directory"),
            }),
            Err(_) => {
                eprintln!("skipped: tmux is not installed");
                None
            }
        }
    }

    fn socket(&self) -> PathBuf {
        self.directory.path().join("tmux.socket")
    }

    fn core(&self) -> (Core, Receiver<Event>) {
        Core::start(CoreOptions {
            shell: "/bin/sh".into(),
            tmux: TmuxServer {
                socket: TmuxSocket::Path(self.socket()),
                ..TmuxServer::default()
            },
            ..CoreOptions::default()
        })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::process::Command::new("tmux")
            .arg("-S")
            .arg(self.socket())
            .args(["-f", "/dev/null", "kill-server"])
            .output();
    }
}

fn open_request(session: &str, script: &str) -> Request {
    Request::OpenPane {
        command: Some(vec![
            "/bin/sh".into(),
            "-c".into(),
            format!("{WATCHDOG}{script}"),
        ]),
        directory: None,
        session: Some(session.into()),
        columns: 80,
        rows: 24,
    }
}

async fn open(core: &Core, session: &str, script: &str) -> PaneId {
    match core.request(open_request(session, script)).await {
        Response::PaneOpened { pane } => pane,
        other => panic!("the pane did not open: {other:?}"),
    }
}

/// Reads the screen of a pane until it contains `needle`.
async fn screen_shows(core: &Core, pane: PaneId, needle: &str) -> String {
    let mut text = String::new();
    for _ in 0..400 {
        let scope = ReadScope::Screen;
        match core.request(Request::ReadPane { pane, scope }).await {
            Response::PaneContent { text: now, .. } => text = now,
            other => panic!("no content: {other:?}"),
        }
        if text.contains(needle) {
            return text;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the screen never showed {needle:?}, but {text:?}");
}

async fn sessions(core: &Core) -> Vec<String> {
    match core.request(Request::ListSessions {}).await {
        Response::Sessions { sessions } => sessions,
        other => panic!("no sessions: {other:?}"),
    }
}

/// Takes the events so that the panes never wait for their client.
fn drain(mut events: Receiver<Event>) {
    tokio::spawn(async move { while events.recv().await.is_some() {} });
}

fn is_error(response: &Response, expected: ErrorCode) -> bool {
    matches!(response, Response::Error { code, .. } if *code == expected)
}

#[tokio::test]
async fn a_pane_in_a_session_shows_output_and_takes_input() {
    let Some(server) = Server::start() else {
        return;
    };
    let (core, events) = server.core();
    drain(events);
    let script = r#"stty -echo; printf ready; read line; printf ' got:%s.' "$line"; sleep 600"#;
    let pane = open(&core, "pane-1", script).await;
    screen_shows(&core, pane, "ready").await;

    let response = core
        .request(Request::Input {
            pane,
            bytes: b"hi\n".to_vec(),
        })
        .await;

    assert_eq!(response, Response::Done);
    assert_eq!(screen_shows(&core, pane, "got:hi.").await, "ready got:hi.");
    assert_eq!(sessions(&core).await, ["pane-1"]);
}

#[tokio::test]
async fn closing_the_pane_ends_the_session() {
    let Some(server) = Server::start() else {
        return;
    };
    let (core, events) = server.core();
    drain(events);
    let pane = open(&core, "pane-1", "printf ready; sleep 600").await;
    screen_shows(&core, pane, "ready").await;

    let response = timeout(PATIENCE, core.request(Request::ClosePane { pane }))
        .await
        .expect("closes in time");

    assert_eq!(response, Response::Done);
    assert_eq!(sessions(&core).await, Vec::<String>::new());
}

#[tokio::test]
async fn stopping_the_core_leaves_the_session_and_a_later_core_shows_it_again() {
    let Some(server) = Server::start() else {
        return;
    };
    let script =
        r#"stty -echo; printf 'before the stop'; read line; printf ' got:%s.' "$line"; sleep 600"#;
    let (core, events) = server.core();
    drain(events);
    let pane = open(&core, "pane-7", script).await;
    screen_shows(&core, pane, "before the stop").await;

    timeout(PATIENCE, core.stop()).await.expect("stops in time");

    let (core, events) = server.core();
    drain(events);
    assert_eq!(sessions(&core).await, ["pane-7"]);
    // The command is not started again: the session has its program.
    let pane = open(&core, "pane-7", "printf 'a second program'; sleep 600").await;
    let screen = screen_shows(&core, pane, "before the stop").await;
    assert!(!screen.contains("a second program"), "{screen:?}");
    core.request(Request::Input {
        pane,
        bytes: b"still here\n".to_vec(),
    })
    .await;
    screen_shows(&core, pane, "got:still here.").await;
}

#[tokio::test]
async fn a_query_of_a_program_in_a_session_gets_exactly_one_answer() {
    let Some(server) = Server::start() else {
        return;
    };
    let (core, events) = server.core();
    drain(events);
    // Asks for the cursor position, prints the six bytes of the answer and
    // then whatever else arrives within half a second. tmux is the terminal
    // of the program and answers; an answer of Mimir on top would follow.
    let script = "stty raw -echo; printf 'ab\\033[6n'; \
        first=$(head -c 6 | od -An -c | tr -d ' \\n'); stty min 0 time 5; \
        more=$(head -c 6 | od -An -c | tr -d ' \\n'); \
        printf ' first:%s more:[%s].' \"$first\" \"$more\"; sleep 600";
    let pane = open(&core, "pane-1", script).await;

    let screen = screen_shows(&core, pane, "more:[").await;

    assert!(screen.contains("first:033[1;3R more:[]."), "{screen:?}");
}

#[tokio::test]
async fn a_session_is_shown_by_one_pane_at_a_time() {
    let Some(server) = Server::start() else {
        return;
    };
    let (core, events) = server.core();
    drain(events);
    let pane = open(&core, "pane-1", "printf ready; sleep 600").await;
    screen_shows(&core, pane, "ready").await;

    let second = core.request(open_request("pane-1", "true")).await;

    assert!(is_error(&second, ErrorCode::Invalid), "{second:?}");
    // Once the pane is closed the name is free again.
    core.request(Request::ClosePane { pane }).await;
    let again = open(&core, "pane-1", "printf again; sleep 600").await;
    screen_shows(&core, again, "again").await;
}

#[tokio::test]
async fn a_session_name_that_tmux_would_misread_is_refused() {
    let Some(server) = Server::start() else {
        return;
    };
    let (core, events) = server.core();
    drain(events);

    for name in ["", "a b", "a:b", "a.b", "-x", "$(id)", "#{pane_id}"] {
        let response = core.request(open_request(name, "true")).await;
        assert!(
            is_error(&response, ErrorCode::Invalid),
            "{name:?}: {response:?}"
        );
    }
    assert_eq!(sessions(&core).await, Vec::<String>::new());
}

#[tokio::test]
async fn without_tmux_a_session_is_an_error_and_there_are_no_sessions() {
    let directory = tempfile::tempdir().unwrap();
    let (core, events) = Core::start(CoreOptions {
        tmux: TmuxServer {
            program: "/nonexistent/mimir-test-tmux".into(),
            socket: TmuxSocket::Path(directory.path().join("tmux.socket")),
        },
        ..CoreOptions::default()
    });
    drain(events);

    let response = core.request(open_request("pane-1", "true")).await;

    assert!(is_error(&response, ErrorCode::Spawn), "{response:?}");
    assert_eq!(sessions(&core).await, Vec::<String>::new());
    let panes = core.request(Request::ListPanes {}).await;
    assert_eq!(panes, Response::Panes { panes: Vec::new() });
}

#[tokio::test]
async fn a_server_that_was_never_started_has_no_sessions() {
    let Some(server) = Server::start() else {
        return;
    };
    let (core, events) = server.core();
    drain(events);

    assert_eq!(sessions(&core).await, Vec::<String>::new());
}
