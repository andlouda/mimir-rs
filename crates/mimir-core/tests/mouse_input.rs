//! A mouse report that the window sends as input reaches the program in
//! the pane byte for byte (docs/SPEC.md, "Maus beim Agenten"): in a pane
//! of its own and in a pane whose program runs in Mimir's tmux session.
//! tmux takes input through `send-keys -H`, as keys and not as a mouse,
//! so it passes the report on to the program unread.
//!
//! The program is a small script that asks for the mouse the way tmux, vim
//! or an agent does, then writes exactly the bytes it is given into a file.
//! tmux is a real one, on a socket of its own in a temporary directory;
//! the user's tmux is never touched. Without tmux on the machine that test
//! says so and does nothing.

use std::path::{Path, PathBuf};
use std::time::Duration;

use mimir_core::{Core, CoreOptions, TmuxServer, TmuxSocket};
use mimir_proto::{Event, PaneId, ReadScope, Request, Response};
use tokio::sync::mpsc::Receiver;

/// Ends a script and everything it started after ten minutes, in case a
/// test run is interrupted and cannot end its tmux server.
const WATCHDOG: &str = "(sleep 600; kill -HUP 0) >/dev/null 2>&1 & ";

/// A press and a release of the left button at the cell 6,4, in the SGR
/// encoding: what the pane view sends for a click there.
const CLICK: &[u8] = b"\x1b[<0;6;4M\x1b[<0;6;4m";

/// A script that asks for clicks in the SGR encoding, says `ready`, takes
/// exactly `count` bytes as they come, puts them into `file` and says
/// `taken`. `stty raw` keeps the terminal from changing or holding back
/// any of them.
fn mouse_taker(file: &Path, count: usize) -> String {
    format!(
        "{WATCHDOG}printf '\\033[?1000h\\033[?1006h'; stty raw -echo; printf ready; \
         dd bs=1 count={count} of='{}' 2>/dev/null; printf taken; sleep 600",
        file.display()
    )
}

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

async fn open(core: &Core, session: Option<&str>, script: String) -> PaneId {
    let request = Request::OpenPane {
        command: Some(vec!["/bin/sh".into(), "-c".into(), script]),
        directory: None,
        session: session.map(Into::into),
        columns: 80,
        rows: 24,
    };
    match core.request(request).await {
        Response::PaneOpened { pane } => pane,
        other => panic!("the pane did not open: {other:?}"),
    }
}

/// Reads the screen of a pane until it contains `needle`.
async fn screen_shows(core: &Core, pane: PaneId, needle: &str) {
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
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the screen never showed {needle:?}, but {text:?}");
}

/// Takes the events so that the panes never wait for their client.
fn drain(mut events: Receiver<Event>) {
    tokio::spawn(async move { while events.recv().await.is_some() {} });
}

/// Opens the taker, sends it a click as the window does and returns what
/// it took.
async fn click_into(core: &Core, session: Option<&str>, file: &Path) -> Vec<u8> {
    let pane = open(core, session, mouse_taker(file, CLICK.len())).await;
    screen_shows(core, pane, "ready").await;

    let response = core
        .request(Request::Input {
            pane,
            bytes: CLICK.to_vec(),
        })
        .await;
    assert_eq!(response, Response::Done);

    screen_shows(core, pane, "taken").await;
    std::fs::read(file).expect("the program wrote what it took")
}

#[tokio::test]
async fn a_click_reaches_a_program_in_a_pane_of_its_own_unchanged() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let file = directory.path().join("taken");
    let (core, events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        ..CoreOptions::default()
    });
    drain(events);

    assert_eq!(click_into(&core, None, &file).await, CLICK);
}

#[tokio::test]
async fn a_click_reaches_a_program_in_a_tmux_session_unchanged() {
    let Some(server) = Server::start() else {
        return;
    };
    let file = server.directory.path().join("taken");
    let (core, events) = server.core();
    drain(events);

    assert_eq!(click_into(&core, Some("mouse-1"), &file).await, CLICK);
}
