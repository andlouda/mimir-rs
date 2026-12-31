//! Which agent program sits at the terminal of a pane, as the system proves
//! it (`docs/SPEC.md`, "Mit dem Programm im Pane sprechen"): the answer to
//! `Request::AgentInFront`.
//!
//! It has three words and not two. Whoever lets something through asks for
//! [`InFront::Agent`] and for nothing else: a "no" that also stands for
//! "cannot tell" was once read as "a program is there" (finding H1 of the
//! review of `w-auto5`).

use serde::{Deserialize, Serialize};

/// The programs an AI client may be let talk to. More than
/// [`crate::AgentKind`]: Codex is known by the name of its program and
/// nothing else of it is supported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentProgram {
    ClaudeCode,
    OpenCode,
    Codex,
}

impl AgentProgram {
    /// Every program.
    pub const ALL: [Self; 3] = [Self::ClaudeCode, Self::OpenCode, Self::Codex];
}

/// One running agent program. The number of a process is given again after
/// its end, so it counts only together with the start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentInFront {
    pub program: AgentProgram,
    pub process: u32,
    /// Clock ticks since the start of the machine.
    pub started: u64,
}

/// The longest text that goes to an agent without a question: what a
/// terminal holds for a program at once. A longer one would wait in queues
/// behind the terminal, where nobody can see whether it was read.
pub const MOST_TEXT_FOR_AN_AGENT: usize = 4096;

/// Whether a text may go to an agent as pasted text (`Request::TalkTo`): no
/// carriage return (Enter goes alone, and never in the middle of a text),
/// no other control character but the line feed, none of the two separators
/// Unicode has for lines and paragraphs, nothing that shows as nothing at
/// its beginning, and not longer than [`MOST_TEXT_FOR_AN_AGENT`]. One rule
/// for the gate, which lets the call through, and for the core, which
/// writes the bytes.
pub fn is_text_for_an_agent(text: &str) -> bool {
    let fits = |character: char| match character {
        '\n' => true,
        '\u{2028}' | '\u{2029}' => false,
        other => !other.is_control(),
    };
    let begins_plainly = text
        .chars()
        .next()
        .is_some_and(|first| !crate::hidden::is_hidden(first));
    begins_plainly && text.len() <= MOST_TEXT_FOR_AN_AGENT && text.chars().all(fits)
}

/// What sits at the terminal of a pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InFront {
    /// This agent, alone, and it reads keys: every part of the proof holds.
    Agent(AgentInFront),
    /// Another program or a shell leads the foreground there.
    Other,
    /// Not everything of the proof could be seen, or some of it does not
    /// hold. Never a reason to let anything through.
    #[default]
    Unknown,
}
