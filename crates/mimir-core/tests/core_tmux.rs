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

/// A script that says `ready`, then takes exactly `count` bytes as they
/// come, puts them into `file` and says `taken`. With `marks` it asks for
/// pasted text to be marked first.
fn taker(file: &std::path::Path, count: usize, marks: bool) -> String {
    let ask = if marks { r"printf '\033[?2004h'; " } else { "" };
    format!(
        "{ask}stty raw -echo; printf ready; dd bs=1 count={count} of='{}' 2>/dev/null; \
         printf taken; sleep 600",
        file.display()
    )
}

async fn paste(core: &Core, pane: PaneId, text: &str, confirmed: bool) -> Response {
    core.request(Request::Paste {
        pane,
        text: text.into(),
        confirmed,
    })
    .await
}

#[tokio::test]
async fn a_paste_into_a_session_has_the_marks_the_program_asked_for() {
    let Some(server) = Server::start() else {
        return;
    };
    let file = server.directory.path().join("taken");
    let expected = b"\x1b[200~one\rtwo\x1b[201~";
    let (core, events) = server.core();
    drain(events);
    let pane = open(&core, "pane-1", &taker(&file, expected.len(), true)).await;
    screen_shows(&core, pane, "ready").await;

    // The program was seen asking for the marks: no question.
    assert_eq!(paste(&core, pane, "one\ntwo", false).await, Response::Done);

    screen_shows(&core, pane, "taken").await;
    assert_eq!(std::fs::read(&file).unwrap(), expected);
}

#[tokio::test]
async fn after_coming_back_to_a_session_a_paste_of_lines_asks_first_and_still_has_the_marks() {
    let Some(server) = Server::start() else {
        return;
    };
    let file = server.directory.path().join("taken");
    let expected = b"\x1b[200~one\rtwo\x1b[201~";
    let (core, events) = server.core();
    drain(events);
    let pane = open(&core, "pane-1", &taker(&file, expected.len(), true)).await;
    screen_shows(&core, pane, "ready").await;
    timeout(PATIENCE, core.stop()).await.expect("stops in time");

    let (core, events) = server.core();
    drain(events);
    let pane = open(&core, "pane-1", "true").await;
    screen_shows(&core, pane, "ready").await;

    // This core never saw the program ask for the marks, and tmux does not
    // say. So it asks before it pastes lines.
    assert_eq!(
        paste(&core, pane, "one\ntwo", false).await,
        Response::PasteNeedsConfirmation
    );
    assert!(!file.exists() || std::fs::read(&file).unwrap().is_empty());

    // tmux knows what the program asked for, and marks the text.
    assert_eq!(paste(&core, pane, "one\ntwo", true).await, Response::Done);
    screen_shows(&core, pane, "taken").await;
    assert_eq!(std::fs::read(&file).unwrap(), expected);
}

#[tokio::test]
async fn a_paste_into_a_session_whose_program_wants_no_marks_has_none() {
    let Some(server) = Server::start() else {
        return;
    };
    let file = server.directory.path().join("taken");
    let expected = b"one\rtwo\tthree";
    let (core, events) = server.core();
    drain(events);
    let pane = open(&core, "pane-1", &taker(&file, expected.len(), false)).await;
    screen_shows(&core, pane, "ready").await;

    assert_eq!(
        paste(&core, pane, "one\ntwo\tthree", false).await,
        Response::PasteNeedsConfirmation
    );
    // Control characters never reach the program, with or without tmux.
    assert_eq!(
        paste(&core, pane, "one\r\ntwo\x1b\tthree\x03", true).await,
        Response::Done
    );

    screen_shows(&core, pane, "taken").await;
    assert_eq!(std::fs::read(&file).unwrap(), expected);
}

#[tokio::test]
async fn a_paste_of_nothing_into_a_session_is_done_at_once() {
    let Some(server) = Server::start() else {
        return;
    };
    let (core, events) = server.core();
    drain(events);
    let pane = open(&core, "pane-1", "printf ready; sleep 600").await;
    screen_shows(&core, pane, "ready").await;

    assert_eq!(paste(&core, pane, "", false).await, Response::Done);
    assert_eq!(paste(&core, pane, "\x1b\x07", false).await, Response::Done);
}

#[tokio::test]
async fn the_core_says_what_its_host_is_called_and_can_do() {
    let Some(server) = Server::start() else {
        return;
    };
    let (core, events) = server.core();
    drain(events);

    match core.request(Request::Host {}).await {
        Response::Host { name, capabilities } => {
            assert!(!name.trim().is_empty());
            assert!(
                capabilities.resume,
                "tmux is installed: sessions can be kept"
            );
            assert!(!capabilities.hooks && !capabilities.upload);
        }
        other => panic!("no host: {other:?}"),
    }
}

async fn panes(core: &Core) -> Vec<PaneId> {
    match core.request(Request::ListPanes {}).await {
        Response::Panes { panes } => panes,
        other => panic!("no panes: {other:?}"),
    }
}

#[tokio::test]
async fn detaching_a_pane_leaves_its_session_running_and_listed() {
    let Some(server) = Server::start() else {
        return;
    };
    let (core, events) = server.core();
    drain(events);
    let script = r#"stty -echo; printf 'before the detach'; read line; printf ' got:%s.' "$line"; sleep 600"#;
    let pane = open(&core, "pane-3", script).await;
    screen_shows(&core, pane, "before the detach").await;

    let response = timeout(PATIENCE, core.request(Request::DetachPane { pane }))
        .await
        .expect("detaches in time");

    assert_eq!(response, Response::Done);
    // The pane is gone, the session is not.
    assert_eq!(panes(&core).await, Vec::<PaneId>::new());
    assert_eq!(sessions(&core).await, ["pane-3"]);
    // A pane for it later finds the program that ran on.
    let again = open(&core, "pane-3", "printf 'a second program'; sleep 600").await;
    let screen = screen_shows(&core, again, "before the detach").await;
    assert!(!screen.contains("a second program"), "{screen:?}");
    core.request(Request::Input {
        pane: again,
        bytes: b"still here\n".to_vec(),
    })
    .await;
    screen_shows(&core, again, "got:still here.").await;
}

#[tokio::test]
async fn a_pane_without_a_session_is_not_detached_and_stays() {
    let Some(server) = Server::start() else {
        return;
    };
    let (core, events) = server.core();
    drain(events);
    let opened = core
        .request(Request::OpenPane {
            command: Some(vec![
                "/bin/sh".into(),
                "-c".into(),
                format!("{WATCHDOG}printf ready; sleep 600"),
            ]),
            directory: None,
            session: None,
            columns: 80,
            rows: 24,
        })
        .await;
    let pane = match opened {
        Response::PaneOpened { pane } => pane,
        other => panic!("the pane did not open: {other:?}"),
    };
    screen_shows(&core, pane, "ready").await;

    let response = core.request(Request::DetachPane { pane }).await;

    // Its program would end with it: nothing is closed.
    assert!(is_error(&response, ErrorCode::Invalid), "{response:?}");
    assert_eq!(panes(&core).await, [pane]);
    screen_shows(&core, pane, "ready").await;
    // A pane that is not there is not there.
    let unknown = core
        .request(Request::DetachPane { pane: PaneId(999) })
        .await;
    assert!(is_error(&unknown, ErrorCode::UnknownPane), "{unknown:?}");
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

/// Whether the tmux server at this socket has a session of this name.
fn has_session(socket: &std::path::Path, name: &str) -> bool {
    std::process::Command::new("tmux")
        .arg("-S")
        .arg(socket)
        .args(["-f", "/dev/null", "has-session", "-t"])
        .arg(format!("={name}"))
        .env_remove("TMUX")
        .output()
        .is_ok_and(|output| output.status.success())
}

async fn without_pane(core: &Core) -> Vec<String> {
    match core.request(Request::ListSessionsWithoutPane {}).await {
        Response::Sessions { sessions } => sessions,
        other => panic!("no sessions: {other:?}"),
    }
}

#[tokio::test]
async fn a_detached_session_is_listed_as_one_without_a_pane() {
    let Some(server) = Server::start() else {
        return;
    };
    let (core, events) = server.core();
    drain(events);
    let shown = open(&core, "pane-2", "printf shown; sleep 600").await;
    let detached = open(&core, "pane-3", "printf detached; sleep 600").await;
    screen_shows(&core, shown, "shown").await;
    screen_shows(&core, detached, "detached").await;
    // A session that a pane shows has a pane.
    assert_eq!(without_pane(&core).await, Vec::<String>::new());

    let response = timeout(
        PATIENCE,
        core.request(Request::DetachPane { pane: detached }),
    )
    .await
    .expect("detaches in time");

    assert_eq!(response, Response::Done);
    assert_eq!(without_pane(&core).await, ["pane-3"]);
    // A pane for it takes it off the list again.
    let again = open(&core, "pane-3", "true").await;
    screen_shows(&core, again, "detached").await;
    assert_eq!(without_pane(&core).await, Vec::<String>::new());
}

#[tokio::test]
async fn only_sessions_of_mimirs_making_on_its_own_server_are_listed() {
    let Some(server) = Server::start() else {
        return;
    };
    let Some(other) = Server::start() else {
        return;
    };
    // Sessions of the user's own naming on Mimir's server, a name that
    // only looks like Mimir's, and one of Mimir's naming on another server.
    make_session(&server.socket(), "work");
    make_session(&server.socket(), "pane-07");
    make_session(&server.socket(), "pane-5");
    make_session(&other.socket(), "pane-6");
    let (core, events) = server.core();
    drain(events);

    assert_eq!(without_pane(&core).await, ["pane-5"]);
    // The list of all sessions still has them all: it is the server's.
    assert_eq!(sessions(&core).await, ["pane-07", "pane-5", "work"]);
}

#[tokio::test]
async fn a_session_without_a_pane_is_ended_but_never_one_of_the_user_or_one_a_pane_shows() {
    let Some(server) = Server::start() else {
        return;
    };
    make_session(&server.socket(), "work");
    make_session(&server.socket(), "pane-4");
    let (core, events) = server.core();
    drain(events);
    let shown = open(&core, "pane-1", "printf shown; sleep 600").await;
    screen_shows(&core, shown, "shown").await;

    // The user's session is not Mimir's to end.
    let refused = core
        .request(Request::EndSession {
            session: "work".into(),
        })
        .await;
    assert!(is_error(&refused, ErrorCode::Invalid), "{refused:?}");
    assert!(has_session(&server.socket(), "work"));
    // A session a pane shows is ended by closing the pane.
    let refused = core
        .request(Request::EndSession {
            session: "pane-1".into(),
        })
        .await;
    assert!(is_error(&refused, ErrorCode::Invalid), "{refused:?}");
    assert!(has_session(&server.socket(), "pane-1"));
    screen_shows(&core, shown, "shown").await;

    let ended = timeout(
        PATIENCE,
        core.request(Request::EndSession {
            session: "pane-4".into(),
        }),
    )
    .await
    .expect("ends in time");

    assert_eq!(ended, Response::Done);
    assert!(!has_session(&server.socket(), "pane-4"));
    assert_eq!(without_pane(&core).await, Vec::<String>::new());
    assert_eq!(sessions(&core).await, ["pane-1", "work"]);
}

// A restart of the machine (docs/SPEC.md, "Lokale Panes nach einem Neustart
// des Rechners"): the tmux server is gone with its sessions, and what the
// last run kept is opened anew.

/// A shell for the panes of a core that ends itself and everything it
/// started after ten minutes, like the scripts of the other tests: the
/// panes of these tests are opened without a command.
fn guarded_shell(server: &Server) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = server.directory.path().join("guarded-shell");
    std::fs::write(
        &path,
        format!("#!/bin/sh\n{WATCHDOG}\nexec /bin/sh \"$@\"\n"),
    )
    .expect("the shell is written");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
        .expect("the shell can be started");
    path
}

/// A core on the server of the test whose panes start the guarded shell.
fn core_with_shell(server: &Server, shell: &std::path::Path) -> (Core, Receiver<Event>) {
    Core::start(CoreOptions {
        shell: shell.to_owned(),
        tmux: TmuxServer {
            socket: TmuxSocket::Path(server.socket()),
            ..TmuxServer::default()
        },
        ..CoreOptions::default()
    })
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

/// A directory of the test, as the system names it (without links).
fn test_directory(server: &Server, name: &str) -> String {
    let path = server.directory.path().join(name);
    std::fs::create_dir_all(&path).expect("the directory is made");
    std::fs::canonicalize(&path)
        .expect("the directory has a name")
        .to_str()
        .expect("the name is text")
        .to_owned()
}

/// Asks where the shells of the sessions work until `session` is told,
/// and says where.
async fn directory_of(core: &Core, session: &str) -> String {
    let mut told = Vec::new();
    for _ in 0..200 {
        match core.request(Request::SessionDirectories {}).await {
            Response::SessionDirectories { directories } => told = directories,
            other => panic!("no directories: {other:?}"),
        }
        if let Some(place) = told.iter().find(|place| place.session == session) {
            return place.directory.clone();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the directory of {session} was never told, but {told:?}");
}

fn reopen_request(session: &str, directory: Option<&str>) -> Request {
    Request::ReopenPane {
        session: session.into(),
        directory: directory.map(str::to_owned),
        columns: 80,
        rows: 24,
        isolated: false,
    }
}

/// The rest of owner's decision D6 (docs/SPEC.md, "Kein gemeinsamer Verlauf
/// der Shell"), with a real bash and a home of its own: the shell of a pane
/// that was isolated in the last run and is opened anew reads no history
/// file and writes none. The same pane without isolation does both, so the
/// test would see it.
///
/// On the old code the isolated pane did both as well: `ReopenPane` did not
/// know that it was isolated.
#[tokio::test]
async fn the_shell_of_an_isolated_pane_opened_anew_reads_and_writes_no_history_file() {
    use std::os::unix::fs::PermissionsExt;
    let Some(server) = Server::start() else {
        return;
    };
    let home = test_directory(&server, "home");
    let history = PathBuf::from(&home).join(".bash_history");
    let before = "echo from-another-shell\n";
    let shell = server.directory.path().join("guarded-bash");
    std::fs::write(
        &shell,
        format!(
            "#!/bin/sh\n{WATCHDOG}\nHOME='{home}'; export HOME\nexec bash --norc --noprofile\n"
        ),
    )
    .expect("the shell is written");
    std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755))
        .expect("the shell can be started");
    let (core, events) = core_with_shell(&server, &shell);
    drain(events);

    for (session, isolated) in [("pane-1", true), ("pane-2", false)] {
        std::fs::write(&history, before).expect("the history of another shell");
        let request = Request::ReopenPane {
            session: session.to_owned(),
            directory: None,
            columns: 80,
            rows: 24,
            isolated,
        };
        let reopened = timeout(PATIENCE, core.request(request))
            .await
            .expect("answers in time");
        let Response::PaneReopened { pane, .. } = reopened else {
            panic!("not opened: {reopened:?}");
        };
        // What the shell knows of the commands of others.
        let typed = Request::Input {
            pane,
            bytes: b"history; echo typed-$((40 + 2))\n".to_vec(),
        };
        assert_eq!(core.request(typed).await, Response::Done);
        let shown = screen_shows(&core, pane, "typed-42").await;
        assert_eq!(
            shown.contains("from-another-shell"),
            !isolated,
            "{session}: {shown}"
        );
        // It ends as a shell does when the user leaves it: now it would
        // write.
        let typed = Request::Input {
            pane,
            bytes: b"exit\n".to_vec(),
        };
        assert_eq!(core.request(typed).await, Response::Done);
        for _ in 0..200 {
            if !sessions(&core).await.iter().any(|name| name == session) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(!sessions(&core).await.iter().any(|name| name == session));
        let after = std::fs::read_to_string(&history).expect("the file is there");
        if isolated {
            assert_eq!(after, before, "{session}");
        } else {
            assert!(after.contains("typed-$((40 + 2))"), "{session}: {after}");
        }
    }
}

#[tokio::test]
async fn a_session_lost_with_the_machine_is_made_anew_in_its_directory_and_said_to_be_new() {
    let Some(server) = Server::start() else {
        return;
    };
    let shell = guarded_shell(&server);
    let work = test_directory(&server, "work");
    let (core, events) = core_with_shell(&server, &shell);
    drain(events);
    let opened = core
        .request(Request::OpenPane {
            command: None,
            directory: Some(work.clone()),
            session: Some("pane-4".into()),
            columns: 80,
            rows: 24,
        })
        .await;
    let pane = match opened {
        Response::PaneOpened { pane } => pane,
        other => panic!("the pane did not open: {other:?}"),
    };
    // The shell's directory is told for its session and pane.
    assert_eq!(directory_of(&core, "pane-4").await, work);
    let told = match core.request(Request::SessionDirectories {}).await {
        Response::SessionDirectories { directories } => directories,
        other => panic!("no directories: {other:?}"),
    };
    assert_eq!(
        told,
        [mimir_proto::SessionDirectory {
            pane,
            session: "pane-4".into(),
            directory: work.clone(),
        }]
    );
    timeout(PATIENCE, core.stop()).await.expect("stops in time");

    restart_the_machine(&server);
    let (core, events) = core_with_shell(&server, &shell);
    drain(events);
    assert_eq!(sessions(&core).await, Vec::<String>::new());

    let reopened = timeout(
        PATIENCE,
        core.request(reopen_request("pane-4", Some(&work))),
    )
    .await
    .expect("answers in time");

    // A new program in a new session of the same name, in the directory it
    // was left in.
    assert!(
        matches!(
            reopened,
            Response::PaneReopened {
                anew: true,
                at_home: false,
                ..
            }
        ),
        "{reopened:?}"
    );
    assert_eq!(sessions_once_there(&core, "pane-4").await, ["pane-4"]);
    assert_eq!(directory_of(&core, "pane-4").await, work);
}

#[tokio::test]
async fn a_directory_that_is_gone_starts_the_new_session_at_home_and_says_so() {
    let Some(server) = Server::start() else {
        return;
    };
    let shell = guarded_shell(&server);
    let gone = format!("{}/gone", test_directory(&server, "was-here"));
    let (core, events) = core_with_shell(&server, &shell);
    drain(events);

    let reopened = timeout(
        PATIENCE,
        core.request(reopen_request("pane-2", Some(&gone))),
    )
    .await
    .expect("answers in time");

    assert!(
        matches!(
            reopened,
            Response::PaneReopened {
                anew: true,
                at_home: true,
                ..
            }
        ),
        "{reopened:?}"
    );
    assert_eq!(sessions_once_there(&core, "pane-2").await, ["pane-2"]);
    // Not where it cannot be.
    assert_ne!(directory_of(&core, "pane-2").await, gone);
}

#[tokio::test]
async fn a_session_that_is_there_after_all_is_shown_as_it_is_and_not_said_to_be_new() {
    let Some(server) = Server::start() else {
        return;
    };
    let shell = guarded_shell(&server);
    let (core, events) = core_with_shell(&server, &shell);
    drain(events);
    let pane = open(&core, "pane-6", "printf 'still the old one'; sleep 600").await;
    screen_shows(&core, pane, "still the old one").await;
    timeout(PATIENCE, core.stop()).await.expect("stops in time");

    let (core, events) = core_with_shell(&server, &shell);
    drain(events);
    let reopened = timeout(PATIENCE, core.request(reopen_request("pane-6", None)))
        .await
        .expect("answers in time");

    let pane = match reopened {
        Response::PaneReopened {
            pane,
            anew: false,
            at_home: false,
        } => pane,
        other => panic!("not shown as it is: {other:?}"),
    };
    screen_shows(&core, pane, "still the old one").await;
}

#[tokio::test]
async fn only_a_session_of_mimirs_making_that_no_pane_shows_is_opened_anew() {
    let Some(server) = Server::start() else {
        return;
    };
    let shell = guarded_shell(&server);
    let (core, events) = core_with_shell(&server, &shell);
    drain(events);
    let shown = open(&core, "pane-1", "printf shown; sleep 600").await;
    screen_shows(&core, shown, "shown").await;

    for refused in [
        reopen_request("work", None),
        reopen_request("pane-07", None),
        reopen_request("pane-1", None),
        // What the last run kept is data: only a plain absolute path.
        reopen_request("pane-3", Some("relative/path")),
        reopen_request("pane-3", Some("/tmp/a\nline")),
    ] {
        let response = core.request(refused.clone()).await;
        assert!(
            is_error(&response, ErrorCode::Invalid),
            "{refused:?}: {response:?}"
        );
    }
    // Nothing was opened.
    assert_eq!(panes(&core).await, [shown]);
    assert_eq!(sessions(&core).await, ["pane-1"]);
}

// What runs in a session of this machine without a pane, and since when.

async fn described_without_pane(core: &Core) -> Vec<mimir_proto::SessionOnHost> {
    match core.request(Request::DescribeSessionsWithoutPane {}).await {
        Response::SessionsOnHostDescribed {
            connected: true,
            sessions,
        } => sessions,
        other => panic!("no description: {other:?}"),
    }
}

#[tokio::test]
async fn a_session_of_this_machine_without_a_pane_says_what_runs_in_it_and_since_when() {
    let Some(server) = Server::start() else {
        return;
    };
    // The user's own session on Mimir's server is never described.
    make_session(&server.socket(), "work");
    let (core, events) = server.core();
    drain(events);
    let shown = open(&core, "pane-1", "printf shown; sleep 600").await;
    let detached = open(&core, "pane-2", "printf detached; sleep 600").await;
    screen_shows(&core, shown, "shown").await;
    screen_shows(&core, detached, "detached").await;
    let response = timeout(
        PATIENCE,
        core.request(Request::DetachPane { pane: detached }),
    )
    .await
    .expect("detaches in time");
    assert_eq!(response, Response::Done);

    let described = described_without_pane(&core).await;

    // The session a pane shows is not without one.
    assert_eq!(described.len(), 1, "{described:?}");
    let one = &described[0];
    assert_eq!(one.session, "pane-2");
    assert_eq!(one.program.as_deref(), Some("sleep"));
    let age = one.age_seconds.expect("the age is told");
    assert!(age < 600, "{age}");
    // The names are the same as without a description.
    assert_eq!(without_pane(&core).await, ["pane-2"]);
}

/// When the session of a pane was made, as the core tells it.
async fn made(core: &Core, pane: PaneId) -> (Option<String>, Option<u64>) {
    let asked = core.request(Request::SessionMade { pane });
    match timeout(PATIENCE, asked).await.expect("answers in time") {
        Response::SessionMade { session, created } => (session, created),
        other => panic!("no answer about the session: {other:?}"),
    }
}

#[tokio::test]
async fn when_a_session_was_made_tells_it_from_a_later_one_of_the_same_name() {
    let Some(server) = Server::start() else {
        return;
    };
    let (core, events) = server.core();
    drain(events);
    let pane = open(&core, "pane-1", "exec sleep 60").await;
    let first = made(&core, pane).await;
    assert_eq!(first.0.as_deref(), Some("pane-1"));
    assert!(first.1.is_some(), "tmux says when");
    timeout(PATIENCE, core.stop()).await.expect("stops in time");

    // Mimir starts again: the pane has another number, the session is the
    // same one.
    let (core, events) = server.core();
    drain(events);
    let pane = open(&core, "pane-1", "true").await;
    assert_eq!(made(&core, pane).await, first);
    timeout(PATIENCE, core.stop()).await.expect("stops in time");

    // The machine starts again: the name is the same, the session is not.
    // tmux counts in whole seconds.
    restart_the_machine(&server);
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let (core, events) = server.core();
    drain(events);
    let pane = open(&core, "pane-1", "exec sleep 60").await;
    let later = made(&core, pane).await;
    assert_eq!(later.0, first.0);
    assert!(later.1 > first.1, "{later:?} after {first:?}");

    // A pane that is not there has no session.
    assert!(matches!(
        core.request(Request::SessionMade { pane: PaneId(999) })
            .await,
        Response::Error { .. }
    ));
}

#[tokio::test]
async fn a_server_that_is_not_there_describes_no_session() {
    let Some(server) = Server::start() else {
        return;
    };
    let (core, events) = server.core();
    drain(events);

    assert_eq!(
        described_without_pane(&core).await,
        Vec::<mimir_proto::SessionOnHost>::new()
    );
}
