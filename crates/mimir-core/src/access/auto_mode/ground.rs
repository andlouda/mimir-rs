//! Where a command of a pane in auto mode stands, and whether it has left the
//! directory auto mode began in (`docs/SPEC.md`, "Automodus eines Panes", "Wo
//! ein Befehl steht"): for the commands of clients and, where the owner
//! switched that on, for the checking hook of the agent in the pane.

use std::sync::{Arc, OnceLock, Weak};

use mimir_judge::call::is_directory;
use tokio::time::timeout;

use super::super::Gate;
use crate::command::{Ground, Place};

/// The directory the shell stood in at the first look since auto mode began.
/// A pane that took auto mode over has that of the pane it took it over from,
/// never a wider one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Start {
    NotLooked,
    At(String),
    /// Nobody could say it then, so nobody knows whether the shell has left
    /// it since.
    Unknown,
}

impl Start {
    /// Whether a directory is this one or lies below it.
    fn holds(&self, directory: &str) -> bool {
        let Start::At(start) = self else {
            return false;
        };
        directory
            .strip_prefix(start.trim_end_matches('/'))
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    }
}

/// Where the shell of a pane stands, as the system says it.
#[derive(Debug, Default)]
pub(in crate::access) struct Stands {
    pub(in crate::access) directory: Option<String>,
    pub(in crate::access) homes: Vec<String>,
    /// The pane is in auto mode and has not left the directory it began in.
    pub(in crate::access) sure: bool,
}

impl Stands {
    /// The same as the judge takes it; `homes` are those of this.
    pub(in crate::access) fn ground<'a>(&'a self, homes: &'a [&'a str]) -> Ground<'a> {
        Ground {
            place: Place {
                directory: self.directory.as_deref(),
                homes,
                hook: None,
            },
            sure: self.sure,
        }
    }
}

impl Gate {
    /// Where the shell of a pane stands, as the system of its host says it.
    /// What a program in the pane says of it counts for nothing.
    pub(in crate::access) async fn where_stands(&self, pane: u64) -> Stands {
        let patience = self.state().remotes_patience;
        let told = timeout(patience, self.executor.shell_place(pane))
            .await
            .ok()
            .flatten();
        let (directory, homes) = match told {
            Some((directory, homes)) => (Some(directory), homes),
            None => (None, Vec::new()),
        };
        let directory = directory.filter(|directory| is_directory(directory));
        let homes = homes
            .into_iter()
            .filter(|home| is_directory(home))
            .collect();
        let sure = self.has_not_left(pane, directory.as_deref());
        Stands {
            directory,
            homes,
            sure,
        }
    }

    /// Whether the shell is in the directory it was in at the first look
    /// since auto mode began, or below it. The first look keeps it.
    fn has_not_left(&self, pane: u64, directory: Option<&str>) -> bool {
        let mut state = self.state();
        let Some(auto) = state.auto.on.get_mut(&pane) else {
            return false;
        };
        if auto.start == Start::NotLooked {
            auto.start = directory.map_or(Start::Unknown, |there| Start::At(there.to_owned()));
        }
        directory.is_some_and(|directory| auto.start.holds(directory))
    }

    /// Whether the checking hook of an agent in this pane may leave out what
    /// auto mode leaves out, for a call that runs in this directory: as for a
    /// command of a client, not while the approvals rest, not in a session
    /// that is isolated in another window, and only while neither the shell
    /// of the pane nor the call has left the directory auto mode began in
    /// (finding M1 of the second review: the hook took whatever directory
    /// the call named).
    pub async fn auto_for_hooks(self: Arc<Self>, pane: u64, directory: Option<String>) -> bool {
        let Some(directory) = directory.filter(|_| self.state().has_auto(pane)) else {
            return false;
        };
        self.look_elsewhere().await;
        if !self.where_stands(pane).await.sure {
            return false;
        }
        // The register is read for it, which may wait for the disk.
        let look = tokio::task::spawn_blocking(move || {
            let is_on = self.standing_counts() && self.auto_mode(pane);
            let state = self.state();
            let auto = state.auto.on.get(&pane);
            is_on
                && !state.is_in_doubt(pane)
                && auto.is_some_and(|auto| auto.start.holds(&directory))
        });
        look.await.unwrap_or(false)
    }
}

/// The gate of this process, for the checking hook of agents, which is
/// answered where no gate is: set once, by the program that has both.
static OF_PROCESS: OnceLock<Weak<Gate>> = OnceLock::new();

/// Has the checking hook of this process ask this gate which panes are in
/// auto mode. Only the first call counts: a process has one gate, and one
/// that made a second would be asked about the panes of the first alone.
pub fn use_gate_for_hooks(gate: &Arc<Gate>) {
    let _ = OF_PROCESS.set(Arc::downgrade(gate));
}

/// Whether the gate of this process lets a hook leave its questions out for
/// a call in this pane and directory. Without a gate none may.
pub(crate) async fn hooks_may_leave_out(pane: u64, directory: Option<String>) -> bool {
    match OF_PROCESS.get().and_then(Weak::upgrade) {
        Some(gate) => gate.auto_for_hooks(pane, directory).await,
        None => false,
    }
}
