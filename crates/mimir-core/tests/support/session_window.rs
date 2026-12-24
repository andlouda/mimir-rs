//! A window behind the gate for the tests of the earlier sessions of an
//! agent (`tests/agent_session_tools.rs`, `tests/agent_sessions_kept.rs`):
//! it carries nothing out and remembers what it was asked. Not every test
//! file uses all of it.

#![allow(dead_code)]

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mimir_core::access::{
    AccessSettings, Carried, ClientInfo, Confirmation, Executor, Gate, Offer, Refusal, Reply,
    Role, Service, Verdict,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditOutcome, AuditSink};
use mimir_proto::control::{
    AgentSessionInfo, Levels, PaneInfo, RefusalCode, ServerMessage, Tool, THIS_MACHINE,
};
use mimir_proto::{AgentKind, AgentState, PaneAgent, PaneId};
use tokio::time::timeout;

pub const PATIENCE: Duration = Duration::from_secs(20);
/// The id of the calls of these tests.
pub const ID: u64 = 7;
/// The pane the window says it opened.
pub const OPENED: u64 = 9;
/// The id of a profile.
pub const PROFILE: &str = "0123456789abcdef0123456789abcdef";
/// A project directory and a session in it that no pane shows.
pub const PROJECT: &str = "-home-u-proj";
pub const SESSION: &str = "0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e";
/// Another project directory and the session in it that pane 2 shows.
pub const OTHER_PROJECT: &str = "-home-u-other";
pub const SHOWN_SESSION: &str = "1c8e2d0f-6b4a-4d32-8e9f-0a1b2c3d4e5f";

pub const ALL: Levels = Levels {
    read: true,
    navigate: true,
    write: true,
    run: true,
};

/// A log that keeps its entries in memory and can be told to fail.
#[derive(Default)]
pub struct Log {
    pub entries: Mutex<Vec<AuditEntry>>,
    pub fails: Mutex<bool>,
}

impl Log {
    pub fn entries(&self) -> Vec<AuditEntry> {
        self.entries.lock().unwrap().clone()
    }

    pub fn outcomes(&self) -> Vec<AuditOutcome> {
        self.entries().iter().map(|entry| entry.outcome).collect()
    }
}

impl AuditSink for Log {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        if *self.fails.lock().unwrap() {
            return Err(AuditError);
        }
        self.entries.lock().unwrap().push(entry.clone());
        Ok(())
    }
}

/// A window with the panes 1, 2 and 3 that knows two earlier sessions. It
/// carries nothing out: it remembers what it was asked.
pub struct Window {
    /// What it says the earlier sessions are, to a client and to the gate.
    pub sessions: Mutex<Result<Carried, Refusal>>,
    /// What it answers to `resume_agent_session`.
    pub resumed: Mutex<Carried>,
    /// What the user answers.
    pub says: Mutex<Verdict>,
    /// What it was told to carry out.
    pub carried: Mutex<Vec<Tool>>,
    /// The questions it was told to ask, each with what it offered.
    pub questions: Mutex<Vec<(Confirmation, Offer)>>,
    /// How often the gate looked at the sessions itself.
    pub looks: AtomicUsize,
    /// What the user does while a question stands.
    pub meanwhile: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// Whether it can show the user the line that resuming runs.
    pub shows_line: Mutex<bool>,
    /// The sessions it was asked to show the line of: profile, project, id.
    pub lines_asked: Mutex<Vec<[String; 3]>>,
}

impl Window {
    fn new() -> Self {
        Self {
            sessions: Mutex::new(Ok(two_sessions())),
            resumed: Mutex::new(Carried::Resumed {
                pane: OPENED,
                typed: true,
                was_open: false,
            }),
            says: Mutex::new(Verdict::Once),
            carried: Mutex::new(Vec::new()),
            questions: Mutex::new(Vec::new()),
            looks: AtomicUsize::new(0),
            meanwhile: Mutex::new(None),
            shows_line: Mutex::new(true),
            lines_asked: Mutex::new(Vec::new()),
        }
    }

    pub fn carried(&self) -> Vec<Tool> {
        self.carried.lock().unwrap().clone()
    }

    pub fn questions(&self) -> Vec<(Confirmation, Offer)> {
        self.questions.lock().unwrap().clone()
    }

    pub fn looks(&self) -> usize {
        self.looks.load(Ordering::SeqCst)
    }

    pub fn lists(&self, sessions: Result<Carried, Refusal>) {
        *self.sessions.lock().unwrap() = sessions;
    }
}

impl Executor for Window {
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>> {
        Box::pin(async { Ok(vec![pane(1), pane(2), pane(3)]) })
    }

    fn carry_out(&self, tool: Tool) -> Reply<'_, Result<Carried, Refusal>> {
        let answer = match &tool {
            Tool::ListAgentSessions { .. } => self.sessions.lock().unwrap().clone(),
            Tool::ResumeAgentSession { .. } => Ok(self.resumed.lock().unwrap().clone()),
            _ => Ok(Carried::Done),
        };
        self.carried.lock().unwrap().push(tool);
        Box::pin(async move { answer })
    }

    /// The look of the gate before a session is resumed: counted, and not
    /// among what was carried out.
    fn agent_sessions(&self, _profile: String) -> Reply<'_, Result<Carried, Refusal>> {
        self.looks.fetch_add(1, Ordering::SeqCst);
        let answer = self.sessions.lock().unwrap().clone();
        Box::pin(async move { answer })
    }

    fn shows_resume_line(&self, session: [String; 3]) -> Reply<'_, bool> {
        self.lines_asked.lock().unwrap().push(session);
        let shows = *self.shows_line.lock().unwrap();
        Box::pin(async move { shows })
    }

    /// The gate asks with what the question offers (`confirm_offer`).
    fn confirm(&self, _question: Confirmation) -> Reply<'_, bool> {
        let yes = *self.says.lock().unwrap() != Verdict::Refuse;
        Box::pin(async move { yes })
    }

    fn confirm_offer(&self, question: Confirmation, offer: Offer) -> Reply<'_, Verdict> {
        self.questions.lock().unwrap().push((question, offer));
        let happens = self.meanwhile.lock().unwrap().take();
        if let Some(happens) = happens {
            happens();
        }
        let verdict = *self.says.lock().unwrap();
        Box::pin(async move { verdict })
    }
}

pub fn pane(number: u64) -> PaneInfo {
    PaneInfo {
        pane: number,
        title: format!("shell {number}"),
        host: "localhost".to_owned(),
        active: number == 1,
        minimized: false,
        zoomed: false,
        name: None,
        agent: None,
        tmux: false,
        folder: None,
        simple_commands_unasked: false,
    }
}

pub fn info(project: &str, session: &str, pane: Option<u64>) -> AgentSessionInfo {
    AgentSessionInfo {
        project: project.to_owned(),
        session: session.to_owned(),
        modified_ms: 1_800_000_000_000,
        pane,
    }
}

/// A list of the window with no older sessions beyond it.
pub fn listing(sessions: Vec<AgentSessionInfo>) -> Carried {
    listing_with(sessions, 0, false)
}

pub fn listing_with(sessions: Vec<AgentSessionInfo>, more: u32, marks_unknown: bool) -> Carried {
    Carried::AgentSessions {
        connected: true,
        readable: true,
        sessions,
        more,
        marks_unknown,
    }
}

/// Whether an answer says that there are sessions beyond the ones listed.
pub fn more_of(answer: &ServerMessage) -> bool {
    match answer {
        ServerMessage::AgentSessions { more, .. } => *more,
        other => panic!("not a list of sessions: {other:?}"),
    }
}

/// One session no pane shows, and one that pane 2 shows.
pub fn two_sessions() -> Carried {
    listing(vec![
        info(PROJECT, SESSION, None),
        info(OTHER_PROJECT, SHOWN_SESSION, Some(2)),
    ])
}

/// Claude Code in a pane, working in this directory if one is named.
pub fn agent(pane: u64, directory: Option<&str>) -> PaneAgent {
    PaneAgent {
        pane: PaneId(pane),
        kind: AgentKind::ClaudeCode,
        directory: directory.map(str::to_owned),
        state: AgentState::Unknown,
        running: None,
        from_hooks: false,
        subagents: 0,
        waits_for: None,
    }
}

pub struct Setup {
    pub gate: Arc<Gate>,
    pub window: Arc<Window>,
    pub log: Arc<Log>,
}

/// A gate with access switched on and these levels, in front of the
/// window, which has told that no pane has an agent, and with
/// `resume_agent_session` OPENED for the test: the tool is held back in
/// every gate the program makes (`docs/SPEC.md`, "`resume_agent_session`
/// ist zurückgehalten"), and what stands behind that one guard is tested
/// here as it will work once the guard goes. [`shipped`] is the gate as
/// the program makes it.
pub fn setup(levels: Levels) -> Setup {
    let setup = untold(levels);
    setup.gate.set_agents(Vec::new(), BTreeSet::new());
    setup
}

/// The same before the window has told the gate anything about agents.
pub fn untold(levels: Levels) -> Setup {
    let setup = as_made(levels);
    setup.gate.open_resume_for_tests();
    setup
}

/// A gate as the program makes it, with access switched on and these
/// levels: `resume_agent_session` is held back.
pub fn shipped(levels: Levels) -> Setup {
    let setup = as_made(levels);
    setup.gate.set_agents(Vec::new(), BTreeSet::new());
    setup
}

fn as_made(levels: Levels) -> Setup {
    let log = Arc::new(Log::default());
    let window = Arc::new(Window::new());
    let gate = Arc::new(Gate::new(window.clone(), log.clone()));
    gate.set_settings(AccessSettings {
        enabled: true,
        levels,
    });
    Setup { gate, window, log }
}

pub fn client() -> ClientInfo {
    ClientInfo {
        role: Role::Test,
        name: "a test".to_owned(),
    }
}

pub async fn call(setup: &Setup, tool: Tool) -> ServerMessage {
    let client = client();
    let answer = timeout(PATIENCE, setup.gate.call(&client, ID, tool)).await;
    answer.expect("the gate answers in time")
}

pub fn list(profile: &str) -> Tool {
    Tool::ListAgentSessions {
        profile: profile.to_owned(),
    }
}

pub fn resume(profile: &str, project: &str, session: &str) -> Tool {
    Tool::ResumeAgentSession {
        profile: profile.to_owned(),
        project: project.to_owned(),
        session: session.to_owned(),
        name: None,
    }
}

/// The sessions an answer lists.
pub fn listed(answer: &ServerMessage) -> Vec<AgentSessionInfo> {
    match answer {
        ServerMessage::AgentSessions { sessions, .. } => sessions.clone(),
        other => panic!("not a list of sessions: {other:?}"),
    }
}

pub fn code_of(answer: &ServerMessage) -> RefusalCode {
    match answer {
        ServerMessage::Refused { code, .. } => *code,
        other => panic!("not a refusal: {other:?}"),
    }
}

/// What a client is told for a session that is not there.
pub async fn refusal_for_a_missing_session() -> ServerMessage {
    let setup = setup(ALL);
    let answer = call(&setup, resume(THIS_MACHINE, PROJECT, "ffffffff-0000")).await;
    assert_eq!(code_of(&answer), RefusalCode::Invalid);
    answer
}
