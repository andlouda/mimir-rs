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

mod takings;

use std::fs::File;
use std::path::Path;
use std::sync::{Arc, Mutex};

use mimir_core::access::{
    AccessSettings, Allows, Gate, PaneSession, PaneSite, UserChange, DEVELOPER_KIND, PRESET_SAVED,
    SET_SAVED, SWITCH_KIND,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditSink};
use mimir_core::presets::plan::HookEntry;
use mimir_core::presets::PRESET_KIND;
use mimir_core::seal::{MemorySeals, Seals, INDEX_NAME};
use mimir_core::store::testing::RawStore;
use mimir_core::store::Store;
use mimir_proto::control::{Level, Levels};
use serde_json::Value;
use takings::{words, Window, DEVELOPER_ON, MADE, SESSION};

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

/// The window the user says yes in (`one`), and the one they say no in.
struct Two {
    directory: tempfile::TempDir,
    store: Arc<Store>,
    log: Arc<Log>,
    place: Arc<MemorySeals>,
    one: Arc<Gate>,
    other: Arc<Gate>,
}

fn window(directory: &Path, place: &Arc<MemorySeals>, vault: bool, log: &Arc<Log>) -> Arc<Gate> {
    let store = Arc::new(Store::open(directory).unwrap());
    let seals = Seals::new(place.clone());
    if !vault {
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
        let directory = tempfile::tempdir().unwrap();
        let place = if vault {
            MemorySeals::open()
        } else {
            MemorySeals::not_set_up()
        };
        let others = place.another_window();
        if vault {
            others.unlock();
        }
        let log = Arc::new(Log::default());
        let one = window(directory.path(), &place, vault, &log);
        let other = window(directory.path(), &others, vault, &Arc::default());
        Self {
            store: Arc::new(Store::open(directory.path()).unwrap()),
            directory,
            log,
            place,
            one,
            other,
        }
    }

    /// The other window does this while the first one writes `at` into the log.
    fn while_logging(&self, at: &'static str, no: impl FnOnce(&Gate) + Send + 'static) {
        let other = self.other.clone();
        *self.log.step.lock().unwrap() = Some((at, Box::new(move || no(&other))));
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
        let said = self.log.said.lock().unwrap();
        said.iter().filter(|said| **said == word).count()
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
    assert!(two.one.take_turn_missed());
    assert!(!two.one.take_turn_missed(), "said once");
    assert_eq!(two.one.rules().len(), 1);
    assert!(two.one.remove_rule(&id), "a no is a no");
    assert!(two.one.rules().is_empty());

    held.unlock().unwrap();
    assert!(two.one.add_rule(&host));
    assert!(!two.one.take_turn_missed());
}

/// The first window stands still in the middle of its yes, so the other one
/// waits for the turn in vain and says no without it. Fails if
/// `Gate::seal_yes` does not look once more after the seal.
#[test]
fn a_no_that_comes_in_the_middle_of_a_yes_takes_it_back() {
    let two = Two::new(true);
    let other = two.other.clone();
    // The index is made by the first look.
    assert!(two.one.rules().is_empty());
    two.place.after_put(INDEX_NAME, move || {
        other.finish(other.begin(UserChange::Isolated {
            pane: 9,
            isolated: true,
        }));
    });
    assert!(!two.one.add_rule(&a_tool()));
    assert!(two.one.rules().is_empty());
    assert!(two.one.add_rule(&a_tool()));
    assert_eq!(two.one.rules().len(), 1);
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
/// the moment it writes and not by the one tmux was asked in.
#[test]
fn a_session_that_began_after_tmux_was_asked_keeps_its_level() {
    let two = Two::new(false);
    let asked = two.one.clicked();
    let lower = UserChange::PaneLevel {
        pane: 1,
        highest: Level::Read,
    };
    two.other.finish(two.other.begin(lower));
    let listed = ["another".to_owned()];
    two.one
        .end_gone_switches_as_of(asked, Some(&listed), Some(&[]));
    assert_eq!(two.other.pane_level(1), Level::Read);
    assert_eq!(two.one.pane_level(1), Level::Read);
}
