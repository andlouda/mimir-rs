//! Which sessions of this machine were left isolated, for the question
//! whether a program that connects as a client runs in one of them
//! (`core/peer_inside.rs`; `docs/SPEC.md`, "Mit einem Tresor belegt die
//! Platte allein kein 'nicht isoliert'").
//!
//! Beside a vault nothing the disk alone says ends an isolation here either:
//! an entry with a lifting, or with the end of its session, still says that a
//! pane ran isolated there. It counts for a session tmux lists that could be
//! the one of the entry, and never for one this run knows itself
//! ([`LeftHere::could_be`]): a new session under an old name is nobody's
//! past. An entry that was removed leaves nothing to go by: the stated limit.

use super::known::{is_lost, Known};
use super::pane_records::{held_as, Made, PaneEntry};
use super::{IsolatedPanes, Marked};

/// See the top of this file.
#[derive(Debug, Default)]
pub(crate) struct LeftHere {
    /// Left isolated by the word of the entries themselves.
    stood: Vec<Marked>,
    /// Isolated once, and only the disk says that this is over, while nobody
    /// vouches for it.
    unsealed: Vec<Marked>,
    /// The sessions this run knows itself: it made them, or noted last how it
    /// stands with them. For these only `stood` counts.
    known_here: Vec<Made>,
    /// After a run nobody knows everything of: any session made before this
    /// may have been left isolated (`known::is_lost`).
    lost_before: Option<u64>,
}

impl LeftHere {
    pub(crate) fn is_empty(&self) -> bool {
        self.stood.is_empty() && self.unsealed.is_empty() && self.lost_before.is_none()
    }

    /// Whether a session tmux lists under this name, with what tells it from
    /// every other, could be one that was left isolated.
    pub(crate) fn could_be(&self, name: &str, made: Option<Made>) -> bool {
        let held = held_as(name);
        let is_it = |mark: &Marked| match (mark.made, made) {
            (Some(marked), Some(made)) => marked.could_be(made),
            // Nothing tells the two apart.
            (Some(_), None) => true,
            (None, _) => mark.held_in == held,
        };
        let is_known = made.is_some_and(|made| self.known_here.contains(&made));
        let may_be = || is_lost(self.lost_before, made) || self.unsealed.iter().any(is_it);
        self.stood.iter().any(is_it) || (!is_known && may_be())
    }
}

fn marked(entry: &PaneEntry) -> Option<Marked> {
    Some(Marked {
        held_in: entry.held_in.clone()?,
        made: entry.made(),
        stood: true,
    })
}

impl IsolatedPanes {
    /// The sessions of this machine that were left isolated. `made_here` are
    /// those panes of this run made. Looks itself what another run wrote since
    /// and whether anybody vouches for the record: reads the disk.
    pub(crate) fn left_here(&self, made_here: Vec<Made>) -> LeftHere {
        self.refresh();
        let vouched = self.vouched();
        let known = self.known();
        let standing = |known: &Known, vouched: bool| -> Vec<Marked> {
            let all = known.standing_by(None, vouched).into_iter();
            all.filter(|(_, stood)| *stood)
                .filter_map(|(entry, _)| marked(entry))
                .collect()
        };
        let mut unsealed = Vec::new();
        if !vouched {
            unsealed = standing(&known, false);
            unsealed.extend(known.said_over(None).filter_map(marked));
        }
        let mut known_here = made_here;
        known_here.extend(known.noted_sessions(None));
        LeftHere {
            stood: standing(&known, true),
            unsealed,
            known_here,
            lost_before: known.lost_before,
        }
    }
}

#[cfg(test)]
#[path = "left_here_tests.rs"]
mod tests;
