//! Where the first process of a pane is found: the one answer to that for
//! every question about what runs in a pane.

use std::sync::Arc;

use mimir_proto::PaneId;

use super::State;
use crate::agent;
use crate::host::Host;

impl State {
    /// Where the first process of a pane on this machine is found: the
    /// session of the pane, or the program the core started for it, while
    /// it runs.
    pub(super) fn root_here(&self, pane: PaneId) -> Option<agent::Root> {
        let session = self.sessions.get(&pane).cloned();
        session.map(agent::Root::Session).or_else(|| {
            let process = self.processes.get(&pane)?.now()?;
            Some(agent::Root::Process(process))
        })
    }

    /// The host of a pane and where on it the first process of the pane is
    /// found: the one answer to that for every question about what runs
    /// in a pane (the agents of all panes, the agent panel, the remote,
    /// whether the shell waits, the branches, the foregrounds, the offer of
    /// tmux).
    ///
    /// On this machine [`State::root_here`]. On a host the session of the
    /// pane if the host keeps it, else the shell that carries the mark of
    /// the pane: always, not only once hooks have spoken, so that a pane
    /// without tmux is asked like one in tmux. `None` for a pane on a host
    /// without either, and for a pane on this machine whose program has
    /// ended: Mimir cannot say what runs in it.
    pub(super) fn agent_root(&self, pane: PaneId) -> Option<(Arc<dyn Host>, agent::Root)> {
        let Some(host) = self.pane_hosts.get(&pane) else {
            return Some((Arc::clone(&self.host), self.root_here(pane)?));
        };
        let session = self.remote_sessions.get(&pane).cloned();
        let root = match self.pane_marks.get(&pane) {
            Some(mark) => agent::Root::Marked {
                session,
                mark: mark.clone(),
            },
            None => agent::Root::Session(session?),
        };
        Some((Arc::clone(host) as Arc<dyn Host>, root))
    }
}
