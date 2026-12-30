//! A yes of the user's to the bar, on the thread that waits for the log
//! (`mimir_ui::access::GateWork`): the moment of the yes is that of the
//! click and not of the thread's turn, whatever the window goes through, and
//! the window hears of a yes that came to nothing (`docs/SPEC.md`, "Was du
//! nach dem Ja wegnimmst, gilt"; findings M2 and M4 and gap 2 of the review
//! of 26 December 2026).

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mimir_core::access::{
    AccessSettings, AnswerWay, Gate, PaneSite, Ticket, UserChange, Void, VoidReason, Widening,
    WIDENING_REST_MS,
};
use mimir_core::audit::{AuditLog, YES_VOID};
use mimir_core::seal::{MemorySeals, Seals};
use mimir_core::store::Store;
use mimir_proto::control::{Level, Levels};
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
    log: Arc<AuditLog>,
    /// The yeses that came to nothing, as the window was told.
    void: Arc<Mutex<Vec<Void>>>,
}

fn setup(directory: &Path) -> Setup {
    let log = Arc::new(AuditLog::open(&directory.join("log")).unwrap());
    let (asks, _window) = tokio::sync::mpsc::channel(1);
    let executor = Arc::new(WindowExecutor::new(asks, Duration::from_millis(50)));
    let now = Arc::new(AtomicU64::new(1_766_160_000_000));
    let clock = now.clone();
    let gate = Gate::with_clock(executor, log.clone(), move || clock.load(Ordering::SeqCst));
    gate.set_settings_unticketed(READ_ONLY);
    let work = GateWork::start().expect("a thread");
    let void = Arc::new(Mutex::new(Vec::new()));
    let told = void.clone();
    work.tell_void(move |why| told.lock().unwrap().push(why));
    Setup {
        gate: Arc::new(gate),
        work,
        now,
        tickets: AtomicU64::new(0),
        log,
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

    /// Why each of them did, in their order.
    fn void(&self) -> Vec<VoidReason> {
        let void = self.void.lock().unwrap();
        void.iter().map(|void| void.reason).collect()
    }

    /// The same as the log has it.
    fn void_in_log(&self) -> Vec<VoidReason> {
        let recent = self.log.recent(100).unwrap();
        assert_eq!(recent.damaged, 0);
        let lines = recent.entries.iter().filter(|entry| entry.tool == YES_VOID);
        let details = lines.map(|entry| entry.void.as_ref().expect("why"));
        details
            .map(|void| void.reason().expect("a reason"))
            .collect()
    }

    /// The user switches level 3 on.
    fn switches_write_on(&self) {
        let with_write = |now: AccessSettings| AccessSettings {
            levels: Levels {
                write: true,
                ..now.levels
            },
            ..now
        };
        self.work.switch(&self.gate, true, with_write, || {});
        assert!(self.work.done_within(LONG));
    }
}

/// Each way a yes goes to the thread, with and without a later no. Fails if
/// `GateWork::change`, `switch` or `lift` takes `Gate::clicked` inside the
/// job, and if a yes that came to nothing is not told.
#[test]
fn the_moment_of_a_yes_is_the_click_and_a_void_one_is_told() {
    for later_no in [true, false] {
        let expected = if later_no {
            vec![VoidReason::TakenHere]
        } else {
            Vec::new()
        };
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
        assert_eq!(one.void(), expected);
        assert_eq!(one.void_in_log(), expected);

        let directory = tempfile::tempdir().unwrap();
        let one = setup(directory.path());
        let go = one.held();
        one.yes(Widening::LevelOn(Level::Run));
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
        assert_eq!(one.void(), expected);
        assert_eq!(one.void_in_log(), expected);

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
            let _ = answer.send(lifted.map_err(|void| void.reason));
        });
        let nobody = Err(VoidReason::NotConfirmed);
        assert_eq!(told.recv_timeout(LONG), Ok(nobody), "nobody said yes");
        assert!(one.gate.is_isolated(1));
        let go = one.held();
        one.yes(Widening::IsolationLifted { pane: 1 });
        one.work.lift(&one.gate, 1, move |lifted| {
            let _ = tell.send(lifted.map_err(|void| void.reason));
        });
        if later_no {
            one.gate.set_isolated(5, true);
        }
        go.send(()).unwrap();
        let came = if later_no {
            Err(VoidReason::TakenHere)
        } else {
            Ok(())
        };
        assert_eq!(told.recv_timeout(LONG), Ok(came));
        assert_eq!(one.gate.is_isolated(1), later_no);
        assert!(one.void().is_empty(), "its own answer says it");
        assert!(one.work.done_within(LONG));
        let mut logged = vec![VoidReason::NotConfirmed];
        logged.extend(expected);
        assert_eq!(one.void_in_log(), logged);
    }
}

/// The report of the owner of 30 December 2026: "Write" is confirmed, and every
/// time the window says that the yes was overtaken or something held the data.
/// A vault that was not opened since the start is enough. Fails if the window
/// hears anything but that, if the level goes on, or if it does not go on once
/// the vault is open.
#[test]
fn a_level_confirmed_while_the_vault_is_locked_says_to_open_it() {
    let directory = tempfile::tempdir().unwrap();
    let one = setup(directory.path());
    let data = directory.path().join("data");
    let vault = MemorySeals::locked();
    one.gate.use_seals(Seals::new(vault.clone()));
    one.gate
        .use_store(Arc::new(Store::open(&data).unwrap()), data);
    for times in 1..=2 {
        one.yes(Widening::LevelOn(Level::Write));
        one.switches_write_on();
        assert_eq!(one.void(), vec![VoidReason::VaultLocked; times]);
        assert_eq!(one.void_in_log(), one.void());
        assert!(!one.gate.settings().levels.write);
    }
    vault.unlock();
    one.gate.settle_seals();
    one.yes(Widening::LevelOn(Level::Write));
    one.switches_write_on();
    assert_eq!(one.void().len(), 2, "{:?}", one.void());
    assert!(one.gate.settings().levels.write);
}

/// The yes itself is refused, and the change that follows finds no grant. Fails
/// if the user hears "nobody confirmed it" and not the first cause, or hears of
/// the cause of an older question.
#[test]
fn a_refused_yes_is_the_reason_of_the_change_that_follows() {
    let directory = tempfile::tempdir().unwrap();
    let one = setup(directory.path());
    let write = || Widening::LevelOn(Level::Write);

    // Before the rest of the question is over.
    assert!(one.gate.ask_to_widen(Ticket(1), write()));
    one.work.confirm(&one.gate, Ticket(1), AnswerWay::Click);
    one.switches_write_on();
    // One the gate was never asked with, and one that is gone.
    one.work.confirm(&one.gate, Ticket(9), AnswerWay::Click);
    one.switches_write_on();
    one.gate.withdraw_widening(Ticket(1));
    one.work.confirm(&one.gate, Ticket(1), AnswerWay::Click);
    one.switches_write_on();
    // One refused, and then asked anew and never answered.
    assert!(one.gate.ask_to_widen(Ticket(2), write()));
    one.work.confirm(&one.gate, Ticket(2), AnswerWay::Click);
    assert!(one.work.done_within(LONG));
    assert!(one.gate.ask_to_widen(Ticket(3), write()));
    one.switches_write_on();

    let expected = [
        VoidReason::TooEarly,
        VoidReason::QuestionUnknown,
        VoidReason::QuestionGone,
        VoidReason::NotConfirmed,
    ];
    assert_eq!(one.void(), expected);
    assert!(!one.gate.settings().levels.write);
}

/// The file of the log cannot be written: a directory stands in its place.
/// Fails if the window is not told that it is the log, where it is and that it
/// cannot be written, or if the level goes on without its entry.
#[test]
fn a_log_that_cannot_be_written_is_named_with_its_place() {
    let directory = tempfile::tempdir().unwrap();
    let one = setup(directory.path());
    let place = directory.path().join("log");
    let file = place.join("audit.log");
    let _ = std::fs::remove_file(&file);
    std::fs::create_dir(&file).unwrap();
    one.yes(Widening::LevelOn(Level::Write));
    one.switches_write_on();
    assert_eq!(one.void(), [VoidReason::LogUnwritable]);
    let void = one.void.lock().unwrap()[0].clone();
    assert_eq!(void.place.as_deref(), Some(one.log.directory()));
    assert!(!one.gate.settings().levels.write);
}

/// Another program holds the log until the patience is over. Fails if that is
/// said to be a log that cannot be written, or if the level goes on.
#[test]
fn a_log_somebody_holds_is_named_as_held() {
    let directory = tempfile::tempdir().unwrap();
    let one = setup(directory.path());
    let other = std::fs::File::open(directory.path().join("log")).unwrap();
    other.lock().unwrap();
    one.yes(Widening::LevelOn(Level::Write));
    one.switches_write_on();
    other.unlock().unwrap();
    assert_eq!(one.void(), [VoidReason::LogHeld]);
    assert!(!one.gate.settings().levels.write);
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
    let Lifted::NotByTheGate(why) = came else {
        panic!("{came:?}");
    };
    assert_eq!(why.reason, VoidReason::TakenHere);
    assert!(one.gate.is_isolated(1));
}
