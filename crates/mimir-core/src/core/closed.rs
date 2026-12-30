//! How a pane begins that enters a session, what the core writes down of
//! the panes that run isolated (`crate::isolated_panes`; `docs/SPEC.md`,
//! "Isolation: was über ein Terminal hinaus gilt", finding I1 and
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
//! - Whether a pane that enters a marked name begins **isolated** as well
//!   is asked of tmux, and only one answer makes it "no": tmux itself
//!   listed its sessions and none has that name. Then the pane begins
//!   closed and not isolated, and the marks stay. Everything else leaves
//!   the pane closed and isolated: no answer, a tmux that could not be
//!   started or said no, a session of that name that is another one than
//!   the entry says. Nothing tmux shows lets a mark go.
//! - **The mark is the session's, not its name's** (finding IK3-1 of the
//!   third review: `tmux rename-session` moved a live session out from
//!   under its mark). An entry says when tmux made its session and under
//!   which id (`pane_records::Made`). Where a session of the profile is
//!   marked with that, tmux is asked before a pane enters **any** session
//!   of the profile, and a session tmux lists under the name to be
//!   entered that could be a marked one of another name **is** that one:
//!   closed, and isolated where that isolation stood ([`Seen`],
//!   [`judged`]).
//! - Marks retire in one way: Mimir itself ended the session, tmux itself
//!   said that it did (the pane's own client heard it, or `kill-session`
//!   ended with status 0), and tmux then shows no session that could be
//!   the marked one, under any name ([`Ended`]).

use std::sync::Arc;
use std::time::Duration;

use mimir_proto::{Event, IsolatedHow, PaneId, RecordIncomplete, Response};
use tokio::sync::oneshot;

use super::entered::{self, Arrived, Came};
use super::{Envelope, State};
use crate::host::Host;
use crate::isolated_panes::pane_records::{held_as, Made};
use crate::isolated_panes::{IsolatedPanes, Marked};
use crate::sessions_listed::{Listed, ListedSession};

/// A pane of this machine that is to be opened in a session, once tmux was
/// asked what it shows under that name.
pub(super) struct MarkedOpen {
    command: Option<Vec<String>>,
    directory: Option<String>,
    session: String,
    columns: u16,
    rows: u16,
    /// What tmux shows of the session.
    seen: Seen,
    reply: oneshot::Sender<Response>,
}

/// How a pane of this machine that is being started will begin
/// ([`State::enters_here`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Entering {
    pub(super) closed: Option<mimir_proto::ClosedWhy>,
    pub(super) isolated: bool,
    /// tmux itself said that its session is not there yet.
    pub(super) new: bool,
    /// When the pane was asked for, in seconds since 1970 by the clock of
    /// this machine.
    pub(super) asked_s: u64,
    /// This run itself noted last how it stands with the session the pane
    /// has entered ([`IsolatedPanes::spoke_of`]): known once it has.
    pub(super) spoken: bool,
}

impl Entering {
    /// Its session appeared while the start waited, or nobody can say which
    /// one it is: isolated, like one that cannot be judged.
    pub(super) fn appeared(&mut self) {
        self.new = false;
        self.isolated = true;
        self.closed = Some(mimir_proto::ClosedWhy::SessionUnjudged);
    }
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
    /// What the pane's own client of tmux entered, where that is known.
    made: Option<Made>,
}

impl Noted {
    /// Asks tmux when the session of the pane was made and under which id
    /// it keeps it, if nobody has said yet, and writes that into the entry:
    /// by it the session is told from every other, whatever it is called
    /// later. `false` where it could not be written. After
    /// [`Noted::write`]: that a pane is isolated is on the disk before
    /// tmux is asked anything.
    pub(super) async fn session_written(self) -> bool {
        let (true, Some(session)) = (self.panes.asks_made(self.pane.0), &self.session) else {
            return true;
        };
        // By its name only where the pane's own client has not said it: the
        // name can be another session's by now.
        let made = match self.made {
            Some(made) => Some(made),
            None => made_now(&*self.host, session).await,
        };
        let Some(made) = made else {
            return true;
        };
        let ids = self.panes.set_made(self.pane.0, made);
        let panes = self.panes;
        tokio::task::spawn_blocking(move || panes.write(&ids))
            .await
            .unwrap_or(false)
    }

    /// Writes the entries as they are now. `false` where one could not be
    /// written although the place of the entries can be used. Blocking.
    pub(super) fn write(&self) -> bool {
        self.panes.write(&self.ids)
    }

    /// Both, one after the other, away from the core.
    pub(super) async fn written(self) -> bool {
        let written = tokio::task::spawn_blocking(move || (self.write(), self)).await;
        match written {
            Ok((true, noted)) => noted.session_written().await,
            _ => false,
        }
    }
}

/// What tells a listed session from every other, if tmux said when it
/// was made.
pub(super) fn made_of(listed: &ListedSession) -> Option<Made> {
    Some(Made {
        at: listed.created?,
        id: listed.id,
    })
}

/// What tells the session of this name from every other, as tmux says it
/// now; `None` where it did not say, for whatever reason.
async fn made_now(host: &dyn Host, session: &str) -> Option<Made> {
    match list(host).await? {
        Listed::Whole(sessions) => made_of(named(&sessions, session)?),
        Listed::Partial
        | Listed::NoServer
        | Listed::NoSocket
        | Listed::Refused
        | Listed::NotInstalled => None,
    }
}

/// What tmux shows under the name of a session that is to be entered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shown {
    /// The session of the marks of this name, as far as anybody can say;
    /// or the name has no mark.
    Same,
    /// tmux itself listed its sessions, and none has this name: a pane
    /// that is opened in it gets a new one.
    NoSuch,
    /// Nobody can judge: tmux did not answer, could not be started, said
    /// no for whatever reason, gave a list Mimir did not read whole, or
    /// shows under this name another session than every entry of the name
    /// says. Never a reason to open anything, and never one to let a mark
    /// go: what an entry says of its session is a plain file's word
    /// (finding IK2-1 of the second review).
    Unjudged,
}

/// What tmux shows of a session a pane is about to enter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Seen {
    /// What it shows under the name.
    pub(super) shown: Shown,
    /// `Some` where the session under this name is, or cannot be told
    /// from, one a pane ran isolated in under **another** name: whether
    /// the isolation of that one stood. The pane then begins closed, and
    /// isolated if it did.
    pub(super) other: Option<bool>,
}

impl Seen {
    /// Nobody was asked: nothing is marked that a question could change.
    pub(super) fn unasked() -> Self {
        Self {
            shown: Shown::Same,
            other: None,
        }
    }
}

/// Asks tmux for its sessions (`Host::sessions_listed`). `None` where
/// nothing came of asking: a tmux that could not be started, one that did
/// not answer in time, a host that is not connected. The one door to
/// tmux's list for everything in this file, so that what counts as "tmux
/// itself listed its sessions" is decided once: only [`Listed::Whole`] is
/// a list that can say "there is no such session". "No server running"
/// ([`Listed::NoServer`]), "error connecting" ([`Listed::NoSocket`],
/// [`Listed::Refused`]), a list Mimir did not read to its end
/// ([`Listed::Partial`]) and no answer are none (findings IK2-5 and IK3-8).
pub(super) async fn list(host: &dyn Host) -> Option<Listed> {
    host.sessions_listed().await.ok()
}

/// The session of this name in a list.
fn named<'a>(sessions: &'a [ListedSession], session: &str) -> Option<&'a ListedSession> {
    sessions.iter().find(|one| one.name == session)
}

/// What a list tmux gave, read whole, says of the session `session`, with
/// the marks of its profile.
///
/// Under the name: no such session; the session of the marks of that
/// name; or another one than every one of them says (then nobody can
/// judge). An entry that does not say when its session was made, and a
/// session tmux gave no time for, are taken for the same.
///
/// Under another name: a mark whose session could be the one listed here
/// (`Made::could_be`) makes this session that one, **unless tmux lists
/// the marked one under its own name as well**: then that is the marked
/// one, and this is another session made in the same second.
pub(super) fn judged(marks: &[Marked], sessions: &[ListedSession], session: &str) -> Seen {
    let Some(found) = named(sessions, session) else {
        return Seen {
            shown: Shown::NoSuch,
            other: None,
        };
    };
    let held = held_as(session);
    let now = made_of(found);
    let own: Vec<&Marked> = marks.iter().filter(|mark| mark.held_in == held).collect();
    let another = |mark: &&Marked| match (mark.made, now) {
        (Some(marked), Some(now)) => !marked.could_be(now),
        _ => false,
    };
    let shown = if !own.is_empty() && own.iter().all(another) {
        Shown::Unjudged
    } else {
        Shown::Same
    };
    // Whether tmux lists the session of a mark under the mark's own name.
    let is_itself = |mark: &Marked, marked: Made| {
        sessions.iter().any(|one| {
            held_as(&one.name) == mark.held_in
                && made_of(one).is_some_and(|its| marked.could_be(its))
        })
    };
    let others: Vec<&Marked> = marks
        .iter()
        .filter(|mark| mark.held_in != held)
        .filter(|mark| match (mark.made, now) {
            // Nothing tells the session of this mark from another.
            (None, _) => false,
            // tmux gave no time for the session under this name: it
            // could be any marked one tmux does not list as itself.
            (Some(marked), None) => !is_itself(mark, marked),
            (Some(marked), Some(now)) => marked.could_be(now) && !is_itself(mark, marked),
        })
        .collect();
    Seen {
        shown,
        other: (!others.is_empty()).then(|| others.iter().any(|mark| mark.stood)),
    }
}

/// Where there is no list to judge by: whether a session of the profile is
/// marked under another name with what tells it from every other. The
/// session to be entered cannot be told from it then, and counts as it:
/// `Some`, with whether any such isolation stood.
fn unjudged(marks: &[Marked], session: &str) -> Option<bool> {
    let held = held_as(session);
    let others: Vec<&Marked> = marks
        .iter()
        .filter(|mark| mark.held_in != held && mark.made.is_some())
        .collect();
    (!others.is_empty()).then(|| others.iter().any(|mark| mark.stood))
}

/// What an answer of tmux, or none, says of the session `session`, with
/// the marks of its profile.
///
/// - A list read whole: [`judged`].
/// - tmux said that no server runs, or that its socket is not there
///   ([`Listed::NoServer`], [`Listed::NoSocket`]): the marks of the name
///   count as "cannot be judged", as ever (finding IK2-5); a name without a
///   mark is entered as it is. No session can be entered through a socket
///   nobody listens at, and a new pane after a restart of the machine must
///   not begin isolated because of another name's mark.
/// - tmux said no for another reason, a list that was not read whole, or no
///   answer: nobody can judge either question, and both close
///   ([`unjudged`]).
pub(super) fn seen_in(marks: &[Marked], listed: Option<&Listed>, session: &str) -> Seen {
    match listed {
        Some(Listed::Whole(sessions)) => judged(marks, sessions, session),
        Some(Listed::NoServer | Listed::NoSocket) => Seen {
            shown: Shown::Unjudged,
            other: None,
        },
        Some(Listed::Partial | Listed::Refused | Listed::NotInstalled) | None => Seen {
            shown: Shown::Unjudged,
            other: unjudged(marks, session),
        },
    }
}

/// Asks tmux what it shows of a session of this machine a pane is about
/// to enter ([`seen_in`]).
pub(super) async fn seen(host: &dyn Host, panes: &IsolatedPanes, session: &str) -> Seen {
    let listed = list(host).await;
    seen_in(&panes.marked(None), listed.as_ref(), session)
}

/// For a pane that takes up a session on a host: whether that session is,
/// or cannot be told from, one a pane ran isolated in under **another**
/// name (`Some`, with whether that isolation stood). The marks of its own
/// name are not asked here: they close at `PtyEvent::Kept`, whatever the
/// host says.
///
/// `asked` is what came of asking tmux on the host, `None` where there
/// was no connection to ask over (the first pane of a host logs in
/// itself). Then a session Mimir itself made under this name and still
/// remembers (`remembered`) is entered by its name; one that is only
/// named cannot be told from a marked one. The limit this leaves is in
/// the specification.
pub(super) fn entered_on_host(
    panes: &IsolatedPanes,
    profile: &str,
    session: &str,
    remembered: bool,
    asked: Option<Option<Listed>>,
) -> Option<bool> {
    let marks = panes.marked(Some(profile));
    match asked {
        None if remembered => None,
        None => unjudged(&marks, session),
        Some(listed) => seen_in(&marks, listed.as_ref(), session).other,
    }
}

/// How often tmux is asked again while its list still names a session
/// Mimir has just ended, and how long Mimir waits in between: the end of a
/// session and the list are two questions, and tmux may answer the second
/// before it is done with the first (finding IK3-5: one look, and a mark
/// that stayed for good where the look came a moment early).
const ASKED_AGAIN: u32 = 3;
const AGAIN_AFTER: Duration = Duration::from_millis(400);

/// A session Mimir ended, as tmux itself said: the pane's own client wrote
/// tmux the line that ends its session, by tmux's id of it, and tmux then
/// ended the client (`Tmux::kill_witness`), or `kill-session` for its name
/// ended with status 0 (`Host::end_session_heard`). Without that word
/// nothing is made of one of these: a kill that failed retires nothing
/// (finding IK3-1).
pub(super) struct Ended {
    panes: IsolatedPanes,
    host: Arc<dyn Host>,
    profile: Option<String>,
    session: String,
    /// When the end was asked, by the clock of the entries: what a pane
    /// notes of the name after this moment is none of the session that
    /// ends (finding IK3-6).
    asked_ms: u64,
}

impl Ended {
    /// To be made when the end is asked, before it is carried out.
    pub(super) fn new(
        panes: IsolatedPanes,
        host: Arc<dyn Host>,
        profile: Option<String>,
        session: String,
    ) -> Self {
        let asked_ms = panes.tick();
        Self {
            panes,
            host,
            profile,
            session,
            asked_ms,
        }
    }

    /// What tells each session tmux still shows from every other, once
    /// tmux's list says that the name is free; `None` where it does not
    /// say so.
    ///
    /// - A list read whole that does not name the session: the sessions
    ///   of that list. One of them without a time cannot be told from any
    ///   marked session, so nothing is said then.
    /// - A list read whole that still names it is asked again for a
    ///   moment: the end and the list are two questions.
    /// - tmux says that no server runs: the server ends with its last
    ///   session, and nothing is left (finding IK3-3).
    /// - tmux says no for another reason: the server may be on its way out,
    ///   so it is asked again as well; by itself that says nothing (findings
    ///   IK2-5 and N3).
    /// - A list that was not read whole, and no answer, say nothing.
    async fn left(&self) -> Option<Vec<Made>> {
        for attempt in 0..=ASKED_AGAIN {
            match list(&*self.host).await {
                Some(Listed::Whole(sessions)) => {
                    if named(&sessions, &self.session).is_none() {
                        return sessions.iter().map(made_of).collect();
                    }
                }
                Some(Listed::NoServer) => return Some(Vec::new()),
                Some(Listed::NoSocket | Listed::Refused) => {}
                Some(Listed::Partial | Listed::NotInstalled) | None => return None,
            }
            if attempt < ASKED_AGAIN {
                tokio::time::sleep(AGAIN_AFTER).await;
            }
        }
        None
    }

    /// Lets the marks of the name go, all but those whose session tmux
    /// still shows under another name (`IsolatedPanes::retire`). Away
    /// from the core.
    pub(super) async fn over(self) {
        let Some(alive) = self.left().await else {
            return;
        };
        let Ended {
            panes,
            profile,
            session,
            asked_ms,
            ..
        } = self;
        let _ = tokio::task::spawn_blocking(move || {
            let times = (asked_ms, crate::record_clock::now_ms());
            let ids = panes.retire(profile.as_deref(), &session, times, &alive);
            panes.write(&ids)
        })
        .await;
    }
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
    fn host_of_pane(&self, pane: PaneId) -> Arc<dyn Host> {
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
        let host = self.host_of_pane(pane);
        if isolated.is_some() && !self.panes.contains_key(&pane) {
            return Noted {
                panes,
                pane,
                ids: Vec::new(),
                host,
                session: None,
                made: None,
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
            made: self.pane_made.get(&pane).copied(),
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
        let (panes, host) = (self.isolated_panes.clone(), self.host_of_pane(pane));
        Some(Ended::new(panes, host, profile, session))
    }

    /// The core stops: every isolation that stands ends as one whose pane
    /// went, so that no entry is left without an end by a quit in order, and
    /// the record hears that this run is over. Blocking: for the end of the
    /// core.
    pub(super) fn isolations_end_with_the_core(panes: &IsolatedPanes) {
        let now_ms = crate::record_clock::now_ms();
        for pane in panes.isolated_now() {
            let _ = panes.gone(pane, now_ms);
        }
        panes.ends();
    }

    /// Whether tmux is asked about a session of this machine before a pane
    /// is opened in it: its isolation stood (does the pane begin isolated
    /// as well?), a session of this machine is marked with what tells it
    /// from every other (is the session under this name that one,
    /// renamed?), or the place of the entries cannot be used in this run
    /// (is the pane new in this run, or did it come back?).
    pub(super) fn asks_tmux_first(&self, session: Option<&str>) -> bool {
        session.is_some_and(|name| {
            self.isolated_panes.place_unusable() || self.isolated_panes.asks_first(None, name)
        })
    }

    /// Opens a pane in a session of this machine tmux has to be asked
    /// about first ([`State::asks_tmux_first`]), away from the core.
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
        let panes = self.isolated_panes.clone();
        tokio::spawn(async move {
            let seen = seen(&*host, &panes, &session).await;
            // A core that has stopped answers nothing: the reply goes with
            // the message, and the client hears that.
            if let Some(back) = back.upgrade() {
                let marked = MarkedOpen {
                    command,
                    directory,
                    session,
                    columns,
                    rows,
                    seen,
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
            seen,
            reply,
        } = marked;
        self.enters_here(&session, seen);
        let session = Some(session);
        self.open_pane(
            command, directory, session, columns, rows, false, None, reply,
        );
    }

    /// The pane that is opened next enters this session of this machine:
    /// it begins closed to clients by the marks of the name, whatever tmux
    /// shows, and isolated if the isolation stood and tmux did not itself
    /// say that there is no such session. Where the session tmux shows
    /// under the name is, or cannot be told from, one marked under another
    /// name, it begins closed as that one, and isolated if that isolation
    /// stood. What tmux shows never lets a mark go and never opens
    /// anything; where it cannot be judged, the pane says so.
    pub(super) fn enters_here(&mut self, session: &str, seen: Seen) {
        self.begins_closed = self.isolated_panes.begins_closed(None, session);
        // Where the entries cannot be read, every session that may have
        // been there before counts as one that was left isolated.
        if seen.shown != Shown::NoSuch && self.isolated_panes.begins_isolated(None, session) {
            self.begins_isolated = true;
        }
        // Only a mark of the name becomes "its session cannot be judged":
        // where the entries themselves cannot be read, the pane names
        // them, not tmux, as the reason (finding IK3-10).
        if seen.shown == Shown::Unjudged
            && self.begins_closed == Some(mimir_proto::ClosedWhy::Entered)
        {
            self.begins_closed = Some(mimir_proto::ClosedWhy::SessionUnjudged);
        }
        if let Some(stood) = seen.other {
            self.begins_closed = Some(mimir_proto::ClosedWhy::SessionUnjudged);
            self.begins_isolated |= stood;
        }
        self.enters_new = seen.shown == Shown::NoSuch;
        self.say_unread_entries();
    }

    /// What [`State::enters_here`] has set, for a pane whose program is
    /// started away from the core (`core/start.rs`).
    pub(super) fn taken_entering(&mut self) -> Entering {
        let entering = Entering {
            closed: self.begins_closed,
            isolated: self.begins_isolated,
            new: self.enters_new,
            asked_s: crate::hook_server::now_ms() / 1000,
            spoken: false,
        };
        self.not_entering();
        entering
    }

    /// The program of the pane has started: it begins as was said when it
    /// was asked for. What the marks of its session say by now is asked once
    /// more, from memory, and can only close and isolate more: a session may
    /// have been isolated while the start was on its way.
    ///
    /// Then which session the pane is really in is looked at (`arrived`,
    /// [`judged`](super::entered::judged)).
    pub(super) fn enters_after_start(
        &mut self,
        session: Option<&str>,
        mut entering: Entering,
        arrived: Option<Arrived>,
    ) {
        if let Some(session) = session {
            let now = self.isolated_panes.begins_closed(None, session);
            let marked_since = entering.closed.is_none() && now.is_some();
            entering.closed = entering.closed.or(now);
            // Where tmux said that the session is new, only a mark that came
            // since says otherwise.
            if !entering.new || marked_since {
                entering.isolated |= self.isolated_panes.begins_isolated(None, session);
                entering.new = false;
            }
        }
        if let Some(arrived) = arrived {
            let marks = self.isolated_panes.marked(None);
            let keeps = self.isolated_panes.keeps();
            entering.spoken = session
                .is_some_and(|name| self.isolated_panes.spoke_of(name, arrived.came.made()));
            entering = entered::judged(entering, arrived, &marks, &self.made_here, keeps);
            if let Came::Made(Some(made)) = arrived.came {
                self.made_here.push(made);
            }
        }
        self.begins_closed = entering.closed;
        self.begins_isolated = entering.isolated;
        self.begins_unproven = session.is_some_and(|name| {
            let made = arrived.and_then(|arrived| arrived.came.made());
            !self.isolated_panes.says_it_stood(None, name, made)
        });
        self.enters_new = entering.new;
        self.say_unproven();
    }

    /// Tells the window once in a run that sessions of before begin closed
    /// because the record does not say that no pane ran isolated in them, or,
    /// beside a vault, isolated as well because it carries no seal. Each such
    /// pane alone would be one word too many: after a restart it can be all
    /// of them.
    pub(super) fn say_unproven(&mut self) {
        let is_before = self.begins_closed == Some(mimir_proto::ClosedWhy::BeforeTheRecord);
        let why = if self.begins_isolated && !self.isolated_panes.was_vouched() {
            RecordIncomplete::Unsealed
        } else if self.begins_isolated && self.isolated_panes.lost_a_run() {
            if self.isolated_panes.lost_now() || !is_before {
                // Said by the start, with why; or its isolation stood.
                return;
            }
            RecordIncomplete::LostEarlier
        } else if is_before {
            RecordIncomplete::BeforeTheRecord
        } else {
            return;
        };
        if !self.said_unproven {
            let told = Event::IsolatedRecordIncomplete { why };
            self.said_unproven = self.events.try_send(told).is_ok();
        }
    }

    /// For a pane that takes up a session on a host: closed, unless this run
    /// made that session. The host's clock is not this machine's, so nothing
    /// compares the session with the time since which the record is whole.
    /// Whether it begins isolated as well was said with the request
    /// ([`IsolatedPanes::begins_isolated_on_host`]).
    pub(super) fn unproven_on_host(&self, session: &str) -> Option<mimir_proto::ClosedWhy> {
        let panes = &self.isolated_panes;
        let proven = !panes.keeps() || panes.is_made_on_host(session);
        (!proven).then_some(mimir_proto::ClosedWhy::BeforeTheRecord)
    }

    /// After the call that opens a pane: what was set for it is not the
    /// next pane's, also where the pane was not opened.
    pub(super) fn not_entering(&mut self) {
        self.begins_closed = None;
        self.begins_isolated = false;
        self.begins_unproven = false;
        self.enters_new = false;
    }

    /// Tells the window of entries that do not read, once for each state
    /// of them: what they could concern is closed, and the user has to
    /// know why and where.
    pub(super) fn say_unread_entries(&self) {
        if let Some(files) = self.isolated_panes.unread_to_say() {
            // Said once the window took it: with its queue full now, the
            // next pane that is opened says it.
            let told = Event::IsolatedEntriesUnread { files };
            if self.events.try_send(told).is_ok() {
                self.isolated_panes.said_unread(files);
            }
        }
        // The record was not as Mimir left it, or an earlier run ended
        // without a word: said once.
        if let Some(why) = self.isolated_panes.why_begun_anew() {
            let told = Event::IsolatedRecordIncomplete { why };
            if self.events.try_send(told).is_ok() {
                self.isolated_panes.said_begun_anew();
            }
        }
    }
}

#[cfg(test)]
#[path = "closed_tests.rs"]
mod tests;
