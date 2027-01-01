//! Whose hooks a line is from: the agent of the pane, or a Claude Code that
//! this agent started itself (audit finding A2).
//!
//! An agent that runs `claude -p "..."` through its Bash tool starts a
//! second Claude Code below its own process. That one inherits the mark of
//! the pane and the socket, and its hooks are proven for the same pane.
//! Its session is not the pane's: its start must not replace what is kept,
//! and its `Stop` must not be told as "done".
//!
//! - **On this machine** the ancestry of the sender says it ([`above`]):
//!   with two Claude Code above one another and something between them,
//!   the line is from the inner one and is not taken. Where they stand
//!   right above one another (a start script and its program, or a shell
//!   that became the program) the session decides ([`is_inner`]).
//! - **On an SSH host** there is neither an ancestry nor a session. A
//!   session that starts while the kept one is in its turn is counted as
//!   an inner one; until it ends, a `Stop` and a prompt are its own
//!   ([`inner_event`]). Only while rounds look at the pane, which heal a
//!   wrong count ([`at_round`]).
//! - **Everywhere** the state is bound to the number of the agent's
//!   process once a round found it: a round that finds another process as
//!   the agent of the pane drops the state. That also takes what an agent
//!   left behind that was killed before another one started.

use std::io::Read;

use mimir_agents::process::agent_for_command;
use mimir_proto::agent_event::AgentEventKind as K;
use mimir_proto::{AgentEvent, AgentKind, AgentState};

use super::HookState;

/// The most sessions that are counted as started inside the kept one.
const MAX_INNER: u32 = 8;

/// How the processes of one agent stand above the sender of a line, up to
/// the first process of its pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Above {
    /// None or one: the line is the agent's (or nothing can be told).
    One,
    /// More than one, right above one another: a start script and its
    /// program, or the agent and a Claude Code its shell became.
    Close,
    /// More than one with another program between them: the sender
    /// belongs to a Claude Code that the agent of the pane started.
    Apart,
}

/// Whether a command line starts this agent.
pub(crate) fn is_program_of(agent: AgentKind, command: Option<String>) -> bool {
    command.as_deref().and_then(agent_for_command) == Some(agent)
}

/// How the processes of `agent` stand in `chain` (the sender first, then
/// its ancestors), up to and with `first`, the first process of the pane.
/// `command_of` is the command line of a process; one that cannot be read
/// is no agent.
pub(crate) fn above(
    chain: &[u32],
    first: u32,
    agent: AgentKind,
    command_of: impl Fn(u32) -> Option<String>,
) -> Above {
    let mut agents = 0_u32;
    let mut runs = 0_u32;
    let mut last_was_one = false;
    for process in chain {
        let is_one = is_program_of(agent, command_of(*process));
        if is_one {
            agents += 1;
            if !last_was_one {
                runs += 1;
            }
        }
        last_was_one = is_one;
        if *process == first {
            break;
        }
    }
    if runs > 1 {
        Above::Apart
    } else if agents > 1 {
        Above::Close
    } else {
        Above::One
    }
}

/// The command line of a process of this machine, its words joined by
/// blanks, from `/proc/<pid>/cmdline`. `None` if it is gone or has none.
/// Only looked at for the name of its program; never kept or logged.
pub(crate) fn command_in_proc(process: u32) -> Option<String> {
    let file = std::fs::File::open(format!("/proc/{process}/cmdline")).ok()?;
    let mut bytes = Vec::new();
    // The program and its script stand at the start.
    file.take(4096).read_to_end(&mut bytes).ok()?;
    let words: Vec<String> = bytes
        .split(|byte| *byte == 0)
        .filter(|word| !word.is_empty())
        .map(|word| String::from_utf8_lossy(word).into_owned())
        .collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// Whether the agent of this state is in its turn: it works or waits for
/// the user.
fn in_turn(kept: &HookState) -> bool {
    matches!(kept.state, Some(AgentState::Working | AgentState::Waiting))
}

/// The process of `agent` nearest above the sender of a line, up to and
/// with `first`, the first process of the pane: the one whose hook it is.
/// `None` if none is found there.
pub(crate) fn nearest(
    chain: &[u32],
    first: u32,
    agent: AgentKind,
    command_of: impl Fn(u32) -> Option<String>,
) -> Option<u32> {
    for process in chain {
        let is_one = is_program_of(agent, command_of(*process));
        if is_one {
            return Some(*process);
        }
        if *process == first {
            break;
        }
    }
    None
}

/// Whether an event is one of another Claude Code than the one whose
/// session is kept: it names another session, and
///
/// - it comes from another process than the events of the kept session
///   did (`sender` against [`HookState::sender`]; review finding AS-7:
///   decided by the process, not by whether the kept one is in its turn,
///   so that an inner session can neither take the place of an agent at
///   its prompt nor lock the agent out after `/resume`);
/// - or, where no process is known on either side, the kept session is in
///   its turn (an agent that sits at its prompt starts nothing; a new
///   session there is its own, after `/clear` or `/resume`).
///
/// The same process with another session is the agent itself.
pub(super) fn is_inner(
    before: Option<&HookState>,
    event: &AgentEvent,
    sender: Option<u32>,
) -> bool {
    let (Some(kept), Some(session)) = (before, event.session.as_deref()) else {
        return false;
    };
    if kept.session_id == session {
        return false;
    }
    match (kept.sender, sender) {
        (Some(known), Some(sender)) => known != sender,
        _ => in_turn(kept),
    }
}

/// Whether an event is the `SessionStart` of the kept session after it was
/// made shorter: the turn goes on.
pub(super) fn is_compaction(before: Option<&HookState>, event: &AgentEvent) -> bool {
    event.kind == K::SessionWentOn
        && match (before, event.session.as_deref()) {
            (Some(kept), Some(session)) => kept.session_id == session,
            _ => false,
        }
}

/// Whether a line of an SSH host is the `SessionStart` of the kept session
/// after it was made shorter, as far as the line says, and it names no
/// other session than the one kept. The turn goes on; nothing is counted.
pub(super) fn is_remote_compaction(before: Option<&HookState>, event: &AgentEvent) -> bool {
    let Some(kept) = before else {
        return false;
    };
    let same = match (kept.host_session.as_deref(), event.session.as_deref()) {
        (Some(known), Some(session)) => known == session,
        _ => true,
    };
    event.kind == K::SessionWentOn && same
}

/// Whether a line of an SSH host that names no session must not touch a
/// state with an open question (review findings AS2-1 and AS2-7):
///
/// - A `SessionStart` or `SessionEnd`: the agent whose dialog is open
///   neither starts nor ends its session; the line is another's.
/// - Once lines of this host have named their session
///   ([`HookState::host_session`]), also a `Stop` and a
///   `UserPromptSubmit` without one: the agent's own would name it, so
///   any process of the user on the host could otherwise clear a real
///   question with one line.
///
/// What remains on a host that sends no ids at all: a `UserPromptSubmit`
/// there ends the questions of its pane, and nothing tells the user's
/// own from a forged one.
pub(super) fn spares_the_question(before: Option<&HookState>, event: &AgentEvent) -> bool {
    let Some(kept) = before else {
        return false;
    };
    if kept.calls.asking().is_none() || event.session.is_some() {
        return false;
    }
    match event.kind {
        K::SessionBegan | K::SessionWentOn | K::SessionEnded => true,
        K::TurnEnded | K::Prompt => kept.host_session.is_some(),
        _ => false,
    }
}

/// Takes an event of another agent than the one whose hooks are kept. While
/// that one is in its turn the other is a program it started: it changes
/// nothing, except that a question to the user is never hidden, whoever
/// asks. Otherwise it takes the place; its end alone ends nothing.
pub(super) fn of_this_agent(
    before: Option<HookState>,
    event: &AgentEvent,
    now_ms: u64,
    remote: bool,
) -> Taken {
    match before {
        Some(kept) if kept.agent != event.agent => {
            if in_turn(&kept) && event.kind.asks_the_user() {
                Taken::Kept(super::change(kept, event, now_ms, remote))
            } else if in_turn(&kept) || event.kind == K::SessionEnded {
                Taken::Kept(kept)
            } else {
                Taken::Open(None)
            }
        }
        before => Taken::Open(before),
    }
}

/// What [`inner_event`] made of an event of an SSH host.
pub(super) enum Taken {
    /// The event was an inner session's (or one about it): this is kept,
    /// and nothing else changes.
    Kept(HookState),
    /// The event is for the kept state, as before.
    Open(Option<HookState>),
}

/// Takes the events of an SSH host that are about a session inside the
/// kept one. Only for a state that a round has bound to its process: the
/// rounds heal a count that a lost line or a session made shorter left
/// wrong ([`at_round`]); without them everything is as it was.
///
/// - `SessionStart` while the agent is in its turn: one more inner
///   session (also the kept session made shorter, which starts again
///   without having ended; a round takes that back).
/// - `SessionEnd` while one is counted: one fewer, and the kept state
///   stays.
/// - `Stop` and `UserPromptSubmit` while one is counted: the inner one's.
/// - A count older than [`UNHEARD_MS`] counts no more.
pub(super) fn inner_event(before: Option<HookState>, event: &AgentEvent, now_ms: u64) -> Taken {
    let Some(mut kept) = before else {
        return Taken::Open(None);
    };
    if kept.bound.is_none() {
        return Taken::Open(Some(kept));
    }
    // A count that no round took back does not last (review finding
    // AS-6): a session made shorter starts again without having ended,
    // and where the host is too slow for a round, or a second agent runs
    // below the same first process, nothing else would ever let a `Stop`
    // of the agent through again.
    // Never while a question is open, and only after five minutes
    // without any line of the pane (review finding AS2-1): an inner
    // session that works is heard, and a pane that waits for the user is
    // silent because it waits.
    let quiet = now_ms.saturating_sub(kept.last_ms) >= UNHEARD_MS;
    if kept.inner > 0 && quiet && kept.calls.asking().is_none() {
        kept.inner = 0;
    }
    let about_inner = match event.kind {
        K::SessionBegan | K::SessionWentOn if in_turn(&kept) => {
            kept.inner = kept.inner.saturating_add(1).min(MAX_INNER);
            kept.inner_since_ms = now_ms;
            true
        }
        K::SessionEnded if kept.inner > 0 => {
            kept.inner -= 1;
            true
        }
        K::TurnEnded | K::Prompt => kept.inner > 0,
        _ => false,
    };
    if about_inner {
        kept.last_ms = now_ms;
        Taken::Kept(kept)
    } else {
        Taken::Open(Some(kept))
    }
}

/// For how long a session that is not heard from keeps its place against
/// the lines of another: five minutes. An agent that runs a Claude Code
/// of its own is heard again when that one is over; one whose session was
/// left without a word (interrupted, then `/resume`) is not.
pub(crate) const UNHEARD_MS: u64 = 5 * 60 * 1000;

/// Takes a line of an SSH host that names its session, for a state that
/// knows the session of its pane:
///
/// - The same session, or the first one named: for the kept state.
/// - Another session while the kept one is in its turn and was heard
///   within [`UNHEARD_MS`]: a Claude Code the agent started itself.
///   Nothing of it changes what is kept, except a question to the user:
///   a pane in which anybody asks waits (never hidden, whoever asks).
/// - Another session otherwise: it takes the place (after `/clear` or
///   `/resume`); its `SessionEnd` alone ends nothing.
pub(super) fn named_session(before: Option<HookState>, event: &AgentEvent, now_ms: u64) -> Taken {
    let Some(mut kept) = before else {
        return Taken::Open(None);
    };
    let Some(session) = event.session.as_deref() else {
        return Taken::Open(Some(kept));
    };
    let other = kept
        .host_session
        .as_deref()
        .is_some_and(|known| known != session);
    if !other {
        return Taken::Open(Some(kept));
    }
    // A session that waits for the user is silent because it waits: with
    // a question open it keeps its place for as long as it takes (review
    // finding AS2-1). Otherwise it loses it only when no line of any
    // session came for five minutes: a Claude Code of the agent's own
    // that runs long keeps the pane heard.
    let heard = kept.calls.asking().is_some() || now_ms.saturating_sub(kept.last_ms) < UNHEARD_MS;
    if in_turn(&kept) && heard {
        if event.kind.asks_the_user() {
            return Taken::Open(Some(kept));
        }
        kept.last_ms = now_ms;
        return Taken::Kept(kept);
    }
    if event.kind == K::SessionEnded {
        return Taken::Kept(kept);
    }
    Taken::Open(None)
}

/// The agent a round found in a pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SeenAgent {
    /// The number of its process.
    pub(crate) process: u32,
    /// No other agent runs below the first process of the pane.
    pub(crate) alone: bool,
}

/// Binds the state of a pane to the agent a round found there. False if
/// the state is another process's and must go.
///
/// `asked_ms` is when the question was asked whose answer this is (review
/// finding AS-1: a slow host answers a question that is up to half a
/// minute old). An answer to a question older than the state says nothing
/// of it: the process it names may be the agent before this one. A count
/// of inner sessions is taken back if the answer saw the agent alone and
/// its question was asked after the last of them started: a listing of
/// the processes from before that start says nothing of it.
pub(crate) fn at_round(kept: &mut HookState, seen: SeenAgent, asked_ms: u64) -> bool {
    if asked_ms < kept.born_ms {
        return true;
    }
    let round_began_ms = asked_ms;
    match kept.bound {
        Some(bound) if bound != seen.process => return false,
        _ => kept.bound = Some(seen.process),
    }
    if seen.alone && kept.inner > 0 && kept.inner_since_ms < round_began_ms {
        kept.inner = 0;
    }
    true
}

/// The panes whose hook state began after the host was asked the question
/// that is answered now (review finding AS2-3): the answer says nothing of
/// them, also not that no agent runs there. Their state stays, as that of
/// a pane whose host did not answer; the answer to a later question
/// decides. `answered` is each answered pane with when its question was
/// asked.
pub(crate) fn born_after(
    states: &std::collections::HashMap<mimir_proto::PaneId, HookState>,
    answered: &[(mimir_proto::PaneId, u64)],
) -> Vec<mimir_proto::PaneId> {
    answered
        .iter()
        .filter(|(pane, asked_ms)| {
            states
                .get(pane)
                .is_some_and(|kept| kept.born_ms > *asked_ms)
        })
        .map(|(pane, _)| *pane)
        .collect()
}

#[cfg(test)]
#[path = "bound_tests.rs"]
mod tests;
