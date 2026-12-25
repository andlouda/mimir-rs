//! The rule of `core/closed.rs` with tmux's answers scripted: no tmux is
//! started (finding IK3-5 of the third review: the rule had no test that
//! runs without tmux, and the two that touch it pass silently where tmux
//! is missing).
//!
//! [`Scripted`] is a host whose panes are staged programs that never run,
//! and whose tmux says what the test tells it to: its sessions listed
//! whole, a list that was not read whole, "no", or nothing at all. The
//! core on it is the real one, asked through its requests and watched
//! through its events.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use mimir_proto::{ClosedWhy, ErrorCode, Event, IsolatedHow, PaneId, Request, Response};
use tokio::sync::mpsc;
use tokio::time::timeout;

use super::{shown, Ended, Shown, Witness};
use crate::core::{Core, CoreOptions};
use crate::host::{Answer, Capabilities, Host, HostError, Session, SessionSpec};
use crate::isolated_panes::{IsolatedPanes, Place};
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
    /// It runs and says no (no server).
    Refuses,
    /// It cannot be started, or does not answer.
    Fails,
}

/// A host with a scripted tmux. See the top of this file.
struct Scripted {
    tmux: Mutex<Tmux>,
    /// What keeps the panes it opened open, the newest last.
    panes: Mutex<Vec<(Stages, mpsc::Sender<PtyEvent>)>>,
}

impl Scripted {
    fn new(tmux: Tmux) -> Arc<Self> {
        Arc::new(Self {
            tmux: Mutex::new(tmux),
            panes: Mutex::new(Vec::new()),
        })
    }

    /// From now on tmux answers this.
    fn now(&self, tmux: Tmux) {
        *self.tmux.lock().unwrap_or_else(PoisonError::into_inner) = tmux;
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
                Tmux::Partial | Tmux::Refuses | Tmux::Fails => Vec::new(),
            }
        })
    }

    fn end_session<'a>(&'a self, _name: &'a str) -> Answer<'a, Result<(), HostError>> {
        Box::pin(async { Ok(()) })
    }

    fn sessions_listed(&self) -> Answer<'_, Result<Listed, HostError>> {
        Box::pin(async move {
            match self.says() {
                Tmux::Lists(sessions) => Ok(Listed::Whole(sessions)),
                Tmux::Partial => Ok(Listed::Partial),
                Tmux::Refuses => Ok(Listed::Refused),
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
        first: Some(40),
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

/// Fails if anything but a list read whole counts as "tmux itself listed
/// its sessions": in `closed::shown`, take `Listed::Refused`,
/// `Listed::Partial` or no answer for a list without the session.
#[tokio::test]
async fn only_a_list_read_whole_says_that_a_session_is_not_there() {
    let undated = ListedSession {
        created: None,
        ..session("pane-1", 100, 0)
    };
    let cases = [
        (Tmux::Lists(Vec::new()), Shown::NoSuch),
        (Tmux::Lists(vec![session("pane-2", 100, 1)]), Shown::NoSuch),
        (Tmux::Lists(vec![session("pane-1", 100, 0)]), Shown::Same),
        // Made at another time than the entry says: nobody can judge.
        (
            Tmux::Lists(vec![session("pane-1", 101, 0)]),
            Shown::Unjudged,
        ),
        // tmux did not say when it was made: taken for the same.
        (Tmux::Lists(vec![undated]), Shown::Same),
        (Tmux::Partial, Shown::Unjudged),
        (Tmux::Refuses, Shown::Unjudged),
        (Tmux::Fails, Shown::Unjudged),
    ];
    for (tmux, wanted) in cases {
        let host = Scripted::new(tmux.clone());
        assert_eq!(shown(&*host, "pane-1", Some(100)).await, wanted, "{tmux:?}");
    }
}

/// A record of its own in which a pane ran isolated in `pane-1` and went
/// while the isolation stood.
fn marked() -> IsolatedPanes {
    let panes = IsolatedPanes::of(Place::NoPlace);
    let session = Some("pane-1".to_owned());
    let noted = panes.note(1, session, None, Some(IsolatedHow::User), 1_000);
    assert_eq!(noted.len(), 1);
    assert_eq!(panes.gone(1, 2_000).len(), 1);
    assert!(panes.begins_isolated(None, "pane-1"));
    panes
}

/// Finding IK3-3 and the rule of retiring. Fails if a mark retires where
/// nothing says that its session is over (in `Ended::is_over`: a list that
/// was not read whole, no answer, or tmux's "no" without tmux's own word
/// before it, taken for "over"), and fails if the last session of a
/// server keeps its marks although the pane's own client heard tmux end
/// it (`Listed::Refused` not taken behind `Witness::Heard`).
#[tokio::test]
async fn the_marks_of_a_session_retire_on_tmuxs_own_word_and_never_on_a_question_that_failed() {
    let without = Tmux::Lists(vec![session("pane-2", 100, 1)]);
    let still = Tmux::Lists(vec![session("pane-1", 100, 0)]);
    let cases = [
        (without.clone(), Witness::Heard, true),
        (without, Witness::Asked, true),
        // The server ended with its last session.
        (Tmux::Refuses, Witness::Heard, true),
        // The same answer with nothing before it says nothing.
        (Tmux::Refuses, Witness::Asked, false),
        // The session is still listed: the client ended for another
        // reason.
        (still, Witness::Heard, false),
        (Tmux::Partial, Witness::Heard, false),
        (Tmux::Fails, Witness::Heard, false),
        (Tmux::Fails, Witness::Asked, false),
    ];
    for (tmux, witness, retires) in cases {
        let panes = marked();
        let host = Scripted::new(tmux.clone());
        let asked = Arc::clone(&host) as Arc<dyn Host>;
        Ended::new(panes.clone(), asked, None, "pane-1".to_owned())
            .over(witness)
            .await;
        assert_eq!(
            panes.begins_closed(None, "pane-1").is_none(),
            retires,
            "{tmux:?} behind {witness:?}"
        );
    }
}

/// Fails if a pane that enters a session whose isolation stood begins
/// open or not isolated on any answer of tmux but "my sessions are these,
/// and none has this name": in `State::enters_here`, let `Shown::Unjudged`
/// count as `Shown::NoSuch`, or in `closed::shown`, see the test above.
/// Fails as well if the name alone no longer closes (take
/// `self.begins_closed = ..` out of `enters_here`).
#[tokio::test]
async fn a_session_left_isolated_is_entered_closed_and_isolated_unless_tmux_lists_none_of_its_name()
{
    let (core, host, mut events) = left_isolated().await;
    let unjudged = Began {
        isolated: true,
        closed: Some(ClosedWhy::SessionUnjudged),
    };
    let cases = [
        (
            Tmux::Lists(vec![session("pane-1", 100, 0)]),
            Began {
                isolated: true,
                closed: Some(ClosedWhy::Entered),
            },
        ),
        (Tmux::Lists(vec![session("pane-1", 101, 0)]), unjudged),
        (Tmux::Partial, unjudged),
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
        (
            Tmux::Lists(vec![session("pane-1", 100, 0)]),
            Began {
                isolated: true,
                closed: Some(ClosedWhy::Entered),
            },
        ),
    ];
    for (tmux, wanted) in cases {
        host.now(tmux.clone());
        let (pane, began) = enters(&core, &host, &mut events, "pane-1").await;
        assert_eq!(began, wanted, "{tmux:?}");
        closes(&core, &host, pane).await;
    }
}

/// Fails if the marks of a session Mimir ended by its name retire on
/// anything but tmux's own list, read whole, without it: in
/// `closed::retire_if_gone`, take out the question. `EndSession` answers "done" in every
/// case, as before.
#[tokio::test]
async fn the_marks_of_a_session_mimir_ended_retire_only_when_tmux_lists_its_sessions_without_it() {
    let (core, host, mut events) = left_isolated().await;
    let end = Request::EndSession {
        session: "pane-1".to_owned(),
    };
    let stays = [
        Tmux::Fails,
        Tmux::Refuses,
        Tmux::Partial,
        Tmux::Lists(vec![session("pane-1", 100, 0)]),
    ];
    for tmux in stays {
        host.now(tmux.clone());
        assert_eq!(core.request(end.clone()).await, Response::Done, "{tmux:?}");
        host.now(Tmux::Lists(vec![session("pane-1", 100, 0)]));
        let (pane, began) = enters(&core, &host, &mut events, "pane-1").await;
        assert!(
            began.isolated && began.closed.is_some(),
            "the mark went on {tmux:?}: {began:?}"
        );
        closes(&core, &host, pane).await;
    }
    // tmux lists its sessions, and none has the name: the marks retire,
    // and a new session of the name is nobody's past.
    host.now(Tmux::Lists(vec![session("pane-2", 100, 1)]));
    assert_eq!(core.request(end).await, Response::Done);
    host.now(Tmux::Lists(vec![
        session("pane-1", 200, 2),
        session("pane-2", 100, 1),
    ]));
    let (_pane, began) = enters(&core, &host, &mut events, "pane-1").await;
    assert_eq!(
        began,
        Began {
            isolated: false,
            closed: None
        }
    );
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
}
