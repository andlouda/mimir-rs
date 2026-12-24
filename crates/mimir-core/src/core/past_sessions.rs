//! The core's answers about the earlier sessions of an agent
//! (`docs/SPEC.md`, "Seite Sitzungen: frühere Sitzungen fortsetzen"): the
//! list of a host, and the line that resumes one typed into a pane.
//!
//! What is asked of a host and how it is read: [`crate::past_sessions`].
//! Here stands which host is asked (this machine, or the host of a profile
//! over the connection that stands and never over a new one), which
//! sessions the panes show right now, and that a line is typed only into a
//! shell that waits at its prompt as its host can prove.

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use mimir_agents::project_directory_name;
use mimir_proto::{ErrorCode, PaneId, Request, Response, Said};
use tokio::sync::oneshot;
use tokio::time::timeout;

use super::{error, stopped, unknown, Envelope, State};
use crate::agent;
use crate::host::{Host, HostError};
use crate::input_latch::{FirstLine, Stamp};
use crate::isolation_read::{self, FileTimes, MAX_SHOWN};
use crate::past_sessions::{self, NoLine, Shown};
use crate::ssh::SshHost;

/// What is said where nothing is typed because nobody can tell whether the
/// shell of the pane waits. One sentence for every such case.
const CANNOT_TELL: &str =
    "whether the shell of the pane waits at its prompt cannot be told: nothing was typed";
/// What is said where the shell does not wait, or not yet.
const DOES_NOT_WAIT: &str = "the shell of the pane does not wait at its prompt: nothing was typed";

/// How long everything may take that one request to type the line asks of
/// a host: whether the shell waits, the session file, whether the shell
/// still waits. Each of them has a time of its own, and together they
/// could take more than half a minute; whoever asked may have given up by
/// then (finding RS-5 of the review of the earlier sessions).
const TYPE_PATIENCE: Duration = Duration::from_secs(15);
/// What is said where the host did not answer within that time.
const TOO_LATE: &str = "the host did not answer in time: nothing was typed";

/// What a client of the control interface is told that asks the core
/// anything about earlier sessions: their list, the line that resumes
/// one, the records of the isolated panes. One sentence for all of them,
/// said when the request comes in and before a host, the store or the
/// vault is asked: no name, no count and no difference in time tells a
/// client anything (`docs/SPEC.md`, "Isolierte Panes: was festgehalten
/// wird", KI-Clients). The gate holds both tools back; this is the core's
/// own second layer.
const NOT_FOR_CLIENTS: &str = "earlier sessions are not available to clients yet";

/// The one answer to a client.
fn not_for_clients() -> Response {
    error(ErrorCode::Invalid, NOT_FOR_CLIENTS)
}

/// What is said where the line the core builds from the session file as
/// it is now is not the line the asker was shown. Fixed words: neither
/// line is in them.
const LINE_DIFFERS: &str =
    "the session names another directory than the line that was shown: nothing was typed";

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

/// What the user's question about the sessions of a machine carries away
/// from the core.
struct Asking {
    /// The id of the profile of the machine; `None` for this one.
    profile: Option<String>,
    /// The sessions the panes there show right now.
    shown: Vec<Shown>,
    /// The data directory of the run, where the records of the isolated
    /// panes are read.
    data: Option<PathBuf>,
}

/// The answer of a host that could be asked: every session, each with
/// whether resuming it opens its pane isolated
/// ([`isolation_read::resume_isolated`]).
async fn listed(host: &dyn Host, asking: Asking) -> Response {
    let listed = match past_sessions::list(host, &asking.shown, true).await {
        Ok(listed) => listed,
        Err(HostError::NotConnected) => return not_connected(),
        // Fixed words: what a host said while it failed is not passed on.
        Err(_) => {
            return error(
                ErrorCode::Unavailable,
                "the host could not list the sessions of its agents",
            )
        }
    };
    let on_host = asking.profile.is_some();
    // The records are read away from the runtime; a read that was cut off
    // says nothing, and what is not known resumes isolated.
    let read = tokio::task::spawn_blocking(move || {
        isolation_read::isolation_intervals(asking.data.as_deref(), asking.profile.as_deref())
    });
    let intervals = read.await.unwrap_or(Err(isolation_read::Unknown));
    let mut sessions = listed.sessions;
    for (at, session) in sessions.iter_mut().enumerate() {
        let file = FileTimes {
            modified_ms: session.modified_ms,
            began_ms: listed.began_ms.get(at).copied().flatten(),
        };
        session.resume_isolated = isolation_read::resume_isolated(&intervals, on_host, file);
    }
    Response::AgentSessions {
        connected: true,
        readable: listed.readable,
        sessions,
        more: listed.more,
    }
}

impl State {
    /// Answers [`Request::AgentSessions`]: the earlier sessions of Claude
    /// Code on this machine, or on the host of a profile, for the user's
    /// page. Asked away from the core, which waits for no host. A client
    /// of the control interface is told nothing ([`NOT_FOR_CLIENTS`]).
    pub(super) fn agent_sessions(
        &self,
        profile: Option<String>,
        stamp: Stamp,
        reply: oneshot::Sender<Response>,
    ) {
        if stamp.is_client() {
            let _ = reply.send(not_for_clients());
            return;
        }
        let asked = match &profile {
            None => Asked::Here(Arc::clone(&self.host)),
            Some(id) => match self.ssh_hosts.get(id) {
                Some((_, host)) => Asked::There(Arc::clone(host)),
                None => Asked::Nowhere,
            },
        };
        let asking = Asking {
            shown: self.shown_sessions(profile.as_deref()),
            data: self.options.data.clone(),
            profile,
        };
        tokio::spawn(async move {
            let response = match asked {
                Asked::Here(host) => listed(host.as_ref(), asking).await,
                // Only over the connection that stands: nobody is asked
                // for a password because a list was opened.
                Asked::There(host) if host.connected().await => listed(&*host, asking).await,
                Asked::There(_) | Asked::Nowhere => not_connected(),
            };
            let _ = reply.send(response);
        });
    }

    /// Answers [`Request::IsolatedPaneRecords`]: the records that panes
    /// run or ran isolated, for the user's page, at most [`MAX_SHOWN`].
    /// Where they cannot be read the answer says so (`usable`) and lists
    /// nothing. A client is told nothing ([`NOT_FOR_CLIENTS`]).
    pub(super) fn isolated_pane_records(&self, stamp: Stamp, reply: oneshot::Sender<Response>) {
        if stamp.is_client() {
            let _ = reply.send(not_for_clients());
            return;
        }
        let data = self.options.data.clone();
        tokio::spawn(async move {
            let read =
                tokio::task::spawn_blocking(move || isolation_read::entries(data.as_deref()));
            let response = match read.await {
                Ok(Ok(mut records)) => {
                    let more = records.len() > MAX_SHOWN;
                    records.truncate(MAX_SHOWN);
                    Response::IsolatedPaneRecords {
                        records,
                        more,
                        usable: true,
                    }
                }
                _ => Response::IsolatedPaneRecords {
                    records: Vec::new(),
                    more: false,
                    usable: false,
                },
            };
            let _ = reply.send(response);
        });
    }

    /// The session a pane shows right now: the file its agent writes into,
    /// as the core knows it for the agent panel. A hook of the agent names
    /// the file itself (`~/.claude/projects/<project>/<file>`); without
    /// one it is the file the last round over the agents read, the newest
    /// of the directory the agent works in.
    fn shown_in(&self, pane: PaneId) -> Option<Shown> {
        let hooked = self
            .hook_states
            .get(&pane)
            .and_then(|state| state.transcript.as_ref())
            .and_then(|file| match file.names() {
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

    /// The sessions that the panes on one host show right now
    /// ([`State::shown_in`]). `profile` is the id of the profile of the
    /// host, `None` for this machine.
    fn shown_sessions(&self, profile: Option<&str>) -> Vec<Shown> {
        let mut panes: Vec<PaneId> = self.panes.keys().copied().collect();
        panes.sort_unstable();
        panes
            .into_iter()
            .filter(|pane| self.pane_hosts.get(pane).map(|host| host.profile_id()) == profile)
            .filter_map(|pane| self.shown_in(pane))
            .collect()
    }

    /// Answers [`Request::TypeResume`]: types the line that resumes a
    /// session into the pane and sends it with Enter (the owner's word of
    /// 24 December 2026: resuming takes up the state that was left).
    ///
    /// The order matters. The shell has to wait at its prompt before
    /// anything else is asked: while `ssh` in the pane still asks for a
    /// password no shell waits, and the window asks again and again in
    /// that while. Only then the session file is read for the directory,
    /// which may take a moment; so the shell is asked once more, and the
    /// line follows that answer at once.
    ///
    /// For a client of the control interface nothing is typed at all
    /// ([`NOT_FOR_CLIENTS`]): the request is refused when it comes in,
    /// before anything is asked.
    ///
    /// The line is bound to what was shown (finding R3-M1): the window
    /// names the line it showed (`expected`), the core builds its own from
    /// the session file as it is now, and sends it only if the two are the
    /// same, byte for byte. The window leaves it out only where it showed
    /// none and asked the user about that.
    ///
    /// The line is sent with a stamp that says what it is
    /// ([`Stamp::first_line`]); where the core takes it up, in the order of
    /// its queue, it is refused if the pane has taken text by then
    /// (`core/typed_into.rs`).
    pub(super) fn type_resume(
        &self,
        pane: PaneId,
        (project, session): (String, String),
        expected: Option<Said>,
        stamp: Stamp,
        reply: oneshot::Sender<Response>,
    ) {
        // Before anything else, and whatever the pane is.
        if stamp.is_client() {
            let _ = reply.send(not_for_clients());
            return;
        }
        if !self.panes.contains_key(&pane) {
            let _ = reply.send(unknown(pane));
            return;
        }
        // The line is sent with Enter: only into a pane that has taken no
        // text yet (`core/typed_into.rs`). Said here at once, and decided
        // again where the line is taken up.
        if self.typed_into.holds(pane) {
            let _ = reply.send(error(ErrorCode::Invalid, super::typed_into::TYPED_FIRST));
            return;
        }
        // What the line carries to the place where it is taken up. It is
        // the user's: a client's request went no further than the top.
        let first = FirstLine {
            for_client: false,
            isolations: self.typed_into.isolations(),
        };
        // The host of the pane and where its first process is found, as
        // for every question about what runs in a pane: asked beside the
        // sessions, never over a new connection.
        let Some((host, root)) = self.agent_root(pane) else {
            let _ = reply.send(error(ErrorCode::Unavailable, CANNOT_TELL));
            return;
        };
        let back = self.back.clone();
        tokio::spawn(async move {
            // Everything that is asked of the host before the line is
            // typed, within one time.
            let asked = async {
                waits(host.as_ref(), root.clone()).await?;
                let line = past_sessions::resume_line(host.as_ref(), &project, &session)
                    .await
                    .map_err(|none| match none {
                        NoLine::Never(why) => error(ErrorCode::Invalid, why),
                        NoLine::NotYet(why) => error(ErrorCode::Unavailable, why),
                    })?;
                // The yes was a yes to the line that was shown, and to no
                // other one.
                if expected.is_some_and(|shown| shown.as_str() != line) {
                    return Err(error(ErrorCode::Invalid, LINE_DIFFERS));
                }
                waits(host.as_ref(), root).await?;
                Ok(line)
            };
            let line = match asked_in_time(asked).await {
                Ok(line) => line,
                Err(refused) => {
                    let _ = reply.send(refused);
                    return;
                }
            };
            let Some(back) = back.upgrade() else {
                let _ = reply.send(stopped());
                return;
            };
            let (typed, done) = oneshot::channel();
            // The line and Enter, in one piece.
            let mut bytes = line.into_bytes();
            bytes.push(b'\r');
            let input = Request::Input { pane, bytes };
            // The user's choice types it: one piece nobody typed key by
            // key. If the pane has no room for it, nothing of it is left
            // there, and the answer says so.
            let stamp = Stamp::first_line(first);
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

/// What asking the host gave, if it came within [`TYPE_PATIENCE`]; else
/// the answer that says nothing was typed and that asking again may do.
/// The line is typed right after this, or not at all: no answer of a slow
/// host makes a line appear long after it was asked for (finding RS-5).
async fn asked_in_time<T>(
    asking: impl Future<Output = Result<T, Response>>,
) -> Result<T, Response> {
    match timeout(TYPE_PATIENCE, asking).await {
        Ok(asked) => asked,
        Err(_) => Err(error(ErrorCode::Unavailable, TOO_LATE)),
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

#[cfg(test)]
mod tests {
    use super::*;

    // Fails if `asked_in_time` waits for the host without
    // `timeout(TYPE_PATIENCE, ..)`, or answers a host that was too slow
    // with a code that tells the window to stop asking (finding RS-5).
    #[tokio::test(start_paused = true)]
    async fn a_host_that_takes_too_long_gets_no_line_typed_late() {
        let began = tokio::time::Instant::now();
        let slow = async {
            tokio::time::sleep(Duration::from_secs(3600)).await;
            Ok("a line".to_owned())
        };

        let asked = asked_in_time(slow).await;

        assert!(
            matches!(&asked, Err(Response::Error { code: ErrorCode::Unavailable, .. })),
            "{asked:?}"
        );
        let took = began.elapsed();
        assert!(took >= TYPE_PATIENCE && took < TYPE_PATIENCE + Duration::from_secs(1));
        // What comes in time is handed on as it is.
        assert_eq!(asked_in_time(async { Ok(7) }).await, Ok(7));
        let refused = error(ErrorCode::Invalid, "no");
        assert_eq!(asked_in_time(async { Err::<u8, _>(refused.clone()) }).await, Err(refused));
    }
}
