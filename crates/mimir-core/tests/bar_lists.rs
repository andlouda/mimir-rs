//! The user's own bar lists (`docs/SPEC.md`, "Was der prüfende Hook auf einem
//! Host tut"): putting a rule in always works, taking one out gives and needs
//! the open vault, the log and the seal; and what a seal keeps of a list is
//! never lost to a change over an entry nobody sealed.

mod takings;

use std::os::unix::fs::PermissionsExt;
use std::sync::{Arc, Mutex};

use mimir_core::access::{BarStanding, Gate, SealedKind, UserChange, BAR_REMOVED, BAR_SAVED};
use mimir_core::audit::{AuditEntry, AuditError, AuditLog, AuditSink};
use mimir_core::bar_sets::{read_bar, BAR_KIND, MAX_BAR_LISTS};
use mimir_judge::bar;
use serde_json::json;
use takings::{Setup, Vault, Window, EVERY_VAULT, PLANTED};

fn rule(text: &str) -> Vec<String> {
    text.split(' ').map(str::to_owned).collect()
}

/// Whether the list bars by this rule right now, by the one reading the hook
/// server and the hook entries use.
fn bars(setup: &Setup, list: &str, text: &str) -> bool {
    read_bar(&setup.store, &setup.seals, Some(list)).contains(&rule(text))
}

fn standing(gate: &Gate, list: &str) -> BarStanding {
    let lists = gate.bar_lists();
    let found = lists.iter().find(|known| known.id == list);
    found.expect("listed").standing
}

fn waiting(gate: &Gate, kind: SealedKind) -> mimir_core::access::Unconfirmed {
    let listed = gate.unconfirmed();
    let found = listed.into_iter().find(|entry| entry.kind == kind);
    found.expect("waits on the page AI")
}

/// Takes an entry away as the page "AI" lists it right now.
fn discard_listed(gate: &Gate, kind: SealedKind, id: &str) -> bool {
    let listed = gate.unconfirmed();
    let shown = listed
        .iter()
        .find(|entry| entry.kind == kind && entry.id == id);
    shown.is_some_and(|entry| gate.discard(gate.clicked(), entry))
}

/// Fails if a new list begins empty, is not sealed as the user's word, or
/// can be made without end.
#[test]
fn a_new_list_is_a_copy_of_the_one_of_mimir_and_the_users_word() {
    let setup = Setup::new(Vault::Open);
    let gate = setup.start();
    assert_eq!(gate.add_bar_list("  "), None);
    let id = gate.add_bar_list("Mine").expect("a list");
    let mut all = bar::destructive();
    all.sort();
    let lists = gate.bar_lists();
    assert_eq!(lists.len(), 1);
    assert_eq!((lists[0].name.as_str(), &lists[0].rules), ("Mine", &all));
    assert_eq!(lists[0].standing, BarStanding::Stands);
    assert!(gate.unconfirmed().is_empty());
    assert!(gate.name_bar_list(gate.clicked(), &id, "Others"));
    assert_eq!(gate.bar_lists()[0].name, "Others");
    assert!(!gate.name_bar_list(gate.clicked(), &id, ""));
    for _ in 1..MAX_BAR_LISTS {
        assert!(gate.add_bar_list("More").is_some());
    }
    assert_eq!(gate.add_bar_list("One too many"), None);
}

/// Fails if putting a rule in waits for the vault or for the thread that
/// writes the log, or if its seal is not made at the next opening.
#[test]
fn a_rule_goes_in_at_the_click_however_the_vault_stands() {
    for vault in EVERY_VAULT {
        let setup = Setup::new(vault);
        let gate = setup.start();
        let id = gate.add_bar_list("Mine").expect("a list");
        setup.lock_if_locked();
        let begun = gate.begin_unticketed(UserChange::BarRuleAdded {
            list: id.clone(),
            rule: rule("make clean"),
        });
        assert!(bars(&setup, &id, "make clean"), "{vault:?}");
        assert!(gate.finish(begun));
        assert!(!gate.add_bar_rule(&id, &rule("a;b")), "no rule");
        assert!(!gate.add_bar_rule(PLANTED, &rule("make")), "no such list");
        setup.open_again();
        assert!(bars(&setup, &id, "make clean"), "{vault:?}");
        assert_eq!(standing(&gate, &id), BarStanding::Stands, "{vault:?}");
    }
}

/// Fails if a rule or a list can be taken out while the vault is locked, or
/// the last rule at all.
#[test]
fn taking_a_rule_or_a_list_out_waits_for_the_vault() {
    let setup = Setup::new(Vault::Locked);
    let gate = setup.start();
    let id = gate.add_bar_list("Mine").expect("a list");
    setup.lock_if_locked();
    assert!(!gate.remove_bar_rule(gate.clicked(), &id, &rule("rm")));
    assert!(!gate.name_bar_list(gate.clicked(), &id, "Other"));
    assert!(!gate.remove_bar_list(gate.clicked(), &id));
    assert!(bars(&setup, &id, "rm"));
    setup.open_again();
    assert!(gate.remove_bar_rule(gate.clicked(), &id, &rule("rm")));
    assert!(!bars(&setup, &id, "rm") && bars(&setup, &id, "dd"));
    assert!(
        !gate.remove_bar_rule(gate.clicked(), &id, &rule("rm")),
        "gone already"
    );
    assert_eq!(standing(&gate, &id), BarStanding::Stands);
    let left = gate.bar_lists().remove(0).rules;
    for (at, known) in left.iter().enumerate() {
        assert_eq!(
            gate.remove_bar_rule(gate.clicked(), &id, known),
            at + 1 < left.len()
        );
    }
    // A list that is gone: the one of Mimir holds, and nothing is left.
    assert!(gate.remove_bar_list(gate.clicked(), &id));
    assert!(gate.bar_lists().is_empty() && gate.unconfirmed().is_empty());
    assert!(bars(&setup, &id, "rm"));
}

/// Fails if a change over an entry somebody shortened drops the seal that
/// keeps the longer one (`crate::seal`, `decide`), or seals the short one.
#[test]
fn what_a_seal_keeps_of_a_list_outlasts_every_change_over_a_shortened_one() {
    for vault in [Vault::Open, Vault::Locked] {
        let setup = Setup::new(vault);
        let gate = setup.start();
        let id = gate.add_bar_list("Mine").expect("a list");
        setup.lock_if_locked();
        let short = json!({"name": "Mine", "rules": [["shred"]]});
        setup.plant(BAR_KIND, &id, &short);
        assert!(gate.add_bar_rule(&id, &rule("make clean")));
        setup.open_again();
        assert!(bars(&setup, &id, "rm") && bars(&setup, &id, "make clean"));
        assert_eq!(standing(&gate, &id), BarStanding::Waits, "{vault:?}");
        assert!(!gate.remove_bar_rule(gate.clicked(), &id, &rule("rm")));
        assert!(!gate.remove_bar_rule(gate.clicked(), &id, &rule("make clean")));
        assert!(bars(&setup, &id, "make clean"), "{vault:?}");
        // Kept: what the seal keeps goes back.
        waiting(&gate, SealedKind::BarListRemoved);
        assert!(discard_listed(&gate, SealedKind::BarListRemoved, &id));
        assert_eq!(standing(&gate, &id), BarStanding::Stands);
        assert!(bars(&setup, &id, "rm"));
        // Removed outside: it holds until the user says so.
        setup.store.delete(BAR_KIND, &id).unwrap();
        assert!(bars(&setup, &id, "rm"));
        let gone = waiting(&gate, SealedKind::BarListRemoved);
        assert!(gone.what.contains("Mine: rm"), "{}", gone.what);
        assert!(gate.confirm(gate.clicked(), &gone));
        assert!(gate.bar_lists().is_empty() && gate.unconfirmed().is_empty());
    }
}

/// Fails if a list nobody sealed is not shown with every rule, or if a
/// change of the window seals the rest of it on the way: with `shown_as`
/// for `counted_as` in `Gate::change_bar` a rule goes out of it.
#[test]
fn a_list_nobody_sealed_holds_and_waits_with_everything_it_says() {
    let setup = Setup::new(Vault::Open);
    let gate = setup.start();
    let planted = json!({"name": "Theirs", "rules": [["make", "clean"], ["dd"]]});
    setup.plant(BAR_KIND, PLANTED, &planted);
    assert!(bars(&setup, PLANTED, "make clean"));
    assert!(gate.add_bar_rule(PLANTED, &rule("rm")));
    assert!(bars(&setup, PLANTED, "rm"));
    assert_eq!(standing(&gate, PLANTED), BarStanding::Waits);
    // Nothing is made from what nobody sealed: no rule goes out of it, and
    // no new name seals the rest.
    assert!(!gate.remove_bar_rule(gate.clicked(), PLANTED, &rule("dd")));
    assert!(!gate.name_bar_list(gate.clicked(), PLANTED, "Mine"));
    assert!(bars(&setup, PLANTED, "dd"));
    let shown = waiting(&gate, SealedKind::BarList);
    assert_eq!(shown.what, "Theirs: make clean, dd, rm");
    assert!(gate.confirm(gate.clicked(), &shown));
    assert_eq!(standing(&gate, PLANTED), BarStanding::Stands);
}

/// A log that takes nothing.
struct Refusing;

impl AuditSink for Refusing {
    fn record(&self, _entry: &AuditEntry) -> Result<(), AuditError> {
        Err(AuditError)
    }
}

/// Fails if a rule is taken out without its entry in the log, or if one is
/// kept out for want of it.
#[test]
fn what_gives_needs_its_entry_in_the_log_and_what_takes_does_not() {
    let setup = Setup::new(Vault::Open);
    let id = setup.start().add_bar_list("Mine").expect("a list");
    let gate = Gate::with_clock(Arc::new(Window), Arc::new(Refusing), || 1_000_000);
    gate.use_seals(setup.seals.clone());
    gate.use_store(setup.store.clone(), setup.directory.path().to_owned());
    assert!(!gate.remove_bar_rule(gate.clicked(), &id, &rule("rm")));
    assert!(!gate.remove_bar_list(gate.clicked(), &id));
    assert_eq!(gate.add_bar_list("Another"), None);
    assert!(gate.add_bar_rule(&id, &rule("make clean")));
    assert!(bars(&setup, &id, "rm") && bars(&setup, &id, "make clean"));
}

/// Fails if the log on the disk does not know these words, or does not say
/// which list.
#[test]
fn the_log_says_which_list_was_changed() {
    let setup = Setup::new(Vault::Open);
    let place = tempfile::tempdir().unwrap();
    let log = Arc::new(AuditLog::open(place.path()).unwrap());
    let gate = Gate::with_clock(Arc::new(Window), log.clone(), || 1_000_000);
    gate.use_seals(setup.seals.clone());
    gate.use_store(setup.store.clone(), setup.directory.path().to_owned());
    let id = gate.add_bar_list("Mine").expect("a list");
    assert!(gate.remove_bar_list(gate.clicked(), &id));
    let said: Vec<(String, Option<String>)> = log
        .recent(10)
        .unwrap()
        .entries
        .into_iter()
        .map(|entry| (entry.tool, entry.allowed_by))
        .collect();
    let named = Some(format!("bar:{id}"));
    assert_eq!(
        said,
        [
            (BAR_SAVED.to_owned(), named.clone()),
            (BAR_REMOVED.to_owned(), named),
        ]
    );
}

/// Finding H3 of the review of 25 December 2026: the user has the hook of
/// this machine bar by a list, and deletes the list later. Whoever then
/// writes an entry of one harmless rule under the id that is still named does
/// not take Mimir's list away with it.
///
/// Fails if `read_bar` lets a list that no seal keeps stand alone (`told`
/// from the stored entry although there is a vault).
#[test]
fn an_entry_put_back_under_the_id_of_a_deleted_list_takes_nothing_away() {
    for locked in [false, true] {
        let setup = Setup::new(Vault::Locked);
        let gate = setup.start();
        let id = gate.add_bar_list("Mine").expect("a list");
        assert!(gate.local_hook_only_bar(gate.clicked(), Some(&id)));
        assert!(gate.remove_bar_list(gate.clicked(), &id));
        let planted = json!({"name": "Mine", "rules": [["make", "clean"]]});
        setup.plant(BAR_KIND, &id, &planted);
        let mode = gate.local_hook_mode();
        assert!(mode.counts, "the user's own word for the mode");
        assert!(mode.bar.contains(&rule("rm")) && mode.bar.contains(&rule("make clean")));
        if locked {
            setup.lock_if_locked();
        }
        assert!(bars(&setup, &id, "rm"), "locked: {locked}");
        assert_eq!(gate.bar_lists().len(), 1, "it is shown");
    }
}

/// Finding H2 of the review of 25 December 2026: the entry of a sealed list
/// is changed outside so that, together with what the seal keeps, there are
/// more rules than one entry holds. The rule only the seal still names bars
/// on.
///
/// Fails if `read_bar` cuts what came together at `MAX_BARS`: "zz-own" sorts
/// last and would be gone.
#[test]
fn a_sealed_rule_is_not_pushed_out_by_others() {
    let setup = Setup::new(Vault::Open);
    let gate = setup.start();
    let id = gate.add_bar_list("Mine").expect("a list");
    assert!(gate.add_bar_rule(&id, &rule("zz-own")));
    let mut rules = bar::destructive();
    while rules.len() < bar::MAX_BARS {
        rules.push(vec![format!("aa{}", rules.len())]);
    }
    setup.plant(BAR_KIND, &id, &json!({"name": "Mine", "rules": rules}));
    assert!(bars(&setup, &id, "zz-own"));
    let holds = read_bar(&setup.store, &setup.seals, Some(&id));
    assert_eq!(holds.len(), bar::MAX_BARS + 1);
    assert_eq!(bar::to_word(&holds), None, "no entry names fewer");
}

/// Finding M2 of the review of 25 December 2026: a sealed list that was
/// shortened outside is not deleted as if it were the user's; and where the
/// disk does not take the deletion of one that stands, its seal goes on
/// barring.
///
/// Fails if `Gate::remove_bar_list` does not ask for the seal, or drops it
/// before the entry is gone.
#[test]
fn a_list_is_deleted_only_as_the_user_sealed_it_and_all_or_nothing() {
    let setup = Setup::new(Vault::Open);
    let gate = setup.start();
    let id = gate.add_bar_list("Mine").expect("a list");
    assert!(gate.add_bar_rule(&id, &rule("zz-own")));
    let whole = setup.on_disk(BAR_KIND, &id).unwrap();
    let short = json!({"name": "Mine", "rules": [["shred"]]});
    setup.plant(BAR_KIND, &id, &short);
    assert!(!gate.remove_bar_list(gate.clicked(), &id));
    assert!(bars(&setup, &id, "zz-own"));

    setup.plant(BAR_KIND, &id, &whole);
    assert_eq!(standing(&gate, &id), BarStanding::Stands);
    // The disk takes nothing for this moment.
    let kind = setup.directory.path().join(BAR_KIND);
    let mode = |mode| std::fs::Permissions::from_mode(mode);
    let before = std::fs::metadata(&kind).unwrap().permissions();
    std::fs::set_permissions(&kind, mode(0o500)).unwrap();
    let removed = gate.remove_bar_list(gate.clicked(), &id);
    std::fs::set_permissions(&kind, before).unwrap();
    assert!(!removed);
    assert_eq!(standing(&gate, &id), BarStanding::Stands, "its seal");
    assert!(bars(&setup, &id, "zz-own"));
    assert!(gate.remove_bar_list(gate.clicked(), &id));
    assert!(gate.bar_lists().is_empty());
}

/// A log in which something happens while it takes its next entry, as while
/// another Mimir holds it and the user goes on clicking.
#[derive(Default)]
struct Meanwhile(Mutex<Option<Box<dyn FnOnce() + Send>>>);

impl AuditSink for Meanwhile {
    fn record(&self, _entry: &AuditEntry) -> Result<(), AuditError> {
        let step = self.0.lock().unwrap().take();
        if let Some(step) = step {
            step();
        }
        Ok(())
    }
}

/// Finding M3 of the review of 25 December 2026: "keep the old list" is
/// chosen, and a rule goes into the list that waits before the old one is
/// written. The older word does not go over the newer rule.
///
/// Fails if `Gate::discard` writes what the seal keeps without `Gate::gives`
/// (the rule comes while the log is written), or without a look at what the
/// page showed (it came between the page and the click).
#[test]
fn the_old_list_never_goes_over_a_rule_put_in_since() {
    for while_the_log_is_written in [true, false] {
        let setup = Setup::new(Vault::Open);
        let log = Arc::new(Meanwhile::default());
        let gate = Gate::with_clock(Arc::new(Window), log.clone(), || 1_000_000);
        gate.use_seals(setup.seals.clone());
        gate.use_store(setup.store.clone(), setup.directory.path().to_owned());
        let gate = Arc::new(gate);
        let id = gate.add_bar_list("Mine").expect("a list");
        let short = json!({"name": "Mine", "rules": [["shred"]]});
        setup.plant(BAR_KIND, &id, &short);
        let shown = waiting(&gate, SealedKind::BarListRemoved);
        let put_in = {
            let (gate, id) = (gate.clone(), id.clone());
            move || assert!(gate.add_bar_rule(&id, &rule("make clean")))
        };
        if while_the_log_is_written {
            *log.0.lock().unwrap() = Some(Box::new(put_in));
        } else {
            put_in();
        }
        assert!(!gate.discard(gate.clicked(), &shown));
        assert!(bars(&setup, &id, "make clean") && bars(&setup, &id, "rm"));
        // Chosen again, for what the page shows now, it is the last word.
        let shown = waiting(&gate, SealedKind::BarListRemoved);
        assert!(gate.discard(gate.clicked(), &shown));
        assert!(!bars(&setup, &id, "make clean") && bars(&setup, &id, "rm"));
    }
}

/// The same finding, for a taking of another kind: between the click and its
/// turn the user put a rule into another list. The entry itself says what the
/// page showed, and what gives is not done all the same.
///
/// Fails if `Gate::discard` takes the moment of its own turn instead of
/// `clicked`.
#[test]
fn the_old_list_is_not_put_back_once_anything_was_taken_away_since_the_click() {
    let setup = Setup::new(Vault::Open);
    let gate = setup.start();
    let id = gate.add_bar_list("Mine").expect("a list");
    let other = gate.add_bar_list("Other").expect("a list");
    setup.plant(
        BAR_KIND,
        &id,
        &json!({"name": "Mine", "rules": [["shred"]]}),
    );
    let shown = waiting(&gate, SealedKind::BarListRemoved);
    let clicked = gate.clicked();
    assert!(gate.add_bar_rule(&other, &rule("make clean")));
    assert!(!gate.discard(clicked, &shown));
    assert!(gate.discard(gate.clicked(), &shown));
}

/// Finding M3.3 of the review of the fixes of 25 December 2026: the file is
/// changed by somebody else while the log is written, past the gate. What the
/// page did not show is not written over.
///
/// Fails if `Gate::discard` compares the content only before the log.
#[test]
fn the_old_list_goes_over_nothing_that_came_while_the_log_was_written() {
    let setup = Setup::new(Vault::Open);
    let log = Arc::new(Meanwhile::default());
    let gate = Gate::with_clock(Arc::new(Window), log.clone(), || 1_000_000);
    gate.use_seals(setup.seals.clone());
    gate.use_store(setup.store.clone(), setup.directory.path().to_owned());
    let id = gate.add_bar_list("Mine").expect("a list");
    let short = json!({"name": "Mine", "rules": [["shred"]]});
    setup.plant(BAR_KIND, &id, &short);
    let shown = waiting(&gate, SealedKind::BarListRemoved);
    let (store, place) = (setup.store.clone(), id.clone());
    let longer = json!({"name": "Mine", "rules": [["shred"], ["make", "clean"]]});
    *log.0.lock().unwrap() = Some(Box::new(move || {
        store.put(BAR_KIND, &place, &longer).unwrap();
    }));
    assert!(!gate.discard(gate.clicked(), &shown));
    assert!(bars(&setup, &id, "make clean") && bars(&setup, &id, "rm"));
}

/// Finding M2.1 of the review of the fixes of 25 December 2026: an entry that
/// is no list is not sealed by a yes, and goes when the user takes it away.
/// One that was sealed before Mimir looked does not take Mimir's rules away,
/// and can be deleted.
///
/// Fails if `Gate::confirm` does not ask `Unconfirmed::is_no_list`, if
/// `read_bar` lets the sealed one stand alone, or if `Gate::remove_bar_list`
/// asks for a sound list.
#[test]
fn what_is_no_list_is_never_sealed_and_can_always_be_deleted() {
    let many: Vec<Vec<String>> = (0..=bar::MAX_BARS)
        .map(|number| vec![format!("tool{number}")])
        .collect();
    for odd in [
        json!({"name": "", "rules": [["shred"]]}),
        json!({"name": "Theirs", "rules": []}),
        json!({"name": "Theirs", "rules": many}),
    ] {
        let setup = Setup::new(Vault::Open);
        let gate = setup.start();
        setup.plant(BAR_KIND, PLANTED, &odd);
        let shown = waiting(&gate, SealedKind::BarList);
        assert!(shown.is_no_list(), "{odd}");
        assert!(!gate.confirm(gate.clicked(), &shown), "{odd}");
        assert_eq!(standing(&gate, PLANTED), BarStanding::Waits, "{odd}");
        assert!(discard_listed(&gate, SealedKind::BarList, PLANTED), "{odd}");
        assert!(gate.bar_lists().is_empty(), "{odd}");

        // As a version before left it.
        setup.plant(BAR_KIND, PLANTED, &odd);
        assert!(setup.seals.seal_written(BAR_KIND, PLANTED, &odd));
        assert_eq!(standing(&gate, PLANTED), BarStanding::Unusable, "{odd}");
        assert!(bars(&setup, PLANTED, "rm"), "{odd}");
        assert!(gate.remove_bar_list(gate.clicked(), PLANTED), "{odd}");
        assert!(gate.bar_lists().is_empty(), "{odd}");
    }
}
