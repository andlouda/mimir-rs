//! Hook state is checked against what else is known, so that no state
//! stays that only a lost line could end (audit findings A3 and, of the
//! hooks, M4).
//!
//! A line of a hook can be lost: a limit turned it away, the sender on the
//! host gave up, the connection broke. The events are then no longer a
//! whole story, and what is kept from them is checked at fixed points:
//!
//! - **At a prompt of the user** the count of subagents without ids (an
//!   SSH host) starts at 0 again: a `SubagentStop` that was lost must not
//!   leave the agent "waiting for its subagents" for the rest of its
//!   session. A subagent in the background that outlives the prompt is not
//!   counted from then on; its stop counts nothing below 0.
//! - **At the notice that the agent sits idle at its prompt**, if no event
//!   of the pane came for [`QUIET_MS`] before it and no question to the
//!   user is open, nothing is counted as running any more, with or
//!   without ids.
//! - **At every round** ([`seen_at`]) a wait for subagents that no event
//!   has touched for [`SUBAGENTS_QUIET_MS`] is told as "unknown".
//! - **At every round that reads the session file anyway** (an SSH host,
//!   [`against_file`]): the hooks say the agent works, the file ends with
//!   a finished answer and has not changed for [`QUIET_ROUNDS`] rounds:
//!   the `Stop` was lost, and the state is told as "unknown".
//! - **When a line of the pane was lost** ([`line_lost`]) the state is in
//!   doubt until the counts are known to be right again; in doubt the file
//!   is believed also over a wait for subagents.
//!
//! A wait for the user is never taken away here: it ends by its call, by
//! the answer of the user or by the end of the turn ([`super::calls`]).
//! In doubt the pane says "waits for you".

use mimir_proto::{AgentState, PaneAgent, WaitsFor};

use super::{calls, HookEvent, HookEventName, HookState};
use crate::agent::Hooked;

/// For how long no event of a pane must have come before the notice that
/// the agent is idle ends what is counted as running: ten minutes.
pub(crate) const QUIET_MS: u64 = 10 * 60 * 1000;
/// For how long a wait for subagents may go without any event of the pane
/// before a round tells it as unknown: fifteen minutes. A subagent that
/// works sends an event with every call of a tool.
pub(crate) const SUBAGENTS_QUIET_MS: u64 = 15 * 60 * 1000;
/// For how many rounds in a row the session file must have stayed as it
/// is before it is believed over the hooks.
pub(crate) const QUIET_ROUNDS: u32 = 5;

/// What an event heals of the counts, before it is taken. `now_ms` is the
/// time of the event; `kept.last_ms` still that of the event before it.
pub(super) fn heal(kept: &mut HookState, event: &HookEvent, now_ms: u64) {
    match event.name {
        HookEventName::UserPromptSubmit | HookEventName::SessionStart => {
            kept.counted = 0;
            kept.lost = 0;
        }
        // Never while a question is open (review finding AS-3): ten quiet
        // minutes are then the user being away, not a lost line.
        HookEventName::Notification
            if event.notification_type.as_deref() == Some(calls::IDLE)
                && kept.calls.asking().is_none()
                && kept.turn_ended
                && now_ms.saturating_sub(kept.last_ms) >= QUIET_MS =>
        {
            kept.counted = 0;
            kept.open_tasks.clear();
            kept.subagents.clear();
            kept.lost = 0;
        }
        _ => {}
    }
}

/// A line of the pane of this state was lost to a limit: what is kept may
/// be wrong from here on.
pub(crate) fn line_lost(kept: &mut HookState) {
    kept.lost = kept.lost.saturating_add(1);
}

/// What a round shows of a state at `now_ms`: [`HookState::seen`], and a
/// wait for subagents that nothing has touched for [`SUBAGENTS_QUIET_MS`]
/// as unknown.
pub(crate) fn seen_at(kept: &HookState, now_ms: u64) -> Option<Hooked> {
    let mut seen = kept.seen()?;
    let quiet = now_ms.saturating_sub(kept.last_ms) >= SUBAGENTS_QUIET_MS;
    if quiet && seen.waits_for == Some(WaitsFor::Subagents) {
        seen.state = AgentState::Unknown;
        seen.waits_for = None;
        seen.running = None;
    }
    Some(seen)
}

/// What the session file says beside the hooks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FileSays {
    pub(crate) state: AgentState,
    /// For how many rounds in a row the file has stayed as it is.
    pub(crate) quiet_rounds: u32,
}

/// The state and the wait a round tells for what the hooks said, checked
/// against the session file: "unknown" where the hooks say that the agent
/// works and the file has ended with a finished answer for
/// [`QUIET_ROUNDS`] rounds. A wait for subagents stands against the file
/// (the file of the agent does not change while its subagents work),
/// unless a line of the pane was lost. A wait for the user always stands.
pub(crate) fn against_file(
    hooked: &Hooked,
    file: Option<FileSays>,
) -> (AgentState, Option<WaitsFor>) {
    let told = (hooked.state, hooked.waits_for);
    let Some(file) = file else {
        return told;
    };
    let file_is_over = file.state == AgentState::Done && file.quiet_rounds >= QUIET_ROUNDS;
    let stands = match hooked.waits_for {
        None => false,
        Some(WaitsFor::Subagents) => !hooked.doubt,
        Some(_) => true,
    };
    if file_is_over && hooked.state == AgentState::Working && !stands {
        (AgentState::Unknown, None)
    } else {
        told
    }
}

/// What a round tells of the agent of a pane when its answer is taken in:
/// the hooks as they stand **now** (`hooked`), not as they stood when the
/// host was asked (review finding AS-1). The answer of a slow host is up
/// to half a minute old; a question that came in meanwhile must not be
/// overwritten by it, nor one that was answered meanwhile be shown on.
///
/// `agent` is what the answer says, `file` what it read of the session
/// (`None` if it read none). Only for Claude Code, whose hooks they are.
/// Without hook state now, an answer that told the hooks' state tells the
/// file's, or "unknown" where no file was read.
pub(crate) fn tell_now(
    agent: &mut PaneAgent,
    hooked: Option<Hooked>,
    file: Option<&crate::agent::Remembered>,
) {
    if agent.kind != mimir_proto::AgentKind::ClaudeCode {
        return;
    }
    let Some(hooked) = hooked else {
        if agent.from_hooks {
            agent.from_hooks = false;
            agent.waits_for = None;
            agent.state = file.map_or(AgentState::Unknown, |file| file.state);
            agent.running = file.and_then(|file| file.running.clone());
            agent.subagents = file.map_or(0, |file| file.subagents);
        }
        return;
    };
    // The file is believed beside the hooks only where it is the source
    // of the tool as well (an SSH host), as when the host was asked.
    let read = file.filter(|_| hooked.tool_from_file);
    let says = read.map(|file| FileSays {
        state: file.state,
        quiet_rounds: file.quiet,
    });
    let (state, waits_for) = against_file(&hooked, says);
    let running = if hooked.tool_from_file {
        read.and_then(|file| file.running.clone())
    } else {
        hooked.running.clone()
    };
    agent.state = state;
    agent.waits_for = waits_for;
    agent.running = running.filter(|_| state == AgentState::Working);
    agent.subagents = hooked.subagents.min(64);
    agent.from_hooks = true;
}

#[cfg(test)]
#[path = "reconcile_tests.rs"]
mod tests;
