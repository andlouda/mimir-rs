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
    /// when it said this: from the moment it took the question, not from
    /// the moment anybody looks at it.
    pub left_ms: u64,
    /// The working directory the call runs in, where the hook knew it: a
    /// yes covers the call there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<Said>,
    /// The names of the fields of the call that Mimir neither judges nor
    /// shows (for Bash `run_in_background`, for Write its `content`; `other`
    /// for names that are not said). A yes covers them unseen, so with one
    /// `only_user` is set.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<String>,
    /// The hook of the call holds nothing (a pane in a session of tmux, a
    /// pane on an SSH host): the agent asks the same question in the
    /// terminal of the pane. After an answer here the core presses the key
    /// there itself, where it can say which question is in front.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub terminal: bool,
    /// Such a question, and when it came the core could not say that a key
    /// it presses would answer it (another call of the pane waits as well,
    /// or the pane is in doubt): the terminal has to be answered by hand.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_hand: bool,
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
    /// The answer was taken, and its entry did not get into the log, or the
    /// question ended in the same moment (its hook gone, its time over):
    /// it does not count, and the call does not run.
    NotWritten,
}
