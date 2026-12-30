//! Which sessions of this machine were left isolated, for the question
//! whether a program that connects as a client runs in one of them
//! (`core/peer_inside.rs`; `docs/SPEC.md`, "Mit einem Tresor belegt die
//! Platte allein kein 'nicht isoliert'").
//!
//! The same rule as for a pane that enters a session
//! (`Known::is_unproven`): a session tmux lists that this run neither made nor
//! noted anything of counts as left isolated where the record proves nothing
//! of it. Beside a vault that is **every** such session, also one whose entry
//! somebody removed, and it lasts until the user has entered it and lifted its
//! isolation in this run. Without a vault it is what the entries say, what
//! does not read, and the time of a run that was lost.

use super::pane_records::{held_as, Made};
use super::{IsolatedPanes, Marked};

/// See the top of this file.
pub(crate) struct LeftHere {
    /// Left isolated by the word of the entries themselves.
    stood: Vec<Marked>,
    /// The sessions this run knows itself: it made them, or noted last how it
    /// stands with them. For these only `stood` counts.
    known_here: Vec<Made>,
    /// The record, for what it proves of a session; `None` where nothing of
    /// before is in doubt, or the core never kept a record.
    doubted_by: Option<IsolatedPanes>,
    /// Whether anybody vouched for the record when it was looked at.
    vouched: bool,
    /// See [`LeftHere::names_none`].
    names_none: bool,
}

impl LeftHere {
    pub(crate) fn is_empty(&self) -> bool {
        self.stood.is_empty() && self.doubted_by.is_none()
    }

    /// Whether every entry reads and none names a session of this machine,
    /// whatever it says of it (`Known::names_no_session_here`): all there is,
    /// is doubt about sessions tmux may list.
    pub(crate) fn names_none(&self) -> bool {
        self.names_none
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
        let is_doubted = || {
            self.doubted_by
                .as_ref()
                .is_some_and(|panes| panes.known().is_doubted_here(self.vouched, &held, made))
        };
        self.stood.iter().any(is_it) || (!is_known && is_doubted())
    }
}

impl IsolatedPanes {
    /// The sessions of this machine that were left isolated. `made_here` are
    /// those panes of this run made. Looks itself what another run wrote since
    /// and whether anybody vouches for the record: reads the disk.
    pub(crate) fn left_here(&self, made_here: Vec<Made>) -> LeftHere {
        self.refresh();
        let vouched = self.vouched();
        let known = self.known();
        let standing = known.standing_by(None, true).into_iter();
        let stood = standing
            .filter(|(_, stood)| *stood)
            .filter_map(|(entry, _)| {
                Some(Marked {
                    held_in: entry.held_in.clone()?,
                    made: entry.made(),
                    stood: true,
                })
            })
            .collect();
        let mut known_here = made_here;
        known_here.extend(known.noted_sessions(None));
        let is_in_doubt = self.keeps() && known.doubts_some_here(vouched);
        LeftHere {
            stood,
            known_here,
            doubted_by: is_in_doubt.then(|| self.clone()),
            vouched,
            names_none: known.names_no_session_here(),
        }
    }
}

#[cfg(test)]
#[path = "left_here_tests.rs"]
mod tests;
