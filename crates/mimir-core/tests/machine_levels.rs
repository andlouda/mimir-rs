//! A level the user switched off stays off (`docs/SPEC.md`, "Die Grundhaltung
//! dieses Rechners im Register"; `docs/VORLAGEN-BAUPLAN.md`, V2): over a
//! restart, in every state of the vault, and in another window also where it
//! was given back there. Each order of clicks ends in a real restart.

mod takings;

use std::sync::Arc;

use mimir_core::access::{AccessSettings, ClientInfo, Gate, Role, Service, Widening};
use mimir_core::access::{AnswerWay, Ticket, MACHINE_LEVEL_OFF, STANDING_HELD};
use mimir_core::limits::MachineItem;
use mimir_core::seal::Seals;
use mimir_core::store::Store;
use mimir_proto::control::{Level, Levels, RefusalCode, ServerMessage, Tool};
use takings::{Setup, Vault, EVERY_VAULT};

const LEVEL_2: MachineItem = MachineItem::Level(Level::Navigate);
const LEVEL_4: MachineItem = MachineItem::Level(Level::Run);

const LEVEL_1_ALONE: Levels = Levels {
    read: true,
    navigate: false,
    write: false,
    run: false,
};

const ALL: Levels = Levels {
    read: true,
    navigate: true,
    write: true,
    run: true,
};

/// A window that has every level on, with the register read where it can be.
fn begun(setup: &Setup) -> Gate {
    let gate = setup.start();
    gate.settle_seals();
    assert_eq!(gate.settings().levels, ALL, "{:?}", setup.vault);
    gate
}

fn without_navigate() -> Levels {
    Levels {
        navigate: false,
        ..ALL
    }
}

/// Fails if the switch lives in the run alone, for each state of the vault.
#[test]
fn a_level_switched_off_is_off_after_a_restart() {
    for vault in EVERY_VAULT {
        let mut setup = Setup::new(vault);
        let gate = begun(&setup);
        setup.lock_if_locked();
        let mut less = gate.settings();
        less.levels.navigate = false;
        gate.set_settings(less);
        assert_eq!(gate.settings().levels, without_navigate(), "{vault:?}");
        drop(gate);

        // The new run has every level on by itself.
        let gate = setup.restart_whole();
        assert!(!gate.settings().levels.navigate, "{vault:?}");
        setup.open_again();
        gate.settle_seals();
        assert_eq!(gate.settings().levels, without_navigate(), "{vault:?}");
    }
}

/// The user switches access off while a level is held back only because the
/// register was not read. Fails if that click takes the level for good.
#[test]
fn switching_something_else_says_nothing_about_a_level_held_back() {
    let mut setup = Setup::new(Vault::Locked);
    drop(begun(&setup));
    setup.lock_if_locked();
    let gate = setup.restart_whole();
    assert_eq!(gate.settings().levels, LEVEL_1_ALONE);
    gate.set_settings(AccessSettings {
        enabled: false,
        ..gate.settings()
    });
    setup.open_again();
    assert!(!gate.settings().enabled);
    assert_eq!(gate.settings().levels, ALL);
}

/// Fails if giving a level back in the register turns it on in a run.
#[test]
fn the_register_never_switches_a_level_on() {
    for vault in [Vault::Open, Vault::Absent] {
        let setup = Setup::new(vault);
        let gate = begun(&setup);
        gate.take_on_machine(&[LEVEL_2, LEVEL_4]);
        assert!(gate.give_on_machine_unticketed(&[LEVEL_2, LEVEL_4], gate.clicked()));
        let levels = gate.settings().levels;
        assert!(!levels.navigate && !levels.run, "{vault:?}");
        drop(gate);

        // A run as the program begins it: 3 and 4 are off, whatever is kept.
        let gate = Gate::new(Arc::new(takings::Window), setup.log.clone());
        gate.use_seals(Setup::seals_of(vault, &setup.place, &setup.store));
        gate.use_store(setup.store.clone(), setup.directory.path().to_owned());
        assert_eq!(gate.settings(), AccessSettings::default(), "{vault:?}");
    }
}

/// Another window over the same vault and the same directory.
fn another(setup: &Setup) -> Gate {
    let place = setup.place.another_window();
    place.unlock();
    let store = Arc::new(Store::open(setup.directory.path()).unwrap());
    let gate = Gate::with_clock(Arc::new(takings::Window), setup.log.clone(), || 1_000_000);
    gate.use_seals(Seals::new(place));
    gate.use_store(store, setup.directory.path().to_owned());
    gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: ALL,
    });
    gate
}

/// Taken in window B and given back there: in A, which had it on, it is off.
/// Once with a call in A in between, once without. Fails, without the call, if
/// the count of the takings is not compared.
#[test]
fn a_level_given_in_one_window_does_not_come_back_in_another() {
    for looked_at in [true, false] {
        let mut setup = Setup::new(Vault::Open);
        let here = begun(&setup);
        let there = another(&setup);
        let mut less = there.settings();
        less.levels.run = false;
        there.set_settings(less);
        if looked_at {
            assert!(!here.settings().levels.run);
        }
        there.set_settings_unticketed(AccessSettings {
            enabled: true,
            levels: ALL,
        });
        assert!(there.settings().levels.run, "given there");
        assert!(!here.settings().levels.run, "looked at: {looked_at}");
        // The user's own click here has it on again.
        here.set_settings_unticketed(AccessSettings {
            enabled: true,
            levels: ALL,
        });
        assert!(here.settings().levels.run && there.settings().levels.run);
        drop((here, there));
        assert_eq!(
            setup.restart_whole().settings().levels,
            ALL,
            "nothing is taken"
        );
    }
}

fn client() -> ClientInfo {
    ClientInfo {
        role: Role::Mcp,
        name: "test".to_owned(),
    }
}

/// Every tool above level 1 is refused for its level, whether it names a pane
/// or not.
async fn only_level_1_answers(gate: &Gate, when: &str) {
    for tool in Tool::NAMES.iter().copied().filter_map(Tool::plain) {
        let (name, level) = (tool.name(), tool.level());
        let answer = gate.call(&client(), 1, tool).await;
        let refused = matches!(
            answer,
            ServerMessage::Refused {
                code: RefusalCode::Level,
                ..
            }
        );
        assert_eq!(refused, level != Level::Read, "{when}: {name}: {answer:?}");
    }
}

/// Fails if the register is asked only for tools that name a pane.
#[tokio::test]
async fn with_the_vault_locked_since_the_start_nothing_above_level_1_runs() {
    let mut setup = Setup::new(Vault::Locked);
    drop(begun(&setup));
    setup.lock_if_locked();
    let gate = setup.restart_whole();
    only_level_1_answers(&gate, "locked").await;
    let ServerMessage::Access { levels, .. } =
        gate.call(&client(), 1, Tool::CurrentAccess {}).await
    else {
        panic!("no answer");
    };
    assert_eq!(levels, LEVEL_1_ALONE, "a client is told what holds");
    setup.open_again();
    assert_eq!(gate.settings().levels, ALL);
}

/// The file with the register goes. Fails if a loss gives anything.
#[tokio::test]
async fn an_unreadable_register_leaves_level_1_for_every_tool() {
    let mut setup = Setup::new(Vault::Open);
    drop(begun(&setup));
    setup
        .place
        .take_away(mimir_core::limits::register::LIMITS_NAME);
    let gate = setup.restart_whole();
    only_level_1_answers(&gate, "gone").await;
}

/// The user's ticket is asked for a level as ever, and gives it back in the
/// register too. Fails if a level switched on again is off after a restart.
#[test]
fn a_level_switched_on_with_its_ticket_is_given_back_for_good() {
    let mut setup = Setup::new(Vault::Open);
    let gate = begun(&setup);
    let mut settings = gate.settings();
    settings.levels.navigate = false;
    gate.set_settings(settings);
    settings.levels.navigate = true;
    assert!(
        !gate.set_settings_ticketed(settings, gate.clicked()),
        "no ticket"
    );
    assert!(!gate.settings().levels.navigate);

    // The clock of these gates stands still, so the ticket would never have
    // stood long enough: refused, and nothing is on.
    assert!(gate.ask_to_widen(Ticket(1), Widening::LevelOn(Level::Navigate)));
    assert!(gate.confirm_widening(Ticket(1), AnswerWay::Click).is_err());
    assert!(!gate.set_settings_ticketed(settings, gate.clicked()));

    gate.set_settings_unticketed(settings);
    assert!(gate.settings().levels.navigate);
    drop(gate);
    assert_eq!(setup.restart_whole().settings().levels, ALL);
}

/// Fails if a taking is not in the log, or stands there twice.
#[test]
fn a_level_that_goes_off_has_one_line_in_the_log() {
    let setup = Setup::new(Vault::Open);
    let gate = begun(&setup);
    let mut less = gate.settings();
    less.levels.run = false;
    gate.set_settings(less);
    gate.set_settings(less);
    assert!(
        !setup.said().contains(&MACHINE_LEVEL_OFF),
        "never at the click"
    );
    gate.log_machine_takings();
    gate.log_machine_takings();
    let said = setup.said();
    let lines = said.iter().filter(|word| **word == MACHINE_LEVEL_OFF);
    assert_eq!(lines.count(), 1, "{said:?}");
}

const LEVEL_1: MachineItem = MachineItem::Level(Level::Read);

/// Finding M3 of the review of `w-p1c`: a restart before the vault is opened,
/// and a loss of the register, gave level 1 back. Fails if nothing but the
/// register knows that it is off.
#[test]
fn level_1_switched_off_stays_off_while_nothing_can_be_read() {
    let mut setup = Setup::new(Vault::Locked);
    let gate = begun(&setup);
    gate.take_on_machine(&[LEVEL_1]);
    setup.lock_if_locked();
    let gate = setup.restart_whole();
    assert!(!gate.settings().levels.read, "never opened since the start");
    setup.open_again();
    assert!(!gate.settings().levels.read);

    // Given back it is given back there too.
    assert!(gate.give_on_machine_unticketed(&[LEVEL_1], gate.clicked()));
    setup.lock_if_locked();
    assert!(setup.restart_whole().settings().levels.read);

    for (vault, harm) in [(Vault::Open, true), (Vault::Absent, false)] {
        let mut setup = Setup::new(vault);
        begun(&setup).take_on_machine(&[LEVEL_1]);
        if harm {
            setup
                .place
                .take_away(mimir_core::limits::register::LIMITS_NAME);
        } else {
            let kept = setup.directory.path().join(mimir_core::seal::BESIDE_KIND);
            std::fs::remove_dir_all(kept).unwrap();
        }
        let gate = setup.restart_whole();
        assert!(!gate.settings().levels.read, "{vault:?}: after a loss");
    }
}

/// A run that never switched level 1 off has it, and a register that reads is
/// believed over the note.
#[test]
fn the_note_about_level_1_never_outlives_the_register() {
    let mut setup = Setup::new(Vault::Locked);
    let gate = begun(&setup);
    gate.take_on_machine(&[LEVEL_2]);
    setup.lock_if_locked();
    let gate = setup.restart_whole();
    assert_eq!(gate.settings().levels, LEVEL_1_ALONE);
    // Somebody says so in its place: it bars, until the vault is open.
    setup.plant(
        mimir_core::seal::HELD_KIND,
        "11a1750be51de07e11a1750be51de083",
        &serde_json::json!({"kind": "limits_level_1", "entry": "off"}),
    );
    assert!(!gate.settings().levels.read);
    setup.open_again();
    assert!(gate.settings().levels.read);
}

/// Takes nothing while it is full.
#[derive(Default)]
struct FullLog {
    full: std::sync::atomic::AtomicBool,
    said: std::sync::Mutex<Vec<&'static str>>,
    missing: std::sync::atomic::AtomicU64,
}

impl mimir_core::audit::AuditSink for FullLog {
    fn missing(&self) {
        let one = std::sync::atomic::Ordering::SeqCst;
        self.missing.fetch_add(1, one);
    }

    fn record(
        &self,
        entry: &mimir_core::audit::AuditEntry,
    ) -> Result<(), mimir_core::audit::AuditError> {
        if self.full.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(mimir_core::audit::AuditError);
        }
        self.said.lock().unwrap().push(entry.tool);
        Ok(())
    }
}

/// Fails if a taking the log refused once is never said, or if the window does
/// not hear that its line is missing, or hears it again at every try.
#[test]
fn a_taking_the_log_refused_is_said_at_the_next_turn() {
    let log = Arc::new(FullLog::default());
    let gate = Gate::new(Arc::new(takings::Window), log.clone());
    log.full.store(true, std::sync::atomic::Ordering::SeqCst);
    gate.take_on_machine(&[LEVEL_2, LEVEL_4]);
    let missing = || log.missing.load(std::sync::atomic::Ordering::SeqCst);
    let before = missing();
    for _ in 0..3 {
        gate.log_machine_takings();
        assert_eq!(missing(), before + 2, "each once");
    }
    log.full.store(false, std::sync::atomic::Ordering::SeqCst);
    gate.log_machine_takings();
    gate.log_machine_takings();
    assert_eq!(*log.said.lock().unwrap(), [MACHINE_LEVEL_OFF; 2]);
}

/// What the log says was taken on the machine, sorted: the word, and the level.
fn lines_of_takings(setup: &Setup) -> Vec<(&'static str, Option<u8>)> {
    let mut lines = setup.log.lines.lock().unwrap().clone();
    lines.retain(|(word, _)| [MACHINE_LEVEL_OFF, STANDING_HELD].contains(word));
    lines.sort_unstable();
    lines
}

/// `lines`, and one more for everything there is to take.
fn and_one_each(mut lines: Vec<(&'static str, Option<u8>)>) -> Vec<(&'static str, Option<u8>)> {
    lines.extend((1..=4).map(|level| (MACHINE_LEVEL_OFF, Some(level))));
    lines.push((STANDING_HELD, None));
    lines.sort_unstable();
    lines
}

/// The vault was not open since the start, so every level above 1 counts as
/// taken and the approvals rest. The user takes them all the same, and each
/// has its line; a second click has none, and neither has the opening. Fails
/// if what only counts as taken is held for something the user said before.
#[test]
fn what_is_taken_before_the_vault_was_opened_has_its_line() {
    let mut setup = Setup::new(Vault::Locked);
    drop(begun(&setup));
    setup.lock_if_locked();
    let gate = setup.restart_whole();
    assert_eq!(gate.settings().levels, LEVEL_1_ALONE);
    let before = lines_of_takings(&setup);

    gate.take_on_machine(&MachineItem::ALL);
    gate.log_machine_takings();
    let after = and_one_each(before);
    assert_eq!(lines_of_takings(&setup), after);

    gate.take_on_machine(&MachineItem::ALL);
    gate.log_machine_takings();
    assert_eq!(lines_of_takings(&setup), after, "nothing new to say");

    setup.open_again();
    gate.settle_seals();
    gate.log_machine_takings();
    assert_eq!(lines_of_takings(&setup), after, "said once");
    gate.take_on_machine(&MachineItem::ALL);
    gate.log_machine_takings();
    assert_eq!(lines_of_takings(&setup), after, "the vault knows it now");
}

/// With the vault open the register says of each item that nobody took it. Fails
/// if an item without a word counts as said.
#[test]
fn what_nobody_took_before_has_its_line_with_the_vault_open() {
    let setup = Setup::new(Vault::Open);
    let gate = begun(&setup);
    let before = lines_of_takings(&setup);
    gate.take_on_machine(&MachineItem::ALL);
    gate.log_machine_takings();
    assert_eq!(lines_of_takings(&setup), and_one_each(before));
}

/// The same where the register is lost: what counts as taken then was said by
/// nobody.
#[test]
fn what_is_taken_with_the_register_lost_has_its_line() {
    let mut setup = Setup::new(Vault::Open);
    drop(begun(&setup));
    setup
        .place
        .take_away(mimir_core::limits::register::LIMITS_NAME);
    let gate = setup.restart_whole();
    let before = lines_of_takings(&setup);
    gate.take_on_machine(&MachineItem::ALL);
    gate.log_machine_takings();
    assert_eq!(lines_of_takings(&setup), and_one_each(before));
}
