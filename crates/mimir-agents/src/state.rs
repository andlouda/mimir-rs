//! What an agent is doing, told from the end of its session file.
//!
//! Claude Code adds an entry to the file for every block of every message.
//! While the model works there is nothing new, so the last entry is the
//! prompt of the user or the result of a tool. A tool call in the last
//! entry means that a tool runs, or that Claude Code waits for the user to
//! allow it. Only an entry of the agent that closes its message without a
//! tool call means that the turn is over.
//!
//! The reader of the file ([`crate::transcript::read_with_ending`]) tells
//! how the file ends, as an [`Ending`]; [`state`] makes the state of it.
//! The rules are those of the Go version (`agents/state.go`), with two
//! additions that are marked below.
//!
//! What a file cannot tell: whether a tool call runs or waits for a
//! permission. That is known through the hook of the agent alone, which is
//! not part of this crate; whoever knows it puts [`AgentState::Waiting`] in
//! the place of what this module says.

use crate::transcript::{Part, Role, Transcript};

/// What an agent is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentState {
    /// The agent has the word: the model thinks or a tool runs.
    Working,
    /// The agent cannot go on without the user.
    Waiting,
    /// The agent ended its turn; the next prompt is up to the user. The Go
    /// version called this idle.
    Done,
    /// The file tells nothing: it is empty, or no entry of the user or of
    /// the agent is in what was read of it.
    Unknown,
}

/// How a session file ends: what the last entry of the user or of the agent
/// is that says something about the state. Entries of other kinds, entries
/// Claude Code marked as its own and lines that cannot be read say nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Ending {
    /// No entry of the user or of the agent.
    #[default]
    Nothing,
    /// An entry in the name of the user: a prompt, the result of a tool, or
    /// a note of Claude Code that it did not mark as its own. The agent has
    /// the word.
    ForAgent,
    /// The agent wrote text or thoughts and named a tool call as the reason
    /// its message stopped; the entry with the call is not in the file yet.
    ToolAnnounced,
    /// The agent called a tool, and the result is not in the file yet.
    ToolCall,
    /// The agent closed a message without calling a tool, and the entry
    /// names the reason its message stopped for.
    Answer,
    /// An entry of the agent without a tool call that names no reason for
    /// stopping. In a file of an older Claude Code that is the end of a
    /// turn; a version that writes the reason only with the last block of
    /// a message leaves such an entry in the middle of a turn, before the
    /// tool call of the same message. [`state`] reads it as the end of the
    /// turn, as the Go version did. Who looks at the file again and again
    /// takes "done" from it only once the file has stayed as it is for
    /// one more look (audit finding A6).
    Unclosed,
    /// The user broke the turn off. Not a rule of the Go version, see
    /// [`state`].
    BrokenOff,
}

/// A tool call that runs: the newest call of the agent whose result is not
/// in the file yet, while the agent works.
///
/// Its name alone, not on what it was called: who shows it has a short line
/// for it, and the command belongs where the user reads what the agent
/// does. The name is plain (see [`crate::transcript::MAX_RUNNING_NAME`]),
/// so it can be shown as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningCall {
    /// The name of the tool, e.g. `Bash`.
    pub name: String,
    /// When the entry with the call was written, in milliseconds since the
    /// Unix epoch; `None` if the entry names no time that can be read.
    pub since_ms: Option<u64>,
}

/// The tools of Claude Code that do nothing but ask the user: a question
/// with answers to choose from, and a plan to approve. Such a call has no
/// result before the user answers.
pub const TOOLS_THAT_ASK: [&str; 2] = ["AskUserQuestion", "ExitPlanMode"];

/// What the agent is doing, from the end of its session file. `transcript`
/// and `ending` are of the same reading of the file.
///
/// By the rules of the Go version:
///
/// - Nothing of user or agent in the file: [`AgentState::Unknown`].
/// - The last entry is in the name of the user (a prompt, the result of a
///   tool): [`AgentState::Working`].
/// - The last entry is of the agent and calls a tool, or names a tool call
///   as the reason its message stopped: [`AgentState::Working`]. The second
///   case is text or thoughts before a tool call; read as an answer, it
///   made the Go version say "done" for a moment in the middle of a turn.
/// - The last entry is of the agent and closes its message without a tool
///   call: [`AgentState::Done`]. An older file names no reason for stopping;
///   there every entry of the agent without a tool call counts as that.
///
/// Beyond the Go version:
///
/// - The open tool calls of the agent's last message have one of the
///   [`TOOLS_THAT_ASK`] among them: [`AgentState::Waiting`]. The Go version
///   said "working" until the user answered.
/// - The last entry is the note Claude Code writes when the user breaks a
///   turn off: [`AgentState::Done`]. In the Go version that note counted as
///   an entry of the user, and the agent stayed "working" until the next
///   prompt.
pub fn state(transcript: &Transcript, ending: Ending) -> AgentState {
    match ending {
        Ending::Nothing => AgentState::Unknown,
        Ending::ForAgent | Ending::ToolAnnounced => AgentState::Working,
        Ending::ToolCall if asks_the_user(transcript) => AgentState::Waiting,
        Ending::ToolCall => AgentState::Working,
        Ending::Answer | Ending::Unclosed | Ending::BrokenOff => AgentState::Done,
    }
}

/// The tool call that runs, from the end of a session file: the newest call
/// of the agent without its result ([`Transcript::last_open_call`]), and
/// only while the agent works ([`AgentState::Working`] by [`state`]). An
/// agent that waits or is done runs no tool; one that asks the user through
/// its tool waits for the user and not for the tool. `None` also if the
/// newest open call has a name that is not plain.
pub fn running_call(transcript: &Transcript, ending: Ending) -> Option<RunningCall> {
    if state(transcript, ending) != AgentState::Working {
        return None;
    }
    transcript.last_open_call.clone()
}

/// Whether the last turn is one of the agent with a tool that asks the user.
/// With [`Ending::ToolCall`] the last turn is the message whose calls are
/// open: a result or another message would have changed the ending.
fn asks_the_user(transcript: &Transcript) -> bool {
    transcript.turns.last().is_some_and(|turn| {
        turn.role == Role::Agent
            && turn.parts.iter().any(|part| match part {
                Part::Tool { name, .. } => TOOLS_THAT_ASK.contains(&name.as_str()),
                Part::Text(_) => false,
            })
    })
}
