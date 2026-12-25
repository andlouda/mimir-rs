//! The agent of a pane, as the core reports it: found among the processes
//! below the first process of the pane, with what its session file says.
//! The core asks the host for everything, through its one interface; the
//! host of these tests answers from what a test tells it, and starts the
//! programs of panes on this machine.
//!
//! The second half is the question about all panes at once: which of them
//! have an agent and what each agent does right now, without what it said.
//! There the host also counts how often it was asked, and a test can make
//! it slow or failing. A pane on an SSH host has a program of the test in
//! the place of `ssh`, which reaches no host and writes down that it was
//! called.

use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mimir_core::host::{
    Answer, Capabilities, FileInfo, HomePath, Host, HostError, LocalHost, Session, SessionSpec,
};
use mimir_core::ssh::SshClient;
use mimir_core::{Core, CoreOptions, TmuxServer, TmuxSocket};
use mimir_proto::ssh::{SshProfile, SshPurpose};
use mimir_proto::{
    AgentKind, AgentPart, AgentReport, AgentStamp, AgentState, ErrorCode, Event, GitAt, GitHead,
    PaneAgent, PaneBranch, PaneId, Request, Response,
};
use tokio::time::timeout;

#[path = "agent/all_panes.rs"]
mod all_panes;
#[path = "agent/one_pane.rs"]
mod one_pane;
#[path = "agent/panes_on_hosts.rs"]
mod panes_on_hosts;
#[path = "agent/remote_and_branch.rs"]
mod remote_and_branch;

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
    /// Refuse every question about what runs: there is no connection.
    not_connected: bool,
    /// Refuse every question about what runs: the command for it failed.
    failing: bool,
    /// Refuse to list and to read files, as a host without the programs
    /// for it does.
    no_files: bool,
    /// How long the host takes to list its processes.
    slow: Option<Duration>,
    /// Answer with the processes of this machine and where they work,
    /// instead of with `listing` and `directories`.
    of_this_machine: bool,
    /// The remote `origin` of each directory, as Git would print it.
    remotes: HashMap<String, String>,
    /// How often, and for which directory, the remote was asked for.
    remote_asked: Vec<String>,
    /// Where in Git each directory is.
    heads: HashMap<String, GitHead>,
    /// The top of the worktree of each directory, as Git would print it.
    tops: HashMap<String, String>,
}

impl Script {
    /// A session with a shell in it, as its first process.
    fn shell(&mut self, session: &str, shell: u32) {
        self.sessions.insert(session.to_owned(), shell);
        self.listing.push_str(&format!("{shell} 1 -bash\n"));
    }

    /// A program that the shell started, with the number after the
    /// shell's, working in `/home/u/<project>`.
    fn program(&mut self, shell: u32, command: &str, project: &str) {
        let process = shell + 1;
        self.listing
            .push_str(&format!("{process} {shell} {command}\n"));
        self.directories
            .insert(process, format!("/home/u/{project}"));
    }

    /// A session file of `/home/u/<project>` with this in it, changed at
    /// this time, in the place of the one of that name.
    fn session(&mut self, project: &str, name: &str, content: &str, modified_ms: u64) {
        let place = names(&[".claude", "projects", &format!("-home-u-{project}")]);
        let files = self.files.entry(place.clone()).or_default();
        files.retain(|listed| listed.name != name);
        files.push(file(name, modified_ms, content.len()));
        let mut at = place;
        at.push(name.to_owned());
        self.contents.insert(at, content.as_bytes().to_vec());
    }
}

/// How often a host was asked each of the questions about agents, apart
/// from reading the end of a file.
#[derive(Default)]
struct Asked {
    first_process: AtomicUsize,
    processes: AtomicUsize,
    working_directory: AtomicUsize,
    list_files: AtomicUsize,
}

/// A host that answers the questions about agents from a script and lets
/// this machine start the programs of panes.
struct Scripted {
    machine: LocalHost,
    script: Mutex<Script>,
    /// How often the end of a file was read.
    read: AtomicUsize,
    asked: Asked,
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
            asked: Asked::default(),
        })
    }

    fn set(&self, change: impl FnOnce(&mut Script)) {
        change(&mut self.script.lock().unwrap());
    }

    /// Why the host does not say what runs on it, if the script has it so.
    fn refusal(&self) -> Option<HostError> {
        let script = self.script.lock().unwrap();
        if script.cannot {
            Some(HostError::NotSupported("say anything about agents"))
        } else if script.not_connected {
            Some(HostError::NotConnected)
        } else if script.failing {
            Some(HostError::Failed(1))
        } else {
            None
        }
    }

    /// Why the host does not list or read files, if the script has it so.
    fn no_files(&self) -> Option<HostError> {
        self.script
            .lock()
            .unwrap()
            .no_files
            .then_some(HostError::NotSupported("list or read files"))
    }
}

/// How often something was counted.
fn count(counter: &AtomicUsize) -> usize {
    counter.load(Ordering::SeqCst)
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
            self.asked.first_process.fetch_add(1, Ordering::SeqCst);
            match self.refusal() {
                Some(refusal) => Err(refusal),
                None => Ok(self.script.lock().unwrap().sessions.get(session).copied()),
            }
        })
    }

    fn processes(&self) -> Answer<'_, Result<String, HostError>> {
        Box::pin(async move {
            self.asked.processes.fetch_add(1, Ordering::SeqCst);
            if let Some(refusal) = self.refusal() {
                return Err(refusal);
            }
            // The script is looked at and let go of before the wait.
            let slow = self.script.lock().unwrap().slow;
            if let Some(slow) = slow {
                tokio::time::sleep(slow).await;
            }
            if self.script.lock().unwrap().of_this_machine {
                return self.machine.processes().await;
            }
            Ok(self.script.lock().unwrap().listing.clone())
        })
    }

    fn working_directory(&self, process: u32) -> Answer<'_, Result<Option<String>, HostError>> {
        Box::pin(async move {
            self.asked.working_directory.fetch_add(1, Ordering::SeqCst);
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

    fn remote_origin<'a>(
        &'a self,
        directory: &'a str,
    ) -> Answer<'a, Result<Option<String>, HostError>> {
        Box::pin(async move {
            let mut script = self.script.lock().unwrap();
            script.remote_asked.push(directory.to_owned());
            Ok(script.remotes.get(directory).cloned())
        })
    }

    fn git_head<'a>(
        &'a self,
        directory: &'a str,
    ) -> Answer<'a, Result<Option<GitHead>, HostError>> {
        Box::pin(async move { Ok(self.script.lock().unwrap().heads.get(directory).cloned()) })
    }

    fn git_top<'a>(&'a self, directory: &'a str) -> Answer<'a, Result<Option<String>, HostError>> {
        Box::pin(async move { Ok(self.script.lock().unwrap().tops.get(directory).cloned()) })
    }

    fn list_files<'a>(
        &'a self,
        directory: &'a HomePath,
    ) -> Answer<'a, Result<Vec<FileInfo>, HostError>> {
        Box::pin(async move {
            self.asked.list_files.fetch_add(1, Ordering::SeqCst);
            if let Some(refusal) = self.no_files() {
                return Err(refusal);
            }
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
            if let Some(refusal) = self.no_files() {
                return Err(refusal);
            }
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

// From here on: the question about all panes at once. It says which panes
// have an agent and what each agent does right now, and nothing of what
// was said in a session.

/// How long a test waits for what has to come.
const PATIENCE: Duration = Duration::from_secs(30);

/// The settings of the core of a test.
fn options() -> CoreOptions {
    CoreOptions {
        shell: "/bin/sh".into(),
        ..CoreOptions::default()
    }
}

/// Opens a pane in the session of this name: a program of the test that
/// does nothing. What "runs in" the session is the script's to say.
async fn pane_in(core: &Core, session: &str) -> PaneId {
    let opened = core
        .request(Request::OpenPane {
            command: Some(vec![
                "/bin/sh".into(),
                "-c".into(),
                format!("{WATCHDOG}sleep 600"),
            ]),
            directory: None,
            session: Some(session.to_owned()),
            columns: 80,
            rows: 24,
        })
        .await;
    match opened {
        Response::PaneOpened { pane } => pane,
        other => panic!("no pane: {other:?}"),
    }
}

/// The agents of all panes, as the core lists them.
async fn agents_of(core: &Core) -> Vec<PaneAgent> {
    match core.request(Request::Agents {}).await {
        Response::Agents { agents } => agents,
        other => panic!("no answer about the agents: {other:?}"),
    }
}

/// Claude Code in `/home/u/proj` in this pane, doing this.
fn in_proj(pane: PaneId, state: AgentState) -> PaneAgent {
    PaneAgent {
        pane,
        kind: AgentKind::ClaudeCode,
        directory: Some("/home/u/proj".to_owned()),
        state,
        running: None,
        from_hooks: false,
        subagents: 0,
        waits_for: None,
    }
}
