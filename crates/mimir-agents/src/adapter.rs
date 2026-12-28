//! What one agent does its own way, behind one interface (`docs/SPEC.md`,
//! "Agenten über Adapter").
//!
//! The core knows an agent only through [`Adapter`] and through the events
//! of [`mimir_proto::agent_event`]. Another agent is added by writing its
//! adapter, never by copying the way of an existing one. An adapter is pure:
//! it reads no file, starts nothing and knows no window.
//!
//! The interface grows with what is moved behind it; the specification
//! names the questions that are still answered elsewhere.

use mimir_proto::{AgentEvent, AgentKind, WaitsFor};
use serde_json::{Map, Value};

/// What Mimir can do with an agent. Asked, never assumed: what is `false`
/// here is not offered, and nothing may look as if it were there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Abilities {
    /// Its hooks tell Mimir what it does.
    pub hooks: bool,
    /// A hook can stop a call before it runs.
    pub checks: bool,
    /// Its hooks can tell what a call was about, for the record.
    pub records: bool,
    /// It keeps its sessions in files that this crate reads.
    pub session_files: bool,
    /// An earlier session can be gone on with.
    pub resumes: bool,
}

/// What of the input of a user answers a question of an agent. Only that
/// there was such a key is kept, never a byte of the input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AnswerKeys {
    /// A key that ends a question for a permission whatever its dialog
    /// shows.
    pub ends_a_permission: bool,
}

impl AnswerKeys {
    /// Whether there is anything in them that could answer a question.
    pub fn any(self) -> bool {
        self.ends_a_permission
    }

    /// Whether a question of this kind is answered by them. A question for
    /// an input is ended by no key Mimir could know: its dialog may have
    /// several steps.
    pub fn answers(self, what: WaitsFor) -> bool {
        match what {
            WaitsFor::Permission => self.ends_a_permission,
            WaitsFor::Input | WaitsFor::Subagents => false,
        }
    }
}

/// One agent.
pub trait Adapter: Sync {
    fn kind(&self) -> AgentKind;

    fn abilities(&self) -> Abilities;

    /// The names of the programs that are this agent, in small letters.
    fn programs(&self) -> &'static [&'static str];

    /// The event in the object a hook of this agent sent, held strictly to
    /// its form. `None` for everything else: a field too many, one of
    /// another form, an event Mimir does not know.
    fn event(&self, fields: Map<String, Value>) -> Option<AgentEvent>;

    /// Whether the file its hooks are set up in says itself that none of
    /// them runs. An entry that stands in such a file does nothing.
    fn hooks_switched_off(&self, hook_file: &[u8]) -> bool;

    /// The command that goes on with the earlier session of this id, as
    /// single words and never as text for a shell. `None` where the agent
    /// cannot ([`Abilities::resumes`]) or the id has not the form of one.
    fn resume(&self, session: &str) -> Option<Vec<String>>;

    /// What these bytes, typed into its pane at once, answer.
    fn answer_keys(&self, bytes: &[u8]) -> AnswerKeys;
}

/// The adapters of all agents Mimir knows.
pub fn adapters() -> [&'static dyn Adapter; AgentKind::ALL.len()] {
    AgentKind::ALL.map(adapter)
}

/// The adapter of an agent.
pub fn adapter(kind: AgentKind) -> &'static dyn Adapter {
    match kind {
        AgentKind::ClaudeCode => &crate::claude::ClaudeCode,
        AgentKind::OpenCode => &crate::opencode::OpenCode,
    }
}

/// Whose event a line of a hook is that does not say it: the hooks that are
/// set up already send no name of their agent.
pub const AGENT_OF_UNNAMED_LINES: AgentKind = AgentKind::ClaudeCode;
