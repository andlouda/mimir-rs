//! Whose a line of a hook is, and what it means for the core that it did not
//! reach it (finding M3 of the review of `43d38de9..c481c9e0`).
//!
//! A line that is lost, that nobody can read or whose sender nobody can place
//! may have been the word about a question of Mimir's hook. The core is then
//! told, and asks the user for the next Enter of a client
//! (`crate::core::question_doubt`). A line that is known to be nobody's is no
//! loss: an agent in a session of tmux that no pane shows sends one with every
//! call.

use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use mimir_proto::PaneId;

use crate::core::UNTOLD;

/// Whose a line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Found {
    /// Proven to be this pane's.
    Pane(PaneId),
    /// It names this pane, and is not seen to come from it.
    NotProven(PaneId),
    /// Its sender is known, and runs in no pane of this Mimir.
    Nobody,
    /// Nobody can say: the sender is gone, or a pane did not answer in time.
    Unknown,
}

/// Which panes may miss a line that was lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Loss {
    Of(PaneId),
    /// Whose it was is not known.
    OfAny,
}

impl Found {
    pub(crate) fn pane(self) -> Option<PaneId> {
        match self {
            Found::Pane(pane) => Some(pane),
            Found::NotProven(_) | Found::Nobody | Found::Unknown => None,
        }
    }

    /// What is lost with a line that only its pane was missing for.
    pub(crate) fn loss(self) -> Option<Loss> {
        match self {
            Found::Pane(_) | Found::Nobody => None,
            Found::NotProven(pane) => Some(Loss::Of(pane)),
            Found::Unknown => Some(Loss::OfAny),
        }
    }

    /// The same where the line was dropped (`dropped`) although its pane was
    /// found: the log could not be written.
    pub(crate) fn loss_if_dropped(self, dropped: bool) -> Option<Loss> {
        match self {
            Found::Pane(pane) if dropped => Some(Loss::Of(pane)),
            other => other.loss(),
        }
    }
}

/// When the core was last told of lines nobody can say whose they were: at
/// once for the first, then at most once in [`UNTOLD`], so that a flood of
/// them is none for the core.
#[derive(Debug, Default)]
pub(crate) struct Losses {
    told: Mutex<Option<Instant>>,
}

impl Losses {
    /// Whether the core is to be told now.
    pub(crate) fn is_to_tell(&self) -> bool {
        let now = Instant::now();
        let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
        if told.is_some_and(|told| now.duration_since(told) < UNTOLD) {
            return false;
        }
        *told = Some(now);
        true
    }
}
