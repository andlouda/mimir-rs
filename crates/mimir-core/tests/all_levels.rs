//! All levels with one yes (`docs/SPEC.md`, "Alle Stufen mit einem Ja"): the
//! page "AI" asks for every level that is off under one ticket. The gate
//! writes an entry for each, grants the list or nothing of it, and switches
//! the levels on in one change or not at all.
//!
//! The clock is the test's: a number it moves.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use mimir_core::access::{
    AccessSettings, AnswerWay, Carried, Confirmation, Executor, Gate, Refusal, Reply, Ticket,
    Widening, WideningRefused, WIDENING_REST_MS,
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

/// Every level that is off in `setup`, as the page names them.
const OFF: [Level; 3] = [Level::Navigate, Level::Write, Level::Run];

fn list(levels: &[Level]) -> Vec<Widening> {
    levels.iter().copied().map(Widening::LevelOn).collect()
}

impl Setup {
    fn later(&self, ms: u64) {
        self.now.fetch_add(ms, Ordering::SeqCst);
    }

    fn yes(&self, ticket: u64) -> Result<Vec<Widening>, WideningRefused> {
        self.gate
            .confirm_widenings(Ticket(ticket), AnswerWay::Click)
    }

    /// The one change that follows the yes: these levels on, the rest as
    /// they are. Whether the gate let it.
    fn switch_on(&self, levels: &[Level]) -> bool {
        let clicked = self.gate.clicked();
        let mut settings = self.gate.settings();
        for level in levels {
            match level {
                Level::Read => settings.levels.read = true,
                Level::Navigate => settings.levels.navigate = true,
                Level::Write => settings.levels.write = true,
                Level::Run => settings.levels.run = true,
            }
        }
        self.gate.set_settings_ticketed(settings, clicked)
    }

    fn on(&self) -> Vec<Level> {
        let levels = self.gate.settings().levels;
        let all = Level::ALL.into_iter();
        all.filter(|level| levels.allows(*level)).collect()
    }

    /// The levels the log says the user confirmed, in its order.
    fn confirmed(&self) -> Vec<Option<u8>> {
        let entries = self.log.entries.lock().unwrap();
        let lines = entries
            .iter()
            .filter(|entry| entry.tool == "level_confirmed");
        lines.map(|entry| entry.level).collect()
    }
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
            navigate: false,
            write: false,
            run: false,
        },
    });
    Setup { gate, log, now }
}

/// Fails if the yes grants only the first level, or logs only one.
#[test]
fn one_yes_is_an_entry_for_each_level_and_all_go_on_in_one_change() {
    let setup = setup();
    assert!(setup.gate.ask_to_widen_all(Ticket(1), list(&OFF)));
    setup.later(WIDENING_REST_MS);
    assert_eq!(setup.yes(1), Ok(list(&OFF)));
    assert_eq!(setup.confirmed(), [Some(2), Some(3), Some(4)]);
    assert!(setup.switch_on(&OFF));
    assert_eq!(setup.on(), Level::ALL);
    // The yes is used up: none of the levels goes on a second time by it.
    setup.gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: Levels {
            read: true,
            navigate: false,
            write: false,
            run: false,
        },
    });
    assert!(!setup.switch_on(&[Level::Run]));
    assert_eq!(setup.on(), [Level::Read]);
}

/// The page "AI" says since when a level is on and because of whom, for it
/// has no switches of the levels any more. Fails if a level that began with
/// the run is called the user's, or one that is off is still named.
#[test]
fn a_level_says_since_when_it_is_on_and_whether_the_user_switched_it() {
    let setup = setup();
    let began = setup.now.load(Ordering::SeqCst);
    assert!(setup.gate.ask_to_widen_all(Ticket(1), list(&OFF)));
    setup.later(WIDENING_REST_MS);
    assert_eq!(setup.yes(1), Ok(list(&OFF)));
    assert!(setup.switch_on(&OFF));
    let since = setup.gate.levels_since();
    assert_eq!(since.keys().copied().collect::<Vec<_>>(), Level::ALL);
    let read = since[&Level::Read];
    assert_eq!((read.at, read.by_the_user), (began, false));
    let run = since[&Level::Run];
    assert_eq!((run.at, run.by_the_user), (began + WIDENING_REST_MS, true));

    setup.gate.set_settings(AccessSettings {
        enabled: true,
        levels: Levels {
            read: true,
            navigate: false,
            write: false,
            run: false,
        },
    });
    let left: Vec<Level> = setup.gate.levels_since().into_keys().collect();
    assert_eq!(left, [Level::Read]);
}

/// No entry, no level: wherever the log stops taking, nothing is granted.
/// Fails if a grant is given after each line instead of after the last.
#[test]
fn a_log_that_refuses_one_of_the_entries_switches_no_level_on() {
    for room in 0..OFF.len() {
        let setup = setup();
        assert!(setup.gate.ask_to_widen_all(Ticket(1), list(&OFF)));
        setup.later(WIDENING_REST_MS);
        setup.log.room.store(room, Ordering::SeqCst);
        assert_eq!(setup.yes(1), Err(WideningRefused::NotLogged), "{room}");
        setup.log.room.store(usize::MAX, Ordering::SeqCst);
        assert!(!setup.switch_on(&OFF), "{room}");
        // Not the part of it that was logged either.
        assert!(!setup.switch_on(&[Level::Navigate]), "{room}");
        assert_eq!(setup.on(), [Level::Read], "{room}");
    }
}

/// Never wider than what the question named. Fails if `take_all` uses up
/// what it has and lets the rest through.
#[test]
fn a_change_that_names_one_level_more_than_the_question_switches_none() {
    let setup = setup();
    let asked = [Level::Navigate, Level::Write];
    assert!(setup.gate.ask_to_widen_all(Ticket(1), list(&asked)));
    setup.later(WIDENING_REST_MS);
    assert_eq!(setup.yes(1), Ok(list(&asked)));
    assert!(!setup.switch_on(&OFF));
    assert_eq!(setup.on(), [Level::Read]);
    // What was confirmed still goes, and only that.
    assert!(setup.switch_on(&asked));
    assert_eq!(setup.on(), [Level::Read, Level::Navigate, Level::Write]);
}

/// A no between the question and the yes ends the question for every level
/// of it; one after the yes ends the change. Fails if a list is treated as
/// a single widening, which a no of this window does not end.
#[test]
fn any_no_since_the_question_voids_the_yes_for_every_level() {
    let setup = setup();
    assert!(setup.gate.ask_to_widen_all(Ticket(1), list(&OFF)));
    setup.gate.taken_away();
    setup.later(WIDENING_REST_MS);
    assert_eq!(setup.yes(1), Err(WideningRefused::NoSuchTicket));
    assert_eq!(setup.confirmed(), []);
    assert!(!setup.switch_on(&OFF));
    assert_eq!(setup.on(), [Level::Read]);

    assert!(setup.gate.ask_to_widen_all(Ticket(2), list(&OFF)));
    setup.later(WIDENING_REST_MS);
    let clicked = setup.gate.clicked();
    assert_eq!(setup.yes(2), Ok(list(&OFF)));
    setup.gate.taken_away();
    let mut settings = setup.gate.settings();
    settings.levels = Levels {
        read: true,
        navigate: true,
        write: true,
        run: true,
    };
    assert!(!setup.gate.set_settings_ticketed(settings, clicked));
    assert_eq!(setup.on(), [Level::Read]);
}
