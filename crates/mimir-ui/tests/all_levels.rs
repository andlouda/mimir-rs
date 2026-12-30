//! All levels on with one yes, and all off with one click (`docs/SPEC.md`,
//! "Alle Stufen mit einem Ja"), by the functions `main` calls: the gate is
//! asked with one ticket for the list, the yes goes to the thread that waits
//! for the log (`mimir_ui::access::GateWork`), and the levels follow there in
//! one change.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mimir_core::access::{
    AccessSettings, AnswerWay, Gate, Ticket, UserChange, Void, VoidReason, Widening,
    MACHINE_LEVEL_OFF, WIDENING_REST_MS,
};
use mimir_core::audit::AuditLog;
use mimir_core::limits::MachineItem;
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
const ALL_ON: AccessSettings = AccessSettings {
    enabled: true,
    levels: Levels {
        read: true,
        navigate: true,
        write: true,
        run: true,
    },
};
/// What the page names in the first state: every level that is off.
const OFF: [Level; 3] = [Level::Navigate, Level::Write, Level::Run];

struct Setup {
    gate: Arc<Gate>,
    work: GateWork,
    now: Arc<AtomicU64>,
    log: Arc<AuditLog>,
    /// The yeses that came to nothing, as the window was told.
    void: Arc<Mutex<Vec<Void>>>,
}

/// The gate of a window that starts, over this log.
fn gate_over(log: &Arc<AuditLog>, now: &Arc<AtomicU64>) -> Arc<Gate> {
    let (asks, _window) = tokio::sync::mpsc::channel(1);
    let executor = Arc::new(WindowExecutor::new(asks, Duration::from_millis(50)));
    let clock = now.clone();
    let gate = Gate::with_clock(executor, log.clone(), move || clock.load(Ordering::SeqCst));
    Arc::new(gate)
}

/// Gives a gate the data of this machine and a vault that is open.
fn over_the_data(gate: &Gate, directory: &Path, vault: Arc<MemorySeals>) {
    let data = directory.join("data");
    gate.use_seals(Seals::new(vault));
    gate.use_store(Arc::new(Store::open(&data).unwrap()), data);
    gate.settle_seals();
}

fn setup(directory: &Path) -> Setup {
    let log = Arc::new(AuditLog::open(&directory.join("log")).unwrap());
    let now = Arc::new(AtomicU64::new(1_766_160_000_000));
    let gate = gate_over(&log, &now);
    gate.set_settings_unticketed(READ_ONLY);
    let work = GateWork::start().expect("a thread");
    let void = Arc::new(Mutex::new(Vec::new()));
    let told = void.clone();
    work.tell_void(move |why| told.lock().unwrap().push(why));
    Setup {
        gate,
        work,
        now,
        log,
        void,
    }
}

/// The levels that are in force in a window, lowest first.
fn on_in(gate: &Gate) -> Vec<Level> {
    let levels = gate.settings().levels;
    Level::ALL
        .into_iter()
        .filter(|level| levels.allows(*level))
        .collect()
}

impl Setup {
    /// The window asks for these levels with one ticket: as `main` does it
    /// when the bar comes.
    fn asked_for(&self, ticket: u64, levels: &[Level]) {
        let list = levels.iter().copied().map(Widening::LevelOn).collect();
        assert!(self.gate.ask_to_widen_all(Ticket(ticket), list));
    }

    /// The user says yes after the rest.
    fn yes(&self, ticket: u64) {
        self.now.fetch_add(WIDENING_REST_MS, Ordering::SeqCst);
        self.work
            .confirm(&self.gate, Ticket(ticket), AnswerWay::Click);
    }

    fn yes_to(&self, ticket: u64, levels: &[Level]) {
        self.asked_for(ticket, levels);
        self.yes(ticket);
    }

    /// The change that follows the yes: what `main` calls for
    /// `AiPageEvent::LevelsOn`.
    fn switch_on(&self, levels: &[Level]) {
        self.work.levels_on(&self.gate, levels, || {});
    }

    /// What `main` calls for `AiPageEvent::LevelsOff`.
    fn all_off(&self) {
        self.work.levels_off(&self.gate, || {});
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
        on_in(&self.gate)
    }

    /// The levels of the lines of the log with this word, the lowest first.
    fn logged(&self, word: &str) -> Vec<Option<u8>> {
        let recent = self.log.recent(100).unwrap();
        assert_eq!(recent.damaged, 0);
        let mut lines: Vec<_> = (recent.entries.iter())
            .filter(|entry| entry.tool == word)
            .map(|entry| entry.level)
            .collect();
        lines.sort_unstable();
        lines
    }

    fn void(&self) -> Vec<VoidReason> {
        let void = self.void.lock().unwrap();
        void.iter().map(|void| void.reason).collect()
    }
}

/// Fails if the list is asked level by level, if `GateWork::levels_on` leaves
/// one of the levels off, or if a level goes on without its line in the log.
#[test]
fn one_yes_switches_every_named_level_on_and_the_log_names_each() {
    let directory = tempfile::tempdir().unwrap();
    let one = setup(directory.path());
    one.yes_to(1, &OFF);
    one.switch_on(&OFF);
    assert!(one.work.done_within(LONG));
    assert_eq!(one.on(), Level::ALL);
    assert_eq!(one.logged("level_confirmed"), [Some(2), Some(3), Some(4)]);
    assert!(one.void().is_empty(), "{:?}", one.void());
}

/// The switch of a single level goes the same way. Fails if a level that was
/// not named goes on or off with it, or if it goes on without its yes.
#[test]
fn a_single_level_goes_on_alone_and_only_with_its_yes() {
    let directory = tempfile::tempdir().unwrap();
    let one = setup(directory.path());
    one.switch_on(&[Level::Write]);
    assert!(one.work.done_within(LONG));
    assert_eq!(one.on(), [Level::Read], "nobody said yes");
    assert_eq!(one.void(), [VoidReason::NotConfirmed]);

    assert!(one
        .gate
        .ask_to_widen(Ticket(1), Widening::LevelOn(Level::Write)));
    one.yes(1);
    one.switch_on(&[Level::Write]);
    assert!(one.work.done_within(LONG));
    assert_eq!(one.on(), [Level::Read, Level::Write]);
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
    assert_eq!(one.void().len(), 1, "the user hears of it");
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
    assert_eq!(one.void().len(), 1, "the user hears of it");
}

/// Finding L5 of the review of w-all: a pane that opens while the question
/// stands is isolated by the window itself, which ends the list, and the user
/// read "you took something away". Fails if the reason is another one, or if
/// its text does not name what Mimir does by itself.
#[test]
fn a_pane_the_window_isolates_by_itself_ends_the_list_and_the_text_says_so() {
    let directory = tempfile::tempdir().unwrap();
    let one = setup(directory.path());
    one.asked_for(1, &OFF);
    one.gate.isolation_is_the_windows_own(7, true);
    let isolated = UserChange::Isolated {
        pane: 7,
        isolated: true,
    };
    one.work.change(&one.gate, isolated, || {});
    one.yes(1);
    one.switch_on(&OFF);
    assert!(one.work.done_within(LONG));
    assert_eq!(one.on(), [Level::Read]);
    assert_eq!(one.void(), [VoidReason::TakenHere]);
    for (locale, says) in [
        ("de", "Mimir hat ein Pane von selbst isoliert"),
        ("en", "Mimir isolated a pane by itself"),
    ] {
        let said = mimir_ui::text("void.taken_here", locale);
        assert!(said.contains(says), "{said}");
    }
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
    one.all_off();
    assert!(one.on().is_empty(), "before the thread's turn");
    go.send(()).unwrap();
    assert!(one.work.done_within(LONG));
    assert!(one.on().is_empty());
}

/// Finding H1 of the review of w-all: this window has level 1 alone, another
/// one has all four. "All off" here left 2, 3 and 4 on there. Fails if
/// `GateWork::levels_off` takes only what is on in its own window, and if a
/// level comes back with the next start.
#[test]
fn all_levels_go_off_also_where_another_window_has_them_on() {
    let directory = tempfile::tempdir().unwrap();
    let one = setup(directory.path());
    let vault = MemorySeals::open();
    over_the_data(&one.gate, directory.path(), vault.clone());
    let another_window = || {
        let place = vault.another_window();
        place.unlock();
        let gate = gate_over(&one.log, &one.now);
        over_the_data(&gate, directory.path(), place);
        gate
    };
    let there = another_window();
    there.set_settings_unticketed(ALL_ON);
    assert_eq!(on_in(&there), Level::ALL);
    assert_eq!(one.on(), [Level::Read], "this window shows the others off");

    one.all_off();
    assert!(on_in(&there).is_empty(), "{:?}", on_in(&there));
    assert!(one.on().is_empty());
    assert!(one.work.done_within(LONG));

    // A window that starts has levels 1 and 2 on by itself.
    let later = another_window();
    assert!(on_in(&later).is_empty(), "{:?}", on_in(&later));
}

/// Finding M5: each level that is taken has its line, also one that was off in
/// this window, and a second click writes none. Fails if `GateWork::levels_off`
/// does not have the gate log what it took.
#[test]
fn all_levels_off_writes_one_line_for_each_level() {
    let directory = tempfile::tempdir().unwrap();
    let one = setup(directory.path());
    over_the_data(&one.gate, directory.path(), MemorySeals::open());
    // What the setup took is said before the click.
    one.gate.log_machine_takings();
    let mut lines = one.logged(MACHINE_LEVEL_OFF);

    one.all_off();
    assert!(one.work.done_within(LONG));
    lines.extend([Some(1), Some(2), Some(3), Some(4)]);
    lines.sort_unstable();
    assert_eq!(one.logged(MACHINE_LEVEL_OFF), lines);

    one.all_off();
    assert!(one.work.done_within(LONG));
    assert_eq!(one.logged(MACHINE_LEVEL_OFF), lines, "nothing new to say");
}

/// Seen in the built program: with a log that takes nothing "all off" had no
/// line, and none came once the log was there again. Fails if
/// `GateWork::log_what_is_owed` does not try it, or if the program does not call
/// it by itself, every minute and at its end.
#[test]
fn a_line_the_log_refused_is_written_once_it_can_be() {
    let directory = tempfile::tempdir().unwrap();
    let one = setup(directory.path());
    one.gate.log_machine_takings();
    let before = one.logged(MACHINE_LEVEL_OFF).len();
    one.gate.take_on_machine(&[MachineItem::Level(Level::Read)]);
    assert_eq!(one.logged(MACHINE_LEVEL_OFF).len(), before);
    one.work.log_what_is_owed(&one.gate);
    assert!(one.work.done_within(LONG));
    assert_eq!(one.logged(MACHINE_LEVEL_OFF).len(), before + 1);

    let calls = |file: &str| {
        let place = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
        let text = std::fs::read_to_string(place).unwrap();
        text.matches("log_what_is_owed(&").count()
    };
    assert_eq!(calls("src/main.rs"), 2, "for the run, and at its end");
    assert_eq!(calls("src/gate_changes.rs"), 1, "every minute");
}
