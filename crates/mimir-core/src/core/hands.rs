//! Which boxes name no sender any more, and that the user is told
//! (`docs/SPEC.md`, "Die Hand in der Box"): once for each pane, by the look
//! at the processes of this machine that every round over the agents takes
//! ([`crate::agent::Round`]).

use std::collections::HashSet;

use mimir_proto::{Event, PaneId};

use super::State;

/// What was seen of the hands of the boxes.
#[derive(Debug, Default)]
pub(super) struct Hands {
    /// The boxes the last look found without one.
    missing: HashSet<PaneId>,
    /// Those the user was told of.
    told: HashSet<PaneId>,
}

impl Hands {
    /// Takes in a look at these panes, of which some were found without a
    /// hand, and says of which the user is to be told now.
    ///
    /// Two looks in a row have to say so: a list of processes is not read in
    /// one moment, and a box that begins while it is read can look like one
    /// that has lost its hand.
    fn looked_at(
        &mut self,
        panes: impl IntoIterator<Item = PaneId>,
        without: &[PaneId],
    ) -> Vec<PaneId> {
        let mut to_tell = Vec::new();
        for pane in panes {
            if !without.contains(&pane) {
                self.missing.remove(&pane);
            } else if !self.missing.insert(pane) && self.told.insert(pane) {
                to_tell.push(pane);
            }
        }
        to_tell
    }

    pub(super) fn forget(&mut self, pane: PaneId) {
        self.missing.remove(&pane);
        self.told.remove(&pane);
    }
}

impl State {
    /// A round was answered about these panes, and found these without a
    /// hand.
    pub(super) fn hands_looked_at(&mut self, answered: &[(PaneId, u64)], without: &[PaneId]) {
        let there = answered.iter().map(|(pane, _)| *pane);
        let there = there.filter(|pane| self.panes.contains_key(pane));
        let to_tell = self.runtimes.hands.looked_at(there, without);
        if to_tell.is_empty() {
            return;
        }
        let events = self.events.clone();
        tokio::spawn(async move {
            for pane in to_tell {
                // A window that is gone is told nothing.
                let _ = events.send(Event::BoxSendersUnnamed { pane }).await;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fails if the user is told of a hand that was only not seen for a
    /// moment, if they are told twice of one, or if a pane that is gone
    /// keeps a later one with its number from being told of.
    #[test]
    fn the_user_is_told_once_and_only_after_two_looks_in_a_row() {
        let (one, two) = (PaneId(1), PaneId(2));
        let mut hands = Hands::default();
        let mut look = |without: &[PaneId]| hands.looked_at([one, two], without);
        assert!(look(&[one]).is_empty(), "seen once");
        assert!(look(&[]).is_empty(), "it is there");
        assert!(look(&[one]).is_empty());
        assert_eq!(look(&[one, two]), [one]);
        assert_eq!(look(&[one, two]), [two]);
        for _ in 0..3 {
            assert!(look(&[one, two]).is_empty(), "told twice");
        }
        // A look that was not answered about a pane says nothing of it.
        hands.forget(one);
        assert!(hands.looked_at([one], &[one]).is_empty());
        assert!(hands.looked_at([two], &[two]).is_empty());
        assert_eq!(hands.looked_at([one], &[one]), [one]);
    }
}
