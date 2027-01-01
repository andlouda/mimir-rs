//! What an agent told through its hooks, in words that belong to no agent
//! (`docs/SPEC.md`, "Agenten über Adapter", "Neutrale Ereignisse").
//!
//! The adapter of an agent (`mimir_agents::Adapter`) makes such an event out
//! of the input of that agent's hook; the state of a pane, the audit log and
//! the record know only this. Nothing in it is a text an agent or the user
//! wrote, and nothing in it is a right.

use crate::AgentKind;

/// What happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AgentEventKind {
    SessionBegan,
    /// A session began again under its name after its history was made
    /// shorter: the turn goes on.
    SessionWentOn,
    SessionEnded,
    /// The user gave the agent something to do.
    Prompt,
    /// A call of a tool begins.
    CallBegan,
    CallEnded,
    CallFailed,
    /// The user is asked for a permission.
    AsksPermission,
    /// The user is asked for something else.
    AsksInput,
    /// The agent sits idle at its prompt.
    Idle,
    /// A message of the agent that is none of the above.
    OtherNotice,
    /// The answer of the agent is complete.
    TurnEnded,
    SubagentBegan,
    SubagentEnded,
    /// The history of the session is about to be made shorter.
    HistoryShortens,
}

/// An event of the hooks of an agent, with the plain fields Mimir takes.
/// Every text has the fixed form the adapter held it to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentEvent {
    /// Whose hook told it.
    pub agent: AgentKind,
    pub kind: AgentEventKind,
    /// Told by a message to the user, which names neither a call nor a
    /// subagent. The same question may be told by the call itself as well.
    pub by_notice: bool,
    /// The id of the session, 1 to 64 of `A-Z a-z 0-9 -`.
    pub session: Option<String>,
    /// The file of the session as the hook named it: an absolute path. A
    /// claim, not yet a place Mimir reads.
    pub session_file: Option<String>,
    /// The name of the tool, 1 to 48 of ASCII letters, digits, `_ - .`.
    pub tool: Option<String>,
    /// The id of the call, 1 to 64 of `A-Z a-z 0-9 _ -`.
    pub call: Option<String>,
    /// The id of the subagent that told it, in the same form.
    pub subagent: Option<String>,
    /// Nothing of the agent runs on that could ask the user something: its
    /// turn ended and no subagent is left, or it says that it sits idle.
    pub at_rest: bool,
    /// A prompt that the agent sent itself, as far as its hook can tell.
    pub self_made: bool,
    /// The tool of this call starts a subagent.
    pub starts_subagent: bool,
    /// The event says no more than the command Mimir writes on an SSH host
    /// passes on. One that says more did not come from that command.
    pub fits_host_command: bool,
}

impl AgentEventKind {
    /// Whether the user is asked something.
    pub fn asks_the_user(self) -> bool {
        matches!(self, Self::AsksPermission | Self::AsksInput)
    }

    /// Whether a session begins, newly or again.
    pub fn begins_a_session(self) -> bool {
        matches!(self, Self::SessionBegan | Self::SessionWentOn)
    }
}
