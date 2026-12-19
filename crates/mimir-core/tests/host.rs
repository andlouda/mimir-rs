//! The one interface through which the core starts programs and asks about
//! the machine they run on, and its implementation for this machine. tmux
//! is a real one on a socket of its own in a temporary directory; without
//! tmux installed the tests that need it say so and do nothing.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use mimir_core::host::{Answer, Capabilities, Host, HostError, LocalHost, Session, SessionSpec};
use mimir_core::pty::{PtyEvent, PtySize};
use mimir_core::{Core, CoreOptions, TmuxServer, TmuxSocket};
use mimir_proto::{ErrorCode, Request, Response};
use tokio::time::timeout;

const PATIENCE: Duration = Duration::from_secs(20);
const SIZE: PtySize = PtySize {
    columns: 80,
    rows: 24,
};
/// Ends a script and everything it started after ten minutes, in case a
/// test run is interrupted and cannot end its tmux server.
const WATCHDOG: &str = "(sleep 600; kill -HUP 0) >/dev/null 2>&1 & ";

/// A directory with the socket of a tmux server for one test, ended with
/// the test.
struct Place {
    directory: tempfile::TempDir,
}

impl Place {
    fn new() -> Self {
        Self {
            directory: tempfile::tempdir().expect("a temporary directory"),
        }
    }

    fn socket(&self) -> PathBuf {
        self.directory.path().join("tmux.socket")
    }

    fn host(&self) -> LocalHost {
        LocalHost::new(
            "/bin/sh".into(),
            TmuxServer {
                socket: TmuxSocket::Path(self.socket()),
                ..TmuxServer::default()
            },
            Vec::new(),
        )
    }

    fn host_without_tmux(&self) -> LocalHost {
        LocalHost::new(
            "/bin/sh".into(),
            TmuxServer {
                program: "/nonexistent/mimir-test-tmux".into(),
                socket: TmuxSocket::Path(self.socket()),
            },
            Vec::new(),
        )
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::process::Command::new("tmux")
            .arg("-S")
            .arg(self.socket())
            .args(["-f", "/dev/null", "kill-server"])
            .output();
    }
}

fn tmux_is_installed() -> bool {
    let installed = std::process::Command::new("tmux")
        .arg("-V")
        .output()
        .is_ok();
    if !installed {
        eprintln!("skipped: tmux is not installed");
    }
    installed
}

fn script(session: Option<&str>, script: &str) -> SessionSpec {
    SessionSpec {
        session: session.map(str::to_owned),
        command: Some(vec![
            "/bin/sh".into(),
            "-c".into(),
            format!("{WATCHDOG}{script}"),
        ]),
        directory: None,
        size: SIZE,
        scrollback: 1000,
    }
}

/// Reads output until it contains `needle`.
async fn output_until(events: &mut tokio::sync::mpsc::Receiver<PtyEvent>, needle: &str) -> String {
    let mut output = Vec::new();
    loop {
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(PtyEvent::Output(bytes))) => {
                output.extend_from_slice(&bytes);
                let text = String::from_utf8_lossy(&output).into_owned();
                if text.contains(needle) {
                    return text;
                }
            }
            other => panic!(
                "waiting for {needle:?}, got {other:?} after {:?}",
                String::from_utf8_lossy(&output)
            ),
        }
    }
}

#[tokio::test]
async fn this_machine_has_a_name_and_says_what_it_can_do() {
    let place = Place::new();

    let name = place.host().name();
    let without = place.host_without_tmux().capabilities().await;

    assert!(!name.trim().is_empty());
    assert!(!name.contains('\n'));
    // Without tmux nothing can be taken up again. What is not built yet is
    // not claimed either.
    assert!(!without.resume);
    assert!(!without.hooks && !without.read_files && !without.upload && !without.run);
    if tmux_is_installed() {
        assert!(place.host().capabilities().await.resume);
    }
}

#[tokio::test]
async fn a_program_without_a_session_runs_and_ends_with_its_pane() {
    let place = Place::new();
    let host = place.host_without_tmux();

    let mut session = host
        .open(script(None, "printf 'process %s here' $$; sleep 600"))
        .expect("a plain program needs no tmux");

    let output = output_until(&mut session.events, " here").await;
    let process: u32 = output
        .split_whitespace()
        .nth(1)
        .and_then(|number| number.parse().ok())
        .unwrap_or_else(|| panic!("no process number in {output:?}"));
    let running = std::path::PathBuf::from(format!("/proc/{process}"));
    assert!(running.exists());

    session.end();

    let gone = async {
        while running.exists() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    timeout(PATIENCE, gone)
        .await
        .expect("the program ends with its pane");
    assert_eq!(host.sessions().await, Vec::<String>::new());
}

#[tokio::test]
async fn a_session_outlives_its_pane_is_listed_and_can_be_ended_without_one() {
    if !tmux_is_installed() {
        return;
    }
    let place = Place::new();
    let host = place.host();
    let mut session = host
        .open(script(Some("pane-4"), "printf 'in a session'; sleep 600"))
        .unwrap();
    output_until(&mut session.events, "in a session").await;

    // The pane goes, the program stays.
    session.leave();
    let listed = async {
        loop {
            let sessions = host.sessions().await;
            if sessions == ["pane-4"] {
                return sessions;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    assert_eq!(timeout(PATIENCE, listed).await.unwrap(), ["pane-4"]);

    // A session nobody shows can still be ended, by its name.
    host.end_session("pane-4").await.unwrap();
    assert_eq!(host.sessions().await, Vec::<String>::new());
    // Ending what is not there is no failure: it is gone either way.
    host.end_session("pane-4").await.unwrap();
}

#[tokio::test]
async fn a_session_is_refused_where_none_can_be_kept() {
    let place = Place::new();
    let host = place.host_without_tmux();

    let refused = host.open(script(Some("pane-1"), "sleep 600"));

    assert!(
        matches!(refused, Err(HostError::Spawn(_))),
        "{:?}",
        refused.err()
    );
    assert_eq!(host.sessions().await, Vec::<String>::new());
}

#[tokio::test]
async fn names_that_tmux_would_read_as_something_else_are_refused() {
    let place = Place::new();
    let host = place.host();

    for name in ["", "a b", "a:b", "a.b", "=x", "-x", "x\n", "é", "a;", "$1"] {
        let refused = host.open(script(Some(name), "sleep 600"));
        assert!(
            matches!(refused, Err(HostError::Invalid(_))),
            "{name:?}: {:?}",
            refused.err()
        );
        assert!(
            matches!(host.end_session(name).await, Err(HostError::Invalid(_))),
            "{name:?}"
        );
    }
}

#[tokio::test]
async fn what_is_not_built_yet_is_refused_and_says_so() {
    let place = Place::new();
    let host = place.host();

    let upload = host
        .upload(std::path::Path::new("/tmp/a"), "b")
        .await
        .unwrap_err();
    let read = host.read_file("/etc/hostname").await.unwrap_err();
    let run = host.run(&["true".to_owned()]).await.unwrap_err();

    for refused in [upload, read, run] {
        assert!(matches!(refused, HostError::NotSupported(_)), "{refused:?}");
    }
}

/// A host that counts what is asked of it and lets this machine do it,
/// except for sessions, which it says it cannot keep.
struct Counting {
    machine: LocalHost,
    opened: AtomicUsize,
    listed: AtomicUsize,
    asked: AtomicUsize,
}

impl Host for Counting {
    fn name(&self) -> String {
        "counting".to_owned()
    }

    fn capabilities(&self) -> Answer<'_, Capabilities> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        Box::pin(async {
            Capabilities {
                read_files: true,
                ..Capabilities::default()
            }
        })
    }

    fn open(&self, spec: SessionSpec) -> Result<Session, HostError> {
        self.opened.fetch_add(1, Ordering::SeqCst);
        if spec.session.is_some() {
            return Err(HostError::NotSupported("keep sessions"));
        }
        self.machine.open(spec)
    }

    fn sessions(&self) -> Answer<'_, Vec<String>> {
        self.listed.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { vec!["from-the-host".to_owned()] })
    }

    fn end_session<'a>(&'a self, name: &'a str) -> Answer<'a, Result<(), HostError>> {
        self.machine.end_session(name)
    }
}

#[tokio::test]
async fn the_core_reaches_the_machine_only_through_its_host() {
    let place = Place::new();
    let host = Arc::new(Counting {
        machine: place.host_without_tmux(),
        opened: AtomicUsize::new(0),
        listed: AtomicUsize::new(0),
        asked: AtomicUsize::new(0),
    });
    let options = CoreOptions {
        shell: "/bin/sh".into(),
        ..CoreOptions::default()
    };
    let (core, mut events) = Core::start_on(options, host.clone());
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    let open = |session: Option<&str>| Request::OpenPane {
        command: Some(vec![
            "/bin/sh".into(),
            "-c".into(),
            format!("{WATCHDOG}sleep 600"),
        ]),
        directory: None,
        session: session.map(str::to_owned),
        columns: 80,
        rows: 24,
    };

    // A program is started by the host.
    let opened = core.request(open(None)).await;
    assert!(matches!(opened, Response::PaneOpened { .. }), "{opened:?}");
    assert_eq!(host.opened.load(Ordering::SeqCst), 1);

    // What the host cannot do is an answer, not a pane.
    match core.request(open(Some("pane-1"))).await {
        Response::Error { code, message } => {
            assert_eq!(code, ErrorCode::Invalid);
            assert_eq!(message, "this host cannot keep sessions");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(host.opened.load(Ordering::SeqCst), 2);

    // Sessions, the name and what the host can do come from the host.
    assert_eq!(
        core.request(Request::ListSessions {}).await,
        Response::Sessions {
            sessions: vec!["from-the-host".to_owned()]
        }
    );
    match core.request(Request::Host {}).await {
        Response::Host { name, capabilities } => {
            assert_eq!(name, "counting");
            assert!(capabilities.read_files && !capabilities.resume);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(host.listed.load(Ordering::SeqCst), 1);
    assert_eq!(host.asked.load(Ordering::SeqCst), 1);

    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}
