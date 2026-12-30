//! Two windows of Mimir over one directory: the user says yes in the first, and
//! before that is written no in the second (`docs/SPEC.md`, "Was du nach dem Ja
//! wegnimmst, gilt", "über alle Fenster"). One test for each kind that no
//! register holds: rules, the developer mode, simple commands, sets, presets
//! and the user's own patterns.
//!
//! Where the yes writes an entry of the log first, the no comes at that very
//! moment: the sink does it, so nothing depends on threads or time. Tests in
//! which somebody holds the turn of all windows wait for it, three seconds at a
//! time.

#[path = "two_windows_yes/broken_off.rs"]
mod broken_off;
#[path = "two_windows_yes/by_entry.rs"]
mod by_entry;
#[path = "two_windows_yes/entry_table.rs"]
mod entry_table;
#[path = "two_windows_yes/held_up.rs"]
mod held_up;
#[path = "two_windows_yes/last_word.rs"]
mod last_word;
#[path = "two_windows_yes/on_a_host.rs"]
mod on_a_host;
#[path = "two_windows_yes/seal_again.rs"]
mod seal_again;
#[path = "two_windows_yes/still_says.rs"]
mod still_says;
mod takings;
#[path = "two_windows_yes/two_entries.rs"]
mod two_entries;

use std::fs::File;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mimir_core::access::{
    AccessSettings, Allows, Gate, PaneSession, PaneSite, UserChange, VoidReason, DEVELOPER_KIND,
    PRESET_SAVED, SET_SAVED, SWITCH_KIND,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditSink};
use mimir_core::bar_sets::LOCAL_MODE_KIND;
use mimir_core::limits::MachineItem;
use mimir_core::presets::plan::HookEntry;
use mimir_core::presets::PRESET_KIND;
use mimir_core::seal::{MemorySeals, Seals, BESIDE_KIND, HELD_KIND, INDEX_NAME};
use mimir_core::store::testing::RawStore;
use mimir_core::store::Store;
use mimir_proto::control::{Level, Levels};
use serde_json::{json, Value};
use takings::{words, Window, DEVELOPER_ON, MADE, PLANTED, SESSION};

type Step = Box<dyn FnOnce() + Send>;

/// Takes every entry; with the first one that says `at`, does the step.
#[derive(Default)]
struct Log {
    step: Mutex<Option<(&'static str, Step)>>,
    said: Mutex<Vec<&'static str>>,
}

impl AuditSink for Log {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        self.said.lock().unwrap().push(entry.tool);
        let step = {
            let mut waiting = self.step.lock().unwrap();
            let now = waiting.as_ref().is_some_and(|(at, _)| *at == entry.tool);
            now.then(|| waiting.take()).flatten()
        };
        if let Some((_, step)) = step {
            step();
        }
        Ok(())
    }
}

impl Log {
    fn times_said(&self, word: &str) -> usize {
        let said = self.said.lock().unwrap();
        said.iter().filter(|said| **said == word).count()
    }
}

/// What says whether an entry counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Counts {
    /// The seals of an open vault.
    Sealed,
    /// The notes of a run without one.
    Noted,
    /// Nothing: a run without a place for a vault.
    AsStored,
}

/// The window the user says yes in (`one`), and the one they say no in.
struct Two {
    counts: Counts,
    directory: tempfile::TempDir,
    store: Arc<Store>,
    log: Arc<Log>,
    /// The log of the other window.
    log_of_other: Arc<Log>,
    place: Arc<MemorySeals>,
    one: Arc<Gate>,
    other: Arc<Gate>,
    /// Done by the store of the first window at one of its next writes: after
    /// this many of them.
    at_write: AtWrite,
}

type AtWrite = Arc<Mutex<Option<(usize, Step)>>>;

/// The store of the first window, which does that step.
fn store_with(directory: &Path, at_write: &AtWrite) -> Store {
    let waiting = at_write.clone();
    // A store asks for the time right before it writes.
    let store = Store::open_with_clock(directory, move || {
        let step = {
            let mut waiting = waiting.lock().unwrap();
            let now = waiting.as_mut().is_some_and(|(left, _)| {
                let now = *left == 0;
                *left = left.saturating_sub(1);
                now
            });
            now.then(|| waiting.take()).flatten()
        };
        if let Some((_, step)) = step {
            step();
        }
        1_000_000
    });
    store.unwrap()
}

fn window(
    directory: &Path,
    store: Store,
    place: &Arc<MemorySeals>,
    counts: Counts,
    log: &Arc<Log>,
) -> Arc<Gate> {
    let store = Arc::new(store);
    let seals = match counts {
        Counts::Sealed | Counts::Noted => Seals::new(place.clone()),
        Counts::AsStored => Seals::none(),
    };
    if counts == Counts::Noted {
        seals.load_held(&store, false);
    }
    let gate = Gate::with_clock(Arc::new(Window), log.clone(), || 1_000_000);
    gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: Levels {
            read: true,
            navigate: true,
            write: true,
            run: true,
        },
    });
    gate.use_seals(seals);
    gate.use_store(store, directory.to_owned());
    gate.set_pane_session(
        1,
        PaneSession {
            profile: None,
            session: SESSION.to_owned(),
            created: MADE,
        },
    );
    Arc::new(gate)
}

impl Two {
    fn new(vault: bool) -> Self {
        Self::counting(if vault { Counts::Sealed } else { Counts::Noted })
    }

    fn counting(counts: Counts) -> Self {
        // Below the target directory: every write is brought to the disk.
        let base = Path::new(env!("CARGO_TARGET_TMPDIR"));
        std::fs::create_dir_all(base).unwrap();
        let directory = tempfile::tempdir_in(base).unwrap();
        let place = if counts == Counts::Sealed {
            MemorySeals::open()
        } else {
            MemorySeals::not_set_up()
        };
        let others = place.another_window();
        if counts == Counts::Sealed {
            others.unlock();
        }
        let log = Arc::new(Log::default());
        let at_write = AtWrite::default();
        let path = directory.path();
        let one = window(path, store_with(path, &at_write), &place, counts, &log);
        let store = Store::open(path).unwrap();
        let log_of_other = Arc::new(Log::default());
        let other = window(path, store, &others, counts, &log_of_other);
        Self {
            counts,
            at_write,
            store: Arc::new(Store::open(directory.path()).unwrap()),
            directory,
            log,
            log_of_other,
            place,
            one,
            other,
        }
    }

    /// A new run: it knows what is on the disk and in the vault, and no more.
    fn starts_anew(&self) -> Arc<Gate> {
        self.starts_anew_with(&Arc::default())
    }

    /// The same with this log.
    fn starts_anew_with(&self, log: &Arc<Log>) -> Arc<Gate> {
        let place = self.place.another_window();
        if self.counts == Counts::Sealed {
            place.unlock();
        }
        let store = Store::open(self.directory.path()).unwrap();
        let path = self.directory.path();
        window(path, store, &place, self.counts, log)
    }

    /// The first window ends and starts again, so it knows what was written
    /// beside it.
    fn first_starts_again(&mut self) {
        let path = self.directory.path();
        let store = store_with(path, &self.at_write);
        self.one = window(path, store, &self.place, self.counts, &self.log);
    }

    /// The seals or notes of a run beside the two windows, for what somebody
    /// does without a gate.
    fn seals(&self) -> Seals {
        let place = self.place.another_window();
        if self.counts == Counts::Sealed {
            place.unlock();
        }
        let seals = Seals::new(place);
        if self.counts == Counts::Noted {
            seals.load_held(&self.store, false);
        }
        seals
    }

    /// The first window does this, and is ended in the middle of it if a step
    /// that was put there panics: as with a process that is killed, no line of it
    /// is done any more, and its locks are free. `None` then.
    fn may_break_off<T>(&self, step: impl FnOnce(&Gate) -> T) -> Option<T> {
        let one = std::panic::AssertUnwindSafe(|| step(&self.one));
        std::panic::catch_unwind(one).ok()
    }

    /// The other window does this while the first one writes `at` into the log.
    fn while_logging(&self, at: &'static str, no: impl FnOnce(&Gate) + Send + 'static) {
        let other = self.other.clone();
        *self.log.step.lock().unwrap() = Some((at, Box::new(move || no(&other))));
    }

    /// The other window isolates a pane when the first one is about to write
    /// for the time after `writes` more.
    fn at_write(&self, writes: usize) {
        self.no_at_write(writes, isolated(9));
    }

    /// The same with another no.
    fn no_at_write(&self, writes: usize, no: UserChange) {
        let other = self.other.clone();
        let no = move || {
            other.finish(other.begin(no));
        };
        *self.at_write.lock().unwrap() = Some((writes, Box::new(no)));
    }

    /// Whether that moment came. If not it never does.
    fn came_at_write(&self) -> bool {
        self.at_write.lock().unwrap().take().is_none()
    }

    fn the_no_came(&self) {
        assert!(self.log.step.lock().unwrap().is_none(), "the no came");
    }

    fn live(&self, kind: &str) -> Vec<Value> {
        let listing = self.store.raw_list::<Value>(kind).unwrap();
        listing
            .live()
            .filter_map(|entry| entry.value.clone())
            .collect()
    }

    fn times_said(&self, word: &str) -> usize {
        self.log.times_said(word)
    }
}

fn isolated(pane: u64) -> UserChange {
    UserChange::Isolated {
        pane,
        isolated: true,
    }
}

fn a_tool() -> Allows {
    Allows::Tool("focus_pane".to_owned())
}

/// "Always" was answered in one window, and the same rule is removed in the
/// other. Fails if `Gate::add_rule_at` writes it anew: without the mark of a
/// later no (`LaterNo`) in `Seen`, or without `Gate::tell` in `begin`.
#[test]
fn a_rule_removed_in_another_window_does_not_come_back() {
    for vault in [true, false] {
        let two = Two::new(vault);
        assert!(two.one.add_rule(&a_tool()));
        let id = two.one.rules()[0].id.clone();
        let yes = two.one.clicked();
        two.other.remove_rule(&id);
        assert!(!two.one.add_rule_at(yes, &a_tool()), "vault: {vault}");
        assert!(two.one.rules().is_empty(), "vault: {vault}");
        // Clicked with that known, a yes is one.
        assert!(two.one.add_rule(&a_tool()), "vault: {vault}");
    }
}

/// Fails if `Gate::finish_developer` writes the mode over the later "off".
#[test]
fn a_developer_mode_switched_off_in_another_window_stays_off() {
    for vault in [true, false] {
        let two = Two::new(vault);
        two.while_logging("developer_mode_on", |other| {
            let off = UserChange::Developer(Default::default());
            other.finish(other.begin(off));
        });
        assert!(!two.one.set_developer_unticketed(DEVELOPER_ON));
        two.the_no_came();
        assert!(!two.one.developer().on, "vault: {vault}");
        let written = two.live(DEVELOPER_KIND);
        assert!(written.iter().all(|mode| mode["on"] != true), "{written:?}");
        assert_eq!(two.times_said("developer_mode_off"), 1, "said once");
        assert!(two.one.set_developer_unticketed(DEVELOPER_ON));
        assert!(two.one.developer().on, "vault: {vault}");
    }
}

/// Fails if `Gate::keep_switch` writes the switch after the later "off".
#[test]
fn simple_commands_switched_off_in_another_window_ask() {
    let change = |on| UserChange::SimpleCommands {
        pane: 1,
        site: PaneSite::Local,
        on,
    };
    for vault in [true, false] {
        let two = Two::new(vault);
        let off = change(false);
        two.while_logging("simple_commands_on", move |other| {
            other.finish(other.begin(off));
        });
        assert!(!two.one.finish(two.one.begin_unticketed(change(true))));
        two.the_no_came();
        assert!(!two.one.simple_commands_unasked(1), "vault: {vault}");
        assert!(two.live(SWITCH_KIND).is_empty(), "vault: {vault}");
        assert!(two.one.finish(two.one.begin_unticketed(change(true))));
    }
}

/// Fails if `Gate::write_set` writes the set as it read it before the other
/// window took a rule out.
#[test]
fn a_rule_taken_out_of_a_set_in_another_window_stays_out() {
    for vault in [true, false] {
        let two = Two::new(vault);
        let set = two.one.add_set(two.one.clicked(), "Review").expect("a set");
        assert!(two.one.add_set_rule(&set, &words("git diff")));
        let from = set.clone();
        two.while_logging(SET_SAVED, move |other| {
            other.remove_set_rule(&from, "git_diff");
        });
        assert!(!two.one.add_set_rule(&set, &words("git status")));
        two.the_no_came();
        let listed = two.one.sets();
        let kept = listed.iter().find(|listed| listed.set.id == set);
        let rules = &kept.expect("the set is there").set.set.rules;
        assert!(
            rules.iter().all(|rule| rule.id != "git_diff"),
            "vault: {vault}"
        );
    }
}

/// Fails if `Gate::write_preset` brings a preset back that was removed.
#[test]
fn a_preset_removed_in_another_window_does_not_come_back() {
    for vault in [true, false] {
        let two = Two::new(vault);
        let fits = HookEntry::Fits;
        let shown = two.one.posture(fits).as_preset().expect("known").preset;
        let id = two
            .one
            .save_preset(two.one.clicked(), "Mine", "", fits, &shown)
            .expect("saved");
        let gone = id.clone();
        two.while_logging(PRESET_SAVED, move |other| {
            other.remove_preset(&gone);
        });
        let renamed = two.one.rename_preset(two.one.clicked(), &id, "Other", "");
        assert!(renamed.is_err(), "vault: {vault}");
        two.the_no_came();
        assert!(two.live(PRESET_KIND).is_empty(), "vault: {vault}");
    }
}

/// A pattern only makes the gate stricter, so adding it is the "no" and
/// removing it the yes. Fails if `Gate::add_own_pattern` does not tell the
/// other windows, also where the pattern is there already, or if
/// `Gate::remove_own_pattern_at` does not ask.
#[test]
fn a_pattern_added_again_in_another_window_stays() {
    for vault in [true, false] {
        let two = Two::new(vault);
        let pattern = words("terraform destroy");
        assert!(two.one.add_own_pattern(&pattern));
        let id = two.one.own_patterns()[0].id.clone();
        let yes = two.one.clicked();
        assert!(two.other.add_own_pattern(&pattern));
        assert!(!two.one.remove_own_pattern_at(yes, &id), "vault: {vault}");
        assert_eq!(two.one.own_patterns().len(), 1, "vault: {vault}");
        assert!(two.one.remove_own_pattern(&id), "vault: {vault}");
        assert!(two.one.own_patterns().is_empty(), "vault: {vault}");
    }
}

/// The level of a pane is a yes in one direction and a "no" in the other. Fails
/// if `Gate::mark` tells the other windows of a raise: two windows that raise at
/// the same time void each other then, for ever; or if it no longer tells them of
/// a lower one.
#[test]
fn a_level_that_is_raised_in_another_window_voids_no_yes() {
    let level = |highest| UserChange::PaneLevel { pane: 1, highest };
    for vault in [true, false] {
        let two = Two::new(vault);
        two.one.finish(two.one.begin(level(Level::Read)));
        let yes = two.one.clicked();
        let raised = two.other.begin_unticketed(level(Level::Write));
        assert!(two.other.finish(raised), "vault: {vault}");
        assert!(two.one.add_rule_at(yes, &a_tool()), "vault: {vault}");

        let host = Allows::Host("example.org".to_owned());
        let yes = two.one.clicked();
        two.other.finish(two.other.begin(level(Level::Navigate)));
        assert!(!two.one.add_rule_at(yes, &host), "vault: {vault}");

        // A raise that waits loses against a lower level from there as well.
        let raises = two.one.begin_unticketed(level(Level::Run));
        two.other.finish(two.other.begin(level(Level::Read)));
        assert!(!two.one.finish(raises), "vault: {vault}");
        for window in [&two.one, &two.other] {
            assert_eq!(window.pane_level(1), Level::Read, "vault: {vault}");
        }
    }
}

/// Another program holds the turn of all windows. Fails if a yes is written
/// without it (`Gate::yes_in_turn`), if nobody hears why it was not, or if a
/// "no" waits for that program.
#[test]
fn without_the_turn_of_all_windows_only_a_no_is_written() {
    let two = Two::new(true);
    assert!(two.one.add_rule(&a_tool()));
    let id = two.one.rules()[0].id.clone();
    let held = File::open(two.directory.path()).unwrap();
    held.lock().unwrap();

    let host = Allows::Host("example.org".to_owned());
    assert!(!two.one.add_rule(&host));
    let why = two.one.take_void().map(|void| void.reason);
    assert_eq!(why, Some(VoidReason::DataLock));
    assert!(two.one.take_void().is_none(), "said once");
    assert_eq!(two.one.rules().len(), 1);
    assert!(two.one.remove_rule(&id), "a no is a no");
    assert!(two.one.rules().is_empty());

    held.unlock().unwrap();
    assert!(two.one.add_rule(&host));
    assert!(two.one.take_void().is_none());
}

/// The first window stands still in the middle of its yes, so the other one
/// says no without the turn. Fails if a "no" leaves the draft of that yes where
/// it is (`Store::withdraw_prepared` in `LaterNo`).
#[test]
fn a_no_that_comes_in_the_middle_of_a_yes_takes_it_back() {
    let two = Two::new(true);
    let other = two.other.clone();
    // The index is made by the first look.
    assert!(two.one.rules().is_empty());
    two.place.after_put(INDEX_NAME, move || {
        other.finish(other.begin(isolated(9)));
    });
    assert!(!two.one.add_rule(&a_tool()));
    assert!(two.one.rules().is_empty());
    assert!(two.one.add_rule(&a_tool()));
    assert_eq!(two.one.rules().len(), 1);
}

/// The same without a vault, where a note stands for the seal: the no comes
/// when that note is about to be written. A rule that was new leaves nothing. An
/// entry the user confirmed was there before, and waits as it did: fails if
/// `Gate::seal_yes` leaves the note, or throws away what the user can still
/// confirm. The hook is the kind that was not taken back at all.
#[test]
fn a_yes_that_is_taken_back_without_a_vault_leaves_what_was_there() {
    let two = Two::new(false);
    // The mark of a no is made by the first yes.
    assert!(two.one.add_rule(&Allows::Host("example.org".to_owned())));
    // The mark is tried, then the draft is written, then its note.
    two.at_write(2);
    assert!(!two.one.add_rule(&a_tool()));
    assert!(two.at_write.lock().unwrap().is_none(), "the no came");
    assert_eq!(two.one.rules().len(), 1);
    let listed = two.one.unconfirmed();
    assert!(listed.is_empty(), "{listed:?}");
    assert!(two.one.add_rule(&a_tool()));
    assert_eq!(two.one.rules().len(), 2);

    let mode = json!({"hooks_mode": "only_bar"});
    two.store.put(LOCAL_MODE_KIND, PLANTED, &mode).unwrap();
    let listed = two.one.unconfirmed();
    assert_eq!(listed.len(), 1, "{listed:?}");
    two.at_write(1);
    assert!(!two.one.confirm(two.one.clicked(), &listed[0]));
    assert!(two.at_write.lock().unwrap().is_none(), "the no came");
    assert!(!two.one.local_hook_mode().counts);
    assert_eq!(two.one.unconfirmed().len(), 1);
    assert!(two.one.confirm(two.one.clicked(), &listed[0]));
    assert!(two.one.local_hook_mode().counts);
}

/// A yes waits for a program that holds the turn of all windows, and the user
/// says no in the same window. Fails if `Gate::begin`, `Gate::set_settings` or
/// `Gate::take_on_machine` wait for that yes before the no is in force.
#[test]
fn a_no_is_in_force_while_a_yes_of_its_own_window_waits() {
    type No = fn(&Gate);
    type Holds = fn(&Gate) -> bool;
    let nos: [(&str, No, Holds); 3] = [
        (
            "isolated",
            |gate| {
                gate.finish(gate.begin(isolated(9)));
            },
            |gate| gate.is_isolated(9),
        ),
        (
            "access off",
            |gate| {
                gate.set_settings(AccessSettings {
                    enabled: false,
                    ..gate.settings()
                });
            },
            |gate| !gate.settings().enabled,
        ),
        (
            "level off",
            |gate| {
                gate.take_on_machine(&[MachineItem::Level(Level::Run)]);
            },
            |gate| !gate.settings().levels.run,
        ),
    ];
    for (what, no, holds) in nos {
        let two = Two::new(true);
        let held = File::open(two.directory.path()).unwrap();
        held.lock().unwrap();
        let began = Instant::now();
        std::thread::scope(|scope| {
            let yes = scope.spawn(|| two.one.add_rule(&a_tool()));
            std::thread::sleep(Duration::from_millis(300));
            scope.spawn(|| no(&two.one));
            let until = Instant::now() + Duration::from_secs(1);
            while !holds(&two.one) && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(holds(&two.one), "{what}");
            // Void by now, it does not wait for its whole patience.
            assert!(!yes.join().unwrap(), "{what}");
            assert!(began.elapsed() < Duration::from_secs(2), "{what}");
        });
        held.unlock().unwrap();
        assert!(two.one.rules().is_empty(), "{what}");
    }
}

/// Another program holds the turn of all windows, and the user says no at the
/// window's own thread. Fails if the window stands still for it
/// (`Gate::all_windows` with a whole patience), also behind a yes that waits
/// (`Gate::yes_in_turn`); if that yes waits longer than its patience; or if a
/// "no" without the turn is not told: the older yes of the other window is
/// written then. The best of a few tries counts, for the machine may be busy.
#[test]
fn a_no_at_a_click_does_not_wait_for_another_program() {
    let off = |gate: &Gate| AccessSettings {
        enabled: false,
        ..gate.settings()
    };
    for behind_a_yes in [false, true] {
        let mut best = [Duration::MAX; 3];
        for pane in 1..=4 {
            let two = Two::new(true);
            assert!(two.one.add_rule(&a_tool()));
            let id = two.one.rules()[0].id.clone();
            let older = two.other.clicked();
            let host = Allows::Host("example.org".to_owned());
            let held = File::open(two.directory.path()).unwrap();
            held.lock().unwrap();
            std::thread::scope(|scope| {
                if behind_a_yes {
                    scope.spawn(|| assert!(!two.one.add_rule(&host)));
                    std::thread::sleep(Duration::from_millis(100));
                }
                let mut at = Instant::now();
                let mut took = |which: usize| {
                    best[which] = best[which].min(at.elapsed());
                    at = Instant::now();
                };
                let isolates = two.one.begin(isolated(pane));
                took(0);
                two.one.set_settings(off(&two.one));
                took(1);
                let removes = two.one.begin(UserChange::RuleRemoved(id));
                took(2);
                assert!(two.one.is_isolated(pane) && two.one.rules().is_empty());
                two.one.finish(isolates);
                assert!(two.one.finish(removes));
            });
            held.unlock().unwrap();
            assert!(!two.other.add_rule_at(older, &host), "it was told");
        }
        for (what, took) in ["isolate", "access off", "remove a rule"].iter().zip(best) {
            assert!(took < Duration::from_millis(100), "{what}: {took:?}");
        }
    }

    let two = Two::new(true);
    let held = File::open(two.directory.path()).unwrap();
    held.lock().unwrap();
    let began = Instant::now();
    assert!(!two.one.add_rule(&a_tool()));
    assert!(began.elapsed() < Duration::from_secs(4), "a yes has an end");
    held.unlock().unwrap();
}

/// The directory with the marks takes no file any more, so the no of the other
/// window is told to nobody. Then it takes them again, and nobody asks the
/// window with the no for anything. Fails if an older yes goes through all the
/// same (`LaterNo::works`), also in the moment before the no is told
/// (`LaterNo::is_held_back`), or if Mimir does not tell it by itself
/// (`LaterNo::try_again`): no yes is ever written then. Not as root.
#[test]
fn a_no_that_cannot_be_told_still_wins() {
    use std::os::unix::fs::PermissionsExt;
    let two = Two::new(true);
    assert!(two.one.add_rule(&a_tool()));
    let id = two.one.rules()[0].id.clone();
    let yes = two.one.clicked();
    let place = two.directory.path().join(HELD_KIND);
    let mode = |mode| {
        std::fs::set_permissions(&place, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    mode(0o500);
    assert!(two.other.remove_rule(&id));
    assert!(two.other.limits_not_kept(), "the page says it");
    assert!(!two.one.add_rule_at(yes, &a_tool()));
    let why = two.one.take_void().expect("a reason");
    assert_eq!(why.reason, VoidReason::MarksUnwritable);
    let kind = why.trouble.map(|trouble| trouble.kind);
    assert_eq!(kind, Some(std::io::ErrorKind::PermissionDenied));
    assert!(two.one.rules().is_empty());

    mode(0o700);
    assert!(!two.one.add_rule_at(yes, &a_tool()), "not told yet");
    // The other window is not touched from here on: it tells it by itself, and
    // only then a new yes is one.
    let host = Allows::Host("example.org".to_owned());
    let until = Instant::now() + Duration::from_secs(20);
    while !two.one.add_rule(&host) {
        assert!(Instant::now() < until, "nobody tried again");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!two.one.add_rule_at(yes, &a_tool()), "and heard");
    assert!(!two.other.limits_not_kept(), "told late");
    assert!(two.one.add_rule(&a_tool()));
}

/// The vault takes no seal. Fails if the developer mode is on in memory before
/// it has one (`Gate::finish_developer`), or if the log does not say, once,
/// that it is off after all.
#[test]
fn a_developer_mode_without_its_seal_is_off_and_said_so_once() {
    let two = Two::new(true);
    assert!(!two.one.developer().on);
    two.place.set_refuse_writes(true);
    assert!(!two.one.set_developer_unticketed(DEVELOPER_ON));
    two.place.set_refuse_writes(false);
    assert!(!two.one.developer().on && !two.one.developer_switches().on);
    assert_eq!(two.times_said("developer_mode_on"), 1);
    assert_eq!(two.times_said("developer_mode_off"), 1);
    assert!(two.one.set_developer_unticketed(DEVELOPER_ON));
    assert!(two.one.developer().on);
}

/// tmux was asked which sessions there are; then one began, and the user
/// lowered its level in the other window. Fails if `Gate::lift_gone` goes by
/// the moment it writes and not by the one tmux was asked in, or if
/// `Gate::end_levels` does; with a vault a register holds the level.
#[test]
fn a_session_that_began_after_tmux_was_asked_keeps_its_level() {
    for vault in [true, false] {
        let two = Two::new(vault);
        two.one.settle_seals();
        two.other.settle_seals();
        let asked = two.one.clicked();
        let lower = UserChange::PaneLevel {
            pane: 1,
            highest: Level::Read,
        };
        two.other.finish(two.other.begin(lower));
        let listed = ["another".to_owned()];
        two.one
            .end_gone_switches_as_of(asked, Some(&listed), Some(&[]));
        assert_eq!(two.other.pane_level(1), Level::Read, "vault: {vault}");
        assert_eq!(two.one.pane_level(1), Level::Read, "vault: {vault}");
    }
}

/// Another program has the turn for a moment. What a register holds waits for it
/// also at a click: a "no" of the other window that is written at the same time
/// could be written over. Fails if a change that only tried the turn counts as
/// one without it for the register inside (`of_all_windows`).
#[test]
fn what_a_register_holds_waits_for_its_turn() {
    let two = Two::new(true);
    two.one.settle_seals();
    let held = File::open(two.directory.path()).unwrap();
    held.lock().unwrap();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(400));
            held.unlock().unwrap();
        });
        let began = Instant::now();
        let begun = two.one.begin(UserChange::PaneLevel {
            pane: 1,
            highest: Level::Read,
        });
        assert!(began.elapsed() > Duration::from_millis(300));
        two.one.finish(begun);
    });
    assert_eq!(two.one.pane_level(1), Level::Read);
}
