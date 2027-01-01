//! A call of an agent that Mimir's checking hook holds until somebody who
//! may answer says yes or no (`docs/SPEC.md`, "Mimir fragt im eigenen
//! Fenster: halten statt fragen"): what the window shows of it, and what
//! became of an answer.

use serde::{Deserialize, Serialize};

use crate::{PaneId, Said};

/// A held call, as the window shows it and as the tool `held_call` lists it.
///
/// `what` is the command or the path the agent wants to use, whole up to a
/// bound: data an agent wrote. Printing a held call shows its length and
/// nothing of it ([`Said`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldCall {
    /// The number of the question, for the answer. Never reused in a run.
    pub question: u64,
    /// The pane whose agent made the call.
    pub pane: PaneId,
    /// The tool of the agent, as Claude Code names it (`Bash`, `Edit`, …).
    pub tool: String,
    /// The command, or the path or pattern the tool is to use.
    pub what: Said,
    /// `what` was longer than is shown.
    #[serde(default)]
    pub cut: bool,
    /// The rule that asks, one of the fixed words of the judge.
    pub rule: String,
    /// Only the user may say yes: the question is none an AI client may
    /// answer for another agent.
    pub only_user: bool,
    /// How many milliseconds are left to answer, as the core counted it
    /// when it said this.
    pub left_ms: u64,
}

/// What became of an answer to a held call (`Request::AnswerHeld`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HeldOutcome {
    /// The answer stands, and the hook hears it.
    Answered,
    /// There is no such question any more: answered, out of time, or its
    /// hook is gone.
    Gone,
    /// The question is not one of the pane the answer named.
    OtherPane,
    /// Only the user may say yes to this question.
    OnlyUser,
    /// The client runs in the pane the call came from: nobody answers for
    /// itself.
    OwnCall,
    /// Nobody could prove which pane the client runs in.
    ClientNotPlaced,
    /// There is a vault and it is not open: nothing is given.
    VaultLocked,
    /// The pane is isolated or closed.
    PaneClosed,
}
