//! The hooks of Claude Code as the core takes them, on this machine and
//! with real processes.
//!
//! The pane runs a program of the test called like the agent. When the
//! test leaves an order in its directory, that program starts this test
//! binary with the one test [`hook_client`], which sends a line to the
//! socket as `mimir-hook` would: with the socket and the mark the core put
//! into the environment of the pane. The test then asks the core what the
//! agent of the pane does, reads the session file the core reads, and
//! looks into the audit log.

use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use mimir_core::audit::{AuditLog, ReadOutcome};
use mimir_core::hook_server::HookListener;
use mimir_core::{Core, CoreOptions};
use mimir_proto::{AgentKind, AgentState, PaneAgent, PaneId, Request, Response};
use serde_json::{json, Value};

/// How long a test waits for what has to come.
const PATIENCE: Duration = Duration::from_secs(30);
/// The session the hooks are about.
const SESSION: &str = "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10";
/// Another session of the same directory, changed later.
const OTHER: &str = "11111111-2222-4333-8444-555555555555";
/// A mark that no pane of the test has.
const STRANGE_MARK: &str = "fedcba9876543210fedcba9876543210";
/// The variable that tells [`hook_client`] where its order is.
const ORDER: &str = "MIMIR_TEST_HOOK_ORDER";

/// A prompt, an answer with a tool call, and the result of the tool.
const WORKING: &str = r#"{"type":"user","timestamp":"2026-09-15T10:00:00Z","message":{"role":"user","content":"find the bug"}}
{"type":"assistant","timestamp":"2026-09-15T10:00:05Z","message":{"id":"m1","stop_reason":"tool_use","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"cargo test"}}]}}
{"type":"user","timestamp":"2026-09-15T10:00:09Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}}
"#;

/// The agent closed its answer.
const DONE: &str = r#"{"type":"user","timestamp":"2026-09-15T12:00:00Z","message":{"role":"user","content":"say when you are through"}}
{"type":"assistant","timestamp":"2026-09-15T12:00:05Z","message":{"id":"m3","stop_reason":"end_turn","content":[{"type":"text","text":"All of it is through."}]}}
"#;

/// Not a test of its own: the program in the pane starts this test binary
/// with this test alone, and with [`ORDER`] in its environment, to send
/// one line as the hook would. Without the order it does nothing.
///
/// The order is `{"mark": <a mark or null>, "event": {...}}`; without a
/// mark of its own the line carries the one of the pane.
#[test]
fn hook_client() {
    let Some(order) = std::env::var_os(ORDER) else {
        return;
    };
    let order: Value = serde_json::from_slice(&std::fs::read(order).unwrap()).unwrap();
    let socket = std::env::var_os("MIMIR_HOOK_SOCKET").expect("the pane has the socket");
    let mark = match &order["mark"] {
        Value::String(mark) => mark.clone(),
        _ => std::env::var("MIMIR_PANE_MARK").expect("the pane has a mark"),
    };
    let line = json!({"v": 1, "mark": mark, "event": order["event"]});
    let mut stream = UnixStream::connect(socket).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    writeln!(stream, "{line}").unwrap();
    stream.shutdown(std::net::Shutdown::Write).unwrap();
    let mut ack = [0_u8; 1];
    stream.read_exact(&mut ack).unwrap();
}

/// Everything a test has on disk, each in a directory of its own.
struct Places {
    _home_dir: tempfile::TempDir,
    _socket_dir: tempfile::TempDir,
    _audit_dir: tempfile::TempDir,
    /// The home of the user, with the sessions of Claude Code below it.
    home: PathBuf,
    /// Where the agent works, below the home.
    work: PathBuf,
    socket: PathBuf,
    audit: PathBuf,
}

fn places() -> Places {
    let home_dir = tempfile::tempdir().unwrap();
    let home = std::fs::canonicalize(home_dir.path()).unwrap();
    let work = home.join("work");
    std::fs::create_dir(&work).unwrap();
    let socket_dir = tempfile::tempdir().unwrap();
    std::fs::set_permissions(socket_dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = socket_dir.path().join("hook.sock");
    let audit_dir = tempfile::tempdir().unwrap();
    let audit = audit_dir.path().join("audit");
    Places {
        _home_dir: home_dir,
        _socket_dir: socket_dir,
        _audit_dir: audit_dir,
        home,
        work,
        socket,
        audit,
    }
}

/// The place of the sessions of the directory the agent works in.
fn sessions(places: &Places) -> PathBuf {
    let project = mimir_agents::project_directory_name(places.work.to_str().unwrap());
    places.home.join(".claude").join("projects").join(project)
}

/// Writes a session file, changed at this time.
fn session(places: &Places, id: &str, content: &str, modified: SystemTime) {
    let directory = sessions(places);
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join(format!("{id}.jsonl"));
    std::fs::write(&path, content).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
}

/// The program of the pane: called like the agent, it carries out the
/// orders the test leaves in its directory, one after the other.
fn agent_program(places: &Places) -> PathBuf {
    let work = places.work.to_str().unwrap();
    let test = std::env::current_exe().unwrap();
    let test = test.to_str().unwrap();
    for text in [work, test] {
        assert!(!text.contains('\''), "{text}");
    }
    let script = format!(
        "(sleep 120; kill $$) &\n\
         while :; do\n\
         if [ -f '{work}/order' ]; then\n\
         mv '{work}/order' '{work}/taken'\n\
         {ORDER}='{work}/taken' '{test}' --exact hook_client --test-threads=1 >/dev/null 2>&1\n\
         rm -f '{work}/taken'\n\
         fi\n\
         sleep 0.05\n\
         done\n"
    );
    let program = places.work.join("claude");
    std::fs::write(&program, script).unwrap();
    program
}

/// Waits until `done` holds, at most [`PATIENCE`].
async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < PATIENCE, "waited in vain: {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Leaves an order for the program of the pane and waits until it has
/// been carried out: the line is sent and Mimir has answered it.
async fn order(places: &Places, mark: Option<&str>, event: Value) {
    let (order, taken) = (places.work.join("order"), places.work.join("taken"));
    let draft = places.work.join("order.draft");
    let free = || !order.exists() && !taken.exists();
    until("a free place for the order", free).await;
    std::fs::write(&draft, json!({"mark": mark, "event": event}).to_string()).unwrap();
    std::fs::rename(&draft, &order).unwrap();
    until("the order to be carried out", free).await;
}

async fn agents_of(core: &Core) -> Vec<PaneAgent> {
    match core.request(Request::Agents {}).await {
        Response::Agents { agents } => agents,
        other => panic!("no answer about the agents: {other:?}"),
    }
}

/// Asks until the agent of the pane is as `wanted` says.
async fn agent_becomes(core: &Core, what: &str, wanted: impl Fn(&PaneAgent) -> bool) -> PaneAgent {
    let started = Instant::now();
    loop {
        let agents = agents_of(core).await;
        if let [agent] = agents.as_slice() {
            if wanted(agent) {
                return agent.clone();
            }
        }
        assert!(started.elapsed() < PATIENCE, "{what}: {agents:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The session file the answer about the pane was read from.
async fn panel_file(core: &Core, pane: PaneId) -> Option<String> {
    match core.request(Request::Agent { pane, known: None }).await {
        Response::Agent { agent } => agent?.session.map(|session| session.stamp.file),
        other => panic!("no answer about the agent: {other:?}"),
    }
}

/// Sends a line to the socket from this process, which runs in no pane,
/// and waits for the answer.
fn send_from_outside(socket: &Path, line: &[u8]) {
    let mut stream = UnixStream::connect(socket).unwrap();
    stream.set_read_timeout(Some(PATIENCE)).unwrap();
    stream.write_all(line).unwrap();
    stream.shutdown(std::net::Shutdown::Write).unwrap();
    let mut ack = [0_u8; 1];
    stream.read_exact(&mut ack).unwrap();
}

fn event(name: &str) -> Value {
    json!({"hook_event_name": name, "session_id": SESSION})
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_hooks_of_claude_code_in_a_pane_say_what_its_agent_does() {
    let places = places();
    let now = SystemTime::now();
    // The session of the hooks is done; the newest file of the directory
    // says that an agent works.
    session(&places, SESSION, DONE, now - Duration::from_secs(60));
    session(&places, OTHER, WORKING, now + Duration::from_secs(60));
    let program = agent_program(&places);

    let hooks = HookListener::bind(&places.socket, &places.audit).expect("the socket is bound");
    let options = CoreOptions {
        shell: "/bin/sh".into(),
        home: Some(places.home.clone()),
        hooks: Some(hooks),
        ..CoreOptions::default()
    };
    let (core, mut events) = Core::start(options);
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    let opened = core
        .request(Request::OpenPane {
            command: Some(vec!["/bin/sh".into(), program.to_str().unwrap().to_owned()]),
            directory: Some(places.work.to_str().unwrap().to_owned()),
            session: None,
            columns: 80,
            rows: 24,
        })
        .await;
    let Response::PaneOpened { pane } = opened else {
        panic!("no pane: {opened:?}");
    };

    // Before any hook: the newest session file says what the agent does.
    let agent = agent_becomes(&core, "the agent from its file", |agent| {
        agent.state == AgentState::Working
    })
    .await;
    assert_eq!(agent.pane, pane);
    assert_eq!(agent.kind, AgentKind::ClaudeCode);
    assert!(!agent.from_hooks);
    assert_eq!(
        panel_file(&core, pane).await,
        Some(format!("{OTHER}.jsonl"))
    );

    // The session starts: done, from the hooks, although the newest file
    // says otherwise. The panel reads the file of this session.
    let transcript = sessions(&places).join(format!("{SESSION}.jsonl"));
    let mut start = event("SessionStart");
    start["transcript_path"] = json!(transcript.to_str().unwrap());
    start["source"] = json!("startup");
    order(&places, None, start).await;
    let agent = agent_becomes(&core, "done by the hooks", |agent| agent.from_hooks).await;
    assert_eq!(agent.state, AgentState::Done);
    assert_eq!(agent.running, None);
    assert_eq!(
        panel_file(&core, pane).await,
        Some(format!("{SESSION}.jsonl"))
    );

    // A tool is called: it works, and the tool runs.
    let mut bash = event("PreToolUse");
    bash["tool_name"] = json!("Bash");
    bash["tool_use_id"] = json!("toolu_1");
    order(&places, None, bash).await;
    let agent = agent_becomes(&core, "working on a tool", |agent| {
        agent.state == AgentState::Working && agent.from_hooks
    })
    .await;
    assert_eq!(
        agent.running.as_ref().map(|tool| tool.name.as_str()),
        Some("Bash")
    );

    // It asks for a permission: it waits.
    let mut permission = event("PermissionRequest");
    permission["tool_name"] = json!("Bash");
    order(&places, None, permission).await;
    let agent = agent_becomes(&core, "waiting", |agent| agent.state == AgentState::Waiting).await;
    assert!(agent.from_hooks);
    assert_eq!(agent.running, None);

    // A mark that is no pane's of this run (a session of an earlier run):
    // the one pane above the sender takes it.
    order(&places, Some(STRANGE_MARK), event("Stop")).await;
    agent_becomes(&core, "done by a strange mark", |agent| {
        agent.state == AgentState::Done && agent.from_hooks
    })
    .await;

    // A line of a process in no pane is not taken, whatever its mark says,
    // and a line that is no message neither.
    let outside = json!({"v": 1, "mark": STRANGE_MARK, "event": event("UserPromptSubmit")});
    let socket = places.socket.clone();
    tokio::task::spawn_blocking(move || {
        send_from_outside(&socket, format!("{outside}\n").as_bytes());
        send_from_outside(&socket, b"not a message\n");
    })
    .await
    .unwrap();
    let agent = agent_becomes(&core, "still done", |agent| agent.from_hooks).await;
    assert_eq!(agent.state, AgentState::Done);

    // The session ends: what the hooks said is gone, and the file says
    // what the agent does again.
    order(&places, None, event("SessionEnd")).await;
    let agent = agent_becomes(&core, "the agent from its file again", |agent| {
        !agent.from_hooks
    })
    .await;
    assert_eq!(agent.state, AgentState::Working);

    // Every line is in the audit log, with the event and the pane it was
    // taken for, and nothing of the session or the tool.
    // They stand in the log of hooks, not in the one of the control
    // interface, which an agent at work would otherwise fill.
    let control = AuditLog::open(&places.audit).unwrap().recent(100).unwrap();
    assert!(control.entries.is_empty());
    let log = AuditLog::open(&places.audit.join(mimir_core::hook_server::LOG_DIRECTORY)).unwrap();
    let recent = log.recent(100).unwrap();
    assert_eq!(recent.damaged, 0);
    let read: Vec<(&str, &str, &str, Option<u64>, ReadOutcome)> = recent
        .entries
        .iter()
        .map(|entry| {
            (
                entry.role.as_str(),
                entry.client.as_str(),
                entry.tool.as_str(),
                entry.pane,
                entry.outcome.clone(),
            )
        })
        .collect();
    let done = |tool| ("hook", "claude-code", tool, Some(pane.0), ReadOutcome::Done);
    let refused = |tool, code: &str| {
        (
            "hook",
            "claude-code",
            tool,
            None,
            ReadOutcome::Refused(code.to_owned()),
        )
    };
    assert_eq!(
        read,
        [
            done("hook_session_start"),
            done("hook_pre_tool_use"),
            done("hook_permission_request"),
            done("hook_stop"),
            refused("hook_user_prompt_submit", "unknown_pane"),
            refused("hook_invalid", "protocol"),
            done("hook_session_end"),
        ]
    );
    let mut written = String::new();
    std::fs::File::open(
        places
            .audit
            .join(mimir_core::hook_server::LOG_DIRECTORY)
            .join("audit.log"),
    )
    .unwrap()
    .read_to_string(&mut written)
    .unwrap();
    for never in [SESSION, "Bash", "toolu_1", STRANGE_MARK, "startup"] {
        assert!(!written.contains(never), "{never} in {written}");
    }

    // The socket goes with the core.
    core.stop().await;
    assert!(std::fs::symlink_metadata(&places.socket).is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pane_without_hook_socket_gets_only_its_mark_and_no_socket_of_another_mimir() {
    // Mimir in a pane of Mimir: the variables of the outer one are not
    // handed on. The pane writes what it has into a file.
    let places = places();
    let out = places.work.join("environment");
    let script = format!(
        "printf '%s|%s\\n' \"${{MIMIR_PANE_MARK-none}}\" \"${{MIMIR_HOOK_SOCKET-none}}\" > '{}'\nsleep 600\n",
        out.to_str().unwrap()
    );
    let options = CoreOptions {
        shell: "/bin/sh".into(),
        environment: vec![
            (
                "MIMIR_HOOK_SOCKET".to_owned(),
                Some("/run/other/hook.sock".to_owned()),
            ),
            ("MIMIR_PANE_MARK".to_owned(), Some(STRANGE_MARK.to_owned())),
        ],
        ..CoreOptions::default()
    };
    let (core, mut events) = Core::start(options);
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    let opened = core
        .request(Request::OpenPane {
            command: Some(vec!["/bin/sh".into(), "-c".into(), script]),
            directory: None,
            session: None,
            columns: 80,
            rows: 24,
        })
        .await;
    assert!(matches!(opened, Response::PaneOpened { .. }), "{opened:?}");
    until("the pane to write its environment", || {
        std::fs::read_to_string(&out).is_ok_and(|text| text.ends_with('\n'))
    })
    .await;
    let written = std::fs::read_to_string(&out).unwrap();
    let (mark, socket) = written.trim_end().split_once('|').unwrap();
    // A mark of its own, of the form of a mark, and no socket.
    assert_eq!(mark.len(), 32, "{written}");
    assert!(mark
        .bytes()
        .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()));
    assert_ne!(mark, STRANGE_MARK);
    assert_eq!(socket, "none");
    core.stop().await;
}

/// That the hooks of the panes on this machine reach Mimir is asked of
/// the core, not assumed by the window: true with the socket for hooks,
/// false without it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn this_machine_says_it_has_hooks_only_while_the_core_serves_their_socket() {
    for served in [true, false] {
        let places = places();
        let hooks = served.then(|| {
            HookListener::bind(&places.socket, &places.audit).expect("the socket is bound")
        });
        let options = CoreOptions {
            shell: "/bin/sh".into(),
            home: Some(places.home.clone()),
            hooks,
            ..CoreOptions::default()
        };
        let (core, mut events) = Core::start(options);
        tokio::spawn(async move { while events.recv().await.is_some() {} });
        match core.request(Request::Host {}).await {
            Response::Host { capabilities, .. } => assert_eq!(capabilities.hooks, served),
            other => panic!("{other:?}"),
        }
        core.stop().await;
    }
}
