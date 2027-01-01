//! Whose a line of a hook is, and what it means for the core that it did not
//! reach it (finding M3 of the review of `43d38de9..c481c9e0`).
//!
//! A line that is lost, that nobody can read or whose sender nobody can place
//! may have been the word about a question of Mimir's hook. The core is then
//! told, and asks the user for the next Enter of a client
//! (`crate::core::question_doubt`). A line that is known to be nobody's is no
//! loss: an agent in a session of tmux that no pane shows sends one with every
//! call.

use std::future::Future;
use std::time::Instant;

use mimir_proto::PaneId;
use tokio::sync::Mutex;

use crate::core::{count_for, Speaker, UNTOLD};
use crate::lineage::ProcessId;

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

/// Whose a line about a call is, with the Claude Code whose hook sent it, where
/// the processes of this machine show that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Placed {
    pub(crate) found: Found,
    pub(crate) agent: Option<ProcessId>,
}

impl From<Found> for Placed {
    fn from(found: Found) -> Self {
        Self { found, agent: None }
    }
}

impl Placed {
    /// Who said it, and how many checking entries of Mimir's that one has.
    pub(crate) async fn speaker(self) -> Speaker {
        let entries = match self.agent {
            Some(agent) => count_for(agent).await,
            None => None,
        };
        Speaker {
            agent: self.agent,
            entries,
        }
    }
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
    /// Has the core told by `telling`, unless it was told just now. Back only
    /// once the core has the word in its queue, whoever put it there: a hook
    /// that hears before that could ask first (finding L6 of the review of
    /// `c481c9e0..9d07e04f`).
    pub(crate) async fn tell(&self, telling: impl Future<Output = ()>) {
        let mut told = self.told.lock().await;
        if told.is_some_and(|told| told.elapsed() < UNTOLD) {
            return;
        }
        telling.await;
        *told = Some(Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Duration;

    use super::*;

    /// The production change this fails for: the second of two at once being
    /// let go while the word of the first is still on its way, or a flood of
    /// them being told one by one.
    #[tokio::test]
    async fn whoever_comes_meanwhile_waits_until_the_core_was_told() {
        let (losses, told) = (Losses::default(), AtomicU32::new(0));
        let slowly = || async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            told.fetch_add(1, Ordering::Relaxed);
        };
        let second = async {
            losses.tell(slowly()).await;
            told.load(Ordering::Relaxed)
        };
        let ((), seen) = tokio::join!(losses.tell(slowly()), second);
        assert_eq!(seen, 1, "told before the second one is let go");
        losses.tell(slowly()).await;
        assert_eq!(told.load(Ordering::Relaxed), 1);
    }
}
