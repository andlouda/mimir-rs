//! How a pane begins that enters a session, what the core writes down of
//! the panes that run isolated, and whether a process runs inside one
//! (`crate::isolated_panes`, `crate::peer_lineage`; `docs/SPEC.md`,
//! "Isolation: was über ein Terminal hinaus gilt", findings I1 and T10 and
//! IK-2 to IK-7 of the review).
//!
//! - The window tells the core every isolation and every end of one
//!   (`Request::SealRecord`). The core notes it for the session the pane is
//!   held in ([`State::note_isolation`]); the entry is written away from
//!   the core, and whoever asked hears whether it was.
//! - A pane that enters a session a pane ran isolated in begins closed to
//!   clients ([`State::enters_here`] for this machine;
//!   `State::open_on_host_with` for a host). **Nobody is asked whether the
//!   session is there**: by the name alone, also where the name cannot be
//!   judged. A session that is new loses an empty picture by it.
//! - Whether such a pane begins **isolated** as well is the one thing tmux
//!   is asked about ([`shown`]), and only one answer changes anything:
//!   tmux itself listed its sessions and none has that name. Then the
//!   pane begins closed and not isolated, and the marks stay. Everything
//!   else leaves the pane closed and isolated: no answer, a tmux that
//!   could not be started or said no, a session of that name that was
//!   made at another time than the entry says. Nothing tmux shows lets a
//!   mark go.
//! - Marks retire in one way: Mimir itself ended the session, and tmux
//!   itself says that it is over ([`Ended`]): the pane's own client heard
//!   tmux end it, or tmux lists its sessions without it.

use std::sync::Arc;
use std::time::Duration;

use mimir_proto::{Event, IsolatedHow, PaneId, Response};
use tokio::sync::oneshot;

use super::{Envelope, State};
use crate::agent::Root;
use crate::host::Host;
use crate::isolated_panes::IsolatedPanes;
use crate::peer_lineage;
use crate::sessions_listed::{Listed, ListedSession};

/// A pane of this machine that is to be opened in a session whose
/// isolation stood, once tmux was asked whether it shows another session
/// under that name.
pub(super) struct MarkedOpen {
    command: Option<Vec<String>>,
    directory: Option<String>,
    session: String,
    columns: u16,
    rows: u16,
    /// What tmux shows under the name of the session.
    shown: Shown,
    reply: oneshot::Sender<Response>,
}

/// What the core noted of an isolation, to be written away from it.
pub(super) struct Noted {
    panes: IsolatedPanes,
    pane: PaneId,
    ids: Vec<String>,
    /// Where tmux is asked when the session of the pane was made, and
    /// under which name.
    host: Arc<dyn Host>,
    session: Option<String>,
}

impl Noted {
    /// Asks tmux when the session of the pane was made, if nobody has said
    /// yet: by that a later session of the same name is told from it.
    pub(super) async fn with_its_session(mut self) -> Self {
        if let (true, Some(session)) = (self.panes.asks_made(self.pane.0), &self.session) {
            if let Some(made) = made_of(&*self.host, session).await {
                self.ids.extend(self.panes.set_made(self.pane.0, made));
            }
        }
        self
    }

    /// Writes the entries. `false` where one could not be written although
    /// the place of the entries can be used. Blocking.
    pub(super) fn write(self) -> bool {
        self.panes.write(&self.ids)
    }
}

/// When tmux says a session of this host was made; `None` where it did not
/// say, for whatever reason.
async fn made_of(host: &dyn Host, session: &str) -> Option<u64> {
    match list(host).await? {
        Listed::Whole(sessions) => named(&sessions, session)?.created,
        Listed::Partial | Listed::Refused => None,
    }
}

/// What tmux shows under the name of a session whose isolation stood.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shown {
    /// The session of the mark, as far as anybody can say.
    Same,
    /// tmux itself listed its sessions, and none has this name: a pane
    /// that is opened in it gets a new one.
    NoSuch,
    /// Nobody can judge: tmux did not answer, could not be started, said
    /// no for whatever reason, listed more sessions than Mimir reads, or
    /// shows a session of this name that was made at another time than
    /// the entry says. Never a reason to open anything, and never one to
    /// let a mark go: what an entry says of when its session was made is
    /// a plain file's word (finding IK2-1 of the second review).
    Unjudged,
}

/// Asks tmux for its sessions (`Host::sessions_listed`). `None` where
/// nothing came of asking: a tmux that could not be started, one that did
/// not answer in time, a host that is not connected. The one door to
/// tmux's list for everything in this file, so that what counts as "tmux
/// itself listed its sessions" is decided once: only [`Listed::Whole`] is
/// a list that can say "there is no such session". "No server running",
/// "error connecting" ([`Listed::Refused`]), a list Mimir did not read to
/// its end ([`Listed::Partial`]) and no answer are none (findings IK2-5 and
/// IK3-8).
pub(super) async fn list(host: &dyn Host) -> Option<Listed> {
    host.sessions_listed().await.ok()
}

/// The session of this name in a list.
fn named<'a>(sessions: &'a [ListedSession], session: &str) -> Option<&'a ListedSession> {
    sessions.iter().find(|one| one.name == session)
}

/// Asks tmux what it shows under the name of a session; `made` is when
/// the session of the mark was made, if tmux said so then.
pub(super) async fn shown(host: &dyn Host, session: &str, made: Option<u64>) -> Shown {
    match list(host).await {
        Some(Listed::Whole(sessions)) => match named(&sessions, session) {
            None => Shown::NoSuch,
            Some(found) => match (made, found.created) {
                (Some(marked), Some(now)) if marked != now => Shown::Unjudged,
                _ => Shown::Same,
            },
        },
        Some(Listed::Partial | Listed::Refused) | None => Shown::Unjudged,
    }
}

/// How often tmux is asked again while its list still names a session
/// Mimir has just ended, and how long Mimir waits in between: the end of a
/// session and the list are two questions, and tmux may answer the second
/// before it is done with the first (finding IK3-5: one look, and a mark
/// that stayed for good where the look came a moment early).
const ASKED_AGAIN: u32 = 3;
const AGAIN_AFTER: Duration = Duration::from_millis(400);

/// Who says that a session Mimir asked the end of is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Witness {
    /// tmux itself said so to this program: the pane's own client wrote
    /// tmux the line that ends its session, by tmux's id of the session,
    /// and tmux then ended the client (`Tmux::kill_witness`).
    Heard,
    /// Mimir asked for the end, and nothing came back that says it
    /// happened.
    Asked,
}

/// A session Mimir asked the end of, and what it takes to let its marks
/// go once the end is known.
pub(super) struct Ended {
    panes: IsolatedPanes,
    host: Arc<dyn Host>,
    profile: Option<String>,
    session: String,
}

impl Ended {
    pub(super) fn new(
        panes: IsolatedPanes,
        host: Arc<dyn Host>,
        profile: Option<String>,
        session: String,
    ) -> Self {
        Self {
            panes,
            host,
            profile,
            session,
        }
    }

    /// Whether the session is over, as far as tmux's list can say, for
    /// this witness. A list read whole that still names the session is
    /// asked again for a moment; one that does not name it says "over" for
    /// either witness. A tmux that says no (it has no server: the server
    /// ends with its last session) says "over" only where tmux itself was
    /// heard ending the session: by itself that answer cannot be told from
    /// other failures (finding IK2-5), behind tmux's own word it is what a
    /// server that ended with its last session answers (finding IK3-3).
    /// A list that was not read whole, and no answer, never say "over".
    async fn is_over(&self, witness: Witness) -> bool {
        for attempt in 0..=ASKED_AGAIN {
            match list(&*self.host).await {
                Some(Listed::Whole(sessions)) => {
                    if named(&sessions, &self.session).is_none() {
                        return true;
                    }
                }
                Some(Listed::Refused) => return witness == Witness::Heard,
                Some(Listed::Partial) | None => return false,
            }
            if attempt < ASKED_AGAIN {
                tokio::time::sleep(AGAIN_AFTER).await;
            }
        }
        false
    }

    /// Lets the marks of the session go if it is over ([`Ended::is_over`]).
    /// Away from the core.
    pub(super) async fn over(self, witness: Witness) {
        if !self.is_over(witness).await {
            return;
        }
        let Ended {
            panes,
            profile,
            session,
            ..
        } = self;
        let _ = tokio::task::spawn_blocking(move || {
            let ids = panes.retire(profile.as_deref(), &session, crate::record_clock::now_ms());
            panes.write(&ids)
        })
        .await;
    }
}

/// Mimir asked for the end of a session by its name, and nothing says
/// that it happened: its marks retire only if tmux itself lists its
/// sessions without it. Away from the core.
pub(super) async fn retire_if_gone(
    panes: IsolatedPanes,
    host: Arc<dyn Host>,
    profile: Option<String>,
    session: String,
) {
    Ended::new(panes, host, profile, session)
        .over(Witness::Asked)
        .await;
}

impl State {
    /// The session a pane is held in, and the profile of its host.
    fn held_in(&self, pane: PaneId) -> (Option<String>, Option<String>) {
        let profile = self
            .pane_hosts
            .get(&pane)
            .map(|host| host.profile_id().to_owned());
        let held_in = self
            .sessions
            .get(&pane)
            .or_else(|| self.remote_sessions.get(&pane))
            .cloned();
        (held_in, profile)
    }

    /// The host of a pane as the one to ask about its session.
    fn host_of(&self, pane: PaneId) -> Arc<dyn Host> {
        match self.pane_hosts.get(&pane) {
            Some(host) => Arc::clone(host) as Arc<dyn Host>,
            None => Arc::clone(&self.host),
        }
    }

    /// Notes that the window isolated a pane (with how that came) or
    /// lifted its isolation: for the session the pane is held in, from
    /// this moment on. A pane that is not there is not noted as isolated.
    /// A pane of a server profile is isolated because of its profile,
    /// whatever the window knew of it when it said so.
    pub(super) fn note_isolation(&self, pane: PaneId, isolated: Option<IsolatedHow>) -> Noted {
        let panes = self.isolated_panes.clone();
        let host = self.host_of(pane);
        if isolated.is_some() && !self.panes.contains_key(&pane) {
            return Noted {
                panes,
                pane,
                ids: Vec::new(),
                host,
                session: None,
            };
        }
        let of_a_server = self.pane_hosts.get(&pane).is_some_and(|host| {
            self.ssh_hosts
                .get(host.profile_id())
                .is_some_and(|(profile, _)| profile.is_server())
        });
        let isolated = isolated.map(|how| match how {
            IsolatedHow::Provisional if of_a_server => IsolatedHow::Profile,
            other => other,
        });
        let (held_in, profile) = self.held_in(pane);
        let now_ms = crate::record_clock::now_ms();
        let session = held_in.clone();
        let ids = panes.note(pane.0, held_in, profile, isolated, now_ms);
        Noted {
            panes,
            pane,
            ids,
            host,
            session,
        }
    }

    /// A pane goes: closed or detached. An isolation that stood ends by
    /// that, as one whose pane went; the marks of its session stay.
    pub(super) fn pane_goes(&self, pane: PaneId) {
        let now_ms = crate::record_clock::now_ms();
        let panes = self.isolated_panes.clone();
        let ids = panes.gone(pane.0, now_ms);
        if !ids.is_empty() {
            tokio::task::spawn_blocking(move || panes.write(&ids));
        }
    }

    /// What it takes to retire the marks of the session of a pane once
    /// Mimir has ended that session: asked before the pane is forgotten,
    /// used after the pane has closed ([`Ended::over`]). `None` for a pane
    /// that is held in no session.
    pub(super) fn session_to_retire(&self, pane: PaneId) -> Option<Ended> {
        let (session, profile) = match self.held_in(pane) {
            (Some(session), profile) => (session, profile),
            (None, _) => return None,
        };
        let (panes, host) = (self.isolated_panes.clone(), self.host_of(pane));
        Some(Ended::new(panes, host, profile, session))
    }

    /// The core stops: every isolation that stands ends as one whose pane
    /// went, so that no entry is left without an end by a quit in order.
    /// Blocking: for the end of the core.
    pub(super) fn isolations_end_with_the_core(panes: &IsolatedPanes) {
        let now_ms = crate::record_clock::now_ms();
        let mut ids = Vec::new();
        for pane in panes.isolated_now() {
            ids.extend(panes.gone(pane, now_ms));
        }
        let _ = panes.write(&ids);
    }

    /// Whether tmux is asked about a session of this machine before a pane
    /// is opened in it: its isolation stood (does the pane begin isolated
    /// as well?), or the place of the entries cannot be used in this run
    /// (is the pane new in this run, or did it come back?).
    pub(super) fn asks_tmux_first(&self, session: Option<&str>) -> bool {
        session.is_some_and(|name| {
            self.isolated_panes.place_unusable() || self.isolated_panes.begins_isolated(None, name)
        })
    }

    /// Opens a pane in a session of this machine whose isolation stood:
    /// tmux is asked first, away from the core, whether it shows another
    /// session under that name.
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
        let made = self.isolated_panes.made(None, &session);
        tokio::spawn(async move {
            let shown = shown(&*host, &session, made).await;
            // A core that has stopped answers nothing: the reply goes with
            // the message, and the client hears that.
            if let Some(back) = back.upgrade() {
                let marked = MarkedOpen {
                    command,
                    directory,
                    session,
                    columns,
                    rows,
                    shown,
                    reply,
                };
                let _ = back.send(Envelope::OpenMarked(Box::new(marked))).await;
            }
        });
    }

    /// The pane of [`State::open_marked`], now that tmux was asked.
    pub(super) fn opened_marked(&mut self, marked: MarkedOpen) {
        let MarkedOpen {
            command,
            directory,
            session,
            columns,
            rows,
            shown,
            reply,
        } = marked;
        self.enters_here(&session, shown);
        let opened = self.open_pane(command, directory, Some(session), columns, rows, false);
        self.not_entering();
        let _ = reply.send(opened);
    }

    /// The pane that is opened next enters this session of this machine:
    /// it begins closed to clients by the marks of the name, whatever tmux
    /// shows, and isolated if the isolation stood and tmux did not itself
    /// say that there is no such session. What tmux shows never lets a
    /// mark go and never opens anything; where it cannot be judged, the
    /// pane says so.
    pub(super) fn enters_here(&mut self, session: &str, shown: Shown) {
        self.begins_closed = self.isolated_panes.begins_closed(None, session);
        if shown != Shown::NoSuch && self.isolated_panes.begins_isolated(None, session) {
            self.begins_isolated = true;
        }
        if shown == Shown::Unjudged && self.begins_closed.is_some() {
            self.begins_closed = Some(mimir_proto::ClosedWhy::SessionUnjudged);
        }
        self.enters_new = shown == Shown::NoSuch;
        self.say_unread_entries();
    }

    /// After the call that opens a pane: what was set for it is not the
    /// next pane's, also where the pane was not opened.
    pub(super) fn not_entering(&mut self) {
        self.begins_closed = None;
        self.begins_isolated = false;
        self.enters_new = false;
    }

    /// Tells the window of entries that do not read, once for each state
    /// of them: what they could concern is closed, and the user has to
    /// know why and where.
    pub(super) fn say_unread_entries(&self) {
        if let Some(files) = self.isolated_panes.unread_to_say() {
            let _ = self.events.try_send(Event::IsolatedEntriesUnread { files });
        }
    }

    /// Answers `Request::FromIsolatedPane`: whether the process `pid` of
    /// this machine descends from the first process of a pane that is
    /// isolated right now (`crate::peer_lineage`, finding T10 of the threat
    /// model). Where that cannot be told, the answer is that it does: a
    /// process the system did not name (`pid` 0), a line of parents that
    /// does not read, an isolated pane whose first process tmux did not
    /// name. The window is told of every program that is turned away. Away
    /// from the core: `/proc` and tmux are asked.
    pub(super) fn from_isolated_pane(&self, pid: u32, reply: oneshot::Sender<Response>) {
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
        if roots.is_empty() {
            let _ = reply.send(Response::FromIsolatedPane {
                isolated: false,
                placed: false,
            });
            return;
        }
        let host = Arc::clone(&self.host);
        let events = self.events.clone();
        tokio::spawn(async move {
            let (first_processes, all_known) = first_processes(&*host, roots).await;
            let lineage = match pid {
                0 => None,
                pid => tokio::task::spawn_blocking(move || peer_lineage::lineage(pid))
                    .await
                    .ok()
                    .flatten(),
            };
            let inside = lineage
                .as_ref()
                .map(|lineage| peer_lineage::comes_from(lineage, &first_processes));
            let isolated = !(all_known && inside == Some(false));
            let placed = inside == Some(true);
            if isolated {
                let _ = events.try_send(Event::ClientTurnedAway { placed });
            }
            let _ = reply.send(Response::FromIsolatedPane { isolated, placed });
        });
    }
}

/// The first processes of these panes, and whether every one of them is
/// known. A pane held in a session is asked of tmux: only a list tmux gave
/// that does not name the session says that the session is over; a tmux
/// that did not answer, answered with an error, or gave a list Mimir did
/// not read whole, leaves the pane unknown (findings IK-5 and IK3-8).
async fn first_processes(host: &dyn Host, roots: Vec<Root>) -> (Vec<u32>, bool) {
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
    if sessions.is_empty() {
        return (processes, all_known);
    }
    // Only a list read whole says of a session that it is over.
    let Some(Listed::Whole(listed)) = list(host).await else {
        return (processes, false);
    };
    for session in sessions {
        match named(&listed, &session) {
            // The session is over: nothing runs in it.
            None => {}
            Some(found) => match found.first {
                Some(process) => processes.push(process),
                None => all_known = false,
            },
        }
    }
    (processes, all_known)
}

#[cfg(test)]
#[path = "closed_tests.rs"]
mod tests;
