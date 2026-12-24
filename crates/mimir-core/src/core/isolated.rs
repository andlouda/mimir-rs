//! What the core knows of the panes that are isolated, and what follows
//! from it for the earlier sessions of an agent (`docs/SPEC.md`, "Vermerk:
//! lief isoliert").
//!
//! - Which panes are isolated right now and since when ([`IsolatedPanes`]):
//!   the window tells the core every isolation and every end of one
//!   (`Request::SealRecord`, `Request::KeepIsolation`), and a pane that
//!   begins isolated because its session was is known to the core itself.
//! - The record of them in the vault, with the fingerprints of the
//!   sessions their agents wrote into (`crate::isolated_panes`), written
//!   whenever the core learns of a session of such a pane
//!   ([`State::note_isolated_sessions`]).
//! - Which sessions of a machine a client is told nothing of while the
//!   session of an isolated pane is not known yet: the narrowest circle it
//!   can lie in ([`Circle`]).
//! - The user's word that lifts the mark of a session
//!   ([`State::lift_isolated_mark`]).
//!
//! Who reaches a pane stays the gate's to decide. This is the core's own
//! look for what it tells and types itself for a client.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use mimir_agents::{project_directory_name, session_file_name, session_id};
use mimir_proto::{is_agent_session_id, ErrorCode, PaneId, PastSession, Response};
use tokio::sync::oneshot;

use super::{error, State};
use crate::host::plain_name;
use crate::input_latch::Stamp;
use crate::isolated_panes::{IsolatedNow, IsolatedRecords, RecordsVault};
use crate::past_sessions::Shown;
use crate::secrets::Vault;
use crate::store::Store;

/// The word of the entry the core writes before it lifts the mark of a
/// session on the user's word; one of `crate::audit::ISOLATION_ACTIONS`.
const MARK_LIFTED: &str = "isolated_mark_lifted";
/// How much earlier than the isolation of a pane a file of this machine
/// may have been changed and still count as changed since: the clocks of
/// file systems are coarser than Mimir's.
const SINCE_MARGIN_MS: u64 = 2_000;

/// The panes the core knows as isolated, each with since when. Shared with
/// the work that left the core to ask a host, so that it can look once
/// more right before it types (finding RS-3 of the review of the earlier
/// sessions): the user may isolate a pane while a host is asked.
#[derive(Clone)]
pub(super) struct IsolatedPanes {
    panes: Arc<Mutex<HashMap<PaneId, u64>>>,
    /// The record of them in the vault.
    pub(super) records: Arc<IsolatedRecords>,
    /// When the last round over the agents of all panes came to its end,
    /// in milliseconds since the Unix epoch; 0 before the first.
    looked_ms: Arc<AtomicU64>,
}

impl IsolatedPanes {
    /// `vault` is the vault of the run, `data` where its store is (for
    /// the id of this device).
    pub(super) fn new(vault: Option<Arc<Vault>>, data: Option<&Path>) -> Self {
        let device = data
            .and_then(|directory| Store::open(directory).ok())
            .map(|store| store.device().to_owned())
            .unwrap_or_default();
        let vault = vault.map(|vault| vault as Arc<dyn RecordsVault>);
        Self {
            panes: Arc::default(),
            records: Arc::new(IsolatedRecords::new(vault, device)),
            looked_ms: Arc::default(),
        }
    }

    /// Notes that a pane is isolated, or that it is not any more (also
    /// when it goes). The end of an isolation is written into the record,
    /// away from the core.
    pub(super) fn note(&self, pane: PaneId, isolated: bool) {
        let now_ms = crate::hook_server::now_ms();
        let mut panes = self.panes.lock().unwrap_or_else(PoisonError::into_inner);
        if isolated {
            panes.entry(pane).or_insert(now_ms);
        } else if let Some(since_ms) = panes.remove(&pane) {
            let records = Arc::clone(&self.records);
            tokio::task::spawn_blocking(move || records.ended(pane.0, since_ms, now_ms));
        }
    }

    pub(super) fn holds(&self, pane: PaneId) -> bool {
        self.since(pane).is_some()
    }

    fn since(&self, pane: PaneId) -> Option<u64> {
        let panes = self.panes.lock().unwrap_or_else(PoisonError::into_inner);
        panes.get(&pane).copied()
    }

    /// The isolated panes with since when, in the order of their numbers.
    fn all(&self) -> Vec<(PaneId, u64)> {
        let panes = self.panes.lock().unwrap_or_else(PoisonError::into_inner);
        let mut all: Vec<(PaneId, u64)> = panes.iter().map(|(pane, since)| (*pane, *since)).collect();
        all.sort_unstable();
        all
    }
}

/// The sessions of one machine that a client is told nothing of because of
/// one isolated pane there whose own session is not in the record yet: the
/// narrowest circle that session can lie in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Circle {
    /// The session the pane shows: this file, in this project where the
    /// core knows it.
    Session {
        project: Option<String>,
        file: String,
    },
    /// The core found an agent in the pane and where it works, and not yet
    /// which session it writes: the sessions of that project directory,
    /// changed since `since_ms` (all of them where that is `None`: the
    /// clock of a host is not this machine's).
    Project {
        project: String,
        since_ms: Option<u64>,
    },
    /// The core cannot look into the pane: the sessions of the machine
    /// changed since `since_ms` (all of them where that is `None`).
    Machine { since_ms: Option<u64> },
}

impl Circle {
    /// Whether a session lies in the circle.
    pub(super) fn holds(&self, session: &PastSession) -> bool {
        let since = |since_ms: &Option<u64>| {
            since_ms.is_none_or(|since_ms| {
                session.modified_ms >= since_ms.saturating_sub(SINCE_MARGIN_MS)
            })
        };
        match self {
            Circle::Session { project, file } => {
                session_id(file) == Some(session.session.as_str())
                    && project
                        .as_ref()
                        .is_none_or(|project| *project == session.project)
            }
            Circle::Project { project, since_ms } => {
                *project == session.project && since(since_ms)
            }
            Circle::Machine { since_ms } => since(since_ms),
        }
    }
}

impl State {
    /// The session a pane shows right now: the file its agent writes into,
    /// as the core knows it for the agent panel. A hook of the agent names
    /// the file itself; without one it is the file the last round over the
    /// agents read, the newest of the directory the agent works in.
    pub(super) fn shown_in(&self, pane: PaneId) -> Option<Shown> {
        let hooked = self
            .hook_states
            .get(&pane)
            .and_then(|state| state.transcript.as_ref())
            .and_then(|file| match file.names() {
                // `~/.claude/projects/<project>/<file>`.
                [_, _, project, file] => Some((Some(project.clone()), file.clone())),
                _ => None,
            });
        let (project, file) = hooked.or_else(|| {
            let read = self.agent_states.get(&pane)?;
            let project = self
                .last_agents
                .get(&pane)
                .and_then(|agent| agent.directory.as_deref())
                .map(project_directory_name);
            Some((project, read.stamp.file.clone()))
        })?;
        Some(Shown {
            pane,
            project,
            file,
        })
    }

    /// The id of the profile of the host of a pane; `None` on this machine.
    fn profile_of(&self, pane: PaneId) -> Option<&str> {
        self.pane_hosts.get(&pane).map(|host| host.profile_id())
    }

    /// The isolated panes that are there, each with since when.
    fn isolated_now(&self) -> Vec<(PaneId, u64)> {
        let mut all = self.isolated_panes.all();
        all.retain(|(pane, _)| self.panes.contains_key(pane));
        all
    }

    /// Writes into the record which panes are isolated right now and which
    /// session the agent of each writes into, as far as the core knows it
    /// with its project. Away from the core; what the vault does not take
    /// now is written at the next call.
    pub(super) fn note_isolated_sessions(&self) {
        let now: Vec<IsolatedNow> = self
            .isolated_now()
            .into_iter()
            .map(|(pane, since_ms)| {
                let session = self.shown_in(pane).and_then(|shown| {
                    let id = session_id(&shown.file)?.to_owned();
                    Some((shown.project?, id))
                });
                let held_in = self
                    .sessions
                    .get(&pane)
                    .or_else(|| self.remote_sessions.get(&pane))
                    .cloned();
                IsolatedNow {
                    pane: pane.0,
                    held_in,
                    profile: self.profile_of(pane).map(str::to_owned),
                    since_ms,
                    session,
                }
            })
            .collect();
        let records = Arc::clone(&self.isolated_panes.records);
        tokio::task::spawn_blocking(move || records.note(now));
    }

    /// A round over the agents of all panes came to its end: from now on
    /// the core has looked into every pane it can look into.
    pub(super) fn agents_looked_at(&self) {
        let now_ms = crate::hook_server::now_ms();
        self.isolated_panes.looked_ms.store(now_ms, Ordering::SeqCst);
        self.note_isolated_sessions();
    }

    /// The window said that a pane is isolated, or that it is not any more.
    pub(super) fn isolation_changed(&self, pane: PaneId, isolated: bool) {
        self.isolated_panes.note(pane, isolated);
        if isolated {
            self.note_isolated_sessions();
        }
    }

    /// Whether the core can look into a pane for its agent: it knows where
    /// the first process of the pane is found, and the pane is on this
    /// machine or on a host whose profile lets agents be looked for.
    fn looks_into(&self, pane: PaneId) -> bool {
        let searched = match self.profile_of(pane) {
            None => true,
            Some(profile) => {
                let wanted = self
                    .ssh_hosts
                    .get(profile)
                    .is_some_and(|(made_from, _)| made_from.agent_host);
                wanted && !self.agents_unwanted.contains(profile)
            }
        };
        searched && self.agent_root(pane).is_some()
    }

    /// For each isolated pane on one machine the circle of sessions kept
    /// from clients on its account, beyond what the record marks. `profile`
    /// is the id of the profile of the machine, `None` for this one.
    pub(super) fn circles(&self, profile: Option<&str>) -> Vec<Circle> {
        let looked_ms = self.isolated_panes.looked_ms.load(Ordering::SeqCst);
        // The clock of a host is not this machine's: there the time of a
        // file says nothing about "since".
        let since = |since_ms: u64| profile.is_none().then_some(since_ms);
        self.isolated_now()
            .into_iter()
            .filter(|(pane, _)| self.profile_of(*pane) == profile)
            .filter_map(|(pane, since_ms)| {
                if let Some(shown) = self.shown_in(pane) {
                    return Some(Circle::Session {
                        project: shown.project,
                        file: shown.file,
                    });
                }
                match self.last_agents.get(&pane) {
                    Some(agent) => Some(match agent.directory.as_deref() {
                        Some(directory) => Circle::Project {
                            project: project_directory_name(directory),
                            since_ms: since(since_ms),
                        },
                        // An agent, and nobody knows where it works.
                        None => Circle::Machine {
                            since_ms: since(since_ms),
                        },
                    }),
                    // Looked into since it was isolated, and no agent was
                    // there: nothing of this pane is to be kept.
                    None if self.looks_into(pane) && looked_ms >= since_ms => None,
                    None => Some(Circle::Machine {
                        since_ms: since(since_ms),
                    }),
                }
            })
            .collect()
    }

    /// Answers `Request::LiftIsolatedMark`: the user's word that a session
    /// which ran in an isolated pane may be told to clients again. The
    /// entry of the log comes first; without it nothing is lifted.
    pub(super) fn lift_isolated_mark(
        &self,
        profile: Option<String>,
        project: String,
        session: String,
        stamp: Stamp,
        reply: oneshot::Sender<Response>,
    ) {
        let refused = |code, words: &'static str| error(code, words);
        if stamp.is_client() {
            let _ = reply.send(refused(
                ErrorCode::Invalid,
                "only the user lifts the mark of a session, in Mimir's window",
            ));
            return;
        }
        let named = plain_name(&project) && is_agent_session_id(&session);
        let Some(file) = session_file_name(&session).filter(|_| named) else {
            let _ = reply.send(refused(ErrorCode::Invalid, "this names no session of an agent"));
            return;
        };
        // It would be marked again with the next look at the agents.
        let shown_isolated = self
            .isolated_now()
            .into_iter()
            .filter(|(pane, _)| self.profile_of(*pane) == profile.as_deref())
            .filter_map(|(pane, _)| self.shown_in(pane))
            .any(|shown| {
                shown.file == file && shown.project.as_ref().is_none_or(|of| *of == project)
            });
        if shown_isolated {
            let _ = reply.send(refused(
                ErrorCode::Invalid,
                "a pane that is isolated right now shows this session: its mark stays",
            ));
            return;
        }
        let Some(log) = self.way_log() else {
            let _ = reply.send(not_logged());
            return;
        };
        let records = Arc::clone(&self.isolated_panes.records);
        tokio::spawn(async move {
            let lifting = tokio::task::spawn_blocking(move || {
                use crate::audit::AuditSink;
                if log.record(&crate::vault_lock::vault_entry(MARK_LIFTED)).is_err() {
                    return not_logged();
                }
                let now_ms = crate::hook_server::now_ms();
                match records.lift(profile.as_deref(), &project, &session, now_ms) {
                    Ok(_) => Response::Done,
                    Err(_) => error(
                        ErrorCode::Locked,
                        "which sessions ran isolated cannot be told while the vault is locked: \
                         nothing was lifted",
                    ),
                }
            });
            let answer = lifting.await.unwrap_or_else(|_| super::stopped());
            let _ = reply.send(answer);
        });
    }
}

fn not_logged() -> Response {
    error(
        ErrorCode::LogNotWritten,
        "the log cannot be written, so the mark of the session was not lifted",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(project: &str, id: &str, modified_ms: u64) -> PastSession {
        PastSession {
            project: project.to_owned(),
            session: id.to_owned(),
            modified_ms,
            size: 1,
            directory: None,
            last_prompt: None,
            pane: None,
            resume_line: None,
            ran_isolated: false,
        }
    }

    const ID: &str = "0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e";
    const OTHER: &str = "11111111-2222-4333-8444-555555555555";

    // Fails if `Circle::holds` widens a circle beyond what it names (a
    // project for a session, a machine for a project) or narrows it (the
    // margin, or "all of them" where no time is given): what a client is
    // not told while the session of an isolated pane is not known.
    #[test]
    fn a_circle_holds_the_sessions_it_names_and_no_other() {
        let shown = Circle::Session {
            project: Some("-a".to_owned()),
            file: format!("{ID}.jsonl"),
        };
        assert!(shown.holds(&session("-a", ID, 1)));
        assert!(!shown.holds(&session("-a", OTHER, 1)));
        assert!(!shown.holds(&session("-b", ID, 1)));
        // Known by the name of its file alone: in whichever project.
        let by_file = Circle::Session {
            project: None,
            file: format!("{ID}.jsonl"),
        };
        assert!(by_file.holds(&session("-b", ID, 1)));
        assert!(!by_file.holds(&session("-b", OTHER, 1)));

        let project = Circle::Project {
            project: "-a".to_owned(),
            since_ms: Some(100_000),
        };
        assert!(project.holds(&session("-a", ID, 100_000)));
        assert!(project.holds(&session("-a", ID, 100_000 - SINCE_MARGIN_MS)));
        assert!(!project.holds(&session("-a", ID, 100_000 - SINCE_MARGIN_MS - 1)));
        assert!(!project.holds(&session("-b", ID, 200_000)));
        // On a host, whose clock is not this machine's: all of the project.
        let on_host = Circle::Project {
            project: "-a".to_owned(),
            since_ms: None,
        };
        assert!(on_host.holds(&session("-a", ID, 0)));
        assert!(!on_host.holds(&session("-b", ID, 0)));

        let machine = Circle::Machine {
            since_ms: Some(100_000),
        };
        assert!(machine.holds(&session("-b", OTHER, 150_000)));
        assert!(!machine.holds(&session("-b", OTHER, 50_000)));
        assert!(Circle::Machine { since_ms: None }.holds(&session("-b", OTHER, 0)));
    }
}
