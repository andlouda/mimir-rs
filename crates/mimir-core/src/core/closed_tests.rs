//! The rule of `core/closed.rs` with tmux's answers scripted: no tmux is
//! started (finding IK3-5 of the third review: the rule had no test that
//! runs without tmux, and the two that touch it pass silently where tmux
//! is missing).
//!
//! [`Scripted`] is a host whose panes are staged programs that never run,
//! and whose tmux says what the test tells it to: its sessions listed
//! whole (a session under another name with what tells it from every
//! other included), a list that was not read whole, "no", or nothing at
//! all; and whether `kill-session` ended with status 0. The core on it is
//! the real one, asked through its requests and watched through its
//! events.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use mimir_proto::{ClosedWhy, ErrorCode, Event, IsolatedHow, PaneId, Request, Response};
use tokio::sync::mpsc;
use tokio::time::timeout;

use super::{seen_in, Ended, Seen, Shown};
use crate::core::{Core, CoreOptions};
use crate::host::{Answer, Capabilities, Host, HostError, Session, SessionSpec};
use crate::isolated_panes::pane_records::Made;
use crate::isolated_panes::{IsolatedPanes, Marked, Place};
use crate::pane::{Backend, Staged, Stages};
use crate::pty::{Kept, PtyEvent};
use crate::sessions_listed::{Listed, ListedSession};

const PATIENCE: Duration = Duration::from_secs(20);

/// What tmux answers when it is asked for its sessions.
#[derive(Debug, Clone)]
enum Tmux {
    /// It lists them, and Mimir reads the whole list.
    Lists(Vec<ListedSession>),
    /// It lists them, and Mimir does not read the whole list.
    Partial,
    /// It runs and says that no server runs.
    NoServer,
    /// It runs and says that its socket is not there.
    NoSocket,
    /// It runs and says no for another reason.
    Refuses,
    /// There is no such program.
    Missing,
    /// It cannot be started, or does not answer.
    Fails,
    /// It was started and says nothing as long as anybody waits.
    Waits,
}

/// A host with a scripted tmux. See the top of this file.
struct Scripted {
    tmux: Mutex<Tmux>,
    /// Whether `kill-session` for a name ends with status 0.
    kills: Mutex<bool>,
    /// What keeps the panes it opened open, the newest last.
    panes: Mutex<Vec<(Stages, mpsc::Sender<PtyEvent>)>>,
    /// One more than there are questions for the sessions under way.
    asked: Arc<()>,
}

impl Scripted {
    fn new(tmux: Tmux) -> Arc<Self> {
        Arc::new(Self {
            tmux: Mutex::new(tmux),
            kills: Mutex::new(true),
            panes: Mutex::new(Vec::new()),
            asked: Arc::default(),
        })
    }

    /// Waits until this many questions for the sessions are under way.
    async fn is_asked(&self, times: usize) {
        let becomes = async {
            while Arc::strong_count(&self.asked) != times + 1 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        timeout(PATIENCE, becomes).await.expect("in time");
    }

    /// From now on tmux answers this.
    fn now(&self, tmux: Tmux) {
        *self.tmux.lock().unwrap_or_else(PoisonError::into_inner) = tmux;
    }

    /// From now on `kill-session` ends with status 0, or does not.
    fn kills(&self, heard: bool) {
        *self.kills.lock().unwrap_or_else(PoisonError::into_inner) = heard;
    }

    fn says(&self) -> Tmux {
        self.tmux
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The programs of all panes end: a pane that is closed then answers.
    fn lets_go(&self) {
        self.panes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// The pane opened last hears that it is in its session.
    async fn says_kept(&self, session: &str) {
        let to_pane = {
            let panes = self.panes.lock().unwrap_or_else(PoisonError::into_inner);
            panes.last().expect("a pane was opened").1.clone()
        };
        let kept = PtyEvent::Kept(Some(Kept {
            session: session.to_owned(),
            resumed: true,
        }));
        assert!(to_pane.send(kept).await.is_ok(), "the pane takes the word");
    }
}

impl Host for Scripted {
    fn name(&self) -> String {
        "scripted".to_owned()
    }

    fn capabilities(&self) -> Answer<'_, Capabilities> {
        Box::pin(async { Capabilities::default() })
    }

    fn open(&self, spec: SessionSpec) -> Result<Session, HostError> {
        let (staged, stages) = Staged::new(spec.size);
        let (to_pane, events) = mpsc::channel(4);
        self.panes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((stages, to_pane));
        Ok(Session::new(Backend::Staged(staged), events))
    }

    fn sessions(&self) -> Answer<'_, Vec<String>> {
        Box::pin(async move {
            match self.says() {
                Tmux::Lists(sessions) => sessions.into_iter().map(|one| one.name).collect(),
                Tmux::Partial
                | Tmux::NoServer
                | Tmux::NoSocket
                | Tmux::Refuses
                | Tmux::Missing
                | Tmux::Fails
                | Tmux::Waits => Vec::new(),
            }
        })
    }

    fn end_session<'a>(&'a self, _name: &'a str) -> Answer<'a, Result<(), HostError>> {
        Box::pin(async { Ok(()) })
    }

    fn end_session_heard<'a>(&'a self, _name: &'a str) -> Answer<'a, Result<bool, HostError>> {
        Box::pin(async move { Ok(*self.kills.lock().unwrap_or_else(PoisonError::into_inner)) })
    }

    fn sessions_listed(&self) -> Answer<'_, Result<Listed, HostError>> {
        Box::pin(async move {
            let _asked = Arc::clone(&self.asked);
            match self.says() {
                Tmux::Waits => std::future::pending().await,
                Tmux::Lists(sessions) => Ok(Listed::Whole(sessions)),
                Tmux::Partial => Ok(Listed::Partial),
                Tmux::NoServer => Ok(Listed::NoServer),
                Tmux::NoSocket => Ok(Listed::NoSocket),
                Tmux::Refuses => Ok(Listed::Refused),
                Tmux::Missing => Ok(Listed::NotInstalled),
                Tmux::Fails => Err(HostError::Spawn("scripted: no answer".to_owned())),
            }
        })
    }
}

/// A session as tmux lists it.
fn session(name: &str, created: u64, id: u64) -> ListedSession {
    ListedSession {
        name: name.to_owned(),
        created: Some(created),
        id: Some(id),
        processes: Some(vec![40]),
    }
}

/// The events up to the first one `last` takes, in their order.
async fn until(events: &mut mpsc::Receiver<Event>, last: impl Fn(&Event) -> bool) -> Vec<Event> {
    let mut seen = Vec::new();
    let reading = async {
        loop {
            let event = events.recv().await.expect("the core tells");
            let done = last(&event);
            seen.push(event);
            if done {
                break;
            }
        }
    };
    timeout(PATIENCE, reading).await.expect("told in time");
    seen
}

/// How a pane began, as the window hears it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Began {
    /// The core said that it was isolated, in front of its own first word.
    isolated: bool,
    /// What it showed up to entering its session was closed to clients,
    /// and why.
    closed: Option<ClosedWhy>,
}

/// Opens a pane in a session of this machine and lets it hear that it is
/// in its session.
async fn enters(
    core: &Core,
    host: &Scripted,
    events: &mut mpsc::Receiver<Event>,
    name: &str,
) -> (PaneId, Began) {
    let request = Request::OpenPane {
        command: None,
        directory: None,
        session: Some(name.to_owned()),
        columns: 80,
        rows: 24,
    };
    let opened = timeout(PATIENCE, core.request(request)).await;
    let pane = match opened {
        Ok(Response::PaneOpened { pane }) => pane,
        other => panic!("no pane: {other:?}"),
    };
    let first = until(
        events,
        |event| matches!(event, Event::PaneOpened { pane: of, .. } if *of == pane),
    )
    .await;
    let isolated = first.contains(&Event::PaneWasIsolated { pane });
    host.says_kept(name).await;
    let then = until(
        events,
        |event| matches!(event, Event::PaneKept { pane: of, .. } if *of == pane),
    )
    .await;
    let closed = then.iter().find_map(|event| match event {
        Event::PaneClosedToClients { pane: of, why } if *of == pane => Some(*why),
        _ => None,
    });
    (pane, Began { isolated, closed })
}

/// Closes a pane while tmux answers nothing: whatever its session was, no
/// mark retires by it.
async fn closes(core: &Core, host: &Scripted, pane: PaneId) {
    host.now(Tmux::Fails);
    host.lets_go();
    let closed = timeout(PATIENCE, core.request(Request::ClosePane { pane })).await;
    assert_eq!(closed.expect("closes in time"), Response::Done);
}

async fn isolation(core: &Core, pane: PaneId, isolated: bool) -> Response {
    let request = Request::SealRecord {
        pane,
        isolated,
        how: IsolatedHow::User,
    };
    timeout(PATIENCE, core.request(request))
        .await
        .expect("answered in time")
}

/// A core on a scripted host in which a pane ran isolated in `pane-1`
/// (made at 100, tmux's id 0) and went while the isolation stood.
async fn left_isolated() -> (Core, Arc<Scripted>, mpsc::Receiver<Event>) {
    let host = Scripted::new(Tmux::Lists(vec![session("pane-1", 100, 0)]));
    let (core, mut events) =
        Core::start_on(CoreOptions::default(), Arc::clone(&host) as Arc<dyn Host>);
    let (pane, began) = enters(&core, &host, &mut events, "pane-1").await;
    assert_eq!(
        began,
        Began {
            isolated: false,
            closed: None
        },
        "nothing is marked yet"
    );
    assert_eq!(isolation(&core, pane, true).await, Response::Done);
    closes(&core, &host, pane).await;
    (core, host, events)
}

/// A mark of the session `name`, made at `at` under tmux's id `id`.
fn mark(name: &str, made: Option<(u64, Option<u64>)>, stood: bool) -> Marked {
    Marked {
        held_in: name.to_owned(),
        made: made.map(|(at, id)| Made { at, id }),
        stood,
    }
}

const SAME: Seen = Seen {
    shown: Shown::Same,
    other: None,
};
const NO_SUCH: Seen = Seen {
    shown: Shown::NoSuch,
    other: None,
};
const UNJUDGED: Seen = Seen {
    shown: Shown::Unjudged,
    other: None,
};

/// Fails if anything but a list read whole counts as "tmux itself listed
/// its sessions" (in `closed::seen_in`, take `Listed::Refused`,
/// `Listed::Partial` or no answer for a list without the session), or if
/// a session of the name that is another one than the entry says counts
/// as the same.
#[test]
fn only_a_list_read_whole_says_that_a_session_of_a_name_is_not_there() {
    let marks = [mark("pane-1", Some((100, Some(0))), true)];
    let whole = |sessions: Vec<ListedSession>| Listed::Whole(sessions);
    let undated = ListedSession {
        created: None,
        ..session("pane-1", 100, 0)
    };
    let cases = [
        (Some(whole(Vec::new())), NO_SUCH),
        (Some(whole(vec![session("pane-2", 100, 1)])), NO_SUCH),
        (Some(whole(vec![session("pane-1", 100, 0)])), SAME),
        // Made at another time than the entry says, or under another id:
        // nobody can judge.
        (Some(whole(vec![session("pane-1", 101, 0)])), UNJUDGED),
        (Some(whole(vec![session("pane-1", 100, 5)])), UNJUDGED),
        // tmux did not say when it was made: taken for the same.
        (Some(whole(vec![undated])), SAME),
        (Some(Listed::Partial), UNJUDGED),
        (Some(Listed::NoServer), UNJUDGED),
        (Some(Listed::NoSocket), UNJUDGED),
        (Some(Listed::Refused), UNJUDGED),
        (None, UNJUDGED),
    ];
    for (listed, wanted) in cases {
        assert_eq!(
            seen_in(&marks, listed.as_ref(), "pane-1"),
            wanted,
            "{listed:?}"
        );
    }
}

/// Finding IK3-1, on entering: the mark belonged to the name. Fails if a
/// session tmux lists under another name with what tells the marked one
/// from every other is not taken for the marked one (in `closed::judged`,
/// leave `others` empty), if a session that merely was made in the same
/// second is (tmux's ids not compared, or the marked one listed under its
/// own name not looked at), or if a question that failed lets a session
/// of the profile in as if nothing were marked (`closed::unjudged`).
#[test]
fn a_session_listed_under_another_name_with_what_tells_the_marked_one_is_the_marked_one() {
    let stood = [mark("pane-1", Some((100, Some(0))), true)];
    let lifted = [mark("pane-1", Some((100, Some(0))), false)];
    let whole = |sessions: Vec<ListedSession>| Some(Listed::Whole(sessions));
    let as_marked = |stood: bool| Seen {
        shown: Shown::Same,
        other: Some(stood),
    };
    let without_id = ListedSession {
        id: None,
        ..session("pane-2", 100, 9)
    };
    let undated = ListedSession {
        created: None,
        ..session("pane-2", 100, 9)
    };

    // Renamed: the session of the mark, under the name to be entered.
    let renamed = whole(vec![session("pane-41", 100, 0)]);
    assert_eq!(
        seen_in(&stood, renamed.as_ref(), "pane-41"),
        as_marked(true)
    );
    assert_eq!(
        seen_in(&lifted, renamed.as_ref(), "pane-41"),
        as_marked(false)
    );
    // Made in the same second, and tmux's ids differ: another session.
    let beside = whole(vec![session("pane-1", 100, 0), session("pane-2", 100, 1)]);
    assert_eq!(seen_in(&stood, beside.as_ref(), "pane-2"), SAME);
    let alone = whole(vec![session("pane-2", 100, 1)]);
    assert_eq!(seen_in(&stood, alone.as_ref(), "pane-2"), SAME);
    // Made in the same second and no id to compare: another session only
    // while tmux lists the marked one under its own name as well.
    let beside = whole(vec![session("pane-1", 100, 0), without_id.clone()]);
    assert_eq!(seen_in(&stood, beside.as_ref(), "pane-2"), SAME);
    let alone = whole(vec![without_id]);
    assert_eq!(seen_in(&stood, alone.as_ref(), "pane-2"), as_marked(true));
    // No time at all for the session to be entered: it could be the
    // marked one, unless that is listed as itself.
    let alone = whole(vec![undated.clone()]);
    assert_eq!(seen_in(&stood, alone.as_ref(), "pane-2"), as_marked(true));
    let beside = whole(vec![session("pane-1", 100, 0), undated]);
    assert_eq!(seen_in(&stood, beside.as_ref(), "pane-2"), SAME);
    // Made at another time: another session.
    let later = whole(vec![session("pane-3", 300, 4)]);
    assert_eq!(seen_in(&stood, later.as_ref(), "pane-3"), SAME);

    // No list to judge by: the session cannot be told from the marked
    // one, and a "no" of tmux for a reason nobody knows is as good as no
    // answer (finding N3). "No server" and "no socket" are no list either,
    // but through a server that is not there no session is entered.
    let unjudged = Seen {
        shown: Shown::Unjudged,
        other: Some(true),
    };
    assert_eq!(seen_in(&stood, Some(&Listed::Partial), "pane-5"), unjudged);
    assert_eq!(seen_in(&stood, None, "pane-5"), unjudged);
    let missing = Some(&Listed::NotInstalled);
    assert_eq!(seen_in(&stood, missing, "pane-5"), unjudged);
    assert_eq!(seen_in(&stood, Some(&Listed::Refused), "pane-5"), unjudged);
    for absent in [Listed::NoServer, Listed::NoSocket] {
        assert_eq!(seen_in(&stood, Some(&absent), "pane-5"), UNJUDGED);
    }
    // A mark that does not say when its session was made tells nothing
    // apart: the stated limit.
    let undated_mark = [mark("pane-1", None, true)];
    assert_eq!(seen_in(&undated_mark, renamed.as_ref(), "pane-41"), SAME);
    assert_eq!(seen_in(&undated_mark, None, "pane-5"), UNJUDGED);
}

/// A record of its own in which a pane ran isolated in `pane-1` (made at
/// 100, tmux's id 0) and went while the isolation stood.
fn marked() -> IsolatedPanes {
    let panes = IsolatedPanes::of(Place::NoPlace);
    let session = Some("pane-1".to_owned());
    let noted = panes.note(1, session, None, Some(IsolatedHow::User), 1_000);
    assert_eq!(noted.len(), 1);
    let made = Made {
        at: 100,
        id: Some(0),
    };
    assert_eq!(panes.set_made(1, made).len(), 1);
    assert_eq!(panes.gone(1, 2_000).len(), 1);
    assert!(panes.begins_isolated(None, "pane-1"));
    panes
}

/// The rule of retiring, behind tmux's own word that it ended the session
/// (findings IK3-1 and IK3-3). Fails if a mark retires where tmux's list
/// does not say that the name is free (in `Ended::left`: a list that was
/// not read whole or no answer taken for one), if a session tmux still
/// shows under another name loses its mark (the sessions of the list not
/// handed to `retire`), or if the last session of a server keeps its
/// marks (`Listed::NoServer` not taken). And fails if any other "no" of
/// tmux lets a mark go (finding N3 of the review of 27 December 2026).
#[tokio::test]
async fn behind_tmuxs_own_word_the_marks_retire_unless_tmux_still_shows_the_session() {
    let undated = ListedSession {
        created: None,
        ..session("pane-2", 100, 1)
    };
    let cases = [
        // Another session made in the same second.
        (Tmux::Lists(vec![session("pane-2", 100, 1)]), true),
        (Tmux::Lists(Vec::new()), true),
        // The server ended with its last session.
        (Tmux::NoServer, true),
        (Tmux::NoSocket, false),
        (Tmux::Refuses, false),
        // The name is still listed: the client ended for another reason.
        (Tmux::Lists(vec![session("pane-1", 100, 0)]), false),
        // The session lives on under another name.
        (Tmux::Lists(vec![session("pane-41", 100, 0)]), false),
        // A session nobody can tell from it.
        (Tmux::Lists(vec![undated]), false),
        (Tmux::Partial, false),
        (Tmux::Fails, false),
    ];
    for (tmux, retires) in cases {
        let panes = marked();
        let host = Scripted::new(tmux.clone());
        let asked = Arc::clone(&host) as Arc<dyn Host>;
        Ended::new(panes.clone(), asked, None, "pane-1".to_owned())
            .over()
            .await;
        assert_eq!(
            panes.begins_closed(None, "pane-1").is_none(),
            retires,
            "{tmux:?}"
        );
    }
}

/// Fails if a pane that enters a session whose isolation stood begins
/// open or not isolated on any answer of tmux but "my sessions are these,
/// and none has this name": in `State::enters_here`, let `Shown::Unjudged`
/// count as `Shown::NoSuch`. Fails as well if the name alone no longer
/// closes (take `self.begins_closed = ..` out of `enters_here`).
#[tokio::test]
async fn a_session_left_isolated_is_entered_closed_and_isolated_unless_tmux_lists_none_of_its_name()
{
    let (core, host, mut events) = left_isolated().await;
    let unjudged = Began {
        isolated: true,
        closed: Some(ClosedWhy::SessionUnjudged),
    };
    let entered = Began {
        isolated: true,
        closed: Some(ClosedWhy::Entered),
    };
    let cases = [
        (Tmux::Lists(vec![session("pane-1", 100, 0)]), entered),
        (Tmux::Lists(vec![session("pane-1", 101, 0)]), unjudged),
        (Tmux::Lists(vec![session("pane-1", 100, 5)]), unjudged),
        (Tmux::Partial, unjudged),
        (Tmux::NoServer, unjudged),
        (Tmux::NoSocket, unjudged),
        (Tmux::Refuses, unjudged),
        (Tmux::Fails, unjudged),
        // The one answer that changes anything: a new session gets the
        // name. Closed by the name all the same, and not isolated.
        (
            Tmux::Lists(vec![session("pane-2", 100, 1)]),
            Began {
                isolated: false,
                closed: Some(ClosedWhy::Entered),
            },
        ),
        // And the mark is still there afterwards.
        (Tmux::Lists(vec![session("pane-1", 100, 0)]), entered),
    ];
    for (tmux, wanted) in cases {
        host.now(tmux.clone());
        let (pane, began) = enters(&core, &host, &mut events, "pane-1").await;
        assert_eq!(began, wanted, "{tmux:?}");
        closes(&core, &host, pane).await;
    }
}

/// Scenario A of finding IK3-1: `pane-1` runs isolated, a program renames
/// its session (`tmux rename-session`), the pane goes, and the session is
/// entered under its new name. It was entered open and not isolated, with
/// tmux's whole history. Fails if the core asks tmux only about names
/// that are marked (`IsolatedPanes::asks_first` looking at the name
/// alone), or if `State::enters_here` does not take `Seen::other`.
#[tokio::test]
async fn a_session_renamed_under_its_mark_is_entered_closed_and_isolated_under_any_name() {
    let (core, host, mut events) = left_isolated().await;
    let nothing = Began {
        isolated: false,
        closed: None,
    };
    let as_marked = Began {
        isolated: true,
        closed: Some(ClosedWhy::SessionUnjudged),
    };
    let cases = [
        // The session of the mark under another name.
        (
            Tmux::Lists(vec![session("pane-41", 100, 0)]),
            "pane-41",
            as_marked,
        ),
        // Another session made in the same second: tmux's ids differ.
        (
            Tmux::Lists(vec![session("pane-1", 100, 0), session("pane-2", 100, 1)]),
            "pane-2",
            nothing,
        ),
        // A session of another time.
        (
            Tmux::Lists(vec![session("pane-3", 300, 4)]),
            "pane-3",
            nothing,
        ),
        // A new session where tmux has no server: nothing to be entered.
        (Tmux::NoServer, "pane-5", nothing),
        (Tmux::NoSocket, "pane-5", nothing),
        // No list to tell it from the marked one by.
        (Tmux::Refuses, "pane-5", as_marked),
        (Tmux::Partial, "pane-5", as_marked),
        (Tmux::Fails, "pane-5", as_marked),
    ];
    for (tmux, name, wanted) in cases {
        host.now(tmux.clone());
        let (pane, began) = enters(&core, &host, &mut events, name).await;
        assert_eq!(began, wanted, "{name} with {tmux:?}");
        closes(&core, &host, pane).await;
    }
}

/// The marks of a session Mimir ended by its name (`EndSession`), and
/// scenario B of finding IK3-1: after a rename the kill of the old name
/// fails, was answered `Ok`, tmux's list did not name the old name, and
/// the mark of a session that lives on retired. Fails if a kill that did
/// not end with status 0 retires anything (`end_session` instead of
/// `end_session_heard` in the arm of `Request::EndSession`, or its answer
/// not looked at), or see the test of `Ended` above. `EndSession` answers
/// "done" in every case, as before.
#[tokio::test]
async fn ending_a_name_retires_its_marks_only_on_status_0_and_never_those_of_a_renamed_session() {
    let end = Request::EndSession {
        session: "pane-1".to_owned(),
    };
    let without = Tmux::Lists(vec![session("pane-2", 100, 1)]);
    let renamed = Tmux::Lists(vec![session("pane-41", 100, 0)]);
    // What tmux says after the end, whether the kill ended with status 0,
    // and the name under which the marked session is entered afterwards.
    let stays = [
        // The kill found no session of that name (it was renamed).
        (renamed.clone(), false, "pane-41"),
        (without.clone(), false, "pane-1"),
        // The kill ended some session of that name, and the marked one
        // lives on under another name.
        (renamed, true, "pane-41"),
        (Tmux::Lists(vec![session("pane-1", 100, 0)]), true, "pane-1"),
        (Tmux::Partial, true, "pane-1"),
        (Tmux::Fails, true, "pane-1"),
        (Tmux::Refuses, true, "pane-1"),
    ];
    let (core, host, mut events) = left_isolated().await;
    for (tmux, heard, name) in stays {
        host.now(tmux.clone());
        host.kills(heard);
        assert_eq!(core.request(end.clone()).await, Response::Done, "{tmux:?}");
        host.now(Tmux::Lists(vec![session(name, 100, 0)]));
        let (pane, began) = enters(&core, &host, &mut events, name).await;
        assert!(
            began.isolated && began.closed.is_some(),
            "the mark went on {tmux:?} with status 0: {heard}; {began:?}"
        );
        closes(&core, &host, pane).await;
    }
    // tmux ended the session, and shows none that could be it: the marks
    // retire, and a new session of the name is nobody's past.
    for tmux in [without, Tmux::NoServer] {
        let (core, host, mut events) = left_isolated().await;
        host.now(tmux.clone());
        assert_eq!(core.request(end.clone()).await, Response::Done);
        host.now(Tmux::Lists(vec![
            session("pane-1", 200, 2),
            session("pane-2", 100, 1),
        ]));
        let (_pane, began) = enters(&core, &host, &mut events, "pane-1").await;
        let new = Began {
            isolated: false,
            closed: None,
        };
        assert_eq!(began, new, "{tmux:?}");
    }
}

/// Finding IK3-9 of the third review: the core answered whoever asked
/// whether a process runs in an isolated pane; only the test socket turned
/// the question away. Fails if the arm of `Request::FromIsolatedPane` does
/// not look at who asks.
#[tokio::test]
async fn whether_a_process_runs_in_an_isolated_pane_is_told_to_no_client() {
    let host = Scripted::new(Tmux::Refuses);
    let (core, _events) = Core::start_on(CoreOptions::default(), host as Arc<dyn Host>);
    let asked = Request::FromIsolatedPane { pid: 1 };
    match core.send_for_client(asked.clone()).await {
        Response::Error { code, .. } => assert_eq!(code, ErrorCode::Invalid),
        other => panic!("told to a client: {other:?}"),
    }
    // Mimir's own look at who connects is answered: nothing is isolated.
    let nothing = Response::FromIsolatedPane {
        isolated: false,
        placed: false,
    };
    assert_eq!(core.request(asked).await, nothing);
}

/// Finding N3 of the review of 27 December 2026: a session was left isolated
/// and has no pane, and its agent connects. Every "no" of tmux counted as
/// "no server runs", so a server of another version, or one whose socket was
/// removed, let the agent in. Fails if `peer_inside::first_processes` takes
/// anything but tmux's own word for that, or a list read whole, as evidence
/// that the session is over.
#[tokio::test]
async fn only_tmuxs_own_word_that_no_server_runs_ends_the_look_at_a_session_left_isolated() {
    let (core, host, _events) = left_isolated().await;
    let cases = [
        (Tmux::NoServer, false),
        (Tmux::Lists(Vec::new()), false),
        (Tmux::NoSocket, true),
        (Tmux::Refuses, true),
        (Tmux::Partial, true),
        (Tmux::Fails, true),
        // An entry names a session: a program that went is no evidence.
        (Tmux::Missing, true),
    ];
    for (tmux, isolated) in cases {
        host.now(tmux.clone());
        // This process is in no pane: it is turned away only where nobody
        // can say so.
        let pid = std::process::id();
        let said = core.request(Request::FromIsolatedPane { pid }).await;
        let wanted = Response::FromIsolatedPane {
            isolated,
            placed: false,
        };
        assert_eq!(said, wanted, "{tmux:?}");
    }
}

/// Finding N8 of the second review of that day: whoever asks can go before
/// tmux has answered (too many were asked about at once), and its question
/// ran on for its five seconds: the bound on the looks would have been none
/// on the programs they start. Fails if the look goes on without anybody who
/// waits for it (`State::is_process_of_isolated_pane` without the look at
/// `reply.closed()`), or if tmux is asked about a process nobody named.
#[tokio::test]
async fn a_look_ends_with_whoever_asked_and_one_at_nobody_asks_no_tmux() {
    let (core, host, _events) = left_isolated().await;
    host.now(Tmux::Waits);
    let pid = std::process::id();
    let asking = {
        let core = core.clone();
        tokio::spawn(async move { core.request(Request::FromIsolatedPane { pid }).await })
    };
    host.is_asked(1).await;
    asking.abort();
    host.is_asked(0).await;

    let nobody = core.request(Request::FromIsolatedPane { pid: 0 });
    let said = timeout(PATIENCE, nobody).await.expect("answered at once");
    let wanted = Response::FromIsolatedPane {
        isolated: true,
        placed: false,
    };
    assert_eq!(said, wanted);
}

/// Fails if the core lifts the isolation of a pane that came back from
/// before in a run whose data directory cannot be used: in the arm of
/// `Request::SealRecord`, take out the question `may_lift`. A pane that is
/// new in such a run (tmux itself listed no session of its name) can be
/// freed.
#[tokio::test]
async fn in_a_run_without_a_usable_place_the_core_lifts_only_for_a_pane_that_is_new() {
    // A file where the data directory should be: no store opens there.
    let place = tempfile::tempdir().expect("a temporary directory");
    let no_directory = place.path().join("data");
    std::fs::write(&no_directory, b"").expect("a file");
    let host = Scripted::new(Tmux::Lists(vec![session("pane-1", 100, 0)]));
    let options = CoreOptions {
        data: Some(no_directory),
        ..CoreOptions::default()
    };
    let (core, mut events) = Core::start_on(options, Arc::clone(&host) as Arc<dyn Host>);

    // The session is there: the pane came back from before.
    let (back, began) = enters(&core, &host, &mut events, "pane-1").await;
    assert_eq!(began.closed, Some(ClosedWhy::Unjudged));
    match isolation(&core, back, false).await {
        Response::Error { code, .. } => assert_eq!(code, ErrorCode::Unavailable),
        other => panic!("lifted for a pane of before: {other:?}"),
    }

    // tmux lists its sessions without this name: the pane is new.
    host.now(Tmux::Lists(vec![session("pane-1", 100, 0)]));
    let (new, _) = enters(&core, &host, &mut events, "pane-2").await;
    assert_eq!(isolation(&core, new, false).await, Response::Done);

    // tmux does not answer: the reason the pane names stays the data
    // directory, not its session (finding IK3-10; fails if `enters_here`
    // puts "its session cannot be judged" over every reason).
    host.now(Tmux::Fails);
    let (_, began) = enters(&core, &host, &mut events, "pane-3").await;
    assert_eq!(began.closed, Some(ClosedWhy::Unjudged));
}
