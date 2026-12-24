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
use std::sync::Arc;
use std::time::Duration;

use mimir_proto::{
    ErrorCode, MarksUnknown, PaneId, PastSession, Request, Response, Said,
};
use tokio::sync::oneshot;
use tokio::time::timeout;

use super::isolated::{Hidden, IsolatedPanes};
use super::{error, stopped, unknown, Envelope, State};
use crate::agent;
use crate::host::{Host, HostError};
use crate::input_latch::{FirstLine, Stamp};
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

/// What a client is told for a session it may not resume: one sentence
/// for a session that is not there, one that ran isolated, one of the
/// circle of an isolated pane and every session while the vault is locked.
const NOT_FOR_A_CLIENT: &str = "there is no such session for a client to resume on this host";

/// What a client is told that asks for a line without saying which line
/// its user was shown: the user's yes is a yes to a line, and without it
/// there is none (finding R3-M1 of the review of 25 December 2026).
const NO_LINE_SHOWN: &str = "the line that was shown has to be named: nothing was typed";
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
        marks_unknown: false,
        marks_why: None,
    }
}

/// Who asks for the sessions of a machine, and what the core knows of the
/// isolated panes there at that moment.
struct Asking {
    /// The id of the profile of the machine; `None` for this one.
    profile: Option<String>,
    /// The sessions the panes there show right now.
    shown: Vec<Shown>,
    /// A client of the control interface asks.
    for_client: bool,
    /// What is kept from a client beyond what the marks say: what changed
    /// while a pane there is isolated.
    hidden: Hidden,
    isolated: IsolatedPanes,
}

impl Asking {
    /// What is known of the sessions that ran isolated, read from the
    /// vault away from the runtime; where nothing can be told, why.
    async fn known(&self) -> Result<crate::isolated_panes::Known, MarksUnknown> {
        let records = Arc::clone(&self.isolated.records);
        let read = tokio::task::spawn_blocking(move || records.known());
        match read.await {
            Ok(known) => known.map_err(|unknown| unknown.0),
            Err(_) => Err(MarksUnknown::Damaged),
        }
    }

    /// The list as the asker may have it (`docs/SPEC.md`, "Vermerk: lief
    /// isoliert"). The window is told every session, each with whether it
    /// ran isolated, as far as that can be told. A client is told none
    /// that the record marks and none that lies in a circle of an isolated
    /// pane, and nothing at all where the record cannot be read: without
    /// the key of the vault there is no way to tell, and nothing is
    /// guessed. How many were left out is added to `more`, so that it is
    /// not 0 where something is kept back.
    async fn told(&self, listed: past_sessions::Listed) -> Response {
        let known = self.known().await;
        let profile = self.profile.as_deref();
        let marked = |session: &PastSession| {
            known
                .as_ref()
                .is_ok_and(|known| known.marks(profile, &session.project, &session.session))
        };
        // Why nothing can be said: the marks do not read, or an entry of
        // an earlier isolation on this machine is not resolved yet.
        let why = match &known {
            Err(why) => Some(*why),
            Ok(known) if known.owed_on(profile) => Some(MarksUnknown::Owed),
            Ok(_) => None,
        };
        let mut sessions = listed.sessions;
        let mut more = listed.more;
        if self.for_client {
            let all = sessions.len();
            if why.is_some() {
                sessions.clear();
            }
            sessions.retain(|session| !marked(session) && !self.hidden.holds(session));
            let left_out = u32::try_from(all - sessions.len()).unwrap_or(u32::MAX);
            more = more.saturating_add(left_out);
        } else {
            for session in &mut sessions {
                session.ran_isolated = marked(session);
            }
        }
        Response::AgentSessions {
            connected: true,
            readable: listed.readable,
            sessions,
            more,
            marks_unknown: why.is_some(),
            // Why is the window's to know, never a client's.
            marks_why: why.filter(|_| !self.for_client),
        }
    }

    /// Whether a client may resume this session on this machine: it is in
    /// the list a client is told.
    async fn lets_resume(&self, host: &dyn Host, project: &str, session: &str) -> bool {
        let Ok(listed) = past_sessions::list(host, &self.shown, false).await else {
            return false;
        };
        match self.told(listed).await {
            Response::AgentSessions { sessions, .. } => sessions
                .iter()
                .any(|told| told.project == project && told.session == session),
            _ => false,
        }
    }
}

/// The answer of a host that could be asked.
async fn listed(host: &dyn Host, asking: &Asking) -> Response {
    match past_sessions::list(host, &asking.shown, !asking.for_client).await {
        Ok(listed) => asking.told(listed).await,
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
        let asking = self.asking(profile, stamp.is_client());
        tokio::spawn(async move {
            let response = match asked {
                Asked::Here(host) => listed(host.as_ref(), &asking).await,
                // Only over the connection that stands: nobody is asked
                // for a password because a list was opened.
                Asked::There(host) if host.connected().await => {
                    listed(&*host, &asking).await
                }
                Asked::There(_) | Asked::Nowhere => not_connected(),
            };
            let _ = reply.send(response);
        });
    }

    /// What the core knows right now for whoever asks for the sessions of
    /// a machine.
    fn asking(&self, profile: Option<String>, for_client: bool) -> Asking {
        // An entry of an earlier isolation that is still open keeps its
        // machine from clients: whoever asks sets its resolving off.
        self.resolve_open_entries();
        Asking {
            shown: self.shown_sessions(profile.as_deref()),
            hidden: self.hidden_on(profile.as_deref()),
            for_client,
            isolated: self.isolated_panes.clone(),
            profile,
        }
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
    /// For a client of the control interface nothing is typed into a pane
    /// the core knows as isolated: such a pane is answered like one that
    /// is not there, when the request comes in and once more right before
    /// the line is sent, because the user may have isolated it meanwhile.
    /// And for a client only a session it is told of is resumed: none
    /// that ran isolated, none of the circle of an isolated pane, and none
    /// at all while the record of the isolated panes cannot be read.
    ///
    /// The line is bound to what was shown (finding R3-M1): the asker
    /// names the line it showed (`expected`), the core builds its own from
    /// the session file as it is now, and sends it only if the two are the
    /// same, byte for byte. A client has to name one; the window leaves it
    /// out only where it showed none and asked the user about that.
    ///
    /// The line is sent with a stamp that says what it is
    /// ([`Stamp::first_line`]); where the core takes it up, in the order of
    /// its queue, it is refused if the pane has taken text by then, and for
    /// a client if a pane was isolated by then (`core/typed_into.rs`).
    pub(super) fn type_resume(
        &self,
        pane: PaneId,
        (project, session): (String, String),
        expected: Option<Said>,
        stamp: Stamp,
        reply: oneshot::Sender<Response>,
    ) {
        let isolated = self.isolated_panes.clone();
        let kept_from_asker = move || stamp.is_client() && isolated.holds(pane);
        let profile = self.pane_hosts.get(&pane).map(|host| host.profile_id().to_owned());
        let asking = self.asking(profile, stamp.is_client());
        if !self.panes.contains_key(&pane) || kept_from_asker() {
            let _ = reply.send(unknown(pane));
            return;
        }
        if stamp.is_client() && expected.is_none() {
            let _ = reply.send(error(ErrorCode::Invalid, NO_LINE_SHOWN));
            return;
        }
        // The line is sent with Enter: only into a pane that has taken no
        // text yet (`core/typed_into.rs`). Said here at once, and decided
        // again where the line is taken up.
        if self.typed_into.holds(pane) {
            let _ = reply.send(error(ErrorCode::Invalid, super::typed_into::TYPED_FIRST));
            return;
        }
        // What the line carries to the place where it is taken up: who it
        // is for, and how many isolations the core knew of at this moment,
        // when `asking` above looked at what a client may resume.
        let first = FirstLine {
            for_client: stamp.is_client(),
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
                if asking.for_client && !asking.lets_resume(host.as_ref(), &project, &session).await {
                    return Err(error(ErrorCode::Invalid, NOT_FOR_A_CLIENT));
                }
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
            if kept_from_asker() {
                let _ = reply.send(unknown(pane));
                return;
            }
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
