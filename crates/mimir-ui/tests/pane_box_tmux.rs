//! Panes in boxes on a tmux server, as the core opens them (`docs/SPEC.md`,
//! "Laufzeit eines Panes"): what one pane reaches of another, and what Mimir
//! still sees of a program behind its box. tmux is a real one with a socket
//! of its own; without it, or on a machine that makes no box, the tests say
//! a skip.

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use mimir_core::host::{Host, LocalHost, Session, SessionSpec, Wanted};
use mimir_core::pane_box::Boxes;
use mimir_core::pty::PtySize;
use mimir_core::{TmuxServer, TmuxSocket};
use mimir_proto::PaneRuntime;
use mimir_testkit::skip;
use mimir_testkit::tmux::Guard;

const PATIENCE: Duration = Duration::from_secs(20);

struct Place {
    /// Before the directory: it ends the server whose socket lies there.
    _tmux: Guard,
    directory: tempfile::TempDir,
}

impl Place {
    /// `None`, said as a skip, where the machine lacks something.
    fn new() -> Option<(Self, LocalHost)> {
        mimir_testkit::programs::need("tmux")?;
        // Not below `/tmp`: a box has one of its own. The path of a socket has
        // room for 107 bytes, so its name is short.
        let directory =
            tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("a directory");
        if directory.path().as_os_str().len() > 100 {
            skip("the build directory has too long a path for a socket of tmux");
            return None;
        }
        let place = Self {
            _tmux: Guard::at(directory.path().join("s")),
            directory,
        };
        let home = place.directory.path().to_str().expect("a text").to_owned();
        let boxes = Boxes::new(PathBuf::from(env!("CARGO_BIN_EXE_mimir")), |name| {
            (name == "HOME").then(|| home.clone())
        })
        .hiding_server(place.socket());
        if let Err(why) = boxes.can() {
            // Only the machine's own no is a reason to skip.
            assert!(why.is_machines(), "a box failed: {}", why.word());
            skip(&format!("this machine makes no box: {}", why.word()));
            return None;
        }
        let server = TmuxServer {
            socket: TmuxSocket::Path(place.socket()),
            ..TmuxServer::default()
        };
        let host = LocalHost::new("/bin/sh".into(), server, Vec::new()).boxes(Arc::new(boxes));
        Some((place, host))
    }

    fn socket(&self) -> PathBuf {
        self.directory.path().join("s")
    }

    /// Opens a session whose program is this script.
    fn open(&self, host: &LocalHost, session: &str, script: &str, runtime: PaneRuntime) -> Session {
        let spec = SessionSpec {
            session: Some(session.to_owned()),
            command: Some(["/bin/sh", "-c", script].map(str::to_owned).to_vec()),
            directory: Some(self.directory.path().to_owned()),
            size: PtySize {
                columns: 80,
                rows: 24,
            },
            scrollback: 100,
            isolated: false,
        };
        host.open_in(spec, None, Wanted::Exactly(runtime))
            .expect("a session")
    }

    /// Waits for a file a script writes, and reads it.
    async fn written(&self, name: &str) -> String {
        let file = self.directory.path().join(name);
        let began = Instant::now();
        loop {
            if let Ok(text) = std::fs::read_to_string(&file) {
                if text.ends_with('\n') {
                    return text;
                }
            }
            assert!(began.elapsed() < PATIENCE, "{name} was not written");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

/// The rule itself: from a pane in a box, tmux does not reach another pane;
/// from one without a box it does, which shows that the question is a real
/// one.
///
/// Fails if the socket of the server is not hidden: take the loop over
/// `bases.tmux` out of `pane_box/plan.rs`.
#[tokio::test(flavor = "multi_thread")]
async fn tmux_reaches_another_pane_only_from_a_pane_without_a_box() {
    let Some((place, host)) = Place::new() else {
        return;
    };
    let _other = place.open(&host, "other", "echo here; sleep 600", PaneRuntime::Box);
    let socket = place.socket();
    let asks = |file: &str| {
        format!(
            "tmux -S '{}' capture-pane -p -t other >/dev/null 2>&1; echo $? > {file}.new; \
             mv {file}.new {file}; sleep 600",
            socket.display()
        )
    };
    let _plain = place.open(&host, "plain", &asks("from-plain"), PaneRuntime::Plain);
    assert_eq!(place.written("from-plain").await, "0\n");
    let _boxed = place.open(&host, "boxed", &asks("from-box"), PaneRuntime::Box);
    assert_eq!(place.written("from-box").await, "1\n");
}

/// Fails if a session that is taken up again is given out for one in a box
/// without tmux having started it so, or the other way round.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_session_runs_in_is_known_from_the_server_that_keeps_it() {
    let Some((place, host)) = Place::new() else {
        return;
    };
    let script = "echo x > ready; sleep 600";
    let boxed = place.open(&host, "boxed", script, PaneRuntime::Box);
    place.written("ready").await;
    // Mimir goes and comes again.
    boxed.leave();
    let also = "echo x > also; sleep 600";
    let _plain = place.open(&host, "plain", also, PaneRuntime::Plain);
    place.written("also").await;
    let said = |session: &'static str| host.runtime_of(session);
    assert_eq!(said("boxed").await.unwrap(), Some(PaneRuntime::Box));
    assert_eq!(said("plain").await.unwrap(), Some(PaneRuntime::Plain));
    assert_eq!(said("nobody").await.unwrap(), None);
    // Finding B4: a command with a line break is one command, also where the
    // second line reads like another.
    let lines = "echo x > lines\nsleep 600";
    let _lines = place.open(&host, "lines", lines, PaneRuntime::Box);
    let fake = "echo x > fake\n: /x/mimir box ; sleep 600";
    let _fake = place.open(&host, "fake", fake, PaneRuntime::Plain);
    place.written("lines").await;
    place.written("fake").await;
    assert_eq!(said("lines").await.unwrap(), Some(PaneRuntime::Box));
    assert_eq!(said("fake").await.unwrap(), Some(PaneRuntime::Plain));
}

/// Fails if Mimir asks the box instead of the program in it: the box works
/// in `/`, and is no shell that could wait.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_is_seen_through_its_box() {
    let Some((place, host)) = Place::new() else {
        return;
    };
    let script = "stty -icanon -echo; echo x > ready; read -r line; sleep 600";
    let _session = place.open(&host, "boxed", script, PaneRuntime::Box);
    place.written("ready").await;
    let first = host
        .first_process("boxed")
        .await
        .unwrap()
        .expect("the first process");
    let works_in = host.working_directory(first).await.unwrap();
    let directory = std::fs::canonicalize(place.directory.path()).expect("a path");
    assert_eq!(works_in.as_deref(), directory.to_str());
    // A shell that reads a line in a terminal set as a line editor sets it. It
    // says `ready` a moment before it reads.
    let began = Instant::now();
    while host.shell_waits(first).await.unwrap() != Some(true) {
        assert!(began.elapsed() < PATIENCE, "the shell does not count as waiting");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // Once another program is in front, nobody waits.
    let typed = Command::new("tmux")
        .arg("-S")
        .arg(place.socket())
        .args(["-f", "/dev/null", "send-keys", "-t", "boxed", "x", "Enter"])
        .status()
        .expect("tmux");
    assert!(typed.success());
    let began = Instant::now();
    while host.shell_waits(first).await.unwrap() == Some(true) {
        assert!(began.elapsed() < PATIENCE, "the shell still counts as waiting");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
