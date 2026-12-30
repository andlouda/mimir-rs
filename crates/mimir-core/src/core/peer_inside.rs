//! Whether a process of this machine runs inside an isolated pane, or inside
//! a session that was left isolated (`crate::peer_lineage`; `docs/SPEC.md`,
//! "Isolation: was über ein Terminal hinaus gilt", T10).

use std::sync::{Arc, PoisonError};

use mimir_proto::{Event, PaneId, Response};
use tokio::sync::oneshot;

use super::closed::{list, made_of};
use super::State;
use crate::agent::Root;
use crate::host::Host;
use crate::isolated_panes::left_here::LeftHere;
use crate::peer_lineage;
use crate::sessions_listed::{Listed, ListedSession};

impl State {
    /// Answers `Request::FromIsolatedPane`: whether the process `pid` of
    /// this machine descends from the first process of a pane that is
    /// isolated right now (`crate::peer_lineage`, finding T10 of the threat
    /// model). Where that cannot be told, the answer is that it does: a
    /// process the system did not name (`pid` 0), a line of parents that
    /// does not read, an isolated pane whose first process tmux did not
    /// name. The window is told of every program that is turned away. Away
    /// from the core: `/proc` and tmux are asked, for as long as somebody
    /// waits for the answer.
    pub(super) fn is_process_of_isolated_pane(
        &self,
        pid: u32,
        mut reply: oneshot::Sender<Response>,
    ) {
        // The panes of this machine that are isolated now, each with where
        // its first process is found. One whose program has ended has none.
        let roots: Vec<Root> = self
            .isolated_panes
            .isolated_now()
            .into_iter()
            .map(PaneId)
            .filter(|pane| self.panes.contains_key(pane) && !self.pane_hosts.contains_key(pane))
            .filter_map(|pane| self.root_here(pane))
            .collect();
        // And the sessions that were left isolated and have no pane now: they
        // go on, with the agent in them (finding M3 of the review of 27
        // December 2026). Away from here: whether the record is vouched for
        // is looked up, and that can read the disk.
        let (panes, made_here) = (self.isolated_panes.clone(), self.made_here.clone());
        let look = async move {
            tokio::task::spawn_blocking(move || panes.left_here(made_here)).await
        };
        let host = Arc::clone(&self.host);
        let events = self.events.clone();
        let told_away = Arc::clone(&self.told_away);
        tokio::spawn(async move {
            let asked = async {
                match look.await {
                    Ok(left) if roots.is_empty() && left.is_empty() => (false, false),
                    Ok(left) => placed_in(&*host, roots, &left, pid).await,
                    // The look was cut off: nobody can say.
                    Err(_) => (true, false),
                }
            };
            let (isolated, placed) = tokio::select! {
                biased;
                // The connection has gone, or had to go for another one: the
                // bound on the looks is one on the programs they start only
                // if these end with it (finding N8 of the second review of 27
                // December 2026).
                () = reply.closed() => return,
                said = asked => said,
            };
            // As often as the log gets a line of it, and no more.
            let told = || {
                let mut told = told_away.lock().unwrap_or_else(PoisonError::into_inner);
                let last = &mut told[usize::from(!placed)];
                let due = last.is_none_or(|last| last.elapsed() >= peer_lineage::LINE_EVERY);
                if due {
                    *last = Some(std::time::Instant::now());
                }
                due
            };
            if isolated && told() {
                let _ = events.try_send(Event::ClientTurnedAway { placed });
            }
            let _ = reply.send(Response::FromIsolatedPane { isolated, placed });
        });
    }
}

/// Whether a process counts as one that runs inside one of these panes or
/// sessions, and whether it is known to. One the system did not name (0) does,
/// and nothing is asked about it.
async fn placed_in(host: &dyn Host, roots: Vec<Root>, left: &LeftHere, pid: u32) -> (bool, bool) {
    if pid == 0 {
        return (true, false);
    }
    let (first_processes, all_known) = first_processes(host, roots, left).await;
    let read = tokio::task::spawn_blocking(move || peer_lineage::lineage(pid));
    let inside = match read.await {
        Ok(Some(lineage)) => Some(peer_lineage::comes_from(&lineage, &first_processes)),
        Ok(None) | Err(_) => None,
    };
    let beside = all_known && inside == Some(false);
    (!beside, inside == Some(true))
}

/// The first processes of these panes, and whether every one of them is
/// known. A pane held in a session is asked of tmux: only a list tmux gave
/// that does not name the session says that the session is over; a tmux
/// that did not answer, answered with an error, or gave a list Mimir did
/// not read whole, leaves the pane unknown (findings IK-5 and IK3-8).
///
/// `left` are the sessions that were left isolated: every listed session
/// that could be one of them counts, whatever it is called. Where tmux says
/// in its own words that no server runs, none of them runs any more; every
/// other "no" says nothing of them (finding N3 of the review of 27 December
/// 2026: a server of another version, or one whose socket was removed, goes
/// on with the agent in it). One exception, and it needs all of it: there is
/// no program `tmux` on this machine, no socket of Mimir's server lies where
/// tmux would put it ([`Listed::NotInstalled`]), every entry reads, and none
/// names a session of this machine, also none that is said to be lifted or
/// over ([`LeftHere::names_none`]). Then there is only doubt about sessions
/// nobody could have; else no client would ever come in again on such a
/// machine beside a vault, or after a run that was lost.
async fn first_processes(host: &dyn Host, roots: Vec<Root>, left: &LeftHere) -> (Vec<u32>, bool) {
    let mut processes = Vec::new();
    let mut all_known = true;
    let mut sessions = Vec::new();
    for root in roots {
        match root {
            Root::Process(process) => processes.push(process),
            Root::Session(session) => sessions.push(session),
            // Only a pane on a host is found by its mark.
            Root::Marked { .. } => all_known = false,
        }
    }
    if sessions.is_empty() && left.is_empty() {
        return (processes, all_known);
    }
    // Only a list read whole says of a session that it is over.
    let listed = match list(host).await {
        Some(Listed::Whole(listed)) => listed,
        Some(Listed::NoServer) if sessions.is_empty() => return (processes, all_known),
        Some(Listed::NotInstalled) if sessions.is_empty() && left.names_none() => {
            return (processes, all_known)
        }
        Some(
            Listed::NoServer
            | Listed::NoSocket
            | Listed::Refused
            | Listed::Partial
            | Listed::NotInstalled,
        )
        | None => return (processes, false),
    };
    let was_left = |one: &ListedSession| left.could_be(&one.name, made_of(one));
    // A session that is not listed is over: nothing runs in it.
    for one in &listed {
        if sessions.contains(&one.name) || was_left(one) {
            match &one.processes {
                Some(all) => processes.extend(all),
                None => all_known = false,
            }
        }
    }
    (processes, all_known)
}
