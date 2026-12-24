//! How a pane begins that enters a session, and what the core writes down
//! of the panes that run isolated (`crate::closed_sessions`; `docs/SPEC.md`,
//! "Isolation: was über ein Terminal hinaus gilt", finding I1 of the audit
//! of the isolation).
//!
//! - The window tells the core every isolation and every end of one
//!   (`Request::SealRecord`). The core notes it for the session the pane is
//!   held in ([`State::note_isolation`]); the entry is written away from
//!   the core, and whoever asked hears whether it was.
//! - A pane that enters a session a pane ran isolated in begins closed to
//!   clients, and isolated if that isolation was never lifted
//!   ([`State::enters_here`] for this machine; `State::open_on_host_with`
//!   for a host). Only a session that is **there** is entered: the name of
//!   a session of this machine is given again once the session is over,
//!   and a new session is nobody's past. Whether it is there is asked of
//!   tmux for the sessions the marks concern, and "tmux did not say" counts
//!   as "it is there".

use std::sync::Arc;

use mimir_proto::{PaneId, Response};
use tokio::sync::oneshot;

use super::{Envelope, State};
use crate::agent::Root;
use crate::closed_sessions::{ClosedSessions, ToWrite};
use crate::host::Host;
use crate::peer_lineage;

/// A pane of this machine that is to be opened in a session the marks
/// concern, once tmux has said whether the session is there.
pub(super) struct MarkedOpen {
    command: Option<Vec<String>>,
    directory: Option<String>,
    session: String,
    columns: u16,
    rows: u16,
    /// Whether the session is there; `None` where tmux did not say.
    there: Option<bool>,
    reply: oneshot::Sender<Response>,
}

/// What the core noted of an isolation, to be written away from it.
pub(super) struct Noted {
    sessions: ClosedSessions,
    change: Option<ToWrite>,
}

impl Noted {
    /// Writes the entry. `false` where it could not be written: the mark
    /// holds for this run alone then. Blocking.
    pub(super) fn write(self) -> bool {
        let Noted { sessions, change } = self;
        change.is_none_or(|change| sessions.write(&change))
    }
}

/// Whether a session of this host is there: `None` where the host did not
/// say (it did not answer in time, or cannot be asked).
pub(super) async fn is_there(host: &dyn Host, session: &str) -> Option<bool> {
    match host.first_process(session).await {
        Ok(first) => Some(first.is_some()),
        Err(_) => None,
    }
}

impl State {
    /// Notes that the window isolated a pane or lifted its isolation: for
    /// the session the pane is held in, from this moment on. A pane that
    /// is not there is not noted as isolated.
    pub(super) fn note_isolation(&self, pane: PaneId, isolated: bool) -> Noted {
        let sessions = self.closed_sessions.clone();
        if isolated && !self.panes.contains_key(&pane) {
            return Noted {
                sessions,
                change: None,
            };
        }
        let profile = self
            .pane_hosts
            .get(&pane)
            .map(|host| host.profile_id().to_owned());
        let held_in = self
            .sessions
            .get(&pane)
            .or_else(|| self.remote_sessions.get(&pane))
            .cloned();
        let now_ms = crate::record_clock::now_ms();
        let change = sessions.note(pane.0, held_in, profile, isolated, now_ms);
        Noted { sessions, change }
    }

    /// Whether the marks concern a session of this machine: a pane that
    /// enters it would begin closed or isolated, or nobody can say.
    pub(super) fn marks_concern(&self, session: Option<&str>) -> bool {
        session.is_some_and(|name| {
            self.closed_sessions.begins_closed(None, name)
                || self.closed_sessions.begins_isolated(None, name)
        })
    }

    /// Opens a pane in a session of this machine the marks concern: tmux is
    /// asked first, away from the core, whether the session is there.
    pub(super) fn open_marked(
        &self,
        command: Option<Vec<String>>,
        directory: Option<String>,
        session: String,
        (columns, rows): (u16, u16),
        reply: oneshot::Sender<Response>,
    ) {
        let host = Arc::clone(&self.host);
        let back = self.back.clone();
        let sessions = self.closed_sessions.clone();
        tokio::spawn(async move {
            let there = is_there(&*host, &session).await;
            // What the disk and the vault say now, not what they said when
            // the core started.
            let _ = tokio::task::spawn_blocking(move || sessions.refresh()).await;
            // A core that has stopped answers nothing: the reply goes with
            // the message, and the client hears that.
            if let Some(back) = back.upgrade() {
                let marked = MarkedOpen {
                    command,
                    directory,
                    session,
                    columns,
                    rows,
                    there,
                    reply,
                };
                let _ = back.send(Envelope::OpenMarked(Box::new(marked))).await;
            }
        });
    }

    /// The pane of [`State::open_marked`], now that tmux has answered.
    pub(super) fn opened_marked(&mut self, marked: MarkedOpen) {
        let MarkedOpen {
            command,
            directory,
            session,
            columns,
            rows,
            there,
            reply,
        } = marked;
        self.enters_here(&session, there);
        let opened = self.open_pane(command, directory, Some(session), columns, rows, false);
        self.not_entering();
        let _ = reply.send(opened);
    }

    /// The pane that is opened next enters this session of this machine:
    /// it begins closed to clients, and isolated, as the marks of the
    /// session say. `there` is what tmux said of the session; one that is
    /// not there is new, and nothing of an earlier one of its name is its
    /// own.
    pub(super) fn enters_here(&mut self, session: &str, there: Option<bool>) {
        if there == Some(false) {
            return;
        }
        self.begins_closed = self.closed_sessions.begins_closed(None, session);
        if self.closed_sessions.begins_isolated(None, session) {
            self.begins_isolated = true;
        }
    }

    /// Answers `Request::FromIsolatedPane`: whether the process `pid` of
    /// this machine descends from the first process of a pane that is
    /// isolated right now (`crate::peer_lineage`, finding T10 of the threat
    /// model). Where that cannot be told (the line of its parents does not
    /// read, tmux does not say where a session begins), the answer is that
    /// it does. Away from the core: `/proc` and tmux are asked.
    pub(super) fn from_isolated_pane(&self, pid: u32, reply: oneshot::Sender<Response>) {
        // The panes of this machine that are isolated now, each with where
        // its first process is found. One whose program has ended has none.
        let roots: Vec<Root> = self
            .closed_sessions
            .isolated_now()
            .into_iter()
            .map(PaneId)
            .filter(|pane| self.panes.contains_key(pane) && !self.pane_hosts.contains_key(pane))
            .filter_map(|pane| self.root_here(pane))
            .collect();
        if roots.is_empty() {
            let _ = reply.send(Response::FromIsolatedPane { isolated: false });
            return;
        }
        let host = Arc::clone(&self.host);
        tokio::spawn(async move {
            let mut first_processes = Vec::new();
            let mut all_known = true;
            for root in roots {
                match root {
                    Root::Process(process) => first_processes.push(process),
                    Root::Session(session) => match host.first_process(&session).await {
                        Ok(Some(process)) => first_processes.push(process),
                        // The session is over: nothing runs in it.
                        Ok(None) => {}
                        Err(_) => all_known = false,
                    },
                    // Only a pane on a host is found by its mark.
                    Root::Marked { .. } => all_known = false,
                }
            }
            let lineage = tokio::task::spawn_blocking(move || peer_lineage::lineage(pid))
                .await
                .ok()
                .flatten();
            let isolated = match lineage {
                Some(lineage) if all_known => peer_lineage::comes_from(&lineage, &first_processes),
                _ => true,
            };
            let _ = reply.send(Response::FromIsolatedPane { isolated });
        });
    }

    /// After the call that opens a pane: what was set for it is not the
    /// next pane's, also where the pane was not opened.
    pub(super) fn not_entering(&mut self) {
        self.begins_closed = false;
        self.begins_isolated = false;
    }
}
