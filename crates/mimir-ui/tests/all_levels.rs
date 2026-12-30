//! All levels on with one yes, and all off with one click (`docs/SPEC.md`,
//! "Alle Stufen mit einem Ja"), as the program does it: the gate is asked
//! with one ticket for the list, the yes goes to the thread that waits for
//! the log (`mimir_ui::access::GateWork`), and the levels follow there in
//! one change.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mimir_core::access::{
    AccessSettings, AnswerWay, Gate, Ticket, Void, Widening, WIDENING_REST_MS,
};
use mimir_core::audit::AuditLog;
use mimir_proto::control::{Level, Levels};
use mimir_ui::access::{with_level, GateWork, WindowExecutor};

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
/// What the page names in that state: every level that is off.
const OFF: [Level; 3] = [Level::Navigate, Level::Write, Level::Run];

struct Setup {
    gate: Arc<Gate>,
    work: GateWork,
    now: Arc<AtomicU64>,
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
        log,
        void,
    }
}

impl Setup {
    /// The window asks for these levels with one ticket, and the user says
    /// yes after the rest: as `main` does it for the bar.
    fn yes_to(&self, ticket: u64, levels: &[Level]) {
        let list = levels.iter().copied().map(Widening::LevelOn).collect();
        assert!(self.gate.ask_to_widen_all(Ticket(ticket), list));
        self.now.fetch_add(WIDENING_REST_MS, Ordering::SeqCst);
        self.work.confirm(&self.gate, Ticket(ticket), AnswerWay::Click);
    }

    /// The change that follows the yes, as `main` hands it over for
    /// `AiPageEvent::LevelsOn`.
    fn switch_on(&self, levels: &[Level]) {
        let levels = levels.to_vec();
        let all_on = move |now: AccessSettings| AccessSettings {
            levels: (levels.iter()).fold(now.levels, |all, level| with_level(all, *level, true)),
            ..now
        };
        self.work.switch(&self.gate, true, all_on, || {});
    }

    /// The thread waits, as for a log another Mimir holds.
    fn held(&self) -> Sender<()> {
        let (go, wait) = channel::<()>();
        self.work.push(move || {
            let _ = wait.recv();
        });
        go
    }

    fn on(&self) -> Vec<Level> {
        let levels = self.gate.settings().levels;
        Level::ALL
            .into_iter()
            .filter(|level| levels.allows(*level))
            .collect()
    }

    /// The levels the log says the user confirmed, in its order.
    fn confirmed(&self) -> Vec<Option<u8>> {
        let recent = self.log.recent(100).unwrap();
        assert_eq!(recent.damaged, 0);
        let mut lines: Vec<_> = (recent.entries.iter())
            .filter(|entry| entry.tool == "level_confirmed")
            .map(|entry| entry.level)
            .collect();
        lines.sort_unstable();
        lines
    }
}

/// Fails if the list is asked level by level, if one of the levels stays
/// off, or if a level goes on without its line in the log.
#[test]
fn one_yes_switches_every_named_level_on_and_the_log_names_each() {
    let directory = tempfile::tempdir().unwrap();
    let one = setup(directory.path());
    one.yes_to(1, &OFF);
    one.switch_on(&OFF);
    assert!(one.work.done_within(LONG));
    assert_eq!(one.on(), Level::ALL);
    assert_eq!(one.confirmed(), [Some(2), Some(3), Some(4)]);
    assert!(one.void.lock().unwrap().is_empty());
}

/// Never wider than what the question named. Fails if a grant for two levels
/// lets a third through, or if the two go on without it.
#[test]
fn a_level_the_question_did_not_name_goes_on_with_none_of_them() {
    let directory = tempfile::tempdir().unwrap();
    let one = setup(directory.path());
    one.yes_to(1, &[Level::Navigate, Level::Write]);
    one.switch_on(&OFF);
    assert!(one.work.done_within(LONG));
    assert_eq!(one.on(), [Level::Read], "all of them or none");
    assert_eq!(one.void.lock().unwrap().len(), 1, "the user hears of it");
}

/// What the user takes away after the click and before the thread's turn is
/// the later word, for the whole list. Fails if some of the levels go on.
#[test]
fn a_later_no_voids_the_yes_for_every_level() {
    let directory = tempfile::tempdir().unwrap();
    let one = setup(directory.path());
    let go = one.held();
    one.yes_to(1, &OFF);
    one.switch_on(&OFF);
    one.gate.taken_away();
    go.send(()).unwrap();
    assert!(one.work.done_within(LONG));
    assert_eq!(one.on(), [Level::Read]);
    assert_eq!(one.void.lock().unwrap().len(), 1, "the user hears of it");
}

/// Off is a no: it holds before the thread gets to anything. Fails if
/// `GateWork::levels_off` waits for its turn there.
#[test]
fn all_levels_are_off_at_the_click_whatever_the_thread_waits_for() {
    let directory = tempfile::tempdir().unwrap();
    let one = setup(directory.path());
    one.yes_to(1, &OFF);
    one.switch_on(&OFF);
    assert!(one.work.done_within(LONG));
    assert_eq!(one.on(), Level::ALL);

    let go = one.held();
    one.work.levels_off(&one.gate, &Level::ALL, || {});
    assert!(one.on().is_empty(), "before the thread's turn");
    go.send(()).unwrap();
    assert!(one.work.done_within(LONG));
    assert!(one.on().is_empty());
}
