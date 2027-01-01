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

use mimir_proto::{AgentEvent, AgentKind, AgentProgram, WaitsFor};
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
    /// A key that ends such a question if its dialog has that choice. The
    /// question stays open then, as far as anybody can tell: only what comes
    /// behind it is no answer to that question for sure.
    pub may_end_a_permission: bool,
}

impl AnswerKeys {
    /// Whether there is anything in them that answers a question for sure.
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

/// How the program of an agent is recognised. Apart from [`Adapter`]
/// because one agent is recognised and nothing more ([`crate::codex`]).
pub trait Recognised: Sync {
    fn program(&self) -> AgentProgram;

    /// The names of the programs that are this agent, in small letters.
    fn programs(&self) -> &'static [&'static str];

    /// The directories of its packages, for a script whose own name says
    /// nothing (`cli.js`).
    fn packages(&self) -> &'static [&'static str];

    /// The paths its program, or the script that is it, is installed at
    /// ([`crate::front`]). One that begins with `/` is the whole path; any
    /// other is the end of one, from the directory on that is the agent's
    /// own. `#` stands for a name that is a version, and a `*` at the end
    /// of a name for whatever follows there.
    ///
    /// Only what was seen or what the packages are known to hold: at a path
    /// that is missing here the agent is not recognised, and Mimir asks.
    fn installed_as(&self) -> &'static [&'static str];
}

/// One agent.
pub trait Adapter: Recognised {
    fn kind(&self) -> AgentKind;

    fn abilities(&self) -> Abilities;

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

    /// The one key that says yes to a dialog of the agent that asks for a
    /// permission, and the one that says no, as bytes for its terminal
    /// ([`PermissionKeys`]). `None` for an agent whose dialog Mimir does not
    /// know: nobody presses a key for it.
    fn permission_keys(&self) -> Option<PermissionKeys> {
        None
    }
}

/// The keys that answer a dialog for a permission while it stands in front.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PermissionKeys {
    /// Takes the choice that is marked when the dialog comes: yes, once.
    pub yes: &'static [u8],
    /// Ends the dialog without a yes.
    pub no: &'static [u8],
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

/// Everything that is recognised as an agent program.
pub fn recognised() -> [&'static dyn Recognised; AgentProgram::ALL.len()] {
    AgentProgram::ALL.map(|program| -> &'static dyn Recognised {
        match program {
            AgentProgram::ClaudeCode => &crate::claude::ClaudeCode,
            AgentProgram::OpenCode => &crate::opencode::OpenCode,
            AgentProgram::Codex => &crate::codex::Codex,
        }
    })
}

/// Whose event a line of a hook is that does not say it: the hooks that are
/// set up already send no name of their agent.
pub const AGENT_OF_UNNAMED_LINES: AgentKind = AgentKind::ClaudeCode;
