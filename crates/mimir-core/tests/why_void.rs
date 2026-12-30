//! A yes that came to nothing says why (`docs/SPEC.md`, "Jede Ursache hat ihre
//! eigene Meldung und eine Zeile im Protokoll"; report of the owner of 30
//! December 2026). Each test makes one cause, says yes the way the program does
//! (`mimir_ui::access::GateWork`), and looks that nothing was given and that the
//! reason is that cause. What holds every yes up is in `two_windows_yes`.
//!
//! The clock is the test's: a number it moves.

mod takings;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use mimir_core::access::{
    AccessSettings, Allows, AnswerWay, Clicked, DeveloperSwitch, Gate, PaneSession, PaneSite,
    PresetOpened, Ticket, UserChange, Void, VoidReason, Widening, RULE_KIND, WIDENING_PATIENCE_MS,
    WIDENING_REST_MS,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditLog, AuditSink, VoidDetails, YES_VOID};
use mimir_core::data_place::DataPlace;
use mimir_core::limits::register::LIMITS_NAME;
use mimir_core::limits::MachineItem;
use mimir_core::seal::{MemorySeals, Seals, INDEX_NAME};
use mimir_core::sets::{MAX_PANE_SETS, MAX_RULES};
use mimir_core::store::Store;
use mimir_proto::control::{Level, Levels};
use takings::{Window, MADE, SESSION};

/// Takes every entry, or none while it is full.
#[derive(Default)]
struct Log {
    full: AtomicBool,
}

impl AuditSink for Log {
    fn record(&self, _entry: &AuditEntry) -> Result<(), AuditError> {
        if self.full.load(Ordering::SeqCst) {
            return Err(AuditError);
        }
        Ok(())
    }
}

struct Setup {
    directory: tempfile::TempDir,
    vault: Arc<MemorySeals>,
    log: Arc<Log>,
    now: Arc<AtomicU64>,
    tickets: AtomicU64,
    gate: Gate,
    set: String,
}

const LEVELS_1_AND_2: Levels = Levels {
    read: true,
    navigate: true,
    write: false,
    run: false,
};

/// A window over these files, with pane 1 in its session.
fn window(
    directory: &tempfile::TempDir,
    vault: &Arc<MemorySeals>,
    log: &Arc<Log>,
    now: &Arc<AtomicU64>,
) -> Gate {
    let clock = now.clone();
    let clock = move || clock.load(Ordering::SeqCst);
    let gate = Gate::with_clock(Arc::new(Window), log.clone(), clock);
    gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: LEVELS_1_AND_2,
    });
    gate.use_seals(Seals::new(vault.clone()));
    let store = Arc::new(Store::open(directory.path()).unwrap());
    gate.use_store(store, directory.path().to_owned());
    gate.set_pane_session(
        1,
        PaneSession {
            profile: None,
            session: SESSION.to_owned(),
            created: MADE,
        },
    );
    gate.settle_seals();
    gate
}

/// An open vault, a set of approvals that is on nowhere, and pane 1 at level 1.
fn setup() -> Setup {
    let directory = tempfile::tempdir().unwrap();
    let vault = MemorySeals::open();
    let log = Arc::new(Log::default());
    let now = Arc::new(AtomicU64::new(1_766_160_000_000));
    let gate = window(&directory, &vault, &log, &now);
    let set = gate.add_set(gate.clicked(), "Mine").expect("a set");
    gate.finish(gate.begin(UserChange::PaneLevel {
        pane: 1,
        highest: Level::Read,
    }));
    assert_eq!(gate.pane_level(1), Level::Read);
    Setup {
        directory,
        vault,
        log,
        now,
        tickets: AtomicU64::new(0),
        gate,
        set,
    }
}

impl Setup {
    /// One change of each kind that gives an AI more.
    fn changes(&self) -> [UserChange; KINDS] {
        [
            UserChange::SimpleCommands {
                pane: 1,
                site: PaneSite::Local,
                on: true,
            },
            UserChange::PaneLevel {
                pane: 1,
                highest: Level::Write,
            },
            UserChange::PaneSet {
                pane: 1,
                set: self.set.clone(),
                on: true,
            },
            UserChange::DeveloperSwitch(DeveloperSwitch::Mode, true),
        ]
    }

    fn asked(&self, what: Widening) -> Ticket {
        let ticket = Ticket(self.tickets.fetch_add(1, Ordering::SeqCst) + 1);
        assert!(self.gate.ask_to_widen(ticket, what));
        ticket
    }

    fn later(&self, ms: u64) {
        self.now.fetch_add(ms, Ordering::SeqCst);
    }

    /// The user confirms all this change gives.
    fn confirms(&self, change: &UserChange) {
        let wanted = self.gate.widenings_of(change);
        assert!(!wanted.is_empty(), "{change:?} gives nothing");
        for what in wanted {
            self.confirms_one(what);
        }
    }

    fn confirms_one(&self, what: Widening) {
        let ticket = self.asked(what);
        self.later(WIDENING_REST_MS);
        let taken = self.gate.confirm_widening(ticket, AnswerWay::Click);
        assert!(taken.is_ok(), "{taken:?}");
    }

    /// Carries it out as `GateWork` does. Why not, if nothing came of it.
    fn carries_out(&self, change: UserChange, clicked: Clicked) -> Result<(), Void> {
        if let Some(begun) = self.gate.begin_ticketed(change.clone(), clicked) {
            self.gate.finish(begun);
            if !self.gate.widens(&change) {
                return Ok(());
            }
        }
        Err(self.gate.take_void_or(clicked))
    }

    /// Level 3 is switched on, as `GateWork::switch` does it.
    fn switches_write_on(&self) -> Result<(), Void> {
        let clicked = self.gate.clicked();
        let mut settings = self.gate.settings();
        settings.levels.write = true;
        if self.gate.set_settings_ticketed(settings, clicked) {
            assert!(self.gate.settings().levels.write);
            return Ok(());
        }
        assert!(!self.gate.settings().levels.write, "it stays off");
        Err(self.gate.take_void_or(clicked))
    }
}

/// How many kinds of changes there are ([`Setup::changes`]).
const KINDS: usize = 4;

/// For each kind of change in a setup of its own: the user confirms it, `before`
/// happens, the window takes the moment of the click, `after` happens, and the
/// change is carried out.
fn each_is_void(expected: VoidReason, before: impl Fn(&Setup), after: impl Fn(&Setup)) {
    for kind in 0..KINDS {
        let one = setup();
        let change = one.changes()[kind].clone();
        one.confirms(&change);
        before(&one);
        let clicked = one.gate.clicked();
        after(&one);
        let Err(why) = one.carries_out(change.clone(), clicked) else {
            panic!("{change:?} was carried out");
        };
        assert_eq!(why.reason, expected, "{change:?}: {why:?}");
        assert!(one.gate.take_void().is_none(), "said once");
    }
}

fn each_is_void_for(expected: VoidReason, after: impl Fn(&Setup)) {
    each_is_void(expected, |_| {}, after);
}

/// Fails if the tests below would pass for changes that never work.
#[test]
fn each_kind_is_carried_out_where_nothing_is_in_the_way() {
    for kind in 0..KINDS {
        let one = setup();
        let change = one.changes()[kind].clone();
        one.confirms(&change);
        let done = one.carries_out(change.clone(), one.gate.clicked());
        assert_eq!(done, Ok(()), "{change:?}");
        assert!(one.gate.take_void().is_none());
    }
    let one = setup();
    one.confirms_one(Widening::LevelOn(Level::Write));
    assert_eq!(one.switches_write_on(), Ok(()));
}

/// Fails if a change says anything else than that the vault is locked, or gone.
#[test]
fn a_vault_that_is_not_open_is_the_reason() {
    each_is_void(VoidReason::VaultLocked, |one| one.vault.lock(), |_| {});
    let goes = |one: &Setup| {
        one.vault.move_away();
        // The window has looked since: an end of the vault it does not know of
        // is something another window did.
        let _ = one.gate.settings();
        let _ = one.gate.machine_in_force();
    };
    each_is_void(VoidReason::VaultGone, goes, |_| {});
}

/// The report: a run in which the vault was not opened yet. Every level above 1
/// counts as taken on the machine then. Fails if `Gate::give_on_machine_in_turn`
/// does not say why it gives none back.
#[test]
fn a_level_waits_for_a_vault_nobody_opened_since_the_start() {
    let first = setup();
    first.vault.lock();
    let gate = window(&first.directory, &first.vault, &first.log, &first.now);
    let one = Setup {
        gate,
        tickets: AtomicU64::new(0),
        ..first
    };
    for _ in 0..3 {
        one.confirms_one(Widening::LevelOn(Level::Write));
        let why = one.switches_write_on().expect_err("the vault is locked");
        assert_eq!(why.reason, VoidReason::VaultLocked);
    }
    // The next step the window names helps.
    one.vault.unlock();
    one.gate.settle_seals();
    one.confirms_one(Widening::LevelOn(Level::Write));
    assert_eq!(one.switches_write_on(), Ok(()));
}

/// What the page "AI" says before it asks. Fails if a level is asked about whose
/// yes could only come to nothing, or if one is held back that the register was
/// read to leave alone.
#[test]
fn the_levels_that_wait_are_told_before_the_question() {
    let waiting = |gate: &Gate| {
        let wait = gate.levels_wait()?;
        let levels = Level::ALL.into_iter();
        let levels: Vec<Level> = levels.filter(|level| wait.levels.allows(*level)).collect();
        Some((levels, wait.why))
    };
    let first = setup();
    assert_eq!(waiting(&first.gate), None, "the vault is open");
    // It was read in this run: nothing is taken, and level 3 goes on.
    first.vault.lock();
    assert_eq!(waiting(&first.gate), None);
    first.confirms_one(Widening::LevelOn(Level::Write));
    assert_eq!(first.switches_write_on(), Ok(()));
    // Taken while it is locked, it can only be given back in the vault.
    first
        .gate
        .take_on_machine(&[MachineItem::Level(Level::Write)]);
    let locked = |levels: &[Level]| Some((levels.to_vec(), VoidReason::VaultLocked));
    assert_eq!(waiting(&first.gate), locked(&[Level::Write]));
    first.vault.unlock();
    first.gate.settle_seals();
    assert_eq!(waiting(&first.gate), None);

    // A run in which it was not opened yet: nobody can tell of any above 1.
    first.vault.lock();
    let next = window(&first.directory, &first.vault, &first.log, &first.now);
    let above_1 = [Level::Navigate, Level::Write, Level::Run];
    assert_eq!(waiting(&next), locked(&above_1));
    first.vault.unlock();
    next.settle_seals();
    assert_eq!(waiting(&next), None);
}

/// The place for data cannot be used in this run. Fails if the switch is said to have
/// worked and the level stays off, as it was.
#[test]
fn a_level_without_a_place_for_data_is_told() {
    let settings = AccessSettings {
        enabled: false,
        levels: Levels {
            write: true,
            ..LEVELS_1_AND_2
        },
    };
    let now = Arc::new(AtomicU64::new(1_000_000));
    let clock = now.clone();
    let gate = Gate::with_clock(Arc::new(Window), Arc::new(Log::default()), move || {
        clock.load(Ordering::SeqCst)
    });
    // A file stands where the directory should be.
    let file = tempfile::NamedTempFile::new().unwrap();
    let place = DataPlace::of_program(Some(file.path()));
    gate.use_place(&place);
    assert!(gate.data_unusable());
    let wait = gate.levels_wait().map(|wait| wait.why);
    assert_eq!(wait, Some(VoidReason::NoPlace));
    let clicked = gate.clicked();
    for (nth, level) in [Level::Navigate, Level::Write].into_iter().enumerate() {
        let ticket = Ticket(nth as u64 + 1);
        assert!(gate.ask_to_widen(ticket, Widening::LevelOn(level)));
        now.fetch_add(WIDENING_REST_MS, Ordering::SeqCst);
        gate.confirm_widening(ticket, AnswerWay::Click).unwrap();
    }
    assert!(!gate.set_settings_ticketed(settings, clicked));
    assert_eq!(gate.take_void_or(clicked).reason, VoidReason::NoPlace);
    assert!(!gate.settings().levels.write);
}

/// Fails if one set more than can be is said to be a mistake of the user's yes.
#[test]
fn a_pane_with_as_many_sets_as_can_be_says_so() {
    let one = setup();
    let on = |set: &str| UserChange::PaneSet {
        pane: 1,
        set: set.to_owned(),
        on: true,
    };
    for number in 0..=MAX_PANE_SETS {
        let set = one
            .gate
            .add_set(one.gate.clicked(), &format!("Set {number}"));
        let change = on(&set.expect("a set"));
        one.confirms(&change);
        let said = one.carries_out(change, one.gate.clicked());
        let said = said.map_err(|void| void.reason);
        let expected = if number < MAX_PANE_SETS {
            Ok(())
        } else {
            Err(VoidReason::SetsFull)
        };
        assert_eq!(said, expected, "{number}");
    }
}

/// The directory of the data takes no lock: here it is not there any more, which
/// is what a program can make of it without a file system that knows no locks.
/// Fails if somebody is said to hold it, or if the error is lost.
#[test]
fn a_directory_that_takes_no_lock_is_not_a_held_one() {
    let one = setup();
    one.confirms_one(Widening::LevelOn(Level::Write));
    let (data, away) = (
        one.directory.path(),
        one.directory.path().with_extension("away"),
    );
    std::fs::rename(data, &away).unwrap();
    let said = one.switches_write_on();
    std::fs::rename(&away, data).unwrap();
    let void = said.expect_err("nothing is given");
    assert_eq!(void.reason, VoidReason::NoLock, "{void:?}");
    let trouble = void.trouble.expect("what the system said");
    assert_eq!(trouble.kind, std::io::ErrorKind::NotFound);
}

/// Fails if a yes that worked, or one nobody can explain, is given a cause.
#[test]
fn what_nobody_can_explain_is_said_so() {
    let one = setup();
    let clicked = one.gate.clicked();
    let void = one.gate.take_void_or(clicked);
    assert_eq!(void.reason, VoidReason::Unknown);
}

/// Fails if a register or an index that does not read is said to be a locked
/// vault, which no opening helps.
#[test]
fn what_does_not_read_in_an_open_vault_is_named() {
    for (name, expected) in [
        (LIMITS_NAME, VoidReason::RegisterUnreadable),
        (INDEX_NAME, VoidReason::SealsUnreadable),
    ] {
        let first = setup();
        first.vault.take_away(name);
        let gate = window(&first.directory, &first.vault, &first.log, &first.now);
        let one = Setup {
            gate,
            tickets: AtomicU64::new(0),
            ..first
        };
        one.confirms_one(Widening::LevelOn(Level::Write));
        let why = one.switches_write_on().expect_err("nothing is given");
        assert_eq!(why.reason, expected);
    }
}

/// The log takes the entry of the yes and not that of the change. Fails if
/// something is given without its entry, or if nobody hears that it is the log.
#[test]
fn a_change_the_log_does_not_take_names_the_log() {
    each_is_void_for(VoidReason::LogRefused, |one| {
        one.log.full.store(true, Ordering::SeqCst);
    });
}

/// The log does not take the yes itself: nothing is granted. Fails if the change
/// that follows says that nobody confirmed it.
#[test]
fn a_yes_the_log_does_not_take_is_the_reason_of_its_change() {
    let one = setup();
    let ticket = one.asked(Widening::LevelOn(Level::Write));
    one.later(WIDENING_REST_MS);
    one.log.full.store(true, Ordering::SeqCst);
    assert!(one.gate.confirm_widening(ticket, AnswerWay::Click).is_err());
    one.log.full.store(false, Ordering::SeqCst);
    let why = one.switches_write_on().expect_err("nothing was granted");
    assert_eq!(why.reason, VoidReason::LogRefused);
    // It was the reason of that one alone.
    let why = one.switches_write_on().expect_err("nothing was granted");
    assert_eq!(why.reason, VoidReason::NotConfirmed);
}

/// Fails if a "no" of this window and one of another are said to be the same.
#[test]
fn a_no_after_the_click_says_in_which_window() {
    let isolated = || UserChange::Isolated {
        pane: 9,
        isolated: true,
    };
    each_is_void_for(VoidReason::TakenHere, |one| {
        one.gate.finish(one.gate.begin(isolated()));
    });
    each_is_void_for(VoidReason::TakenElsewhere, |one| {
        let vault = one.vault.another_window();
        vault.unlock();
        let other = window(&one.directory, &vault, &one.log, &one.now);
        other.finish(other.begin(isolated()));
    });
}

/// A yes is good for ten seconds, a question for a minute. Fails if either is
/// said to be a missing confirmation, or without the times.
#[test]
fn what_came_too_late_is_said_so() {
    each_is_void_for(VoidReason::ConfirmedTooLongAgo, |one| one.later(10_001));

    let one = setup();
    let ticket = one.asked(Widening::LevelOn(Level::Write));
    one.later(WIDENING_PATIENCE_MS + 1);
    assert!(one.gate.confirm_widening(ticket, AnswerWay::Click).is_err());
    let why = one.switches_write_on().expect_err("nothing was granted");
    assert_eq!(why.reason, VoidReason::QuestionTooOld);
    let times = (WIDENING_PATIENCE_MS, WIDENING_PATIENCE_MS + 1);
    assert_eq!(why.counts, Some(times));
}

/// Simple commands cannot go on in an isolated pane, nor on a host without the
/// developer mode. Fails if the user is told to confirm it once more.
#[test]
fn a_pane_that_does_not_take_it_is_named() {
    let on_a_host = UserChange::SimpleCommands {
        pane: 2,
        site: PaneSite::Ssh,
        on: true,
    };
    let one = setup();
    one.confirms(&on_a_host);
    let why = one.carries_out(on_a_host, one.gate.clicked());
    assert_eq!(why.unwrap_err().reason, VoidReason::HostNotFree);

    let one = setup();
    let isolated = UserChange::Isolated {
        pane: 1,
        isolated: true,
    };
    one.gate.finish(one.gate.begin(isolated));
    let simple = one.changes()[0].clone();
    one.confirms(&simple);
    let why = one.carries_out(simple, one.gate.clicked());
    assert_eq!(why.unwrap_err().reason, VoidReason::PaneNotOpen);
}

/// The vault takes no write any more. Fails if a level the user had taken on the
/// machine goes on, a rule counts without its seal, or the vault is not named.
#[test]
fn a_vault_that_takes_no_write_is_named() {
    let one = setup();
    one.gate
        .take_on_machine(&[MachineItem::Level(Level::Write)]);
    one.vault.set_refuse_writes(true);
    one.confirms_one(Widening::LevelOn(Level::Write));
    let why = one.switches_write_on().expect_err("not written");
    assert_eq!(why.reason, VoidReason::RegisterNotWritten);

    let rule = Allows::Host("example.org".to_owned());
    assert!(!one.gate.add_rule(&rule));
    assert!(one.gate.rules().is_empty());
    let why = one.gate.take_void().map(|void| void.reason);
    assert_eq!(why, Some(VoidReason::SealNotMade));
}

/// The directory of the rules takes no file. Fails if the place or what the
/// system said is lost on the way. Not as root.
#[test]
fn an_entry_that_cannot_be_written_names_the_place_and_the_error() {
    use std::os::unix::fs::PermissionsExt;
    let one = setup();
    assert!(one.gate.add_rule(&Allows::Tool("focus_pane".to_owned())));
    let place = one.directory.path().join(RULE_KIND);
    let mode = |mode| {
        std::fs::set_permissions(&place, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    mode(0o500);
    let added = one.gate.add_rule(&Allows::Host("example.org".to_owned()));
    let why = one.gate.take_void();
    mode(0o700);
    assert!(!added);
    let why = why.expect("a reason");
    assert_eq!(why.reason, VoidReason::EntryNotWritten);
    assert!(why.place.is_some_and(|named| named.ends_with(RULE_KIND)));
    let trouble = why.trouble.expect("what the system said");
    assert_eq!(trouble.kind, std::io::ErrorKind::PermissionDenied);
    assert!(trouble.os_error.is_some());
}

/// A preset says "something changed" for everything. Fails if the reason of its
/// yes is not the one of the gate.
#[test]
fn a_yes_to_a_preset_nobody_asks_about_has_a_reason() {
    let one = setup();
    let opened = one
        .gate
        .open_preset(Ticket(7), AnswerWay::Click, one.gate.clicked());
    assert_eq!(opened, PresetOpened::Overtaken);
    let why = one.gate.take_void().map(|void| void.reason);
    assert_eq!(why, Some(VoidReason::QuestionUnknown));
}

/// Fails if the reason of a yes on one thread is told for one on another.
#[test]
fn a_reason_stays_with_the_thread_of_its_yes() {
    let one = setup();
    one.vault.lock();
    let simple = one.changes()[0].clone();
    one.confirms(&simple);
    let begun = one.gate.begin_ticketed(simple, one.gate.clicked());
    assert!(!one.gate.finish(begun.expect("begun")));
    std::thread::scope(|scope| {
        let elsewhere = scope.spawn(|| one.gate.take_void());
        assert_eq!(elsewhere.join().unwrap(), None);
    });
    let why = one.gate.take_void().map(|void| void.reason);
    assert_eq!(why, Some(VoidReason::VaultLocked));
}

/// Fails if the line of a yes that came to nothing loses the error, the place or
/// the numbers, or if the log takes a word that is no reason or a place that is
/// none.
#[test]
fn the_log_keeps_the_reason_with_its_error() {
    let directory = tempfile::tempdir().unwrap();
    let log = AuditLog::open(&directory.path().join("log")).unwrap();
    let denied = std::io::Error::from_raw_os_error(13);
    let mut written = Vec::new();
    for reason in VoidReason::ALL {
        let void = Void {
            place: Some("/data/of/mimir".into()),
            trouble: Some((&denied).into()),
            counts: Some((3, 4)),
            ..(*reason).into()
        };
        let details = VoidDetails::of(&void);
        log.record_void(1, &details).unwrap();
        assert_eq!(details.reason(), Some(*reason));
        written.push(details);
    }
    let recent = log.recent(100).unwrap();
    assert_eq!(recent.damaged, 0);
    assert!(recent.entries.iter().all(|entry| entry.tool == YES_VOID));
    let read: Vec<VoidDetails> = (recent.entries.into_iter())
        .map(|entry| entry.void.expect("why"))
        .collect();
    assert_eq!(read, written);
    assert_eq!(read[0].place.as_deref(), Some("/data/of/mimir"));
    assert_eq!(read[0].kind.as_deref(), Some("permission_denied"));
    assert_eq!(read[0].os_error, Some(13));
    assert_eq!((read[0].expected, read[0].found), (Some(3), Some(4)));

    let bad = |change: fn(&mut VoidDetails)| {
        let mut details = written[0].clone();
        change(&mut details);
        assert!(log.record_void(1, &details).is_err(), "{details:?}");
    };
    bad(|details| details.why = "because".to_owned());
    bad(|details| details.place = Some("somewhere".to_owned()));
    bad(|details| details.place = Some("/data\u{1b}[31m".to_owned()));
    bad(|details| details.kind = Some("Permission denied".to_owned()));
}

/// Fails if two reasons have one word, or one is longer than the words of the
/// log may be.
#[test]
fn every_reason_has_a_word_of_its_own() {
    let mut words: Vec<&str> = VoidReason::ALL.iter().map(|reason| reason.word()).collect();
    for word in &words {
        assert!((1..=48).contains(&word.len()), "{word}");
        let fits = |byte: u8| byte.is_ascii_lowercase() || byte == b'_';
        assert!(word.bytes().all(fits), "{word}");
    }
    let all = words.len();
    words.sort_unstable();
    words.dedup();
    assert_eq!(words.len(), all);
}

/// A set with as many rules as it can have. Fails if the reason is missing, or
/// is the one of a pane with too many sets.
#[test]
fn a_set_that_is_full_says_so() {
    let setup = setup();
    for number in 0..MAX_RULES {
        let words = ["git".to_owned(), format!("one-{number}")];
        assert!(setup.gate.add_set_rule(&setup.set, &words), "{number}");
    }
    setup.gate.a_yes_begins();
    let words = ["git".to_owned(), "more".to_owned()];
    assert!(!setup.gate.add_set_rule(&setup.set, &words));
    let why = setup.gate.take_void().map(|void| void.reason);
    assert_eq!(why, Some(VoidReason::SetFull));
}
