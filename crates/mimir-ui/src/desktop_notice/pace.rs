//! When a desktop notice is told: not for a state that does not hold, and
//! not again and again for one pane (docs/SPEC.md, "Agentenmanagement";
//! finding A6 of the audit `agents-data`).
//!
//! [`super::notices`] says which agents changed into "waits" or "is done"
//! with an answer of the core. Told at once and every time, that is a notice
//! for every flicker: a session file that ends for a moment with a text of
//! the agent reads as "done" and as "working" again one answer later, and a
//! host that answers only every other time, or a hook line that is forged,
//! makes the same agent begin to wait every few seconds without end.
//!
//! [`Pace`] stands between the change and the notice. It is plain logic:
//! the moment of every round is handed in, nothing here reads a clock, and
//! a round is one answer of the core about the agents.
//!
//! # The rules
//!
//! - **"Is done" has to hold.** A change into "done" is told only if the
//!   agent is still done at the next answer of the core. A "done" that is
//!   "working" again by then is never told.
//! - **"Waits for you" is told at once.** When in doubt the user sees that
//!   someone waits: a wait that is over one answer later was a wait all the
//!   same, and holding it back would hold back every question by a round.
//!   What bounds it is the next rule.
//! - **One notice per pane and state in [`SAME_NOTICE_EVERY`].** A notice
//!   that would come sooner is owed, not lost: it is told once the time is
//!   over, if the agent is still in that state then. The time counts for
//!   the pane, also over rounds in which its agent was not there at all.
//! - **Nothing for what the user sees or what is isolated**, at the moment
//!   the notice would be told: a pane that has come to the front, or was
//!   isolated, while its notice was held back or owed gets none, and none
//!   later.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use mimir_proto::{AgentState, PaneAgent, PaneId};

use super::NoticeState;

/// Within this time one pane gets at most one notice of the same state.
pub const SAME_NOTICE_EVERY: Duration = Duration::from_secs(30);

/// What is held back, owed and told, for every pane there is something to
/// keep about.
#[derive(Debug, Default)]
pub struct Pace {
    panes: HashMap<PaneId, PaneNotes>,
}

#[derive(Debug, Default)]
struct PaneNotes {
    /// The agent changed into "done" with the last answer: told if it is
    /// still done with the next one.
    done_held: bool,
    waiting: Told,
    done: Told,
}

/// The notices of one state for one pane.
#[derive(Debug, Default)]
struct Told {
    /// A notice is to be told as soon as it may be.
    owed: bool,
    /// When the last one was told.
    last: Option<Instant>,
}

impl Told {
    /// Whether the last notice is so new that it still stands in the way
    /// of the next.
    fn too_soon(&self, at: Instant) -> bool {
        self.last
            .is_some_and(|last| at.saturating_duration_since(last) < SAME_NOTICE_EVERY)
    }
}

impl Pace {
    /// One answer of the core about the agents, at the moment `at`: the
    /// notices to show now, in the order of their panes.
    ///
    /// `changed` is what [`super::notices`] said for this answer: the panes
    /// whose agent changed into "waits" or "is done" and that are neither
    /// in front nor isolated. `now` is what the core says the agents do,
    /// `front` and `isolated` as for [`super::notices`]. `at` must not go
    /// back from one call to the next; a moment that does counts as no time
    /// gone by.
    pub fn round(
        &mut self,
        changed: &[PaneId],
        now: &HashMap<PaneId, PaneAgent>,
        front: Option<PaneId>,
        isolated: &HashSet<PaneId>,
        at: Instant,
    ) -> Vec<(PaneId, NoticeState)> {
        let state_of = |pane: &PaneId| now.get(pane).map(|agent| agent.state);

        // What was held back or owed, against what is true now.
        for (pane, notes) in &mut self.panes {
            let state = state_of(pane);
            if state != Some(AgentState::Waiting) {
                // It waits no more: there is nothing left to say.
                notes.waiting.owed = false;
            }
            if state == Some(AgentState::Done) {
                if notes.done_held {
                    // It held for one more answer.
                    notes.done_held = false;
                    notes.done.owed = true;
                }
            } else {
                notes.done_held = false;
                notes.done.owed = false;
            }
        }

        // What changed with this answer.
        for pane in changed {
            match state_of(pane) {
                Some(AgentState::Waiting) => {
                    self.panes.entry(*pane).or_default().waiting.owed = true;
                }
                Some(AgentState::Done) => {
                    self.panes.entry(*pane).or_default().done_held = true;
                }
                Some(AgentState::Working | AgentState::Unknown) | None => {}
            }
        }

        // What is told now.
        let mut due = Vec::new();
        for (pane, notes) in &mut self.panes {
            let seen = front == Some(*pane) || isolated.contains(pane);
            let both = [
                (NoticeState::Waiting, &mut notes.waiting),
                (NoticeState::Done, &mut notes.done),
            ];
            for (state, told) in both {
                if !told.owed {
                    continue;
                }
                if seen {
                    told.owed = false;
                    continue;
                }
                if told.too_soon(at) {
                    // Stays owed until the time is over.
                    continue;
                }
                told.owed = false;
                told.last = Some(at);
                due.push((*pane, state));
            }
        }

        // What no longer matters is forgotten: a pane with nothing held
        // back or owed, whose last notices stand in the way of nothing.
        self.panes.retain(|_, notes| {
            notes.done_held
                || notes.waiting.owed
                || notes.done.owed
                || notes.waiting.too_soon(at)
                || notes.done.too_soon(at)
        });

        due.sort_unstable_by_key(|(pane, _)| *pane);
        due
    }

    /// For how many panes something is kept. What is kept is bounded by the
    /// panes that had a notice within [`SAME_NOTICE_EVERY`] or wait for one.
    pub fn kept(&self) -> usize {
        self.panes.len()
    }
}
