//! The gate and the place of the entries of the run
//! ([`crate::data_place`]): what holds while a data directory is there and
//! does not open.
//!
//! The gate reads everything strict from the store: the user's own
//! dangerous patterns, the highest level of each pane, which session is
//! held back by its seal. Until 25 December 2026 a store that did not open
//! was no store, and each of these readings answered "nothing is kept"
//! (finding SF-1 of the audit of what Mimir writes to this machine): one
//! byte appended to the file `device` took the user's patterns and every
//! cap of a level away, and told nobody.
//!
//! A place that cannot be used is the opposite of "nothing is kept": what
//! is kept cannot be read. So, for as long as the run lasts:
//!
//! - it cannot be said which patterns hold: every command asks
//!   ([`Gate::pattern_reading`]);
//! - no pane has more than level 1, whatever the user chooses in this run:
//!   the cap that may have been kept cannot be read
//!   ([`Gate::caps_every_pane`]);
//! - every pane counts as isolated. The user ends that in the window only
//!   for a pane this run made: one that shows a session of this machine
//!   which tmux made after this gate began ([`State::lacks`]). A pane from
//!   before the run may be the one whose isolation was sealed, and that is
//!   what whoever damaged the directory is after (finding SO-2 of the
//!   review of 25 December 2026: the first form let the user lift any of
//!   them with the ordinary toggle). A pane without a session the gate was
//!   told of stays hidden as well. A session without a pane is kept from
//!   clients ([`Gate::isolated_by_seal`]);
//! - no rule, no set and no kept switch gives a right: they are entries,
//!   and none is read.
//!
//! A gate that was never given a place (a core without a data directory,
//! as tests have it) is not touched by any of this.

use std::collections::BTreeSet;
use std::sync::Arc;

use super::{Gate, State};
use crate::data_place::DataPlace;

/// What the gate knows of a place that cannot be used.
#[derive(Debug, Default)]
pub(super) struct Lacking {
    /// There is a data directory and it does not open.
    unusable: bool,
    /// When the gate began, in milliseconds since 1970 by the clock of the
    /// system (the one tmux dates its sessions by).
    began: u64,
    /// The panes whose isolation the user ended in the window in this run,
    /// while the place could not be used. It counts only for a pane this
    /// run made ([`State::lacks`]).
    let_out: BTreeSet<u64>,
}

impl Lacking {
    /// The window says that a pane is isolated, or no longer.
    pub(super) fn heard(&mut self, pane: u64, isolated: bool) {
        if !self.unusable {
            return;
        }
        if isolated {
            self.let_out.remove(&pane);
        } else {
            self.let_out.insert(pane);
        }
    }
}

impl State {
    /// Whether this run made the pane: it shows a session of this machine
    /// that tmux made after the gate began. Asked at every look, so that a
    /// pane the user let go before its session was known is free once it
    /// is, and never before.
    fn is_made_in_this_run(&self, pane: u64) -> bool {
        self.sessions.get(&pane).is_some_and(|session| {
            session.profile.is_none() && session.created.saturating_mul(1_000) >= self.lacking.began
        })
    }

    /// Whether this pane is kept from clients although nobody isolated it in
    /// this window: because nothing kept can be read of it (the place cannot
    /// be used, and the pane is none that this run made and the user let go),
    /// or because its session is isolated in another window (`elsewhere`).
    pub(super) fn lacks(&self, pane: u64) -> bool {
        self.is_isolated_elsewhere(pane)
            || (self.lacking.unusable
                && !(self.lacking.let_out.contains(&pane) && self.is_made_in_this_run(pane)))
    }

    /// The panes kept from clients right now by the user's isolation or
    /// for lack of what is kept ([`Hidden`]).
    pub(super) fn hidden(&self) -> Hidden {
        let all_but = self.lacking.unusable.then(|| {
            self.lacking
                .let_out
                .iter()
                .copied()
                .filter(|pane| self.is_made_in_this_run(*pane))
                .collect()
        });
        Hidden {
            named: self
                .isolated
                .union(self.isolated_elsewhere())
                .copied()
                .collect(),
            all_but,
        }
    }
}

/// The panes kept from clients at one moment: those named, and, where the
/// place of the entries cannot be used, every pane but those this run made
/// and the user let go. A set with a complement, so that a pane the gate
/// was never told of is hidden as well.
#[derive(Debug, Clone)]
pub(super) struct Hidden {
    named: BTreeSet<u64>,
    all_but: Option<BTreeSet<u64>>,
}

impl Hidden {
    /// Hides these panes as well.
    pub(super) fn extend(&mut self, panes: impl IntoIterator<Item = u64>) {
        self.named.extend(panes);
    }

    /// Whether this pane is kept from clients.
    pub(super) fn contains(&self, pane: &u64) -> bool {
        self.named.contains(pane)
            || self
                .all_but
                .as_ref()
                .is_some_and(|let_out| !let_out.contains(pane))
    }
}

impl Gate {
    /// Gives the gate the place of the entries of the run, each of the
    /// three ways it can stand ([`DataPlace`]). Open: [`Gate::use_store`].
    /// None: nothing, the gate is as it was made. Unusable: everything
    /// strict is in doubt from this call on (see the head of this module).
    pub fn use_place(&self, place: &DataPlace) {
        match place {
            DataPlace::NoPlace(_) => {}
            DataPlace::Unusable(_) => {
                {
                    let mut state = self.state();
                    state.lacking.unusable = true;
                    state.lacking.began = self.began;
                }
                self.ring();
            }
            DataPlace::Open(store) => {
                self.use_store(Arc::clone(store), store.directory().to_owned());
            }
        }
    }

    /// Whether the gate was given a place that cannot be used.
    pub fn data_unusable(&self) -> bool {
        self.state().lacking.unusable
    }

    /// Whether no pane has more than the lowest level, because the levels
    /// that are kept or the register of what the user restricted cannot be
    /// read. The one place that says it, for a pane with a known session and
    /// for one without (finding M2 of the review of 26 December 2026: the
    /// check of a call asked for the entries alone).
    pub(super) fn caps_every_pane(&self) -> bool {
        self.data_unusable() || self.limits_unreadable()
    }
}
