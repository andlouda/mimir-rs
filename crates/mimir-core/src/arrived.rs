//! Who made a connection to a socket of Mimir's, where a program in the box
//! of a pane may be at the other end (`docs/SPEC.md`, "Die Wache am Ort des
//! Zugriffs", "Wer verbunden hat").
//!
//! A program in a box does not connect itself: the outer process of its box
//! makes the connection for it, with an address it has judged (`mimir_box`,
//! the guard), and the system then names the outer process as the other end.
//! For whom it connected the outer process says in the name it gives the
//! socket first: a name that is no file, which the system hands to whoever
//! takes the connection.
//!
//! **That name counts only from the outer process of a box Mimir knows**: the
//! first process of a pane that was started in a box, by what the core
//! started itself or by the word of its tmux server (`core/boxed_panes.rs`).
//! What file the process runs says nothing (finding M2 of the review of 30
//! December 2026): any program of the user can run Mimir's file and have it
//! write what it likes, and after an update every box from before runs
//! another file than the core.
//!
//! **Where the name is not believed the peer is nobody** (finding M1), and
//! never the outer process, which stands above every program of its pane and
//! would be taken for a better one than the one that connected:
//!
//! - the name is written like one of ours and does not read;
//! - it names another outer process than the one the system names;
//! - the process it names has ended, does not descend from the outer one, or
//!   that cannot be told: also where more processes lie between them than
//!   Mimir reads (`crate::lineage`), which a program can bring about;
//! - the outer process is no first process of a pane with a box, or nobody
//!   can say (tmux does not answer);
//! - the peer is the outer process of a box and its socket has no such name.
//!
//! Everybody else is the process the system names, as ever.

use std::future::Future;

use mimir_box::Vouched;
use tokio::net::unix::UCred;
use tokio::net::UnixStream;

use crate::lineage::{of_peer, ProcessId};
use crate::pane_box::inside::was_started_as_box;

/// A connection as it was when it was taken: read at once, before the number
/// of a process can be another's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Arrived {
    /// The other end, by the word of the system.
    peer: ProcessId,
    says: Says,
}

/// What the name of the socket at the other end says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Says {
    /// Nothing of a box.
    Nothing,
    /// Something of a box that cannot be true.
    Untrue,
    /// The peer connected for this process.
    For(ProcessId),
}

impl Arrived {
    /// `None` where the system names no process, or one that is gone. Whose
    /// process it is (`uid`) is the caller's to ask.
    pub(crate) fn of(stream: &UnixStream, peer: &UCred) -> Option<Self> {
        let peer = of_peer(peer)?;
        let says = Says::read(name_of(stream), peer);
        Some(Self { peer, says })
    }

    /// Who connected if everything is as it is said to be: not to be believed
    /// before [`Arrived::who`] has said the same.
    pub(crate) fn said(&self) -> Option<ProcessId> {
        match self.says {
            Says::Nothing => Some(self.peer),
            Says::For(process) => Some(process),
            Says::Untrue => None,
        }
    }

    /// Who connected; `None` for nobody. `is_box` says whether a process is
    /// the first one of a pane with a box: asked last, and only where the
    /// rest is true.
    pub(crate) async fn who<F, A>(self, is_box: F) -> Option<ProcessId>
    where
        F: FnOnce(u32) -> A,
        A: Future<Output = bool>,
    {
        let peer = self.peer;
        match self.says {
            Says::Untrue => None,
            Says::Nothing => {
                let looked = move || was_started_as_box(peer.number);
                let speaks_for_nobody = tokio::task::spawn_blocking(looked).await;
                (!speaks_for_nobody.unwrap_or(true)).then_some(peer)
            }
            Says::For(process) => {
                let looked = move || crate::peer_lineage::lineage(process.number);
                let line = tokio::task::spawn_blocking(looked).await.ok().flatten()?;
                if !descends(&line, process, peer) || !is_box(peer.number).await {
                    return None;
                }
                // The number that was asked about was this process's all the
                // while.
                (peer.still_runs() && process.still_runs()).then_some(process)
            }
        }
    }
}

impl Says {
    fn read(name: Vouched, peer: ProcessId) -> Self {
        match name {
            Vouched::Nothing => Self::Nothing,
            Vouched::For { outer, process } if outer == peer.number => {
                ProcessId::of(process).map_or(Self::Untrue, Self::For)
            }
            Vouched::For { .. } | Vouched::Unread => Self::Untrue,
        }
    }
}

/// Whether this line of parents is the one of `process` and leads through
/// `outer`, each the very process and not one with its number.
fn descends(line: &[ProcessId], process: ProcessId, outer: ProcessId) -> bool {
    line.first() == Some(&process) && line[1..].contains(&outer)
}

/// The name of the socket at the other end. One that cannot be asked for is
/// one that does not read.
fn name_of(stream: &UnixStream) -> Vouched {
    use std::os::fd::AsFd as _;
    use std::os::linux::net::SocketAddrExt as _;
    // A second descriptor of the same connection: closing it closes nothing.
    let name = stream
        .as_fd()
        .try_clone_to_owned()
        .and_then(|again| std::os::unix::net::UnixStream::from(again).peer_addr());
    match name {
        Ok(name) => name
            .as_abstract_name()
            .map_or(Vouched::Nothing, mimir_box::vouched_by),
        Err(_) => Vouched::Unread,
    }
}

#[cfg(test)]
#[path = "arrived_tests.rs"]
mod tests;
