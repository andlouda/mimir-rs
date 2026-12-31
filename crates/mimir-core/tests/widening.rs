//! The ticket for what gives an AI more (`docs/SPEC.md`, "Aufheben braucht
//! eine Bestätigung"; finding T2 of the threat model and GF-M4 of the
//! review of its first fix, 24 December 2026): the gate holds the asking,
//! its rest and its end, writes the entry with the way the yes came, and
//! lets a widening through the ticketed way in only with it. No entry, no
//! widening.
//!
//! The clock is the test's: a number it moves.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use mimir_core::access::DeveloperMode;
use mimir_core::access::{
    AccessSettings, AnswerWay, Carried, Confirmation, DeveloperSwitch, Executor, Gate, PaneSite,
    Refusal, Reply, StandingList, Ticket, UserChange, Widening, WideningRefused,
    WIDENING_PATIENCE_MS, WIDENING_REST_MS,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditLog, AuditSink};
use mimir_proto::control::{Level, Levels, PaneInfo, Tool};

/// The word of an entry, its pane, its level and what let it through.
type Logged = (&'static str, Option<u64>, Option<u8>, Option<String>);

/// Keeps every entry, or takes none while a test says so.
struct Log {
    entries: Mutex<Vec<AuditEntry>>,
    fails: AtomicBool,
}

impl AuditSink for Log {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        if self.fails.load(Ordering::SeqCst) {
            return Err(AuditError);
        }
        self.entries.lock().unwrap().push(entry.clone());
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

    /// The words of the entries, each with its pane, its level and what
    /// let it through.
    fn logged(&self) -> Vec<Logged> {
        self.log
            .entries
            .lock()
            .unwrap()
            .iter()
            .map(|entry| {
                (
                    entry.tool,
                    entry.pane,
                    entry.level,
                    entry.allowed_by.clone(),
                )
            })
            .collect()
    }

    /// Asks with this ticket, lets it rest and confirms it by a click.
    fn confirmed(&self, ticket: u64, what: Widening) {
        assert!(self.gate.ask_to_widen(Ticket(ticket), what.clone()));
        self.later(WIDENING_REST_MS);
        assert_eq!(
            self.gate.confirm_widening(Ticket(ticket), AnswerWay::Click),
            Ok(what)
        );
    }
}

/// A gate with access on at levels 1 and 2 and nothing else given.
fn setup() -> Setup {
    let log = Arc::new(Log {
        entries: Mutex::new(Vec::new()),
        fails: AtomicBool::new(false),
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

fn lifted(pane: u64) -> UserChange {
    UserChange::Isolated {
        pane,
        isolated: false,
    }
}

/// The finding. The user's isolation of a pane is not let go on the
/// ticketed way in without a confirmed ticket, and with one exactly once.
/// Fails if `Gate::begin_ticketed` begins a widening without taking its
/// grant.
#[test]
fn an_isolation_is_lifted_only_with_a_confirmed_ticket_and_only_once() {
    let setup = setup();
    setup.gate.set_isolated(3, true);
    assert_eq!(
        setup.gate.widening_of(&lifted(3)),
        Some(Widening::IsolationLifted { pane: 3 })
    );

    // Nobody asked: refused, and the pane stays isolated.
    assert!(setup
        .gate
        .begin_ticketed(lifted(3), setup.gate.clicked())
        .is_none());
    assert!(setup.gate.is_isolated(3));

    // Asked and confirmed: let go, and the log said so first, with the way.
    setup.confirmed(1, Widening::IsolationLifted { pane: 3 });
    let begun = setup
        .gate
        .begin_ticketed(lifted(3), setup.gate.clicked())
        .expect("confirmed");
    let _ = setup.gate.finish(begun);
    assert!(!setup.gate.is_isolated(3));
    assert!(setup.logged().contains(&(
        "isolation_lifted",
        Some(3),
        None,
        Some("yes_click".to_owned())
    )));

    // The grant is used up: isolated again, it is not let go once more.
    setup.gate.set_isolated(3, true);
    assert!(setup
        .gate
        .begin_ticketed(lifted(3), setup.gate.clicked())
        .is_none());
    assert!(setup.gate.is_isolated(3));
}

/// A grant is for exactly what was asked: another pane, or another thing,
/// is not covered by it.
#[test]
fn a_ticket_covers_what_it_was_asked_for_and_nothing_else() {
    let setup = setup();
    setup.gate.set_isolated(3, true);
    setup.gate.set_isolated(4, true);
    setup.confirmed(1, Widening::IsolationLifted { pane: 3 });

    assert!(setup
        .gate
        .begin_ticketed(lifted(4), setup.gate.clicked())
        .is_none());
    let simple = UserChange::SimpleCommands {
        pane: 3,
        site: PaneSite::Local,
        on: true,
    };
    assert!(setup
        .gate
        .begin_ticketed(simple, setup.gate.clicked())
        .is_none());
    assert!(setup.gate.is_isolated(4));
    // What it was asked for is still there.
    assert!(setup
        .gate
        .begin_ticketed(lifted(3), setup.gate.clicked())
        .is_some());
}

/// The gate keeps the rest and the end of a ticket itself. Fails if
/// `confirm_widening` takes a yes at once, or a ticket after its time.
#[test]
fn a_ticket_takes_no_yes_before_its_rest_and_none_after_its_time() {
    let setup = setup();
    setup.gate.set_isolated(3, true);
    let what = Widening::IsolationLifted { pane: 3 };

    assert!(setup.gate.ask_to_widen(Ticket(1), what.clone()));
    assert_eq!(
        setup.gate.confirm_widening(Ticket(1), AnswerWay::Click),
        Err(WideningRefused::TooEarly)
    );
    setup.later(WIDENING_REST_MS - 1);
    assert_eq!(
        setup.gate.confirm_widening(Ticket(1), AnswerWay::Click),
        Err(WideningRefused::TooEarly)
    );
    // It stands on, and counts a millisecond later.
    setup.later(1);
    assert_eq!(
        setup.gate.confirm_widening(Ticket(1), AnswerWay::Click),
        Ok(what.clone())
    );
    // Used: the same ticket is no ticket any more, and its number is
    // never taken again.
    assert_eq!(
        setup.gate.confirm_widening(Ticket(1), AnswerWay::Click),
        Err(WideningRefused::NoSuchTicket)
    );
    assert!(!setup.gate.ask_to_widen(Ticket(1), what.clone()));

    // One nobody answered in time.
    assert!(setup.gate.ask_to_widen(Ticket(2), what.clone()));
    setup.later(WIDENING_PATIENCE_MS + 1);
    assert_eq!(
        setup.gate.confirm_widening(Ticket(2), AnswerWay::Click),
        Err(WideningRefused::NoSuchTicket)
    );
    // One the window took back, and one nobody ever asked with.
    assert!(setup.gate.ask_to_widen(Ticket(3), what));
    setup.gate.withdraw_widening(Ticket(3));
    setup.later(WIDENING_REST_MS);
    for ticket in [3, 99] {
        assert_eq!(
            setup
                .gate
                .confirm_widening(Ticket(ticket), AnswerWay::Click),
            Err(WideningRefused::NoSuchTicket)
        );
    }
}

/// No entry, no widening: where the log does not take the entry, nothing
/// is granted and the change is refused. Fails if `confirm_widening`
/// grants before, or without, its entry.
#[test]
fn a_confirmation_the_log_does_not_take_grants_nothing() {
    let setup = setup();
    setup.gate.set_isolated(3, true);
    assert!(setup
        .gate
        .ask_to_widen(Ticket(1), Widening::IsolationLifted { pane: 3 }));
    setup.later(WIDENING_REST_MS);
    setup.log.fails.store(true, Ordering::SeqCst);

    assert_eq!(
        setup.gate.confirm_widening(Ticket(1), AnswerWay::Click),
        Err(WideningRefused::NotLogged)
    );

    setup.log.fails.store(false, Ordering::SeqCst);
    assert!(setup
        .gate
        .begin_ticketed(lifted(3), setup.gate.clicked())
        .is_none());
    assert!(setup.gate.is_isolated(3));
    // And the ticket is gone: a second try does not pass on the same yes.
    assert_eq!(
        setup.gate.confirm_widening(Ticket(1), AnswerWay::Click),
        Err(WideningRefused::NoSuchTicket)
    );
}

/// An isolation the window made itself, before it knew whose pane it is,
/// is let go without a ticket; once the user has isolated the pane, it is
/// the user's. And what takes away needs none.
#[test]
fn only_the_users_isolation_needs_a_ticket_and_isolating_needs_none() {
    let setup = setup();
    setup.gate.isolation_is_the_windows_own(5, true);
    setup.gate.set_isolated(5, true);
    assert_eq!(setup.gate.widening_of(&lifted(5)), None);
    let begun = setup
        .gate
        .begin_ticketed(lifted(5), setup.gate.clicked())
        .expect("no ticket needed");
    let _ = setup.gate.finish(begun);
    assert!(!setup.gate.is_isolated(5));

    // Isolating is never a widening.
    let isolate = UserChange::Isolated {
        pane: 5,
        isolated: true,
    };
    assert_eq!(setup.gate.widening_of(&isolate), None);
    let begun = setup
        .gate
        .begin_ticketed(isolate, setup.gate.clicked())
        .expect("no ticket needed");
    let _ = setup.gate.finish(begun);
    assert!(setup.gate.is_isolated(5));
    // The user isolated it: now it is theirs.
    setup.gate.isolation_is_the_windows_own(5, false);
    assert!(setup
        .gate
        .begin_ticketed(lifted(5), setup.gate.clicked())
        .is_none());
    assert!(setup.gate.is_isolated(5));
}

/// Access and levels: switching on needs each widening confirmed,
/// switching off needs nothing. Fails if `set_settings_ticketed` takes a
/// level that nobody confirmed.
#[test]
fn access_and_a_level_are_switched_on_only_with_their_tickets() {
    let setup = setup();
    let now = setup.gate.settings();
    let with_run = AccessSettings {
        levels: Levels {
            run: true,
            ..now.levels
        },
        ..now
    };

    assert!(!setup
        .gate
        .set_settings_ticketed(with_run, setup.gate.clicked()));
    assert!(!setup.gate.settings().levels.run);

    // The ticket for another level does not do.
    setup.confirmed(1, Widening::LevelOn(Level::Write));
    assert!(!setup
        .gate
        .set_settings_ticketed(with_run, setup.gate.clicked()));
    setup.confirmed(2, Widening::LevelOn(Level::Run));
    assert!(setup
        .gate
        .set_settings_ticketed(with_run, setup.gate.clicked()));
    assert!(setup.gate.settings().levels.run);
    assert!(setup.logged().contains(&(
        "level_confirmed",
        None,
        Some(4),
        Some("yes_click".to_owned())
    )));

    // Off: at once. On again: a new ticket.
    let off = AccessSettings {
        enabled: false,
        ..with_run
    };
    assert!(setup.gate.set_settings_ticketed(off, setup.gate.clicked()));
    assert!(!setup.gate.settings().enabled);
    assert!(!setup
        .gate
        .set_settings_ticketed(with_run, setup.gate.clicked()));
    setup.confirmed(3, Widening::AccessOn);
    assert!(setup
        .gate
        .set_settings_ticketed(with_run, setup.gate.clicked()));
    assert!(setup.gate.settings().enabled);
}

/// The other switches that give more, as the gate sees them: a higher
/// highest level for a pane, a set switched on, the developer mode and its
/// switch SSH are widenings; lowering and switching off are none.
#[test]
fn the_gate_says_which_changes_give_an_ai_more() {
    let setup = setup();
    let level = |pane, highest| UserChange::PaneLevel { pane, highest };
    // A pane has the highest level until the user gives it a lower one:
    // nothing chosen for it is a raise.
    assert_eq!(setup.gate.widening_of(&level(2, Level::Read)), None);
    assert_eq!(setup.gate.widening_of(&level(2, Level::Run)), None);
    // Lowered (kept for this run where there is no store), a higher one is.
    let _ = setup.gate.set_pane_level(2, Level::Read);
    assert_eq!(setup.gate.pane_levels().get(&2), Some(&Level::Read));
    assert_eq!(
        setup.gate.widening_of(&level(2, Level::Write)),
        Some(Widening::PaneLevelRaised {
            pane: 2,
            highest: Level::Write
        })
    );
    let set = |on| UserChange::PaneSet {
        pane: 2,
        set: "0123456789abcdef0123456789abcdef".to_owned(),
        on,
    };
    assert!(matches!(
        setup.gate.widening_of(&set(true)),
        Some(Widening::PaneSetOn { pane: 2, .. })
    ));
    assert_eq!(setup.gate.widening_of(&set(false)), None);
    let developer = |switch, on| UserChange::DeveloperSwitch(switch, on);
    assert_eq!(
        setup
            .gate
            .widening_of(&developer(DeveloperSwitch::Mode, true)),
        Some(Widening::DeveloperOn)
    );
    assert_eq!(
        setup
            .gate
            .widening_of(&developer(DeveloperSwitch::Mode, false)),
        None
    );
    assert_eq!(
        setup
            .gate
            .widening_of(&developer(DeveloperSwitch::OffAtStart, true)),
        None
    );
    assert!(setup.gate.widens(&developer(DeveloperSwitch::Mode, true)));
}

/// The entries of every widening are ones the log on disk takes and gives
/// back, with the way of the yes. Fails if a word of `Widening::word` is
/// missing from `USER_ACTIONS` or `PANE_ACTIONS` in `audit.rs`.
#[test]
fn the_log_on_disk_takes_the_entry_of_every_widening() {
    let directory = tempfile::tempdir().unwrap();
    let on_disk = Arc::new(AuditLog::open(directory.path()).unwrap());
    let now = Arc::new(AtomicU64::new(1_766_160_000_000));
    let clock = now.clone();
    let gate = Gate::with_clock(Arc::new(Window), on_disk.clone(), move || {
        clock.load(Ordering::SeqCst)
    });
    let all = [
        Widening::IsolationLifted { pane: 3 },
        Widening::SimpleCommandsUnasked { pane: 3 },
        Widening::AutoMode { pane: 3 },
        Widening::Talking {
            pane: 3,
            with: mimir_proto::AgentInFront {
                program: mimir_proto::AgentProgram::Codex,
                process: 41,
                started: 9,
            },
        },
        Widening::AccessOn,
        Widening::LevelOn(Level::Run),
        Widening::PaneLevelRaised {
            pane: 3,
            highest: Level::Write,
        },
        Widening::PaneSetOn {
            pane: 3,
            set: "0123456789abcdef0123456789abcdef".to_owned(),
        },
        Widening::DeveloperOn,
        Widening::DeveloperSshOn,
        Widening::DeveloperStays,
        Widening::StandingCounts(StandingList::default()),
        Widening::ClientMade {
            name: "laptop".to_owned(),
            highest: Level::Write,
        },
        Widening::ClientLevelRaised {
            client: "0123456789abcdef0123456789abcdef".to_owned(),
            highest: Level::Run,
        },
        Widening::ClientUnpinned {
            client: "0123456789abcdef0123456789abcdef".to_owned(),
        },
        Widening::ClientsChecked,
    ];

    for (number, what) in (1u64..).zip(all.clone()) {
        assert!(gate.ask_to_widen(Ticket(number), what.clone()));
        now.fetch_add(WIDENING_REST_MS, Ordering::SeqCst);
        assert_eq!(
            gate.confirm_widening(Ticket(number), AnswerWay::HardwareKey),
            Ok(what)
        );
    }

    let read = on_disk.recent(20).unwrap();
    assert_eq!(read.damaged, 0);
    let words: Vec<&str> = read
        .entries
        .iter()
        .map(|entry| entry.tool.as_str())
        .collect();
    let wanted: Vec<&str> = all.iter().map(Widening::word).collect();
    assert_eq!(words, wanted);
    assert!(read.entries.iter().all(
        |entry| entry.role == "user" && entry.allowed_by.as_deref() == Some("yes_hardware_key")
    ));
}

/// Finding M1 of the review of 25 December 2026 for changes that wait for
/// their ticket on the thread: what the user took away after the yes is the
/// later word, whatever it is about. Fails if `begin_ticketed` takes the
/// moment of its own turn for the moment of the click, or if the grant can
/// be used once more afterwards.
#[test]
fn what_was_taken_away_after_the_yes_is_not_given_when_its_turn_comes() {
    let setup = setup();
    let isolate = |isolated| UserChange::Isolated { pane: 3, isolated };
    setup.gate.finish(setup.gate.begin(isolate(true)));
    setup.confirmed(1, Widening::IsolationLifted { pane: 3 });
    let yes = setup.gate.clicked();
    // The user isolates the pane again before the thread gets to the yes.
    setup.gate.finish(setup.gate.begin(isolate(true)));

    assert!(setup.gate.begin_ticketed(isolate(false), yes).is_none());
    assert!(setup.gate.is_isolated(3));
    let now = setup.gate.clicked();
    assert!(setup.gate.begin_ticketed(isolate(false), now).is_none());
    assert!(setup.gate.is_isolated(3));
}

/// The same for access and levels, whatever was switched off after the yes.
/// Fails if switching off does not count as a taking, or if
/// `set_settings_ticketed` does not ask.
#[test]
fn a_yes_to_a_level_is_void_once_something_was_switched_off() {
    let setup = setup();
    let mut less = setup.gate.settings();
    less.levels.navigate = false;
    setup.confirmed(1, Widening::LevelOn(Level::Run));
    let yes = setup.gate.clicked();
    setup.gate.set_settings(less);
    // As the thread makes it from what is on when its turn comes.
    let mut with_run = less;
    with_run.levels.run = true;

    assert!(!setup.gate.set_settings_ticketed(with_run, yes));
    assert_eq!(setup.gate.settings(), less);
    // Switching nothing off is no taking.
    setup.confirmed(2, Widening::LevelOn(Level::Run));
    let yes = setup.gate.clicked();
    setup.gate.set_settings(less);
    assert!(setup.gate.set_settings_ticketed(with_run, yes));
    assert_eq!(setup.gate.settings(), with_run);
}

/// GF-M4, the last step: the gate itself refuses what gives an AI more
/// without its ticket, whoever calls. Fails if one of the plain setters, or
/// `Gate::begin`, carries a widening out.
#[test]
fn the_plain_setters_give_nothing() {
    let setup = setup();
    let gate = &setup.gate;
    let before = gate.settings();
    let all = Levels {
        read: true,
        navigate: true,
        write: true,
        run: true,
    };
    gate.set_settings(AccessSettings {
        enabled: true,
        levels: all,
    });
    assert_eq!(gate.settings(), before);

    gate.set_isolated(3, true);
    gate.set_isolated(3, false);
    assert!(gate.is_isolated(3));
    assert!(!gate.finish(gate.begin(lifted(3))));
    assert!(gate.is_isolated(3));

    assert!(!gate.set_simple_commands(4, PaneSite::Local, true));
    assert!(!gate.simple_commands_unasked(4));

    assert!(gate.set_pane_level(4, Level::Read));
    assert!(!gate.set_pane_level(4, Level::Run));
    assert_eq!(gate.pane_levels().get(&4), Some(&Level::Read));

    let mode = DeveloperMode {
        on: true,
        ssh: true,
        ..DeveloperMode::default()
    };
    assert!(!gate.set_developer(mode));
    assert!(!gate.developer().on);
    assert!(!gate.set_pane_set(4, "any", true));

    // Switching off goes with what is refused beside it.
    gate.set_settings(AccessSettings {
        enabled: false,
        levels: all,
    });
    assert!(!gate.settings().enabled);
    assert_eq!(gate.settings().levels, before.levels);
    // And access stays off.
    gate.set_settings(before);
    assert!(!gate.settings().enabled);
}

/// The names that take a widening without a ticket are for tests and for
/// the test interface. Fails if the program calls one.
#[test]
fn the_program_never_goes_around_the_ticket() {
    use mimir_testkit::sources::{production_sources, program_crates, AtLeast};
    let crates = program_crates();
    let crates: Vec<&str> = crates.iter().map(String::as_str).collect();
    let sources = production_sources(
        &crates,
        AtLeast {
            files: 190,
            bytes: 2_300_000,
        },
    );
    let naming: Vec<&str> = sources
        .iter()
        .filter(|source| source.code.contains("_unticketed("))
        .map(|source| source.name.as_str())
        .collect();
    assert_eq!(
        naming,
        [
            "mimir-core/src/access/unticketed.rs",
            "mimir-ui/src/test_mode.rs"
        ]
    );
}
