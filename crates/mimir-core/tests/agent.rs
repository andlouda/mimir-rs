//! The agent of a pane, as the core reports it: found among the processes
//! below the first process of the pane, with what its session file says.
//! The core asks the host for everything, through its one interface; the
//! host of these tests answers from what a test tells it, and starts the
//! programs of panes on this machine.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use mimir_core::host::{
    Answer, Capabilities, FileInfo, HomePath, Host, HostError, LocalHost, Session, SessionSpec,
};
use mimir_core::{Core, CoreOptions, TmuxServer, TmuxSocket};
use mimir_proto::{
    AgentKind, AgentPart, AgentReport, AgentStamp, AgentState, ErrorCode, PaneId, Request, Response,
};

/// Ends a program of a test if the test does not.
const WATCHDOG: &str = "(sleep 120; kill $$) & ";
/// The session file of the tests.
const SESSION: &str = "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10.jsonl";
/// Where Claude Code keeps the sessions of `/home/u/proj`.
const PROJECT: [&str; 3] = [".claude", "projects", "-home-u-proj"];

/// A prompt, an answer with a tool call, and the result of the tool: the
/// agent has called a tool and the file ends with its result.
const WORKING: &str = r#"{"type":"mode","mode":"default"}
{"type":"user","timestamp":"2026-09-15T10:00:00Z","message":{"role":"user","content":"find the bug"}}
{"type":"assistant","timestamp":"2026-09-15T10:00:05Z","message":{"id":"m1","stop_reason":"tool_use","content":[{"type":"text","text":"Looking at `parser.rs`."},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"cargo test"}}]}}
{"type":"user","timestamp":"2026-09-15T10:00:09Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}}
"#;

/// What the host of a test answers, as the test set it.
#[derive(Default)]
struct Script {
    /// The first process of the session of each name.
    sessions: HashMap<String, u32>,
    /// What `ps` would print.
    listing: String,
    /// Where each process works.
    directories: HashMap<u32, String>,
    /// The files below the home of the user, by the names of their place.
    files: HashMap<Vec<String>, Vec<FileInfo>>,
    /// What is in a file, by its names.
    contents: HashMap<Vec<String>, Vec<u8>>,
    /// Refuse every question about agents as something this host cannot do.
    cannot: bool,
    /// Answer with the processes of this machine and where they work,
    /// instead of with `listing` and `directories`.
    of_this_machine: bool,
}

/// A host that answers the questions about agents from a script and lets
/// this machine start the programs of panes.
struct Scripted {
    machine: LocalHost,
    script: Mutex<Script>,
    /// How often the end of a file was read.
    read: AtomicUsize,
}

impl Scripted {
    fn new() -> Arc<Self> {
        let tmux = TmuxServer {
            program: "tmux".into(),
            socket: TmuxSocket::Name("mimir-test-never-started".to_owned()),
        };
        Arc::new(Self {
            machine: LocalHost::new("/bin/sh".into(), tmux, Vec::new()),
            script: Mutex::new(Script::default()),
            read: AtomicUsize::new(0),
        })
    }

    fn set(&self, change: impl FnOnce(&mut Script)) {
        change(&mut self.script.lock().unwrap());
    }

    fn refusal(&self) -> Option<HostError> {
        self.script
            .lock()
            .unwrap()
            .cannot
            .then_some(HostError::NotSupported("say anything about agents"))
    }
}

impl Host for Scripted {
    fn name(&self) -> String {
        "scripted".to_owned()
    }

    fn capabilities(&self) -> Answer<'_, Capabilities> {
        Box::pin(async { Capabilities::default() })
    }

    fn open(&self, mut spec: SessionSpec) -> Result<Session, HostError> {
        // The session of a pane is only a name here: the program runs in a
        // terminal of its own, and the script says what "runs in" the
        // session.
        spec.session = None;
        self.machine.open(spec)
    }

    fn sessions(&self) -> Answer<'_, Vec<String>> {
        Box::pin(async { Vec::new() })
    }

    fn end_session<'a>(&'a self, _name: &'a str) -> Answer<'a, Result<(), HostError>> {
        Box::pin(async { Ok(()) })
    }

    fn first_process<'a>(&'a self, session: &'a str) -> Answer<'a, Result<Option<u32>, HostError>> {
        Box::pin(async move {
            match self.refusal() {
                Some(refusal) => Err(refusal),
                None => Ok(self.script.lock().unwrap().sessions.get(session).copied()),
            }
        })
    }

    fn processes(&self) -> Answer<'_, Result<String, HostError>> {
        Box::pin(async move {
            if let Some(refusal) = self.refusal() {
                return Err(refusal);
            }
            if self.script.lock().unwrap().of_this_machine {
                return self.machine.processes().await;
            }
            Ok(self.script.lock().unwrap().listing.clone())
        })
    }

    fn working_directory(&self, process: u32) -> Answer<'_, Result<Option<String>, HostError>> {
        Box::pin(async move {
            if self.script.lock().unwrap().of_this_machine {
                return self.machine.working_directory(process).await;
            }
            Ok(self
                .script
                .lock()
                .unwrap()
                .directories
                .get(&process)
                .cloned())
        })
    }

    fn list_files<'a>(
        &'a self,
        directory: &'a HomePath,
    ) -> Answer<'a, Result<Vec<FileInfo>, HostError>> {
        Box::pin(async move {
            let script = self.script.lock().unwrap();
            Ok(script
                .files
                .get(directory.names())
                .cloned()
                .unwrap_or_default())
        })
    }

    fn read_file_end<'a>(
        &'a self,
        file: &'a HomePath,
        most: u64,
    ) -> Answer<'a, Result<Option<Vec<u8>>, HostError>> {
        Box::pin(async move {
            self.read.fetch_add(1, Ordering::SeqCst);
            let script = self.script.lock().unwrap();
            Ok(script.contents.get(file.names()).map(|content| {
                let most = usize::try_from(most).unwrap_or(usize::MAX);
                content[content.len().saturating_sub(most)..].to_vec()
            }))
        })
    }
}

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

fn file(name: &str, modified_ms: u64, size: usize) -> FileInfo {
    FileInfo {
        name: name.to_owned(),
        modified_ms,
        size: size as u64,
    }
}

/// A host on which the session `pane-1` has a shell (40) that started
/// Claude Code (41) in `/home/u/proj`, with [`WORKING`] as its session.
fn with_an_agent() -> Arc<Scripted> {
    let host = Scripted::new();
    host.set(|script| {
        script.sessions.insert("pane-1".to_owned(), 40);
        script.listing = "1 0 init\n40 1 -bash\n41 40 claude\n77 1 opencode\n".to_owned();
        script.directories.insert(41, "/home/u/proj".to_owned());
        script.directories.insert(40, "/home/u".to_owned());
        script
            .files
            .insert(names(&PROJECT), vec![file(SESSION, 5_000, WORKING.len())]);
        let mut place = names(&PROJECT);
        place.push(SESSION.to_owned());
        script.contents.insert(place, WORKING.as_bytes().to_vec());
    });
    host
}

/// A core on this host with one pane in the session `pane-1`.
async fn core_with_a_pane(host: &Arc<Scripted>) -> (Core, PaneId) {
    let options = CoreOptions {
        shell: "/bin/sh".into(),
        ..CoreOptions::default()
    };
    let (core, mut events) = Core::start_on(options, host.clone());
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    let opened = core
        .request(Request::OpenPane {
            command: Some(vec![
                "/bin/sh".into(),
                "-c".into(),
                format!("{WATCHDOG}sleep 600"),
            ]),
            directory: None,
            session: Some("pane-1".to_owned()),
            columns: 80,
            rows: 24,
        })
        .await;
    match opened {
        Response::PaneOpened { pane } => (core, pane),
        other => panic!("no pane: {other:?}"),
    }
}

async fn agent_of(core: &Core, pane: PaneId, known: Option<AgentStamp>) -> Response {
    core.request(Request::Agent { pane, known }).await
}

async fn report_of(core: &Core, pane: PaneId) -> Option<AgentReport> {
    match agent_of(core, pane, None).await {
        Response::Agent { agent } => agent,
        other => panic!("no answer about the agent: {other:?}"),
    }
}

#[tokio::test]
async fn the_agent_of_a_pane_is_reported_with_what_its_session_says() {
    let host = with_an_agent();
    let (core, pane) = core_with_a_pane(&host).await;

    let report = report_of(&core, pane)
        .await
        .expect("an agent runs in the pane");
    assert_eq!(report.kind, AgentKind::ClaudeCode);
    // The directory of the agent, not that of the shell above it.
    assert_eq!(report.directory.as_deref(), Some("/home/u/proj"));
    let session = report.session.expect("its session was found");
    assert_eq!(
        session.stamp,
        AgentStamp {
            file: SESSION.to_owned(),
            size: WORKING.len() as u64,
            modified_ms: 5_000,
        }
    );
    // It called a tool and has its result: it works on.
    assert_eq!(session.state, AgentState::Working);
    assert_eq!(session.damaged, 0);
    assert_eq!(session.turns.len(), 2);
    assert!(session.turns[0].from_user);
    assert_eq!(session.turns[0].time_ms, Some(1_789_466_400_000));
    match session.turns[0].parts.as_slice() {
        [AgentPart::Text { text }] => assert_eq!(text.as_str(), "find the bug"),
        other => panic!("{other:?}"),
    }
    assert!(!session.turns[1].from_user);
    match session.turns[1].parts.as_slice() {
        [AgentPart::Text { text }, AgentPart::Tool { name, on }] => {
            assert_eq!(text.as_str(), "Looking at `parser.rs`.");
            assert_eq!(name, "Bash");
            assert_eq!(on.as_str(), "cargo test");
        }
        other => panic!("{other:?}"),
    }
    core.stop().await;
}

#[tokio::test]
async fn a_pane_with_a_shell_and_nothing_else_has_no_agent() {
    let host = with_an_agent();
    // Another agent runs on the host (77), but not below this pane.
    host.set(|script| script.listing = "1 0 init\n40 1 -bash\n77 1 opencode\n".to_owned());
    let (core, pane) = core_with_a_pane(&host).await;
    assert_eq!(report_of(&core, pane).await, None);
    core.stop().await;
}

#[tokio::test]
async fn a_session_that_the_host_does_not_know_has_no_agent() {
    let host = with_an_agent();
    host.set(|script| script.sessions.clear());
    let (core, pane) = core_with_a_pane(&host).await;
    assert_eq!(report_of(&core, pane).await, None);
    core.stop().await;
}

#[tokio::test]
async fn who_knows_the_state_of_the_session_is_not_sent_it_again() {
    let host = with_an_agent();
    let (core, pane) = core_with_a_pane(&host).await;
    let stamp = report_of(&core, pane)
        .await
        .and_then(|report| report.session)
        .map(|session| session.stamp)
        .expect("a session");
    let read_before = host.read.load(Ordering::SeqCst);

    // The same state: nothing is read and nothing is sent.
    let again = agent_of(&core, pane, Some(stamp.clone())).await;
    assert_eq!(again, Response::AgentUnchanged);
    assert_eq!(host.read.load(Ordering::SeqCst), read_before);

    // The file has grown: it is read again.
    host.set(|script| {
        script.files.insert(
            names(&PROJECT),
            vec![file(SESSION, 6_000, WORKING.len() + 1)],
        );
    });
    match agent_of(&core, pane, Some(stamp)).await {
        Response::Agent {
            agent: Some(report),
        } => {
            assert_eq!(report.session.expect("a session").stamp.modified_ms, 6_000);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(host.read.load(Ordering::SeqCst), read_before + 1);

    // And once the agent is gone, a stamp does not keep it alive.
    host.set(|script| script.listing = "40 1 -bash\n".to_owned());
    let stamp = AgentStamp {
        file: SESSION.to_owned(),
        size: WORKING.len() as u64 + 1,
        modified_ms: 6_000,
    };
    assert_eq!(
        agent_of(&core, pane, Some(stamp)).await,
        Response::Agent { agent: None }
    );
    core.stop().await;
}

#[tokio::test]
async fn the_newest_session_of_the_directory_is_the_one_that_is_read() {
    let host = with_an_agent();
    let other = "11111111-2222-4333-8444-555555555555.jsonl";
    let answer = r#"{"type":"assistant","message":{"id":"m9","stop_reason":"end_turn","content":[{"type":"text","text":"Done."}]}}
"#;
    host.set(|script| {
        script.files.insert(
            names(&PROJECT),
            vec![
                file(SESSION, 5_000, WORKING.len()),
                file(other, 9_000, answer.len()),
                // Not sessions, whatever their time says: a subagent's
                // file, and a name that is no plain file name.
                file("agent-a1b2c3.jsonl", 99_000, 10),
                file("../../etc/x.jsonl", 99_000, 10),
            ],
        );
        let mut place = names(&PROJECT);
        place.push(other.to_owned());
        script.contents.insert(place, answer.as_bytes().to_vec());
    });
    let (core, pane) = core_with_a_pane(&host).await;
    let session = report_of(&core, pane)
        .await
        .and_then(|report| report.session)
        .expect("a session");
    assert_eq!(session.stamp.file, other);
    assert_eq!(session.state, AgentState::Done);
    core.stop().await;
}

#[tokio::test]
async fn an_agent_without_a_session_to_read_is_reported_without_one() {
    // No directory of sessions for where it works.
    let host = with_an_agent();
    host.set(|script| script.files.clear());
    let (core, pane) = core_with_a_pane(&host).await;
    let report = report_of(&core, pane).await.expect("the agent is there");
    assert_eq!(report.kind, AgentKind::ClaudeCode);
    assert_eq!(report.directory.as_deref(), Some("/home/u/proj"));
    assert_eq!(report.session, None);
    core.stop().await;

    // The host does not say where it works.
    let host = with_an_agent();
    host.set(|script| script.directories.clear());
    let (core, pane) = core_with_a_pane(&host).await;
    let report = report_of(&core, pane).await.expect("the agent is there");
    assert_eq!((report.directory, report.session), (None, None));
    core.stop().await;

    // The file went away between the listing and the reading.
    let host = with_an_agent();
    host.set(|script| script.contents.clear());
    let (core, pane) = core_with_a_pane(&host).await;
    let report = report_of(&core, pane).await.expect("the agent is there");
    assert_eq!(report.session, None);
    core.stop().await;

    // It works in a directory whose name is longer than a file name can
    // be: there is no place to look in.
    let host = with_an_agent();
    host.set(|script| {
        script
            .directories
            .insert(41, format!("/{}", "d".repeat(300)));
    });
    let (core, pane) = core_with_a_pane(&host).await;
    let report = report_of(&core, pane).await.expect("the agent is there");
    assert_eq!(report.session, None);
    assert_eq!(host.read.load(Ordering::SeqCst), 0);
    core.stop().await;
}

#[tokio::test]
async fn an_agent_whose_sessions_mimir_cannot_read_is_reported_without_one() {
    let host = with_an_agent();
    host.set(|script| {
        script.listing = "40 1 -bash\n41 40 opencode\n".to_owned();
    });
    let (core, pane) = core_with_a_pane(&host).await;
    let report = report_of(&core, pane).await.expect("the agent is there");
    assert_eq!(report.kind, AgentKind::OpenCode);
    assert_eq!(report.session, None);
    // Nothing of Claude Code's was read for it.
    assert_eq!(host.read.load(Ordering::SeqCst), 0);
    core.stop().await;
}

#[tokio::test]
async fn a_host_that_cannot_say_what_runs_on_it_is_an_answer_and_not_a_guess() {
    let host = with_an_agent();
    host.set(|script| script.cannot = true);
    let (core, pane) = core_with_a_pane(&host).await;
    match agent_of(&core, pane, None).await {
        Response::Error { code, .. } => assert_eq!(code, ErrorCode::Unavailable),
        other => panic!("{other:?}"),
    }
    core.stop().await;
}

#[tokio::test]
async fn a_pane_that_is_not_there_has_no_agent_to_ask_for() {
    let host = with_an_agent();
    let (core, pane) = core_with_a_pane(&host).await;
    match agent_of(&core, PaneId(pane.0 + 100), None).await {
        Response::Error { code, .. } => assert_eq!(code, ErrorCode::UnknownPane),
        other => panic!("{other:?}"),
    }
    core.stop().await;
}

#[tokio::test]
async fn a_damaged_session_is_read_as_far_as_it_goes_and_says_how_much_is_damaged() {
    let host = with_an_agent();
    let damaged = format!("not json\n{WORKING}{{\"type\":\"user\",\"message\":\n");
    host.set(|script| {
        script
            .files
            .insert(names(&PROJECT), vec![file(SESSION, 7_000, damaged.len())]);
        let mut place = names(&PROJECT);
        place.push(SESSION.to_owned());
        script.contents.insert(place, damaged.clone().into_bytes());
    });
    let (core, pane) = core_with_a_pane(&host).await;
    let session = report_of(&core, pane)
        .await
        .and_then(|report| report.session)
        .expect("a session");
    assert_eq!(session.turns.len(), 2);
    assert_eq!(session.damaged, 2);
    core.stop().await;
}

#[tokio::test]
async fn nothing_of_a_session_shows_when_an_answer_is_printed() {
    let host = with_an_agent();
    let (core, pane) = core_with_a_pane(&host).await;
    let printed = format!("{:?}", agent_of(&core, pane, None).await);
    for said in ["find the bug", "parser.rs", "cargo test"] {
        assert!(!printed.contains(said), "{said} in {printed}");
    }
    // What it is made of is still to be seen: the kind, the file, the
    // state.
    assert!(printed.contains("ClaudeCode"), "{printed}");
    assert!(printed.contains(SESSION), "{printed}");
    core.stop().await;
}

#[tokio::test]
async fn a_pane_without_a_session_is_asked_about_by_the_program_the_core_started() {
    // A program of the test that is called like the agent, as the program
    // of the pane itself, in a directory of the test. The processes and
    // where they work are the real ones of this machine; the session file
    // is the script's.
    let place = tempfile::tempdir().unwrap();
    let directory = std::fs::canonicalize(place.path()).unwrap();
    let program = directory.join("claude");
    std::fs::write(&program, format!("{WATCHDOG}sleep 600\n")).unwrap();
    let project = mimir_agents::project_directory_name(directory.to_str().unwrap());

    let host = Scripted::new();
    host.set(|script| {
        script.of_this_machine = true;
        let place = names(&[".claude", "projects", &project]);
        script
            .files
            .insert(place.clone(), vec![file(SESSION, 5_000, WORKING.len())]);
        let mut session = place;
        session.push(SESSION.to_owned());
        script.contents.insert(session, WORKING.as_bytes().to_vec());
    });
    let options = CoreOptions {
        shell: "/bin/sh".into(),
        ..CoreOptions::default()
    };
    let (core, mut events) = Core::start_on(options, host.clone());
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    let opened = core
        .request(Request::OpenPane {
            // Through the shell by name, not by running the file itself: a
            // file that was just written cannot always be run at once.
            command: Some(vec!["/bin/sh".into(), program.to_str().unwrap().to_owned()]),
            directory: Some(directory.to_str().unwrap().to_owned()),
            session: None,
            columns: 80,
            rows: 24,
        })
        .await;
    let Response::PaneOpened { pane } = opened else {
        panic!("no pane: {opened:?}");
    };

    // The program is there a moment after it was started.
    let mut report = None;
    for _ in 0..100 {
        report = report_of(&core, pane).await;
        if report.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let report = report.expect("the program of the pane is found as the agent");
    assert_eq!(report.kind, AgentKind::ClaudeCode);
    assert_eq!(report.directory.as_deref(), directory.to_str());
    assert_eq!(
        report.session.map(|session| session.stamp.file),
        Some(SESSION.to_owned())
    );

    // Once the pane is closed there is nothing to ask about.
    core.request(Request::ClosePane { pane }).await;
    match agent_of(&core, pane, None).await {
        Response::Error { code, .. } => assert_eq!(code, ErrorCode::UnknownPane),
        other => panic!("{other:?}"),
    }
    core.stop().await;
}
