//! Two things the gate asks about for a pane in auto mode (`docs/SPEC.md`,
//! "Automodus eines Panes"): where the shell of a pane stands, and in which
//! pane of this machine the program of a client runs. Both are answered by
//! the system, from `/proc` of the machine it is about: nothing a program in
//! a pane writes on its terminal counts for either.

use std::sync::Arc;
use std::time::Duration;

use mimir_proto::{PaneId, Response};
use tokio::sync::oneshot;
use tokio::time::timeout;

use super::closed::list;
use super::{unknown, State};
use crate::agent::{self, Root};
use crate::host::Host;
use crate::peer_lineage;
use crate::sessions_listed::Listed;

/// How long either question may take. A host that does not answer in that
/// time says nothing, and then nothing is known.
const PATIENCE: Duration = Duration::from_secs(5);

/// What stands behind a directory that is gone in `/proc/<pid>/cwd`.
const GONE: &str = " (deleted)";

impl State {
    /// Answers `Request::ShellPlace`: the directory of the first process of
    /// the pane, which is the shell the gate asks about in
    /// `Request::ShellWaits`, and the homes of its user on that host. On an
    /// SSH host over the connection that stands, never with a new one.
    pub(super) fn shell_place(&self, pane: PaneId, reply: oneshot::Sender<Response>) {
        if !self.panes.contains_key(&pane) {
            let _ = reply.send(unknown(pane));
            return;
        }
        let asked = self.agent_root(pane);
        tokio::spawn(async move {
            let told = async {
                let (host, root) = asked?;
                let first = agent::first_of(host.as_ref(), root).await.ok().flatten()?;
                let directory = host.working_directory(first).await.ok().flatten()?;
                let homes = host.login_homes().await.unwrap_or_default();
                (!directory.ends_with(GONE)).then_some((directory, homes))
            };
            let (directory, homes) = match timeout(PATIENCE, told).await.ok().flatten() {
                Some((directory, homes)) => (Some(directory), homes),
                None => (None, Vec::new()),
            };
            let _ = reply.send(Response::ShellPlace { directory, homes });
        });
    }

    /// Answers `Request::PaneOfProcess`: the pane of this machine whose
    /// first process the process `pid` descends from. `None` wherever that
    /// is not proven: a line of parents that does not read, a program that
    /// left it, a session tmux says nothing of, or more than one such pane.
    pub(super) fn pane_of_process(&self, pid: u32, reply: oneshot::Sender<Response>) {
        let roots: Vec<(PaneId, Root)> = self
            .panes
            .keys()
            .filter(|pane| !self.pane_hosts.contains_key(pane))
            .filter_map(|pane| Some((*pane, self.root_here(*pane)?)))
            .collect();
        let host = Arc::clone(&self.host);
        tokio::spawn(async move {
            let found = timeout(PATIENCE, pane_of(&*host, roots, pid)).await;
            let pane = found.ok().flatten();
            let _ = reply.send(Response::PaneOfProcess { pane });
        });
    }
}

async fn pane_of(host: &dyn Host, roots: Vec<(PaneId, Root)>, pid: u32) -> Option<PaneId> {
    if pid == 0 {
        return None;
    }
    let lineage = tokio::task::spawn_blocking(move || peer_lineage::lineage(pid))
        .await
        .ok()
        .flatten()?;
    let in_sessions = roots
        .iter()
        .any(|(_, root)| matches!(root, Root::Session(_)));
    let mut listed = Vec::new();
    if in_sessions {
        // Only a list read whole says which processes a session has.
        if let Some(Listed::Whole(all)) = list(host).await {
            listed = all;
        }
    }
    let mut found = None;
    for (pane, root) in roots {
        let first_processes: Vec<u32> = match root {
            Root::Process(process) => vec![process],
            Root::Session(session) => listed
                .iter()
                .find(|one| one.name == session)
                .and_then(|one| one.processes.clone())
                .unwrap_or_default(),
            Root::Marked { .. } => Vec::new(),
        };
        if peer_lineage::comes_from(&lineage, &first_processes)
            && found.replace(pane).is_some()
        {
            // Two panes on one session, or one inside the other.
            return None;
        }
    }
    found
}
