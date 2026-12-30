//! A yes of the user's to the bar, on the thread that waits for the log
//! (`mimir_ui::access::GateWork`): the moment of the yes is that of the
//! click and not of the thread's turn, whatever the window goes through, and
//! the window hears of a yes that came to nothing (`docs/SPEC.md`, "Was du
//! nach dem Ja wegnimmst, gilt"; findings M2 and M4 and gap 2 of the review
//! of 26 December 2026).

use std::path::Path;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use std::time::Duration;

use mimir_core::access::{
    AccessSettings, AnswerWay, Gate, PaneSite, Ticket, UserChange, Widening, WIDENING_REST_MS,
};
use mimir_core::audit::AuditLog;
use mimir_proto::control::Levels;
use mimir_ui::access::{GateWork, WindowExecutor};

const LONG: Duration = Duration::from_secs(20);
const READ_ONLY: AccessSettings = AccessSettings {
    enabled: true,
    levels: Levels {
        read: true,
        navigate: false,
        write: false,
        run: false,
    },
};

struct Setup {
    gate: Arc<Gate>,
    work: GateWork,
    now: Arc<AtomicU64>,
    tickets: AtomicU64,
    /// How many yeses came to nothing.
    void: Arc<AtomicUsize>,
}

fn setup(directory: &Path) -> Setup {
    let log = Arc::new(AuditLog::open(&directory.join("log")).unwrap());
    let (asks, _window) = tokio::sync::mpsc::channel(1);
    let executor = Arc::new(WindowExecutor::new(asks, Duration::from_millis(50)));
    let now = Arc::new(AtomicU64::new(1_766_160_000_000));
    let clock = now.clone();
    let gate = Gate::with_clock(executor, log, move || clock.load(Ordering::SeqCst));
    gate.set_settings_unticketed(READ_ONLY);
    let work = GateWork::start().expect("a thread");
    let void = Arc::new(AtomicUsize::new(0));
    let counted = void.clone();
    work.tell_void(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
    });
    Setup {
        gate: Arc::new(gate),
        work,
        now,
        tickets: AtomicU64::new(0),
        void,
    }
}

impl Setup {
    /// The user says yes to the bar, after its rest.
    fn yes(&self, what: Widening) {
        let ticket = Ticket(self.tickets.fetch_add(1, Ordering::SeqCst) + 1);
        assert!(self.gate.ask_to_widen(ticket, what));
        self.now.fetch_add(WIDENING_REST_MS, Ordering::SeqCst);
        self.work.confirm(&self.gate, ticket, AnswerWay::Click);
    }

    /// The thread waits, as for a log another Mimir holds.
    fn held(&self) -> Sender<()> {
        let (go, wait) = channel::<()>();
        self.work.push(move || {
            let _ = wait.recv();
        });
        go
    }

    fn void(&self) -> usize {
        self.void.load(Ordering::SeqCst)
    }
}

/// Each way a yes goes to the thread, with and without a later no. Fails if
/// `GateWork::change`, `switch` or `lift` takes `Gate::clicked` inside the
/// job, and if a yes that came to nothing is not told.
#[test]
fn the_moment_of_a_yes_is_the_click_and_a_void_one_is_told() {
    for later_no in [true, false] {
        let directory = tempfile::tempdir().unwrap();
        let one = setup(directory.path());
        let go = one.held();
        one.yes(Widening::SimpleCommandsUnasked { pane: 1 });
        let simple = UserChange::SimpleCommands {
            pane: 1,
            site: PaneSite::Local,
            on: true,
        };
        one.work.change(&one.gate, simple, || {});
        if later_no {
            one.gate.drop_pane_permissions(9);
        }
        go.send(()).unwrap();
        assert!(one.work.done_within(LONG));
        assert_eq!(one.gate.simple_commands_unasked(1), !later_no);
        assert_eq!(one.void(), usize::from(later_no));

        let directory = tempfile::tempdir().unwrap();
        let one = setup(directory.path());
        let go = one.held();
        one.yes(Widening::LevelOn(mimir_proto::control::Level::Run));
        let with_run = |now: AccessSettings| AccessSettings {
            levels: Levels {
                run: true,
                ..now.levels
            },
            ..now
        };
        one.work.switch(&one.gate, true, with_run, || {});
        if later_no {
            one.gate.taken_away();
        }
        go.send(()).unwrap();
        assert!(one.work.done_within(LONG));
        assert_eq!(one.gate.settings().levels.run, !later_no);
        assert_eq!(one.void(), usize::from(later_no));

        // An isolation says it itself, for its pane. One the window made
        // before it knew whose pane it is needs the ticket as well once the
        // user is asked (finding L1).
        let directory = tempfile::tempdir().unwrap();
        let one = setup(directory.path());
        one.gate.isolation_is_the_windows_own(1, true);
        one.gate.set_isolated(1, true);
        let (tell, told) = channel();
        let answer = tell.clone();
        one.work.lift(&one.gate, 1, move |lifted| {
            let _ = answer.send(lifted);
        });
        assert_eq!(told.recv_timeout(LONG), Ok(false), "nobody said yes");
        assert!(one.gate.is_isolated(1));
        let go = one.held();
        one.yes(Widening::IsolationLifted { pane: 1 });
        one.work.lift(&one.gate, 1, move |lifted| {
            let _ = tell.send(lifted);
        });
        if later_no {
            one.gate.set_isolated(5, true);
        }
        go.send(()).unwrap();
        assert_eq!(told.recv_timeout(LONG), Ok(!later_no));
        assert_eq!(one.gate.is_isolated(1), later_no);
        assert_eq!(one.void(), 0);
    }
}

/// Finding M4 of the review of 29 December 2026: something keeps every yes from
/// being written. Fails if the window goes on saying "confirm it once more"
/// (`mimir_ui::gate_changes::why_void`), or does not say where it is.
#[test]
fn what_keeps_every_yes_from_being_written_is_named() {
    use mimir_core::access::{HeldUp, HeldUpBy};
    use mimir_ui::gate_changes::why_void;
    let once_more = why_void(None);
    let mut said = Vec::new();
    for by in [
        HeldUpBy::DataLock,
        HeldUpBy::MarksUnwritable,
        HeldUpBy::MarksChange,
    ] {
        let held_up = |again| HeldUp {
            by,
            place: "/data/of/mimir".into(),
            again,
        };
        assert_eq!(why_void(Some(&held_up(false))), once_more);
        let plain = why_void(Some(&held_up(true)));
        assert!(plain.contains("/data/of/mimir"), "{plain}");
        said.push(plain);
    }
    said.push(once_more);
    said.sort();
    said.dedup();
    assert_eq!(said.len(), 4, "{said:?}");
}

/// The order of a lifting (`mimir_ui::gate_changes::lift`): the user's yes,
/// the mark of the core, the gate. Fails if the gate is asked before the core
/// has answered, or although the core could not write; if a gate that does
/// not let the pane go is taken for one that did; or if the moment of the yes
/// is taken only once the core has answered.
#[tokio::test]
async fn an_isolation_is_lifted_by_the_core_first_and_then_by_the_gate() {
    use mimir_proto::{ErrorCode, PaneId, Response};
    use mimir_ui::gate_changes::{lift_in_order, Lifted};

    let pane = PaneId(1);
    let isolated = |directory: &Path| {
        let one = setup(directory);
        one.gate.set_isolated(1, true);
        one.yes(Widening::IsolationLifted { pane: 1 });
        let at_gate = Some((Arc::clone(&one.gate), one.gate.clicked()));
        (one, at_gate)
    };

    // The core takes its time: the pane is isolated at the gate until then.
    let directory = tempfile::tempdir().unwrap();
    let (one, at_gate) = isolated(directory.path());
    let (says, core) = tokio::sync::oneshot::channel();
    let gate = Arc::clone(&one.gate);
    let answer = async move {
        assert!(one.work.done_within(LONG));
        assert!(gate.is_isolated(1), "open before the mark was written");
        says.send(Response::Done).unwrap();
        one
    };
    let work = GateWork::start().expect("a thread");
    let lifting = lift_in_order(&work, at_gate, pane, async { core.await.unwrap() });
    let (one, came) = tokio::join!(answer, lifting);
    assert_eq!(came, Lifted::Yes);
    assert!(!one.gate.is_isolated(1));

    // The core cannot write: the gate is not asked.
    let directory = tempfile::tempdir().unwrap();
    let (one, at_gate) = isolated(directory.path());
    let refused = Response::Error {
        code: ErrorCode::Unavailable,
        message: "the disk is full".to_owned(),
    };
    let came = lift_in_order(&one.work, at_gate, pane, async { refused }).await;
    assert!(matches!(came, Lifted::NotWritten { .. }), "{came:?}");
    assert!(one.work.done_within(LONG));
    assert!(one.gate.is_isolated(1));

    // The user takes something away while the core writes: the later word.
    let directory = tempfile::tempdir().unwrap();
    let (one, at_gate) = isolated(directory.path());
    let gate = Arc::clone(&one.gate);
    let meanwhile = async move {
        gate.set_isolated(5, true);
        Response::Done
    };
    let came = lift_in_order(&one.work, at_gate, pane, meanwhile).await;
    assert_eq!(came, Lifted::NotByTheGate);
    assert!(one.gate.is_isolated(1));
}
