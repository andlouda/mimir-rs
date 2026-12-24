//! The core's answers about the earlier sessions of an agent
//! (`docs/SPEC.md`, "Seite Sitzungen: frühere Sitzungen fortsetzen"): the
//! list of a host, and the line that resumes one typed into a pane.
//!
//! What is asked of a host and how it is read: [`crate::past_sessions`].
//! Here stands which host is asked (this machine, or the host of a profile
//! over the connection that stands and never over a new one), which
//! sessions the panes show right now, and that a line is typed only into a
//! shell that waits at its prompt as its host can prove.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};

use mimir_agents::project_directory_name;
use mimir_proto::{ErrorCode, PaneId, Request, Response};
use tokio::sync::oneshot;

use super::{error, stopped, unknown, Envelope, State};
use crate::agent;
use crate::host::{Host, HostError};
use crate::input_latch::{InputSource, Stamp};
use crate::past_sessions::{self, NoLine, Shown};
use crate::ssh::SshHost;

/// What is said where nothing is typed because nobody can tell whether the
/// shell of the pane waits. One sentence for every such case.
const CANNOT_TELL: &str =
    "whether the shell of the pane waits at its prompt cannot be told: nothing was typed";
/// What is said where the shell does not wait, or not yet.
const DOES_NOT_WAIT: &str = "the shell of the pane does not wait at its prompt: nothing was typed";

/// The panes the core knows as isolated: the window tells it every
/// isolation and every end of one (`Request::SealRecord`,
/// `Request::KeepIsolation`), and a pane that begins isolated because its
/// session was is known to the core itself. Shared with the work that left
/// the core to ask a host, so that it can look once more right before it
/// types (finding RS-3 of the review of the earlier sessions): the user may
/// isolate a pane while a host is asked.
///
/// Who reaches a pane stays the gate's to decide. This is the core's own
/// second look for the one thing it types itself for a client.
#[derive(Clone, Default)]
pub(super) struct IsolatedPanes(Arc<Mutex<HashSet<PaneId>>>);

impl IsolatedPanes {
    /// Notes that a pane is isolated, or that it is not any more (also
    /// when it goes).
    pub(super) fn note(&self, pane: PaneId, isolated: bool) {
        let mut panes = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if isolated {
            panes.insert(pane);
        } else {
            panes.remove(&pane);
        }
    }

    fn holds(&self, pane: PaneId) -> bool {
        let panes = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        panes.contains(&pane)
    }
}

/// The host whose sessions are asked for.
enum Asked {
    /// This machine.
    Here(Arc<dyn Host>),
    /// The host of a profile that a pane of this run has reached.
    There(Arc<SshHost>),
    /// A profile no pane of this run was opened for: the core makes no
    /// connection behind the user.
    Nowhere,
}

/// The answer where the host could not be asked.
fn not_connected() -> Response {
    Response::AgentSessions {
        connected: false,
        readable: false,
        sessions: Vec::new(),
        more: 0,
    }
}

/// The answer of a host that could be asked.
async fn listed(host: &dyn Host, shown: &[Shown], with_content: bool) -> Response {
    match past_sessions::list(host, shown, with_content).await {
        Ok(listed) => Response::AgentSessions {
            connected: true,
            readable: listed.readable,
            sessions: listed.sessions,
            more: listed.more,
        },
        Err(HostError::NotConnected) => not_connected(),
        // Fixed words: what a host said while it failed is not passed on.
        Err(_) => error(
            ErrorCode::Unavailable,
            "the host could not list the sessions of its agents",
        ),
    }
}

impl State {
    /// Answers [`Request::AgentSessions`]: the earlier sessions of Claude
    /// Code on this machine, or on the host of a profile. Asked away from
    /// the core, which waits for no host. For a client of the control
    /// interface nothing out of a session file is read.
    pub(super) fn agent_sessions(
        &self,
        profile: Option<String>,
        stamp: Stamp,
        reply: oneshot::Sender<Response>,
    ) {
        let asked = match &profile {
            None => Asked::Here(Arc::clone(&self.host)),
            Some(id) => match self.ssh_hosts.get(id) {
                Some((_, host)) => Asked::There(Arc::clone(host)),
                None => Asked::Nowhere,
            },
        };
        let shown = self.shown_sessions(profile.as_deref());
        let with_content = !stamp.is_client();
        tokio::spawn(async move {
            let response = match asked {
                Asked::Here(host) => listed(host.as_ref(), &shown, with_content).await,
                // Only over the connection that stands: nobody is asked
                // for a password because a list was opened.
                Asked::There(host) if host.connected().await => {
                    listed(&*host, &shown, with_content).await
                }
                Asked::There(_) | Asked::Nowhere => not_connected(),
            };
            let _ = reply.send(response);
        });
    }

    /// The sessions that the panes on one host show right now: for each
    /// pane the file its agent writes into, as the core knows it for the
    /// agent panel. A hook of the agent names the file itself; without one
    /// it is the file the last round over the agents read, the newest of
    /// the directory the agent works in. `profile` is the id of the
    /// profile of the host, `None` for this machine.
    fn shown_sessions(&self, profile: Option<&str>) -> Vec<Shown> {
        let mut panes: Vec<PaneId> = self.panes.keys().copied().collect();
        panes.sort_unstable();
        panes
            .into_iter()
            .filter(|pane| self.pane_hosts.get(pane).map(|host| host.profile_id()) == profile)
            .filter_map(|pane| {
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
            })
            .collect()
    }

    /// Answers [`Request::TypeResume`]: types the line that resumes a
    /// session into the pane, without Enter.
    ///
    /// The order matters. The shell has to wait at its prompt before
    /// anything else is asked: while `ssh` in the pane still asks for a
    /// password no shell waits, and the window asks again and again in
    /// that while. Only then the session file is read for the directory,
    /// which may take a moment; so the shell is asked once more, and the
    /// line follows that answer at once.
    ///
    /// For a client of the control interface nothing is typed into a pane
    /// the core knows as isolated: such a pane is answered like one that
    /// is not there, when the request comes in and once more right before
    /// the line is sent, because the user may have isolated it meanwhile.
    pub(super) fn type_resume(
        &self,
        pane: PaneId,
        project: String,
        session: String,
        stamp: Stamp,
        reply: oneshot::Sender<Response>,
    ) {
        let isolated = self.isolated_panes.clone();
        let kept_from_asker = move || stamp.is_client() && isolated.holds(pane);
        if !self.panes.contains_key(&pane) || kept_from_asker() {
            let _ = reply.send(unknown(pane));
            return;
        }
        // The host of the pane and where its first process is found, as
        // for every question about what runs in a pane: asked beside the
        // sessions, never over a new connection.
        let Some((host, root)) = self.agent_root(pane) else {
            let _ = reply.send(error(ErrorCode::Unavailable, CANNOT_TELL));
            return;
        };
        let back = self.back.clone();
        tokio::spawn(async move {
            if let Err(refused) = waits(host.as_ref(), root.clone()).await {
                let _ = reply.send(refused);
                return;
            }
            let line = match past_sessions::resume_line(host.as_ref(), &project, &session).await {
                Ok(line) => line,
                Err(NoLine::Never(why)) => {
                    let _ = reply.send(error(ErrorCode::Invalid, why));
                    return;
                }
                Err(NoLine::NotYet(why)) => {
                    let _ = reply.send(error(ErrorCode::Unavailable, why));
                    return;
                }
            };
            if let Err(refused) = waits(host.as_ref(), root).await {
                let _ = reply.send(refused);
                return;
            }
            if kept_from_asker() {
                let _ = reply.send(unknown(pane));
                return;
            }
            let Some(back) = back.upgrade() else {
                let _ = reply.send(stopped());
                return;
            };
            let (typed, done) = oneshot::channel();
            let input = Request::Input {
                pane,
                bytes: line.into_bytes(),
            };
            // The user's choice types it: one piece nobody typed key by
            // key. If the pane has no room for it, nothing of it is left
            // there, and the answer says so.
            let stamp = Stamp::now(InputSource::OnBehalf);
            if back
                .send(Envelope::Request(input, stamp, typed))
                .await
                .is_err()
            {
                let _ = reply.send(stopped());
                return;
            }
            let _ = reply.send(done.await.unwrap_or_else(|_| stopped()));
        });
    }
}

/// Whether the shell of a pane waits at its prompt, as its host can prove.
/// Where it does not, or nobody can tell, the answer that says nothing
/// was typed: nothing is typed into a program that is not the shell at
/// its prompt, least of all into a question of `ssh`.
async fn waits(host: &dyn Host, root: agent::Root) -> Result<(), Response> {
    let waits = match agent::shell_waits(host, root).await {
        Response::ShellWaits { waits } => waits,
        _ => None,
    };
    match waits {
        Some(true) => Ok(()),
        Some(false) => Err(error(ErrorCode::Unavailable, DOES_NOT_WAIT)),
        None => Err(error(ErrorCode::Unavailable, CANNOT_TELL)),
    }
}
