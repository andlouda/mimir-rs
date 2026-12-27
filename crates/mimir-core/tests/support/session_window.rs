//! A window behind the gate for the tests of the two tools for earlier
//! sessions (`tests/agent_session_tools.rs`): it carries nothing out and
//! remembers everything it was asked, so that a test can hold that it was
//! asked nothing.

#![allow(dead_code)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mimir_core::access::{
    AccessSettings, Carried, ClientInfo, Confirmation, Executor, Gate, Offer, Refusal, Reply,
    Role, Service, Verdict,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditOutcome, AuditSink};
use mimir_proto::control::{Levels, PaneInfo, RefusalCode, ServerMessage, Tool};
use tokio::time::timeout;

pub const PATIENCE: Duration = Duration::from_secs(20);
/// The id of the calls of these tests.
pub const ID: u64 = 7;
/// The id of a profile.
pub const PROFILE: &str = "0123456789abcdef0123456789abcdef";
/// The id of another profile, which nobody stored.
pub const NO_PROFILE: &str = "ffffffffffffffffffffffffffffffff";
/// A project directory and a session in it.
pub const PROJECT: &str = "-home-u-proj";
pub const SESSION: &str = "0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e";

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

/// A window with the panes 1, 2 and 3. Whatever it is asked, it remembers
/// and answers as a window would that carried it out.
pub struct Window {
    /// What the user answers.
    pub says: Mutex<Verdict>,
    /// What it was told to carry out.
    pub carried: Mutex<Vec<Tool>>,
    /// The questions it was told to ask, each with what it offered.
    pub questions: Mutex<Vec<(Confirmation, Offer)>>,
    /// How often it was asked for its panes.
    pub panes_asked: AtomicUsize,
}

impl Window {
    fn new() -> Self {
        Self {
            says: Mutex::new(Verdict::Once),
            carried: Mutex::new(Vec::new()),
            questions: Mutex::new(Vec::new()),
            panes_asked: AtomicUsize::new(0),
        }
    }

    pub fn carried(&self) -> Vec<Tool> {
        self.carried.lock().unwrap().clone()
    }

    pub fn questions(&self) -> Vec<(Confirmation, Offer)> {
        self.questions.lock().unwrap().clone()
    }

    pub fn panes_asked(&self) -> usize {
        self.panes_asked.load(Ordering::SeqCst)
    }
}

impl Executor for Window {
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>> {
        self.panes_asked.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(vec![pane(1), pane(2), pane(3)]) })
    }

    fn carry_out(&self, tool: Tool) -> Reply<'_, Result<Carried, Refusal>> {
        // A window that would oblige: it says that a pane was opened.
        self.carried.lock().unwrap().push(tool);
        Box::pin(async { Ok(Carried::Opened { pane: 9 }) })
    }

    /// The gate asks with what the question offers (`confirm_offer`).
    fn confirm(&self, _question: Confirmation) -> Reply<'_, bool> {
        let yes = *self.says.lock().unwrap() != Verdict::Refuse;
        Box::pin(async move { yes })
    }

    fn confirm_offer(&self, question: Confirmation, offer: Offer) -> Reply<'_, Verdict> {
        self.questions.lock().unwrap().push((question, offer));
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

pub struct Setup {
    pub gate: Arc<Gate>,
    pub window: Arc<Window>,
    pub log: Arc<Log>,
}

/// A gate as the program makes it, with access switched on and these
/// levels, in front of the window.
pub fn setup(levels: Levels) -> Setup {
    let log = Arc::new(Log::default());
    let window = Arc::new(Window::new());
    let gate = Arc::new(Gate::new(window.clone(), log.clone()));
    gate.set_settings_unticketed(AccessSettings {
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

/// The code and the words of a refusal.
pub fn refusal_of(answer: &ServerMessage) -> (RefusalCode, &str) {
    match answer {
        ServerMessage::Refused { code, message, .. } => (*code, message.as_str()),
        other => panic!("not a refusal: {other:?}"),
    }
}
