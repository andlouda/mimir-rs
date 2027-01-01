//! Panes in boxes on a tmux server, as the core opens them (`docs/SPEC.md`,
//! "Laufzeit eines Panes"): what one pane reaches of another, and what Mimir
//! still sees of a program behind its box. tmux is a real one with a socket
//! of its own; without it, or on a machine that makes no box, the tests say
//! a skip.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use mimir_core::host::{Host, LocalHost, Session, SessionSpec, Wanted};
use mimir_core::pane_box::Boxes;
use mimir_core::pty::PtySize;
use mimir_core::{TmuxServer, TmuxSocket};
use mimir_proto::PaneRuntime;
use mimir_testkit::programs::running_with;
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
        let below = Path::new(env!("CARGO_TARGET_TMPDIR"));
        let directory = tempfile::tempdir_in(below).expect("a directory");
        if directory.path().as_os_str().len() > 100 {
            skip("the build directory has too long a path for a socket of tmux");
            return None;
        }
        let place = Self {
            _tmux: Guard::in_target(below, directory.path().join("s")),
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
    let there = "echo here; echo x > other-is-there; sleep 600";
    let _other = place.open(&host, "other", there, PaneRuntime::Box);
    // Or the answer is about a session nobody has made yet (red on x86-64 on
    // 1 January 2027).
    place.written("other-is-there").await;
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
    // Whose word counts for whom it connected (`mimir_core::arrived`): the
    // first processes of these two, and of no other. Fails if a pane without
    // a box is among them, or one from an earlier run is not.
    let mut boxed = Vec::new();
    for session in ["boxed", "lines"] {
        let first = host.first_process(session).await.expect("an answer");
        boxed.push(first.expect("a process"));
    }
    let mut known = host.boxed_processes().await.expect("an answer");
    boxed.sort_unstable();
    known.sort_unstable();
    assert_eq!(known, boxed);
}

/// Finding A8, where it was open: tmux ends a session with a hang-up and
/// nothing more. Fails if a program that does not care about it runs on
/// without its pane: take the end after `AFTER_THE_TERMINAL` out of `between`
/// in `relay.rs`.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_ignores_the_hang_up_ends_with_its_session() {
    let Some((place, host)) = Place::new() else {
        return;
    };
    let word = format!("7{}", std::process::id());
    let script = format!("trap '' HUP TERM INT; echo x > ready; exec sleep {word}");
    let _session = place.open(&host, "stubborn", &script, PaneRuntime::Box);
    place.written("ready").await;
    let began = Instant::now();
    while running_with(&word) == 0 {
        assert!(began.elapsed() < PATIENCE, "it never became `sleep`");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    host.end_session("stubborn").await.expect("ended");
    let began = Instant::now();
    while running_with(&word) > 0 {
        let long = began.elapsed() > Duration::from_secs(3);
        assert!(!long, "it runs on without its session");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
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
        assert!(
            began.elapsed() < PATIENCE,
            "the shell does not count as waiting"
        );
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
        assert!(
            began.elapsed() < PATIENCE,
            "the shell still counts as waiting"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Boxes are what is set, and none can be made for a reason that is not the
/// machine's (here Mimir's program is no program). Fails if a session that runs
/// already cannot be entered then, which needs no box, or if a session that is
/// not there is made without one.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_that_runs_is_entered_also_where_no_box_can_be_made() {
    let Some((place, host)) = Place::new() else {
        return;
    };
    let _runs = place.open(&host, "runs", "sleep 600", PaneRuntime::Plain);
    let began = Instant::now();
    while host.runtime_of("runs").await.expect("an answer").is_none() {
        assert!(began.elapsed() < PATIENCE, "no session");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let program = place.directory.path().join("no-program");
    std::fs::write(&program, "no program").expect("written");
    let server = TmuxServer {
        socket: TmuxSocket::Path(place.socket()),
        ..TmuxServer::default()
    };
    let broken = LocalHost::new("/bin/sh".into(), server, Vec::new())
        .boxes(Arc::new(Boxes::new(program, |_| None)));
    let enters = |session: &str| {
        let spec = SessionSpec {
            session: Some(session.to_owned()),
            command: None,
            directory: Some(place.directory.path().to_owned()),
            size: PtySize {
                columns: 80,
                rows: 24,
            },
            scrollback: 100,
            isolated: false,
        };
        broken.open_in(spec, None, Wanted::AsSet(PaneRuntime::Box))
    };
    assert!(enters("runs").is_ok());
    assert!(matches!(
        enters("not-there").err(),
        Some(mimir_core::host::HostError::NoBox(_))
    ));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(host.sessions().await, ["runs"]);
}
