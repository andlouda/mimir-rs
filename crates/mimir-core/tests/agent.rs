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

async fn remote_of(core: &Core, pane: PaneId) -> Option<String> {
    match core.request(Request::PaneRemote { pane }).await {
        Response::PaneRemote { remote } => remote,
        other => panic!("no answer about the remote: {other:?}"),
    }
}

#[tokio::test]
async fn the_remote_of_a_pane_is_that_of_the_directory_of_its_agent() {
    let host = with_an_agent();
    host.set(|script| {
        // The shell works somewhere else than the agent it started: the
        // agent's directory counts.
        script.remotes.insert(
            "/home/u/proj".to_owned(),
            "git@gitlab.example.org:group/project.git".to_owned(),
        );
        script.remotes.insert(
            "/home/u".to_owned(),
            "git@gitlab.example.org:other/home.git".to_owned(),
        );
    });
    let (core, pane) = core_with_a_pane(&host).await;

    let remote = remote_of(&core, pane).await;

    assert_eq!(
        remote.as_deref(),
        Some("https://gitlab.example.org/group/project")
    );
    assert_eq!(
        host.script.lock().unwrap().remote_asked,
        ["/home/u/proj".to_owned()]
    );
    core.stop().await;
}

#[tokio::test]
async fn without_an_agent_the_remote_of_a_pane_is_that_of_its_first_process() {
    let host = with_an_agent();
    host.set(|script| {
        script.listing = "1 0 init\n40 1 -bash\n".to_owned();
        script.remotes.insert(
            "/home/u".to_owned(),
            "https://github.com/owner/repo.git".to_owned(),
        );
    });
    let (core, pane) = core_with_a_pane(&host).await;

    assert_eq!(
        remote_of(&core, pane).await.as_deref(),
        Some("https://github.com/owner/repo")
    );
    core.stop().await;
}

#[tokio::test]
async fn a_user_and_a_password_in_the_remote_never_leave_the_core() {
    let host = with_an_agent();
    host.set(|script| {
        script.remotes.insert(
            "/home/u/proj".to_owned(),
            "https://oauth2:s3cr3t-token@gitlab.example.org/group/project.git".to_owned(),
        );
    });
    let (core, pane) = core_with_a_pane(&host).await;

    let answer = core.request(Request::PaneRemote { pane }).await;

    assert_eq!(
        answer,
        Response::PaneRemote {
            remote: Some("https://gitlab.example.org/group/project".to_owned())
        }
    );
    assert!(!format!("{answer:?}").contains("s3cr3t"));
    core.stop().await;
}

#[tokio::test]
async fn no_remote_a_remote_that_is_no_address_or_nothing_known_of_the_pane_say_nothing() {
    // The host has no remote for the directory.
    let host = with_an_agent();
    let (core, pane) = core_with_a_pane(&host).await;
    assert_eq!(remote_of(&core, pane).await, None);
    core.stop().await;

    // The host tells something that is no remote of a project.
    let host = with_an_agent();
    host.set(|script| {
        script
            .remotes
            .insert("/home/u/proj".to_owned(), "/srv/git/project.git".to_owned());
    });
    let (core, pane) = core_with_a_pane(&host).await;
    assert_eq!(remote_of(&core, pane).await, None);
    core.stop().await;

    // The host does not know the session of the pane.
    let host = with_an_agent();
    host.set(|script| {
        script.sessions.clear();
        script.remotes.insert(
            "/home/u/proj".to_owned(),
            "https://github.com/owner/repo.git".to_owned(),
        );
    });
    let (core, pane) = core_with_a_pane(&host).await;
    assert_eq!(remote_of(&core, pane).await, None);
    assert!(host.script.lock().unwrap().remote_asked.is_empty());
    core.stop().await;

    // The host does not answer the question for the processes at all.
    let host = with_an_agent();
    host.set(|script| {
        script.cannot = true;
        script.remotes.insert(
            "/home/u/proj".to_owned(),
            "https://github.com/owner/repo.git".to_owned(),
        );
    });
    let (core, pane) = core_with_a_pane(&host).await;
    assert_eq!(remote_of(&core, pane).await, None);
    core.stop().await;
}

#[tokio::test]
async fn the_branch_of_every_pane_is_told_for_the_directory_of_its_agent_and_nothing_unknown() {
    let host = with_an_agent();
    let worktree = GitHead {
        at: GitAt::Branch {
            name: "fix/login".to_owned(),
        },
        worktree: Some("hotfix".to_owned()),
    };
    host.set(|script| {
        // The shell works somewhere else than the agent it started: the
        // agent's directory counts.
        script
            .heads
            .insert("/home/u/proj".to_owned(), worktree.clone());
        script.heads.insert(
            "/home/u".to_owned(),
            GitHead {
                at: GitAt::Detached {
                    commit: "1a2b3c4".to_owned(),
                },
                worktree: None,
            },
        );
    });
    let (core, pane) = core_with_a_pane(&host).await;

    let answer = core.request(Request::PaneBranches {}).await;

    assert_eq!(
        answer,
        Response::PaneBranches {
            branches: vec![PaneBranch {
                pane,
                head: worktree,
                top: None,
            }],
        }
    );
    core.stop().await;

    // Where the directory is nowhere in Git, the pane is not in the list.
    let host = with_an_agent();
    let (core, _pane) = core_with_a_pane(&host).await;
    assert_eq!(
        core.request(Request::PaneBranches {}).await,
        Response::PaneBranches { branches: vec![] }
    );
    core.stop().await;
}

#[tokio::test]
async fn the_top_of_the_worktree_of_a_pane_is_told_with_its_branch_and_only_as_plain_text() {
    let main = GitHead {
        at: GitAt::Branch {
            name: "main".to_owned(),
        },
        worktree: None,
    };
    for (top, told) in [
        // A worktree the agent works in, shown as the header shows a
        // directory: this host reports no home, so no "~".
        ("/home/u/proj", Some("/home/u/proj")),
        (
            "/srv/agents/wt/one/two/proj",
            Some("\u{2026}/wt/one/two/proj"),
        ),
        // What hides or turns something is no top; the branch stays.
        ("/home/u/pr\u{202e}oj", None),
        ("/home/u/pr\u{200b}oj", None),
        ("/home/u/proj\nbranch evil", None),
        ("relative/proj", None),
    ] {
        let host = with_an_agent();
        host.set(|script| {
            script.heads.insert("/home/u/proj".to_owned(), main.clone());
            script
                .tops
                .insert("/home/u/proj".to_owned(), top.to_owned());
        });
        let (core, pane) = core_with_a_pane(&host).await;

        let answer = core.request(Request::PaneBranches {}).await;

        assert_eq!(
            answer,
            Response::PaneBranches {
                branches: vec![PaneBranch {
                    pane,
                    head: main.clone(),
                    top: told.map(str::to_owned),
                }],
            },
            "{top:?}"
        );
        core.stop().await;
    }
}

#[tokio::test]
async fn the_remote_of_a_pane_that_is_not_there_is_an_error() {
    let host = with_an_agent();
    let (core, _pane) = core_with_a_pane(&host).await;

    match core
        .request(Request::PaneRemote { pane: PaneId(999) })
        .await
    {
        Response::Error { code, .. } => assert_eq!(code, ErrorCode::UnknownPane),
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
    // The question about all panes finds it the same way.
    assert_eq!(
        agents_of(&core).await,
        [PaneAgent {
            pane,
            kind: AgentKind::ClaudeCode,
            directory: directory.to_str().map(str::to_owned),
            state: AgentState::Working,
            running: None,
            from_hooks: false,
            subagents: 0,
            waits_for: None,
        }]
    );

    // Once the pane is closed there is nothing to ask about.
    core.request(Request::ClosePane { pane }).await;
    match agent_of(&core, pane, None).await {
        Response::Error { code, .. } => assert_eq!(code, ErrorCode::UnknownPane),
        other => panic!("{other:?}"),
    }
    assert_eq!(agents_of(&core).await, Vec::<PaneAgent>::new());
    core.stop().await;
}

// From here on: the question about all panes at once. It says which panes
// have an agent and what each agent does right now, and nothing of what
// was said in a session.

/// How long a test waits for what has to come.
const PATIENCE: Duration = Duration::from_secs(30);
/// Another session file than [`SESSION`].
const OTHER: &str = "11111111-2222-4333-8444-555555555555.jsonl";

/// The agent asked the user something and has no answer yet.
const WAITING: &str = r#"{"type":"user","timestamp":"2026-09-15T11:00:00Z","message":{"role":"user","content":"paint the fence"}}
{"type":"assistant","timestamp":"2026-09-15T11:00:05Z","message":{"id":"m2","stop_reason":"tool_use","content":[{"type":"tool_use","id":"t2","name":"AskUserQuestion","input":{"questions":[{"question":"Which colour is it to be?"}]}}]}}
"#;

/// The agent closed its answer: the next prompt is up to the user.
const DONE: &str = r#"{"type":"user","timestamp":"2026-09-15T12:00:00Z","message":{"role":"user","content":"say when you are through"}}
{"type":"assistant","timestamp":"2026-09-15T12:00:05Z","message":{"id":"m3","stop_reason":"end_turn","content":[{"type":"text","text":"All of it is through."}]}}
"#;

/// A host with six sessions, each with a shell in it:
///
/// - `pane-1`: Claude Code in `/home/u/proj`, in the middle of its work;
/// - `pane-2`: the shell and nothing else;
/// - `pane-3`: Claude Code in `/home/u/ask`, which asked the user something;
/// - `pane-4`: Claude Code in `/home/u/done`, which closed its answer;
/// - `pane-5`: OpenCode in `/home/u/open`, whose sessions Mimir cannot read;
/// - `pane-6`: Claude Code in `/home/u/new`, which has written no session.
fn with_many_agents() -> Arc<Scripted> {
    let host = Scripted::new();
    host.set(|script| {
        script.listing = "1 0 init\n".to_owned();
        for (number, shell) in [(1, 40), (2, 50), (3, 60), (4, 70), (5, 80), (6, 90)] {
            script.shell(&format!("pane-{number}"), shell);
        }
        script.program(40, "claude", "proj");
        // Started the way the package of Claude Code starts it.
        let packaged = "node /usr/lib/node_modules/@anthropic-ai/claude-code/cli.js";
        script.program(60, packaged, "ask");
        script.program(70, "claude --continue", "done");
        script.program(80, "opencode", "open");
        script.program(90, "claude", "new");
        script.session("proj", SESSION, WORKING, 5_000);
        script.session("ask", SESSION, WAITING, 6_000);
        script.session("done", SESSION, DONE, 7_000);
        // A session of Claude Code where OpenCode works is not OpenCode's.
        script.session("open", SESSION, WORKING, 8_000);
    });
    host
}

/// The settings of the core of a test.
fn options() -> CoreOptions {
    CoreOptions {
        shell: "/bin/sh".into(),
        ..CoreOptions::default()
    }
}

/// A core on the host of a test, without a pane. Nobody reads its events.
fn core_on(host: &Arc<Scripted>, options: CoreOptions) -> Core {
    let (core, mut events) = Core::start_on(options, host.clone());
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    core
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

/// The panes with an agent and what each agent does.
async fn states_of(core: &Core) -> Vec<(PaneId, AgentState)> {
    let agents = agents_of(core).await;
    agents
        .into_iter()
        .map(|agent| (agent.pane, agent.state))
        .collect()
}

/// The panes with an agent.
async fn panes_with_an_agent(core: &Core) -> Vec<PaneId> {
    let agents = agents_of(core).await;
    agents.into_iter().map(|agent| agent.pane).collect()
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

#[tokio::test]
async fn the_agents_of_all_panes_are_listed_in_order_each_with_what_it_does() {
    let host = with_many_agents();
    let core = core_on(&host, options());
    let mut panes = Vec::new();
    for number in 1..=6 {
        panes.push(pane_in(&core, &format!("pane-{number}")).await);
    }

    let agents = agents_of(&core).await;

    let agent = |number: usize, kind: AgentKind, project: &str, state: AgentState| PaneAgent {
        pane: panes[number - 1],
        kind,
        directory: Some(format!("/home/u/{project}")),
        state,
        running: None,
        from_hooks: false,
        subagents: 0,
        waits_for: None,
    };
    // Exactly the panes with an agent, in the order of their numbers. The
    // pane with nothing but a shell is not among them.
    assert_eq!(
        agents,
        [
            agent(1, AgentKind::ClaudeCode, "proj", AgentState::Working),
            agent(3, AgentKind::ClaudeCode, "ask", AgentState::Waiting),
            agent(4, AgentKind::ClaudeCode, "done", AgentState::Done),
            // An agent without a session Mimir can read is there all the
            // same; what it does is not known.
            agent(5, AgentKind::OpenCode, "open", AgentState::Unknown),
            agent(6, AgentKind::ClaudeCode, "new", AgentState::Unknown),
        ]
    );
    // Each of the three sessions was read once, and nothing was read for
    // the agent whose sessions are no files.
    assert_eq!(count(&host.read), 3);
    assert_eq!(count(&host.asked.list_files), 4);
    assert_eq!(count(&host.asked.working_directory), 5);
    core.stop().await;
}

#[tokio::test]
async fn a_round_lists_the_processes_of_a_host_once_however_many_panes_it_has() {
    let host = with_many_agents();
    let core = core_on(&host, options());

    // Without a pane there is nothing to ask a host.
    assert_eq!(agents_of(&core).await, Vec::<PaneAgent>::new());
    assert_eq!(count(&host.asked.processes), 0);
    assert_eq!(count(&host.asked.first_process), 0);

    pane_in(&core, "pane-1").await;
    assert_eq!(agents_of(&core).await.len(), 1);
    assert_eq!(count(&host.asked.processes), 1);
    assert_eq!(count(&host.asked.first_process), 1);

    // Five more panes: one more listing for the round, not five. Only the
    // first process is asked for pane by pane.
    for number in 2..=6 {
        pane_in(&core, &format!("pane-{number}")).await;
    }
    assert_eq!(agents_of(&core).await.len(), 5);
    assert_eq!(count(&host.asked.processes), 2);
    assert_eq!(count(&host.asked.first_process), 1 + 6);
    core.stop().await;
}

#[tokio::test]
async fn panes_whose_sessions_the_host_does_not_know_cost_no_listing() {
    let host = with_many_agents();
    host.set(|script| script.sessions.clear());
    let core = core_on(&host, options());
    pane_in(&core, "pane-1").await;
    pane_in(&core, "pane-3").await;

    // No pane has a first process to look below.
    assert_eq!(agents_of(&core).await, Vec::<PaneAgent>::new());
    assert_eq!(count(&host.asked.first_process), 2);
    assert_eq!(count(&host.asked.processes), 0);
    core.stop().await;
}

#[tokio::test]
async fn the_end_of_a_session_is_read_once_and_again_only_when_the_file_has_changed() {
    let host = with_an_agent();
    let (core, pane) = core_with_a_pane(&host).await;

    assert_eq!(states_of(&core).await, [(pane, AgentState::Working)]);
    assert_eq!(count(&host.read), 1);

    // The file is as it was: the directory is listed again, the file is
    // not read again, and the state is the one that was found.
    for _ in 0..3 {
        assert_eq!(states_of(&core).await, [(pane, AgentState::Working)]);
    }
    assert_eq!(count(&host.read), 1);
    assert_eq!(count(&host.asked.list_files), 4);

    // The agent closed its answer: the file is another, it is read, and
    // the state follows it.
    host.set(|script| script.session("proj", SESSION, DONE, 6_000));
    assert_eq!(states_of(&core).await, [(pane, AgentState::Done)]);
    assert_eq!(count(&host.read), 2);
    assert_eq!(states_of(&core).await, [(pane, AgentState::Done)]);
    assert_eq!(count(&host.read), 2);

    // Written again with the same length: the time alone says that it
    // changed.
    host.set(|script| script.session("proj", SESSION, DONE, 6_001));
    assert_eq!(states_of(&core).await, [(pane, AgentState::Done)]);
    assert_eq!(count(&host.read), 3);
    core.stop().await;
}

#[tokio::test]
async fn what_is_remembered_of_a_session_goes_when_another_file_is_the_newest() {
    let host = with_an_agent();
    let (core, pane) = core_with_a_pane(&host).await;
    assert_eq!(states_of(&core).await, [(pane, AgentState::Working)]);
    assert_eq!(count(&host.read), 1);

    // A newer session in the same directory: that one is the agent's now.
    host.set(|script| script.session("proj", OTHER, WAITING, 9_000));
    assert_eq!(states_of(&core).await, [(pane, AgentState::Waiting)]);
    assert_eq!(count(&host.read), 2);
    assert_eq!(states_of(&core).await, [(pane, AgentState::Waiting)]);
    assert_eq!(count(&host.read), 2);

    // The other one turns out to be the older: the first session is the
    // newest again, exactly as it was when it was read. It is read anew:
    // one file is remembered for a pane, not every file that ever was its
    // session.
    host.set(|script| script.session("proj", OTHER, WAITING, 1_000));
    assert_eq!(states_of(&core).await, [(pane, AgentState::Working)]);
    assert_eq!(count(&host.read), 3);
    core.stop().await;
}

#[tokio::test]
async fn an_agent_that_ended_is_gone_at_the_next_round_and_nothing_of_it_is_remembered() {
    let host = with_an_agent();
    let (core, pane) = core_with_a_pane(&host).await;
    assert_eq!(states_of(&core).await, [(pane, AgentState::Working)]);
    assert_eq!(count(&host.read), 1);

    // The agent ends; the shell it was started from stays.
    host.set(|script| script.listing = "1 0 init\n40 1 -bash\n".to_owned());
    assert_eq!(agents_of(&core).await, Vec::<PaneAgent>::new());

    // An agent is started in the pane again. Its session file is as the
    // one before left it, and it is read all the same: what was known of
    // the agent that ended went with it.
    host.set(|script| script.listing = "1 0 init\n40 1 -bash\n41 40 claude\n".to_owned());
    assert_eq!(states_of(&core).await, [(pane, AgentState::Working)]);
    assert_eq!(count(&host.read), 2);
    core.stop().await;
}

#[tokio::test]
async fn a_pane_that_is_closed_is_not_listed_even_by_a_round_that_was_under_way() {
    let host = with_many_agents();
    let core = core_on(&host, options());
    let works = pane_in(&core, "pane-1").await;
    let asks = pane_in(&core, "pane-3").await;
    assert_eq!(panes_with_an_agent(&core).await, [works, asks]);

    // Closed between two rounds. (For the host of the test the session is
    // still there: the core alone knows that its pane is not.)
    let closed = core.request(Request::ClosePane { pane: works }).await;
    assert_eq!(closed, Response::Done);
    assert_eq!(panes_with_an_agent(&core).await, [asks]);

    // Closed while a round asks the host about it: the round finds the
    // agent, and the core does not pass on what was found for a pane that
    // is gone.
    host.set(|script| script.slow = Some(Duration::from_millis(200)));
    let round = core.send(Request::Agents {});
    let closed = core.send(Request::ClosePane { pane: asks });
    assert_eq!(closed.await, Response::Done);
    assert_eq!(round.await, Response::Agents { agents: Vec::new() });
    core.stop().await;
}

#[tokio::test]
async fn a_host_that_cannot_say_what_runs_on_it_leaves_its_panes_out_of_the_list() {
    for way in ["not supported", "not connected", "failed"] {
        let host = with_an_agent();
        host.set(|script| match way {
            "not supported" => script.cannot = true,
            "not connected" => script.not_connected = true,
            _ => script.failing = true,
        });
        let (core, pane) = core_with_a_pane(&host).await;

        // An answer without the panes of that host, not a failure of the
        // whole question, and nothing of a session was looked at.
        let answer = core.request(Request::Agents {}).await;
        assert_eq!(answer, Response::Agents { agents: Vec::new() }, "{way}");
        assert_eq!(count(&host.asked.list_files), 0, "{way}");
        assert_eq!(count(&host.read), 0, "{way}");

        // Once the host answers again, its panes are back.
        host.set(|script| {
            script.cannot = false;
            script.not_connected = false;
            script.failing = false;
        });
        assert_eq!(agents_of(&core).await, [in_proj(pane, AgentState::Working)]);
        core.stop().await;
    }
}

#[tokio::test]
async fn an_agent_whose_session_the_host_cannot_read_is_listed_with_an_unknown_state() {
    let host = with_an_agent();
    host.set(|script| script.no_files = true);
    let (core, pane) = core_with_a_pane(&host).await;

    // The agent runs, and the list says so; what it does is not known.
    assert_eq!(agents_of(&core).await, [in_proj(pane, AgentState::Unknown)]);
    assert_eq!(agents_of(&core).await, [in_proj(pane, AgentState::Unknown)]);

    // Nothing was remembered of a session that could not be read.
    host.set(|script| script.no_files = false);
    assert_eq!(agents_of(&core).await, [in_proj(pane, AgentState::Working)]);
    assert_eq!(count(&host.read), 1);

    // The host does not tell where the agent works: no directory, and so
    // no session to look for.
    host.set(|script| script.directories.clear());
    let nowhere = PaneAgent {
        directory: None,
        ..in_proj(pane, AgentState::Unknown)
    };
    assert_eq!(agents_of(&core).await, [nowhere]);
    core.stop().await;
}

#[tokio::test]
async fn a_host_that_does_not_answer_in_time_is_left_out_and_holds_up_nothing_else() {
    let host = with_an_agent();
    // An hour for a listing: the test is over long before.
    host.set(|script| script.slow = Some(Duration::from_secs(3600)));
    let impatient = CoreOptions {
        agent_patience: Duration::from_millis(300),
        ..options()
    };
    let core = core_on(&host, impatient);
    let pane = pane_in(&core, "pane-1").await;

    let round = core.send(Request::Agents {});
    // While the host is silent the core answers everything else at once.
    let listed = timeout(PATIENCE, core.request(Request::ListPanes {})).await;
    let listed = listed.expect("the core is not held up");
    assert_eq!(listed, Response::Panes { panes: vec![pane] });
    // The round ends when the patience with the host does, without the
    // panes of that host.
    let answer = timeout(PATIENCE, round).await;
    let answer = answer.expect("the round does not wait for the host");
    assert_eq!(answer, Response::Agents { agents: Vec::new() });

    // The round that gave up is not in the way of the next one, and the
    // host is asked again as if nothing had been.
    host.set(|script| script.slow = None);
    let agents = timeout(PATIENCE, agents_of(&core)).await;
    let agents = agents.expect("a new round is answered");
    assert_eq!(agents, [in_proj(pane, AgentState::Working)]);
    core.stop().await;
}

#[tokio::test]
async fn who_asks_while_a_round_is_under_way_gets_the_answer_of_that_round() {
    let host = with_an_agent();
    host.set(|script| script.slow = Some(Duration::from_millis(200)));
    let (core, pane) = core_with_a_pane(&host).await;

    // Three ask at once.
    let first = core.send(Request::Agents {});
    let second = core.send(Request::Agents {});
    let third = core.send(Request::Agents {});
    let (first, second, third) = tokio::join!(first, second, third);

    let expected = Response::Agents {
        agents: vec![in_proj(pane, AgentState::Working)],
    };
    assert_eq!(first, expected);
    assert_eq!(second, expected);
    assert_eq!(third, expected);
    // One round answered the three: the host was asked once.
    assert_eq!(count(&host.asked.first_process), 1);
    assert_eq!(count(&host.asked.processes), 1);
    assert_eq!(count(&host.read), 1);

    // Who asks when that round is done starts one of its own.
    assert_eq!(core.request(Request::Agents {}).await, expected);
    assert_eq!(count(&host.asked.processes), 2);
    core.stop().await;
}

#[tokio::test]
async fn more_askers_than_one_round_answers_are_told_that_the_core_is_busy() {
    let host = with_an_agent();
    host.set(|script| script.slow = Some(Duration::from_millis(200)));
    let (core, pane) = core_with_a_pane(&host).await;

    // More than one round lets wait for it, fewer than the core takes in
    // at all. They are all queued before the core gets to the first.
    let asked: Vec<_> = (0..200).map(|_| core.send(Request::Agents {})).collect();
    let (mut answered, mut busy) = (0, 0);
    for response in asked {
        match response.await {
            Response::Agents { agents } => {
                assert_eq!(agents, [in_proj(pane, AgentState::Working)]);
                answered += 1;
            }
            Response::Error {
                code: ErrorCode::Busy,
                ..
            } => busy += 1,
            other => panic!("{other:?}"),
        }
    }
    assert!(answered > 1 && busy > 0, "{answered} answered, {busy} busy");
    assert_eq!(answered + busy, 200);
    // Whoever was answered was answered by the one round.
    assert_eq!(count(&host.asked.processes), 1);
    core.stop().await;
}

#[tokio::test]
async fn nothing_a_session_says_is_in_the_answer_about_all_panes() {
    let host = with_many_agents();
    let core = core_on(&host, options());
    for number in 1..=6 {
        pane_in(&core, &format!("pane-{number}")).await;
    }

    let answer = core.request(Request::Agents {}).await;

    // Neither printed nor as it travels: not what was typed to an agent,
    // not what it answered or ran, not the name of its session file.
    let printed = format!("{answer:?}");
    let sent = serde_json::to_string(&answer).unwrap();
    for said in [
        "find the bug",
        "parser.rs",
        "cargo test",
        "paint the fence",
        "Which colour",
        "through",
        SESSION,
    ] {
        assert!(!printed.contains(said), "{said} in {printed}");
        assert!(!sent.contains(said), "{said} in {sent}");
    }
    // What it is made of is to be seen: the kind, where the agent works,
    // what it does.
    for shown in ["ClaudeCode", "OpenCode", "/home/u/ask", "Waiting", "Done"] {
        assert!(printed.contains(shown), "{shown} not in {printed}");
    }

    // And there is no place in it for more: every agent is its pane, its
    // kind, where it works and one of four states.
    let sent: serde_json::Value = serde_json::from_str(&sent).unwrap();
    let agents = sent["agents"].as_array().expect("a list of agents");
    assert_eq!(agents.len(), 5);
    for agent in agents {
        let mut fields: Vec<&str> = agent
            .as_object()
            .expect("an object")
            .keys()
            .map(String::as_str)
            .collect();
        fields.sort_unstable();
        assert_eq!(fields, ["directory", "kind", "pane", "state"]);
        assert!(agent["pane"].is_u64(), "{agent}");
        let kind = agent["kind"].as_str().expect("a kind");
        assert!(["claude_code", "open_code"].contains(&kind), "{agent}");
        let state = agent["state"].as_str().expect("a state");
        let states = ["working", "waiting", "done", "unknown"];
        assert!(states.contains(&state), "{agent}");
    }
    core.stop().await;
}

// Panes on SSH hosts. The questions of a round go to a host only if the
// profile of that host asks for it. No host is contacted here: a program
// of the test stands in the place of `ssh`.

/// What stands in the place of `ssh`: it writes a line for each call into
/// a file beside itself and ends the way `ssh` does without a connection.
/// While a file `ssh.silent` is beside it, it says nothing for a long
/// while instead, as `ssh` does over a connection that went dead; it is
/// the sleeping program itself then, so that it ends when the core lets
/// go of it.
const NO_SSH: &str = r#"#!/bin/sh
echo called >> "$0.calls"
if [ -e "$0.silent" ]; then exec sleep 120; fi
exit 255
"#;

/// A program in the place of `ssh` that reaches no host.
struct NoSsh {
    directory: tempfile::TempDir,
}

impl NoSsh {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let program = directory.path().join("ssh");
        std::fs::write(&program, NO_SSH).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        Self { directory }
    }

    fn path(&self, name: &str) -> std::path::PathBuf {
        self.directory.path().join(name)
    }

    /// An ssh client that is this program and reads nothing of the user's.
    fn client(&self) -> SshClient {
        SshClient {
            program: self.path("ssh"),
            config: Some("/dev/null".into()),
            known_hosts: Some(self.path("known_hosts")),
            own_known_hosts: None,
            agent: false,
            control_directory: self.path("control"),
        }
    }

    /// How often the program was called so far, for whatever.
    fn calls(&self) -> usize {
        std::fs::read_to_string(self.path("ssh.calls"))
            .unwrap_or_default()
            .lines()
            .count()
    }

    /// From now on the program says nothing when it is called, or ends at
    /// once again.
    fn silent(&self, silent: bool) {
        if silent {
            std::fs::write(self.path("ssh.silent"), b"").unwrap();
        } else {
            std::fs::remove_file(self.path("ssh.silent")).unwrap();
        }
    }
}

/// A core on the host of a test that keeps its data in `data` and reaches
/// "hosts" with the program of the test.
fn core_with_hosts(
    host: &Arc<Scripted>,
    ssh: &NoSsh,
    data: &Path,
    options: CoreOptions,
) -> (Core, tokio::sync::mpsc::Receiver<Event>) {
    let options = CoreOptions {
        data: Some(data.to_owned()),
        ssh: Some(ssh.client()),
        ..options
    };
    Core::start_on(options, host.clone())
}

/// Stores a made-up profile whose panes get a session on their host, and
/// which asks for agents to be looked for there or does not.
async fn stored_profile(core: &Core, agent_host: bool) -> SshProfile {
    let profile = Box::new(SshProfile {
        host: "example.invalid".to_owned(),
        user: "dev".to_owned(),
        tmux: true,
        agent_host,
        purpose: Some(kind_for(agent_host)),
        ..SshProfile::default()
    });
    match core.request(Request::SaveProfile { profile }).await {
        Response::ProfileSaved { profile } => *profile,
        other => panic!("not saved: {other:?}"),
    }
}

/// The kind a new profile needs: a profile that looks for agents is an
/// agent host, one that does not a server (the core has no third kind for
/// a new profile).
fn kind_for(agent_host: bool) -> SshPurpose {
    if agent_host {
        SshPurpose::AgentHost
    } else {
        SshPurpose::Server
    }
}

/// Stores the profile again with the search for agents on or off.
async fn switched(core: &Core, profile: &SshProfile, agent_host: bool) {
    let profile = Box::new(SshProfile {
        agent_host,
        purpose: Some(kind_for(agent_host)),
        ..profile.clone()
    });
    let saved = core.request(Request::SaveProfile { profile }).await;
    assert!(matches!(saved, Response::ProfileSaved { .. }), "{saved:?}");
}

/// Opens a pane on the host of a profile and waits until its try to
/// connect has ended. From then on the program in the place of `ssh` is
/// called only when somebody asks the host something.
async fn pane_on_host(
    core: &Core,
    events: &mut tokio::sync::mpsc::Receiver<Event>,
    profile: &str,
) -> PaneId {
    let opened = core
        .request(Request::OpenSshPane {
            profile: profile.to_owned(),
            session: None,
            columns: 80,
            rows: 24,
            for_client: false,
            isolated: false,
        })
        .await;
    let Response::PaneOpened { pane } = opened else {
        panic!("no pane: {opened:?}");
    };
    loop {
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(Event::PaneExited { pane: ended, .. })) if ended == pane => return pane,
            Ok(Some(_)) => {}
            other => panic!("the pane never gave up connecting: {other:?}"),
        }
    }
}

#[tokio::test]
async fn a_pane_on_a_host_is_asked_about_only_if_its_profile_says_so() {
    let ssh = NoSsh::new();
    let data = tempfile::tempdir().unwrap();
    let host = with_an_agent();
    let (core, mut events) = core_with_hosts(&host, &ssh, data.path(), options());
    let here = pane_in(&core, "pane-1").await;

    // A profile that does not ask for agents to be looked for.
    let quiet = stored_profile(&core, false).await;
    pane_on_host(&core, &mut events, &quiet.id).await;
    let before = ssh.calls();
    assert!(before > 0, "the pane tried to connect with the program");

    // Its host is not asked: not by a command beside the session, not even
    // whether its connection stands. The agent on this machine is listed.
    assert_eq!(agents_of(&core).await, [in_proj(here, AgentState::Working)]);
    assert_eq!(ssh.calls(), before);

    // A profile that asks for it: its host is asked. It cannot answer, for
    // there is no connection and nothing here makes one. Its pane is left
    // out, and the agent on this machine is listed all the same.
    let looked_at = stored_profile(&core, true).await;
    pane_on_host(&core, &mut events, &looked_at.id).await;
    let before = ssh.calls();
    assert_eq!(agents_of(&core).await, [in_proj(here, AgentState::Working)]);
    assert!(ssh.calls() > before, "the host of the profile was asked");
    core.stop().await;
}

#[tokio::test]
async fn a_host_is_asked_no_more_once_the_user_has_switched_that_off() {
    let ssh = NoSsh::new();
    let data = tempfile::tempdir().unwrap();
    let host = with_an_agent();
    let (core, mut events) = core_with_hosts(&host, &ssh, data.path(), options());
    let profile = stored_profile(&core, true).await;
    pane_on_host(&core, &mut events, &profile.id).await;
    let before = ssh.calls();
    agents_of(&core).await;
    assert!(ssh.calls() > before, "the host of the profile was asked");

    // The user switches it off in the profile. No pane is opened after
    // that, so the core still has the host as it was made: it is asked no
    // more all the same.
    switched(&core, &profile, false).await;
    let before = ssh.calls();
    agents_of(&core).await;
    assert_eq!(ssh.calls(), before);

    // Switched on again, it holds from the next pane that is opened on the
    // host: the profile is read for that, and what it says then counts.
    switched(&core, &profile, true).await;
    agents_of(&core).await;
    assert_eq!(ssh.calls(), before);
    pane_on_host(&core, &mut events, &profile.id).await;
    let before = ssh.calls();
    agents_of(&core).await;
    assert!(ssh.calls() > before, "the host is asked again");

    // A profile that is deleted leaves no wish behind.
    let id = profile.id.clone();
    let deleted = core.request(Request::DeleteProfile { id }).await;
    assert_eq!(deleted, Response::Done);
    let before = ssh.calls();
    agents_of(&core).await;
    assert_eq!(ssh.calls(), before);
    core.stop().await;
}

#[tokio::test]
async fn a_silent_host_does_not_keep_the_agents_of_this_machine_waiting() {
    let ssh = NoSsh::new();
    let data = tempfile::tempdir().unwrap();
    let host = with_an_agent();
    let impatient = CoreOptions {
        agent_patience: Duration::from_millis(500),
        ..options()
    };
    let (core, mut events) = core_with_hosts(&host, &ssh, data.path(), impatient);
    let here = pane_in(&core, "pane-1").await;
    let profile = stored_profile(&core, true).await;
    pane_on_host(&core, &mut events, &profile.id).await;
    ssh.silent(true);
    let before = ssh.calls();

    // The host is asked and says nothing. The round waits for it as long
    // as its patience goes, not as long as the host takes, and the agent
    // on this machine is in the answer.
    let agents = timeout(PATIENCE, agents_of(&core)).await;
    let agents = agents.expect("the round does not wait for the silent host");
    assert_eq!(agents, [in_proj(here, AgentState::Working)]);
    assert!(ssh.calls() > before, "the host of the profile was asked");

    // The core ends the connections of its hosts when it stops; that is
    // not to wait for a program that says nothing either.
    ssh.silent(false);
    core.stop().await;
}
