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

#[path = "core_tmux/described.rs"]
mod described;
#[path = "core_tmux/detaching.rs"]
mod detaching;
#[path = "core_tmux/opened_anew.rs"]
mod opened_anew;
#[path = "core_tmux/pasting.rs"]
mod pasting;
#[path = "core_tmux/sessions.rs"]
mod sessions;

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
        mimir_testkit::programs::need("tmux")?;
        Some(Self {
            directory: tempfile::tempdir().expect("a temporary directory"),
        })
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
        let request = Request::ReadPane {
            pane,
            scope: ReadScope::Screen,
            lines: None,
            since: None,
        };
        match core.request(request).await {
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

/// The sessions of the server once this one is among them, or as they are
/// after a while: the answer to a reopen comes as the pane starts, and tmux
/// makes the session a moment later.
async fn sessions_once_there(core: &Core, session: &str) -> Vec<String> {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        let listed = sessions(core).await;
        if listed.iter().any(|name| name == session) || tokio::time::Instant::now() > deadline {
            return listed;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Takes the events so that the panes never wait for their client.
fn drain(mut events: Receiver<Event>) {
    tokio::spawn(async move { while events.recv().await.is_some() {} });
}

fn is_error(response: &Response, expected: ErrorCode) -> bool {
    matches!(response, Response::Error { code, .. } if *code == expected)
}

async fn panes(core: &Core) -> Vec<PaneId> {
    match core.request(Request::ListPanes {}).await {
        Response::Panes { panes } => panes,
        other => panic!("no panes: {other:?}"),
    }
}

/// Makes a session on the tmux server at this socket behind the core's
/// back, as the user would with tmux itself.
fn make_session(socket: &std::path::Path, name: &str) {
    let made = std::process::Command::new("tmux")
        .arg("-S")
        .arg(socket)
        .args(["-f", "/dev/null", "new-session", "-d", "-s", name])
        .arg(format!("{WATCHDOG}sleep 600"))
        .env_remove("TMUX")
        .output()
        .expect("tmux runs");
    assert!(made.status.success(), "{made:?}");
}

async fn without_pane(core: &Core) -> Vec<String> {
    match core.request(Request::ListSessionsWithoutPane {}).await {
        Response::Sessions { sessions } => sessions,
        other => panic!("no sessions: {other:?}"),
    }
}

/// Ends the tmux server of the test with all its sessions, as a restart of
/// the machine does.
fn restart_the_machine(server: &Server) {
    let _ = std::process::Command::new("tmux")
        .arg("-S")
        .arg(server.socket())
        .args(["-f", "/dev/null", "kill-server"])
        .env_remove("TMUX")
        .output();
}

/// When the session of a pane was made, as the core tells it.
async fn made(core: &Core, pane: PaneId) -> (Option<String>, Option<u64>) {
    let asked = core.request(Request::SessionMade { pane });
    match timeout(PATIENCE, asked).await.expect("answers in time") {
        Response::SessionMade { session, created } => (session, created),
        other => panic!("no answer about the session: {other:?}"),
    }
}
