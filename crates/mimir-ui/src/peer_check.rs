//! The look at the process at the other end of a connection of an AI
//! client, as the program gives it to the server of the control interface
//! (`mimir_core::peer_lineage`; `docs/SPEC.md`, "Isolation: was über ein
//! Terminal hinaus gilt", finding T10 of the threat model).
//!
//! The core knows which panes are isolated and where their first processes
//! are; the window counts the isolations. A program that descends from an
//! isolated pane of this machine is turned away, and so is one nobody can
//! say that of.

use std::sync::Arc;

use mimir_core::peer_lineage::{Checked, IsolationSeen, PeerCheck};
use mimir_core::Core;
use mimir_proto::{Request, Response};

/// Asks the core where a peer runs.
pub struct LineageCheck {
    core: Core,
    seen: Arc<IsolationSeen>,
}

impl LineageCheck {
    /// `seen` counts the isolations of this run, as the window hears them.
    pub fn new(core: Core, seen: Arc<IsolationSeen>) -> Self {
        Self { core, seen }
    }
}

impl PeerCheck for LineageCheck {
    fn isolations(&self) -> u64 {
        self.seen.times()
    }

    fn turns_away(&self, pid: Option<u32>) -> Checked<'_> {
        Box::pin(async move {
            // A peer the system does not name is nobody Mimir can place.
            let Some(pid) = pid else {
                return true;
            };
            // No pane was isolated in this run: there is none to run in.
            if !self.seen.ever() {
                return false;
            }
            match self.core.request(Request::FromIsolatedPane { pid }).await {
                Response::FromIsolatedPane { isolated } => isolated,
                // The core did not answer the question: nobody can say.
                _ => true,
            }
        })
    }
}
