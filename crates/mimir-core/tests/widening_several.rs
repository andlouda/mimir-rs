//! One ticket for a list (`docs/SPEC.md`, "Einstellungsvorlagen", "Anwenden";
//! `docs/VORLAGEN-BAUPLAN.md`, V4): a settings preset opens several things
//! with one yes. The gate grants exactly the list or nothing of it.
//!
//! The clock is the test's: a number it moves.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use mimir_core::access::{
    AccessSettings, AnswerWay, Carried, Confirmation, DeveloperMode, Executor, Gate, Refusal,
    Reply, Ticket, UserChange, Widening, WideningRefused, WIDENING_PATIENCE_MS, WIDENING_REST_MS,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditSink};
use mimir_proto::control::{Level, Levels, PaneInfo, Tool};

/// Keeps every entry and takes no more than `room`.
struct Log {
    entries: Mutex<Vec<AuditEntry>>,
    room: AtomicUsize,
}

impl AuditSink for Log {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        let mut entries = self.entries.lock().unwrap();
        if entries.len() >= self.room.load(Ordering::SeqCst) {
            return Err(AuditError);
        }
        entries.push(entry.clone());
        Ok(())
    }
}

struct Window;

impl Executor for Window {
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn carry_out(&self, _tool: Tool) -> Reply<'_, Result<Carried, Refusal>> {
        Box::pin(async { Ok(Carried::Done) })
    }

    fn confirm(&self, _question: Confirmation) -> Reply<'_, bool> {
        Box::pin(async { false })
    }
}

struct Setup {
    gate: Gate,
    log: Arc<Log>,
    now: Arc<AtomicU64>,
}

impl Setup {
    fn later(&self, ms: u64) {
        self.now.fetch_add(ms, Ordering::SeqCst);
    }

    /// The words of the log, each with its level.
    fn logged(&self) -> Vec<(&'static str, Option<u8>)> {
        let entries = self.log.entries.lock().unwrap();
        (entries.iter())
            .map(|entry| (entry.tool, entry.level))
            .collect()
    }

    /// Switches on what the list names, each on its own ticketed way, and
    /// says whether the gate let it. The level first: a change of the
    /// developer mode that has it end at the next start counts as a taking,
    /// and what comes after it needs a yes of its own.
    fn switch_on(&self) -> [bool; 2] {
        let clicked = self.gate.clicked();
        let mut settings = self.gate.settings();
        settings.levels.run = true;
        let level = self.gate.set_settings_ticketed(settings, clicked);
        let mode = UserChange::Developer(open_mode());
        let developer = match self.gate.begin_ticketed(mode, clicked) {
            Some(begun) => {
                let _ = self.gate.finish(begun);
                true
            }
            None => false,
        };
        [level, developer]
    }

    fn nothing_is_open(&self) {
        assert!(!self.gate.developer().on);
        assert!(!self.gate.settings().levels.run);
        assert_eq!(self.switch_on(), [false, false], "a grant was left");
    }
}

/// The developer mode as "Open development" wants it.
fn open_mode() -> DeveloperMode {
    DeveloperMode {
        on: true,
        ssh: true,
        off_at_start: true,
    }
}

/// What `switch_on` needs, in the order a preset opens it.
fn list() -> Vec<Widening> {
    vec![
        Widening::DeveloperOn,
        Widening::DeveloperSshOn,
        Widening::LevelOn(Level::Run),
    ]
}

fn setup() -> Setup {
    let log = Arc::new(Log {
        entries: Mutex::new(Vec::new()),
        room: AtomicUsize::new(usize::MAX),
    });
    let now = Arc::new(AtomicU64::new(1_766_160_000_000));
    let clock = now.clone();
    let gate = Gate::with_clock(Arc::new(Window), log.clone(), move || {
        clock.load(Ordering::SeqCst)
    });
    gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: Levels {
            read: true,
            navigate: true,
            write: false,
            run: false,
        },
    });
    Setup { gate, log, now }
}

fn yes(setup: &Setup, ticket: u64) -> Result<Vec<Widening>, WideningRefused> {
    setup
        .gate
        .confirm_widenings(Ticket(ticket), AnswerWay::Click)
}

/// Fails if only the first of the list is granted or logged.
#[test]
fn one_yes_grants_exactly_the_list() {
    let setup = setup();
    assert!(setup.gate.ask_to_widen_all(Ticket(1), list()));
    setup.later(WIDENING_REST_MS);
    assert_eq!(yes(&setup, 1), Ok(list()));
    assert_eq!(
        setup.logged(),
        [
            ("developer_mode_confirmed", None),
            ("developer_ssh_confirmed", None),
            ("level_confirmed", Some(4)),
        ]
    );
    // Level 3 was not in the list: refused, and nothing of it is used up.
    let mut more = setup.gate.settings();
    more.levels.run = true;
    more.levels.write = true;
    assert!(!setup.gate.set_settings_ticketed(more, setup.gate.clicked()));
    assert!(!setup.gate.settings().levels.run);

    assert_eq!(setup.switch_on(), [true, true]);
    assert!(setup.gate.settings().levels.run);
    assert_eq!(setup.gate.developer(), open_mode());
}

/// Fails if a grant is given after each line instead of after the last.
#[test]
fn a_log_that_fails_at_the_third_line_grants_nothing() {
    for room in 0..list().len() {
        let setup = setup();
        assert!(setup.gate.ask_to_widen_all(Ticket(1), list()));
        setup.later(WIDENING_REST_MS);
        setup.log.room.store(room, Ordering::SeqCst);
        assert_eq!(yes(&setup, 1), Err(WideningRefused::NotLogged), "{room}");
        assert_eq!(setup.logged().len(), room);
        setup.log.room.store(usize::MAX, Ordering::SeqCst);
        setup.nothing_is_open();
    }
}

/// What was taken away before the yes: fails if the list does not know the
/// moment it was asked at.
#[test]
fn a_taking_between_the_question_and_the_yes_voids_the_whole_list() {
    let setup = setup();
    assert!(setup.gate.ask_to_widen_all(Ticket(1), list()));
    setup.gate.taken_away();
    setup.later(WIDENING_REST_MS);
    assert_eq!(yes(&setup, 1), Err(WideningRefused::NoSuchTicket));
    assert_eq!(setup.logged(), []);
    setup.nothing_is_open();
}

/// What was taken away after it: every part of the list is refused by the
/// moment of the yes.
#[test]
fn a_taking_after_the_yes_voids_the_whole_list() {
    let setup = setup();
    assert!(setup.gate.ask_to_widen_all(Ticket(1), list()));
    setup.later(WIDENING_REST_MS);
    let clicked = setup.gate.clicked();
    assert_eq!(yes(&setup, 1), Ok(list()));
    setup.gate.taken_away();
    let mode = UserChange::Developer(open_mode());
    assert!(setup.gate.begin_ticketed(mode, clicked).is_none());
    let mut settings = setup.gate.settings();
    settings.levels.run = true;
    assert!(!setup.gate.set_settings_ticketed(settings, clicked));
    setup.nothing_is_open();
}

#[test]
fn a_list_is_confirmed_once_neither_too_early_nor_too_late() {
    let setup = setup();
    assert!(setup.gate.ask_to_widen_all(Ticket(1), list()));
    setup.later(WIDENING_REST_MS - 1);
    assert_eq!(yes(&setup, 1), Err(WideningRefused::TooEarly));
    setup.later(1);
    assert_eq!(yes(&setup, 1), Ok(list()));
    assert_eq!(yes(&setup, 1), Err(WideningRefused::NoSuchTicket));

    assert!(setup.gate.ask_to_widen_all(Ticket(2), list()));
    setup.later(WIDENING_PATIENCE_MS + 1);
    assert_eq!(yes(&setup, 2), Err(WideningRefused::NoSuchTicket));
}

#[test]
fn a_list_without_a_line_or_with_one_twice_is_no_question() {
    let setup = setup();
    assert!(!setup.gate.ask_to_widen_all(Ticket(1), Vec::new()));
    let twice = vec![
        Widening::LevelOn(Level::Run),
        Widening::DeveloperOn,
        Widening::LevelOn(Level::Run),
    ];
    assert!(!setup.gate.ask_to_widen_all(Ticket(2), twice));
    setup.later(WIDENING_REST_MS);
    for ticket in [1, 2] {
        assert_eq!(yes(&setup, ticket), Err(WideningRefused::NoSuchTicket));
    }
    assert_eq!(setup.logged(), []);
}
