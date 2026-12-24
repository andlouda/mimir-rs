//! What the user takes away from AI clients is gone when the click returns
//! (`docs/SPEC.md`, "Was der Nutzer am Zugang der KI ändert"; finding R6 of
//! the seventh review, built anew after the review of 24 December 2026).
//!
//! Every test here drives the gate the way the program does: the window's
//! thread begins a change (`Gate::begin`), and the thread that finishes it
//! (`Gate::finish`) may never come to it, because the log is held by a Mimir
//! that was stopped and the end of the program cuts it off. A change that is
//! "never finished" below is begun and then dropped. A restart is a new gate
//! with new seals over the same store and the same vault: what a run kept in
//! memory for the next opening is lost with it.
//!
//! The vault is a place in memory that the test opens and locks; the store
//! is a real one. Each case runs with the vault open, locked, absent (never
//! one here: what the user wrote counts by a note) and ended (one ended
//! here: every start asks).

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use mimir_core::access::{
    AccessSettings, Allows, Carried, Confirmation, DeveloperMode, Executor, Gate, PaneSession,
    PaneSite, Refusal, Reply, SealedKind, UserChange, DEVELOPER_KIND, PANE_LEVEL_KIND, RULE_KIND,
    SWITCH_KIND,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditSink};
use mimir_core::seal::{MemorySeals, Reading, Seals};
use mimir_core::sets::{PANE_SETS_KIND, REVIEW, SET_KIND};
use mimir_core::store::testing::RawStore;
use mimir_core::store::Store;
use mimir_proto::control::{Level, Levels, PaneInfo, Tool};
use serde_json::{json, Value};

const SESSION: &str = "pane-1";
const MADE: u64 = 1_700_000_000;
/// The id of an entry somebody else put there.
const PLANTED: &str = "bb11bb11bb11bb11bb11bb11bb11bb11";

const DEVELOPER_ON: DeveloperMode = DeveloperMode {
    on: true,
    ssh: true,
    off_at_start: false,
};

/// How the vault stands while the user takes something away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Vault {
    Open,
    Locked,
    Absent,
    Ended,
}

const EVERY_VAULT: [Vault; 4] = [Vault::Open, Vault::Locked, Vault::Absent, Vault::Ended];

/// A log that takes every entry and keeps its word.
#[derive(Default)]
struct Log {
    said: Mutex<Vec<&'static str>>,
}

impl AuditSink for Log {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        self.said.lock().unwrap().push(entry.tool);
        Ok(())
    }
}

/// The window is asked nothing here.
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
    vault: Vault,
    directory: tempfile::TempDir,
    store: Arc<Store>,
    log: Arc<Log>,
    place: Arc<MemorySeals>,
    seals: Seals,
}

/// What the user gave before anything is taken away.
struct Given {
    rule: String,
    set: String,
}

impl Setup {
    /// A store, and a vault that is open where there is to be one: the test
    /// locks it once the user has given what is taken away afterwards.
    fn new(vault: Vault) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(directory.path()).unwrap());
        let place = match vault {
            Vault::Open | Vault::Locked => MemorySeals::open(),
            Vault::Absent | Vault::Ended => MemorySeals::not_set_up(),
        };
        let seals = Self::seals_of(vault, &place, &store);
        Self {
            vault,
            directory,
            store,
            log: Arc::default(),
            place,
            seals,
        }
    }

    /// The seals of one run: with nothing in memory of a run before.
    fn seals_of(vault: Vault, place: &Arc<MemorySeals>, store: &Arc<Store>) -> Seals {
        let seals = Seals::new(place.clone());
        match vault {
            Vault::Open | Vault::Locked => {}
            Vault::Absent => seals.load_held(store, false),
            Vault::Ended => seals.load_held(store, true),
        }
        seals
    }

    /// A gate as a start of Mimir makes it, with pane 1 back in its session.
    fn start(&self) -> Gate {
        let gate = Gate::with_clock(Arc::new(Window), self.log.clone(), || 1_000_000);
        gate.set_settings(AccessSettings {
            enabled: true,
            levels: Levels {
                read: true,
                navigate: true,
                write: true,
                run: true,
            },
        });
        gate.use_seals(self.seals.clone());
        gate.use_store(self.store.clone(), self.directory.path().to_owned());
        gate.set_pane_session(
            1,
            PaneSession {
                profile: None,
                session: SESSION.to_owned(),
                created: MADE,
            },
        );
        gate
    }

    /// Mimir ends and starts again: nothing a run kept in memory is left.
    fn restart(&mut self) -> Gate {
        self.seals = Self::seals_of(self.vault, &self.place, &self.store);
        self.start()
    }

    /// The vault locks, where the case is one with a locked vault.
    fn lock_if_locked(&self) {
        if self.vault == Vault::Locked {
            self.place.lock();
        }
    }

    /// The user opens the vault again, where it was locked.
    fn open_again(&self) {
        if self.vault == Vault::Locked {
            self.place.unlock();
        }
    }

    /// Puts a file there as somebody else would: no seal and no note is
    /// made for it.
    fn plant(&self, kind: &str, id: &str, value: &Value) {
        self.store.put(kind, id, value).unwrap();
    }

    /// What an entry says on the disk, if it is there and not deleted.
    fn on_disk(&self, kind: &str, id: &str) -> Option<Value> {
        self.store
            .raw_get::<Value>(kind, id)
            .unwrap()
            .and_then(|entry| entry.value)
    }

    /// The ids of the live entries of a kind.
    fn live(&self, kind: &str) -> Vec<String> {
        let listing = self.store.raw_list::<Value>(kind).unwrap();
        listing.live().map(|entry| entry.id.clone()).collect()
    }

    /// Every seal the open vault holds over a kind that gives a right.
    fn granting_seals(&self) -> BTreeSet<(String, String)> {
        let Reading::Open(opened) = self.seals.reading() else {
            panic!("asked only while the vault is open");
        };
        [
            RULE_KIND,
            DEVELOPER_KIND,
            SWITCH_KIND,
            SET_KIND,
            PANE_SETS_KIND,
        ]
        .into_iter()
        .flat_map(|kind| {
            opened
                .sealed_ids(kind)
                .into_iter()
                .map(move |id| (kind.to_owned(), id))
        })
        .collect()
    }

    fn said(&self) -> Vec<&'static str> {
        self.log.said.lock().unwrap().clone()
    }
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

/// Gives one of everything, as the user does in the window: a rule, the
/// developer mode with SSH, simple commands in pane 1, a set with two rules
/// that is on in pane 1, and the level "write" for pane 1.
fn give_everything(gate: &Gate) -> Given {
    assert!(gate.add_rule(&Allows::Tool("focus_pane".to_owned())));
    assert!(gate.set_developer(DEVELOPER_ON));
    assert!(gate.set_simple_commands(1, PaneSite::Local, true));
    let set = gate.add_set("Review").expect("a set");
    assert!(gate.add_set_rule(&set, &words("git diff")));
    assert!(gate.add_set_rule(&set, &words("git status")));
    assert!(gate.set_pane_set(1, &set, true));
    assert!(gate.set_pane_level(1, Level::Write));
    let rule = gate.rules()[0].id.clone();
    assert!(holds_everything(gate, &set), "given, and it holds");
    Given { rule, set }
}

/// The rules of a set that count right now, by their ids.
fn counting_rules(gate: &Gate, set: &str) -> Vec<String> {
    gate.sets()
        .into_iter()
        .filter(|listed| listed.counts && listed.set.id == set)
        .flat_map(|listed| listed.set.set.rules)
        .map(|rule| rule.id)
        .collect()
}

fn set_is_on(gate: &Gate, pane: u64, set: &str) -> bool {
    gate.pane_sets()
        .get(&pane)
        .is_some_and(|sets| sets.on.contains(set))
}

fn holds_everything(gate: &Gate, set: &str) -> bool {
    gate.rules().len() == 1
        && gate.developer().ssh_free()
        && gate.simple_commands_unasked(1)
        && counting_rules(gate, set).len() == 2
        && set_is_on(gate, 1, set)
        && gate.pane_level(1) == Level::Write
}

/// Everything the user takes away in these tests, one click each.
fn takings(given: &Given) -> Vec<UserChange> {
    vec![
        UserChange::RuleRemoved(given.rule.clone()),
        UserChange::SetRuleRemoved {
            set: given.set.clone(),
            rule: "git_diff".to_owned(),
        },
        UserChange::PaneSet {
            pane: 1,
            set: given.set.clone(),
            on: false,
        },
        UserChange::SimpleCommands {
            pane: 1,
            site: PaneSite::Local,
            on: false,
        },
        UserChange::Developer(DeveloperMode::default()),
        UserChange::PaneLevel {
            pane: 1,
            highest: Level::Read,
        },
    ]
}

/// What must be true of a gate once all of [`takings`] were clicked.
fn assert_all_taken(gate: &Gate, given: &Given, when: &str) {
    assert!(gate.rules().is_empty(), "{when}: the rule");
    assert!(!gate.developer().on, "{when}: the developer mode");
    assert!(!gate.simple_commands_unasked(1), "{when}: simple commands");
    assert!(
        !counting_rules(gate, &given.set).contains(&"git_diff".to_owned()),
        "{when}: the rule of the set"
    );
    assert!(
        !set_is_on(gate, 1, &given.set),
        "{when}: the set in the pane"
    );
    assert_eq!(gate.pane_level(1), Level::Read, "{when}: the level");
}

/// Finding R6: the page said "removed", the thread that writes it down
/// waited for a log somebody else held, the end of the program cut it off,
/// and the next start gave the right again.
///
/// Fails if `Gate::begin` does not call `Gate::take_at_click`, or if any
/// branch of that function leaves its entry as it was: the change is begun
/// here and never finished. With the vault locked it fails as well if
/// `begin` refuses the change (finding D7), and if a reader took an entry
/// without a fitting seal for more than nothing.
#[test]
fn what_is_taken_away_is_gone_after_a_restart_although_the_change_was_never_finished() {
    for vault in EVERY_VAULT {
        let mut setup = Setup::new(vault);
        let gate = setup.start();
        let given = give_everything(&gate);
        setup.lock_if_locked();

        for change in takings(&given) {
            // The window's thread, and nothing after it.
            drop(gate.begin(change));
        }
        // At once, in this run.
        if vault != Vault::Locked {
            assert_all_taken(&gate, &given, &format!("{vault:?}, at the click"));
        }
        drop(gate);

        let again = setup.restart();
        setup.open_again();
        assert_all_taken(&again, &given, &format!("{vault:?}, after a restart"));
    }
}

/// The same for a set that is removed whole, and for a pane that is
/// isolated: its switch and its sets do not come back when the isolation
/// is lifted in a later run.
///
/// Fails if `take_at_click` does nothing for `UserChange::SetRemoved` or
/// for `UserChange::Isolated`.
#[test]
fn a_set_removed_and_the_rights_of_an_isolated_pane_are_gone_after_a_restart() {
    for vault in EVERY_VAULT {
        let mut setup = Setup::new(vault);
        let gate = setup.start();
        let given = give_everything(&gate);
        setup.lock_if_locked();

        drop(gate.begin(UserChange::Isolated {
            pane: 1,
            isolated: true,
        }));
        drop(gate.begin(UserChange::SetRemoved(given.set.clone())));
        drop(gate);

        // The new run knows nothing of the isolation: the pane is as any.
        let again = setup.restart();
        setup.open_again();
        assert!(!again.simple_commands_unasked(1), "{vault:?}");
        assert!(!again.pane_sets().contains_key(&1), "{vault:?}");
        assert!(counting_rules(&again, &given.set).is_empty(), "{vault:?}");
        assert!(setup.on_disk(SET_KIND, &given.set).is_none(), "{vault:?}");
    }
}

/// Finding D7: with the vault locked the user could not take away a rule, a
/// set, a set in a pane or the developer mode, and had to open the vault
/// first, at which moment they held.
///
/// Fails if any change that takes is refused while the vault is locked, if
/// what was taken counts for a moment when the vault opens in the same run,
/// or if the page lists what the user took away as something to confirm.
#[test]
fn with_the_vault_locked_everything_is_taken_away_at_once_and_stays_so_when_it_opens() {
    let setup = Setup::new(Vault::Locked);
    let gate = setup.start();
    let given = give_everything(&gate);
    setup.place.lock();

    for change in takings(&given) {
        gate.finish(gate.begin(change));
    }
    assert!(setup.on_disk(RULE_KIND, &given.rule).is_none());

    setup.place.unlock();
    assert_all_taken(&gate, &given, "opened in the same run");
    // What is left of the set counts again without a question: its seal was
    // made at the opening, over what the user left of it.
    assert_eq!(counting_rules(&gate, &given.set), ["git_status"]);
    assert!(
        gate.unconfirmed().is_empty(),
        "nothing of it waits: {:?}",
        gate.unconfirmed()
    );
    assert_eq!(gate.seals_left(), 0);
    // The log has each of them, as the user's.
    for word in [
        "approval_set_saved",
        "approval_set_off",
        "simple_commands_off",
        "developer_mode_off",
        "pane_level_read",
    ] {
        assert!(setup.said().contains(&word), "{word}: {:?}", setup.said());
    }
}

/// While the vault is locked only taking works: what would give is refused
/// as before, and nothing of it is written.
///
/// Fails if a change that gives is written at the click, or by `finish`
/// while the seals cannot be made.
#[test]
fn with_the_vault_locked_nothing_is_given() {
    let setup = Setup::new(Vault::Locked);
    let gate = setup.start();
    let set = gate.add_set("Review").expect("a set");
    setup.place.lock();

    assert!(!gate.set_developer(DEVELOPER_ON));
    assert!(!gate.set_simple_commands(1, PaneSite::Local, true));
    assert!(!gate.set_pane_set(1, &set, true));
    assert!(setup.live(DEVELOPER_KIND).is_empty());
    assert!(setup.live(SWITCH_KIND).is_empty());
    assert!(setup.live(PANE_SETS_KIND).is_empty());

    setup.place.unlock();
    assert!(!gate.developer().on);
    assert!(!gate.simple_commands_unasked(1));
    assert!(!set_is_on(&gate, 1, &set));
}

/// A seal whose entry the user took away while the vault was locked, in a
/// run that ended before the vault opened, stands until the next opening.
/// It gives nothing by itself, and once it is settled the old file put back
/// gives nothing either.
///
/// The first half never calls `Gate::settle_seals`: nothing a client may do
/// depends on that call (finding D1 of the review of 24 December 2026: what
/// puts things right must not be what holds the right back). It fails if a
/// reader counted an entry by its seal alone. The second half calls it the
/// way the window does when the vault opened, and fails if a seal without
/// its entry stays, or if dropping it is not in the log.
#[test]
fn a_seal_left_behind_gives_nothing_and_goes_at_the_next_opening() {
    let mut setup = Setup::new(Vault::Locked);
    let gate = setup.start();
    let given = give_everything(&gate);
    let old_rule = setup.on_disk(RULE_KIND, &given.rule).unwrap();
    setup.place.lock();
    drop(gate.begin(UserChange::RuleRemoved(given.rule.clone())));
    drop(gate.begin(UserChange::Developer(DeveloperMode::default())));
    drop(gate);

    let again = setup.restart();
    setup.place.unlock();
    assert!(again.rules().is_empty());
    assert!(!again.developer().on);
    assert_eq!(again.seals_left(), 2, "the page says that seals are left");

    assert_eq!(again.settle_seals(), 2);
    assert_eq!(again.seals_left(), 0);
    assert!(setup.said().contains(&"seals_settled"));
    let left = setup.granting_seals();
    assert!(!left.contains(&(RULE_KIND.to_owned(), given.rule.clone())));
    assert!(!left.iter().any(|(kind, _)| kind == DEVELOPER_KIND));
    // Settled once, nothing more to do.
    assert_eq!(again.settle_seals(), 0);

    setup.plant(RULE_KIND, &given.rule, &old_rule);
    setup.plant(
        DEVELOPER_KIND,
        &setup.live(DEVELOPER_KIND)[0],
        &serde_json::to_value(DEVELOPER_ON).unwrap(),
    );
    assert!(again.rules().is_empty(), "the old file put back");
    assert!(!again.developer().on, "the old file put back");
}

/// The limit `docs/SPEC.md` names, held here so that nobody takes it for
/// closed: while the vault stays locked from the click to the old file
/// being put back, the seal of before still fits that file.
///
/// If this test fails because the rule no longer counts, the limit is gone:
/// then SPEC and the page "AI" say too little, and this test is to be
/// turned round, not deleted.
#[test]
fn while_the_vault_stays_locked_an_old_file_put_back_fits_its_seal_as_spec_says() {
    let mut setup = Setup::new(Vault::Locked);
    let gate = setup.start();
    let given = give_everything(&gate);
    let old_rule = setup.on_disk(RULE_KIND, &given.rule).unwrap();
    setup.place.lock();
    drop(gate.begin(UserChange::RuleRemoved(given.rule.clone())));
    drop(gate);

    setup.plant(RULE_KIND, &given.rule, &old_rule);
    let again = setup.restart();
    setup.place.unlock();
    assert_eq!(again.rules().len(), 1);
}

/// With the vault open there is no such moment: the seal goes before the
/// entry does, at the click.
///
/// Fails if `Gate::drop_and_delete` deletes the entry and leaves its seal
/// for the thread that finishes the change.
#[test]
fn with_the_vault_open_the_seal_goes_at_the_click_and_an_old_file_put_back_counts_for_nothing() {
    let mut setup = Setup::new(Vault::Open);
    let gate = setup.start();
    let given = give_everything(&gate);
    let old_rule = setup.on_disk(RULE_KIND, &given.rule).unwrap();
    let old_set = setup.on_disk(SET_KIND, &given.set).unwrap();

    drop(gate.begin(UserChange::RuleRemoved(given.rule.clone())));
    drop(gate.begin(UserChange::SetRuleRemoved {
        set: given.set.clone(),
        rule: "git_diff".to_owned(),
    }));
    drop(gate);
    setup.plant(RULE_KIND, &given.rule, &old_rule);
    setup.plant(SET_KIND, &given.set, &old_set);

    let again = setup.restart();
    assert!(again.rules().is_empty());
    assert!(counting_rules(&again, &given.set).is_empty());
    assert_eq!(again.seals_left(), 0);
}

/// Finding C2, as a class: a change that gives, begun before one that
/// takes, must not be written after it. The level of a pane is "read". The
/// user sets "all", and corrects to "write" while the first change still
/// waits for the log. The end cuts the second change off.
///
/// Fails if `Gate::keep_level` or `Gate::take_level` write without asking
/// `Gate::gives`, or if `UserChange::takes` judges a level by what is
/// stored at the click ("write" raises "read", so nothing is taken): then
/// the pane is at "all" after the restart.
#[test]
fn a_level_that_is_raised_and_then_lowered_never_ends_above_the_users_last_word() {
    for vault in [Vault::Open, Vault::Absent, Vault::Ended] {
        let mut setup = Setup::new(vault);
        let gate = setup.start();
        assert!(gate.set_pane_level(1, Level::Read));
        let level = |highest| UserChange::PaneLevel { pane: 1, highest };

        let all = gate.begin(level(Level::Run));
        let write = gate.begin(level(Level::Write));
        assert!(
            !gate.finish(all),
            "{vault:?}: not given, something came after"
        );
        assert_eq!(gate.pane_level(1), Level::Read, "{vault:?}");
        // The end of the program: the second change is never finished.
        drop(write);
        drop(gate);
        let again = setup.restart();
        assert!(
            again.pane_level(1) <= Level::Write,
            "{vault:?}: after a restart"
        );

        // And finished in order it is the user's last word.
        let gate = again;
        let all = gate.begin(level(Level::Run));
        let write = gate.begin(level(Level::Write));
        assert!(!gate.finish(all), "{vault:?}");
        assert!(gate.finish(write), "{vault:?}");
        assert_eq!(gate.pane_level(1), Level::Write, "{vault:?}");
    }
}

/// The same class for every other right: what was begun to be given before
/// the user took something away is not written afterwards.
///
/// Fails if a write that gives does not go through `Gate::gives`: the
/// switch of the pane, the developer mode, a set in a pane, a rule into a
/// set.
#[test]
fn what_was_begun_to_be_given_before_a_taking_is_not_given() {
    let setup = Setup::new(Vault::Open);
    let gate = setup.start();
    let set = gate.add_set("Review").expect("a set");
    assert!(gate.add_rule(&Allows::Tool("focus_pane".to_owned())));
    let rule = gate.rules()[0].id.clone();

    let gives = [
        UserChange::SimpleCommands {
            pane: 1,
            site: PaneSite::Local,
            on: true,
        },
        UserChange::Developer(DEVELOPER_ON),
        UserChange::PaneSet {
            pane: 1,
            set: set.clone(),
            on: true,
        },
    ]
    .map(|change| gate.begin(change));
    // The user's later word, about something else altogether.
    let taken = gate.begin(UserChange::RuleRemoved(rule));
    for given in gives {
        assert!(!gate.finish(given));
    }
    assert!(gate.finish(taken));

    assert!(!gate.simple_commands_unasked(1));
    assert!(!gate.developer().on);
    assert!(!set_is_on(&gate, 1, &set));
    assert!(setup.live(SWITCH_KIND).is_empty());
    assert!(setup.live(PANE_SETS_KIND).is_empty());
    assert!(setup
        .live(DEVELOPER_KIND)
        .iter()
        .all(|id| setup.on_disk(DEVELOPER_KIND, id)
            != Some(serde_json::to_value(DEVELOPER_ON).unwrap())));
    // The log does not end on a right that is not there.
    let said = setup.said();
    let last = |word: &str| said.iter().rposition(|said| *said == word);
    assert!(
        last("developer_mode_off") > last("developer_mode_on"),
        "{said:?}"
    );
    assert!(
        last("simple_commands_off") > last("simple_commands_on"),
        "{said:?}"
    );
    // Asked again, with nothing in between, they are given.
    assert!(gate.set_developer(DEVELOPER_ON));
    assert!(gate.set_simple_commands(1, PaneSite::Local, true));
    assert!(gate.set_pane_set(1, &set, true));
}

/// Finding C1: entries nobody sealed, lowered by a click, must not come out
/// sealed. A developer mode that is on with SSH, a set with two rules and a
/// choice of two sets for the pane are planted; the user takes one thing
/// out of each. Of the developer mode only where the page shows the planted
/// switches at all, which is while the vault is locked: there it is
/// switched off, and its switch SSH must not stay behind for the day it is
/// switched on again.
///
/// Fails if `Gate::lower_entry` seals what it wrote without asking for the
/// seal of what stood there before, if `Gate::lower_developer` makes what
/// it writes from the switches of an entry that does not count, or if a
/// reader counted an entry by anything but its own seal or note.
#[test]
fn a_planted_entry_that_a_click_lowers_gives_nothing_and_gets_no_seal_that_gives() {
    for vault in EVERY_VAULT {
        let mut setup = Setup::new(vault);
        let gate = setup.start();
        // One real set, so that a choice can name something that counts,
        // and so that the planted set is one Mimir could have written: a
        // copy of it under another id.
        let real = gate.add_set("Real").expect("a set");
        assert!(gate.add_set_rule(&real, &words("git diff")));
        assert!(gate.add_set_rule(&real, &words("git status")));
        let before = match vault {
            Vault::Open | Vault::Locked => setup.granting_seals(),
            _ => BTreeSet::new(),
        };
        let (set, choice, mode) = (PLANTED, PLANTED, PLANTED);
        let copied = setup.on_disk(SET_KIND, &real).unwrap();
        setup.plant(SET_KIND, set, &copied);
        setup.plant(
            PANE_SETS_KIND,
            choice,
            &json!({"profile": null, "session": SESSION, "created": MADE,
                "sets": [real, REVIEW]}),
        );
        setup.plant(
            DEVELOPER_KIND,
            mode,
            &serde_json::to_value(DEVELOPER_ON).unwrap(),
        );
        drop(gate);
        let gate = setup.restart();
        setup.lock_if_locked();

        let mut changes = vec![
            UserChange::SetRuleRemoved {
                set: set.to_owned(),
                rule: "git_status".to_owned(),
            },
            UserChange::PaneSet {
                pane: 1,
                set: REVIEW.to_owned(),
                on: false,
            },
        ];
        if vault == Vault::Locked {
            // The mode goes off; its switch SSH is as the page showed it.
            changes.push(UserChange::Developer(DeveloperMode {
                on: false,
                ..DEVELOPER_ON
            }));
        }
        for change in changes {
            gate.finish(gate.begin(change));
        }
        // The planted set has one rule less on the disk: the click did
        // lower it, and still it counts for nothing below.
        assert_eq!(
            setup.on_disk(SET_KIND, set).unwrap()["rules"]
                .as_array()
                .map(Vec::len),
            Some(1),
            "{vault:?}"
        );
        drop(gate);

        let again = setup.restart();
        setup.open_again();
        assert!(
            counting_rules(&again, set).is_empty(),
            "{vault:?}: the planted set"
        );
        assert!(
            !set_is_on(&again, 1, &real),
            "{vault:?}: the planted choice"
        );
        assert!(!again.developer().on, "{vault:?}: the planted mode");
        // Not a switch of the planted mode is left to be found later.
        if vault == Vault::Locked {
            assert_eq!(
                setup.on_disk(DEVELOPER_KIND, mode),
                Some(serde_json::to_value(DeveloperMode::LEAST).unwrap()),
                "{vault:?}"
            );
        }
        if matches!(vault, Vault::Open | Vault::Locked) {
            let after = setup.granting_seals();
            let new: Vec<_> = after.difference(&before).collect();
            // The mode that says the least may carry a seal: it gives
            // nothing. Nothing else was sealed.
            assert!(
                new.iter().all(|(kind, _)| kind == DEVELOPER_KIND),
                "{vault:?}: {new:?}"
            );
        }
    }
}

/// Finding D8: the page showed the switches of a planted developer entry
/// and sent them back with the one switch the user changed; taking such an
/// entry away sealed its other switches.
///
/// Fails if `Gate::developer_switches` gives the switches of an entry that
/// does not count, if `Gate::finish_developer` compares with anything but
/// what the page showed, or if `Gate::discard` writes a switch of the
/// planted entry.
#[test]
fn the_switches_of_a_developer_mode_nobody_sealed_are_neither_shown_sent_nor_sealed() {
    for vault in [Vault::Open, Vault::Absent, Vault::Ended] {
        let mut setup = Setup::new(vault);
        setup.plant(
            DEVELOPER_KIND,
            PLANTED,
            &serde_json::to_value(DEVELOPER_ON).unwrap(),
        );
        let gate = setup.restart();
        assert_eq!(gate.developer_switches(), DeveloperMode::LEAST, "{vault:?}");
        assert!(!gate.developer().on, "{vault:?}");

        // The page: the switches as shown, with the one the user pressed.
        let pressed = DeveloperMode {
            on: true,
            ..gate.developer_switches()
        };
        assert!(gate.set_developer(pressed), "{vault:?}");
        assert!(
            gate.developer().on && !gate.developer().ssh_free(),
            "{vault:?}"
        );
        assert!(gate.developer_switches().off_at_start, "{vault:?}");
        let said = setup.said();
        assert!(said.contains(&"developer_mode_on"), "{vault:?}: {said:?}");
        assert!(!said.contains(&"developer_ssh_on"), "{vault:?}: {said:?}");
    }

    // "Take away" on the list of entries to confirm.
    let mut setup = Setup::new(Vault::Open);
    setup.plant(
        DEVELOPER_KIND,
        PLANTED,
        &serde_json::to_value(DEVELOPER_ON).unwrap(),
    );
    let gate = setup.restart();
    assert!(gate.discard(SealedKind::Developer, PLANTED));
    assert_eq!(
        setup.on_disk(DEVELOPER_KIND, PLANTED),
        Some(serde_json::to_value(DeveloperMode::LEAST).unwrap())
    );
    assert!(gate.set_developer(DeveloperMode {
        on: true,
        ..gate.developer_switches()
    }));
    assert!(
        !gate.developer().ssh_free(),
        "SSH was never the user's word"
    );
}

/// What a run that ended with the vault locked left lowered gets its seal at
/// the next opening, and never more than the seal of before kept: a level
/// that was lowered, and a choice of sets with one set less. Until then the
/// lower of the two holds for the level, and nothing is on in the pane.
///
/// Fails if `Gate::settle_seals` seals an entry that says more than its
/// seal kept, or leaves one that says less without a seal (then the old
/// file put back would fit the old seal for good).
#[test]
fn a_lowered_level_and_choice_get_their_seal_at_the_next_opening_and_never_a_higher_one() {
    let mut setup = Setup::new(Vault::Locked);
    let gate = setup.start();
    let given = give_everything(&gate);
    assert!(gate.set_pane_set(1, REVIEW, true));
    let level = setup.live(PANE_LEVEL_KIND)[0].clone();
    let choice = setup.live(PANE_SETS_KIND)[0].clone();
    let old_level = setup.on_disk(PANE_LEVEL_KIND, &level).unwrap();
    setup.place.lock();
    drop(gate.begin(UserChange::PaneLevel {
        pane: 1,
        highest: Level::Read,
    }));
    drop(gate.begin(UserChange::PaneSet {
        pane: 1,
        set: given.set.clone(),
        on: false,
    }));
    drop(gate);

    let again = setup.restart();
    setup.place.unlock();
    assert_eq!(again.pane_level(1), Level::Read);
    assert!(!again.pane_sets().contains_key(&1), "not told yet: nothing");
    assert_eq!(again.settle_seals(), 2);
    assert_eq!(again.pane_level(1), Level::Read);
    assert!(set_is_on(&again, 1, REVIEW));
    assert!(!set_is_on(&again, 1, &given.set));
    // The old files put back: more than the seals say now.
    let more = json!({"profile": null, "session": SESSION, "created": MADE,
        "sets": [given.set, REVIEW]});
    setup.plant(PANE_LEVEL_KIND, &level, &old_level);
    setup.plant(PANE_SETS_KIND, &choice, &more);
    assert_eq!(again.settle_seals(), 0, "what says more is never sealed");
    assert_eq!(again.pane_level(1), Level::Read);
    assert!(!again.pane_sets().contains_key(&1));
}

/// Finding D5: planted files could use the seals up. Settling replaces a
/// seal that is there or drops one, and never adds one.
///
/// Fails if `Gate::settle_seals` seals an entry that had no seal.
#[test]
fn settling_never_adds_a_seal_however_many_entries_are_planted() {
    let setup = Setup::new(Vault::Open);
    let gate = setup.start();
    give_everything(&gate);
    let before = setup.granting_seals();
    let Reading::Open(opened) = setup.seals.reading() else {
        panic!("open");
    };
    let levels = opened.sealed_ids(PANE_LEVEL_KIND).len();
    for number in 0..40_u32 {
        let id = format!("{number:032x}");
        let session = format!("planted-{number}");
        setup.plant(
            PANE_LEVEL_KIND,
            &id,
            &json!({"profile": null, "session": session, "highest": 1}),
        );
        setup.plant(
            PANE_SETS_KIND,
            &id,
            &json!({"profile": null, "session": session, "created": MADE, "sets": []}),
        );
    }
    assert_eq!(gate.settle_seals(), 0);
    assert_eq!(setup.granting_seals(), before);
    let Reading::Open(opened) = setup.seals.reading() else {
        panic!("open");
    };
    assert_eq!(opened.sealed_ids(PANE_LEVEL_KIND).len(), levels);
}
