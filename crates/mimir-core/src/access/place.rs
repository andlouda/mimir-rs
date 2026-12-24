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
//! - every pane counts as isolated until the user ends its isolation in
//!   the window in this run ([`Lacking`]): which one was isolated cannot be
//!   read, and the user's word of now is the only one there is. A session
//!   without a pane is kept from clients ([`Gate::isolated_by_seal`]);
//! - no rule, no set and no kept switch gives a right: they are entries,
//!   and none is read.
//!
//! A gate that was never given a place (a core without a data directory,
//! as tests have it) is not touched by any of this.

use std::collections::BTreeSet;
use std::sync::Arc;

use super::Gate;
use crate::data_place::DataPlace;

/// What the gate knows of a place that cannot be used.
#[derive(Debug, Default)]
pub(super) struct Lacking {
    /// There is a data directory and it does not open.
    unusable: bool,
    /// The panes whose isolation the user ended in the window in this run,
    /// while the place could not be used.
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

    /// Whether this pane is kept from clients because nothing can be read
    /// of it.
    pub(super) fn hides(&self, pane: u64) -> bool {
        self.unusable && !self.let_out.contains(&pane)
    }

    /// The panes that are not hidden for it, where the place cannot be
    /// used; `None` where it can, or where there is none.
    fn all_but(&self) -> Option<BTreeSet<u64>> {
        self.unusable.then(|| self.let_out.clone())
    }
}

/// The panes kept from clients at one moment: those named, and, where the
/// place of the entries cannot be used, every pane the user did not let out
/// in this run. A set with a complement, so that a pane the gate was never
/// told of is hidden as well.
#[derive(Debug, Clone)]
pub(super) struct Hidden {
    named: BTreeSet<u64>,
    all_but: Option<BTreeSet<u64>>,
}

impl Hidden {
    pub(super) fn of(named: BTreeSet<u64>, lacking: &Lacking) -> Self {
        Self {
            named,
            all_but: lacking.all_but(),
        }
    }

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
                self.state().lacking.unusable = true;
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

    /// Whether no pane has more than the lowest level because the levels
    /// that are kept cannot be read.
    pub(super) fn caps_every_pane(&self) -> bool {
        self.data_unusable()
    }
}
