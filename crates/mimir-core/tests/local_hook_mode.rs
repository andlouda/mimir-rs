//! What the checking hook of this machine does (`docs/SPEC.md`, "Nur sperren
//! auf diesem Rechner"): "only bar" asks less, so it is given only with the
//! open vault, the log and a list that carries its seal, and counts only with
//! its own; back to asking works always and at the click.

mod takings;

use mimir_core::access::{Gate, SealedKind, UserChange, LOCAL_ASKS, LOCAL_ONLY_BAR};
use mimir_core::bar_sets::{BAR_KIND, LOCAL_MODE_KIND};
use serde_json::json;
use takings::{Setup, Vault, EVERY_VAULT, PLANTED};

fn only_bars(gate: &Gate) -> bool {
    gate.local_hook_mode().counts
}

/// Fails if going back to asking waits for the vault or the thread that
/// writes the log, or if an old file put back counts after the next opening.
#[test]
fn it_asks_again_at_the_click_however_the_vault_stands() {
    for vault in EVERY_VAULT {
        let mut setup = Setup::new(vault);
        let gate = setup.start();
        assert!(!only_bars(&gate));
        assert!(gate.local_hook_only_bar(gate.clicked(), None), "{vault:?}");
        assert!(only_bars(&gate), "{vault:?}");
        let id = setup.live(LOCAL_MODE_KIND).remove(0);
        let old = setup.on_disk(LOCAL_MODE_KIND, &id).unwrap();
        setup.lock_if_locked();
        let begun = gate.begin(UserChange::LocalHookAsks);
        assert!(setup.live(LOCAL_MODE_KIND).is_empty(), "{vault:?}");
        assert!(gate.finish(begun));
        assert_eq!(setup.said(), [LOCAL_ONLY_BAR, LOCAL_ASKS]);
        setup.open_again();
        let again = setup.restart();
        assert!(!only_bars(&again), "{vault:?}");
        if matches!(vault, Vault::Open | Vault::Locked) {
            again.settle_seals();
            setup.plant(LOCAL_MODE_KIND, &id, &old);
            assert!(!only_bars(&again), "{vault:?}: the old file");
        }
    }
}

/// Fails if the mode can be switched on while the vault is locked, by a list
/// nobody sealed or that is not there, or if two entries stand for it.
#[test]
fn it_is_switched_on_only_with_the_open_vault_and_a_list_that_stands() {
    let setup = Setup::new(Vault::Locked);
    let gate = setup.start();
    let mine = gate.add_bar_list("Mine").expect("a list");
    let planted = json!({"name": "Theirs", "rules": [["shred"]]});
    setup.plant(BAR_KIND, PLANTED, &planted);
    assert!(!gate.local_hook_only_bar(gate.clicked(), Some(PLANTED)));
    assert!(!gate.local_hook_only_bar(gate.clicked(), Some("no id")));
    assert!(gate.local_hook_only_bar(gate.clicked(), None));
    assert!(gate.local_hook_only_bar(gate.clicked(), Some(&mine)));
    assert_eq!(setup.live(LOCAL_MODE_KIND).len(), 1);
    let mode = gate.local_hook_mode();
    assert_eq!(mode.says.unwrap().bar_set, Some(mine));
    assert!(mode.bar.contains(&vec!["rm".to_owned()]));
    setup.lock_if_locked();
    assert!(!only_bars(&gate), "locked: it asks");
    let before = setup.live(LOCAL_MODE_KIND);
    assert!(!gate.local_hook_only_bar(gate.clicked(), None));
    assert_eq!(setup.live(LOCAL_MODE_KIND), before, "nothing was written");
    setup.open_again();
    assert!(only_bars(&gate));
}

/// Fails if the question about the vault is taken out of
/// `Gate::local_hook_only_bar`: with no mode chosen before, an entry without
/// a seal would stand there, for a choice the window said was refused.
#[test]
fn while_the_vault_is_locked_the_first_choice_writes_nothing() {
    let setup = Setup::new(Vault::Locked);
    let gate = setup.start();
    setup.lock_if_locked();
    assert!(!gate.local_hook_only_bar(gate.clicked(), None));
    assert!(setup.live(LOCAL_MODE_KIND).is_empty());
    setup.open_again();
    assert!(!only_bars(&gate) && gate.unconfirmed().is_empty());
}

/// Fails if an entry somebody else wrote switches the hook to only bar, or
/// if the page "AI" does not list it by the name of its list.
#[test]
fn one_nobody_sealed_waits_for_the_user() {
    let setup = Setup::new(Vault::Open);
    let gate = setup.start();
    let mine = gate.add_bar_list("Mine").expect("a list");
    let planted = json!({"hooks_mode": "only_bar", "bar_set": mine});
    setup.plant(LOCAL_MODE_KIND, PLANTED, &planted);
    assert!(!only_bars(&gate));
    assert!(gate.local_hook_mode().says.is_some(), "said, not hidden");
    let listed = gate.unconfirmed();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0].kind, SealedKind::LocalHookMode);
    assert_eq!(listed[0].what, "Mine");
    assert!(gate.confirm(gate.clicked(), &listed[0]));
    assert!(only_bars(&gate));
    assert_eq!(setup.said().last(), Some(&LOCAL_ONLY_BAR));
    // One that says something Mimir does not write is none.
    let odd = json!({"hooks_mode": "only_bar", "bar_set": "../x"});
    setup.plant(LOCAL_MODE_KIND, PLANTED, &odd);
    assert_eq!(gate.local_hook_mode().says, None);
}

/// Finding H4 of the review of 25 December 2026: a planted mode that names a
/// planted list. A yes to the mode is a yes to the list, so the list comes
/// first; and the log says what every other way to switch it on says.
///
/// Fails if `Gate::confirm` seals the mode without `Gate::list_in_force_of`,
/// if it does not write `LOCAL_ONLY_BAR`, or if a list without a name is told
/// like the one of Mimir.
#[test]
fn a_mode_is_confirmed_only_after_the_list_it_names() {
    let setup = Setup::new(Vault::Open);
    let gate = setup.start();
    let list = "cc11cc11cc11cc11cc11cc11cc11cc11";
    setup.plant(
        BAR_KIND,
        list,
        &json!({"name": "", "rules": [["shred"]]}),
    );
    let planted = json!({"hooks_mode": "only_bar", "bar_set": list});
    setup.plant(LOCAL_MODE_KIND, PLANTED, &planted);
    let mode = |gate: &Gate| {
        let listed = gate.unconfirmed();
        let mut found = listed.into_iter();
        found
            .find(|entry| entry.kind == SealedKind::LocalHookMode)
            .expect("listed")
    };
    let shown = mode(&gate);
    assert_eq!(shown.what, list, "by its id, not as the one of Mimir");
    assert!(!shown.list.as_ref().expect("a list").stands);
    assert!(!gate.confirm(gate.clicked(), &shown));
    assert!(!only_bars(&gate));
    assert!(setup.said().is_empty(), "{:?}", setup.said());

    // The list, with a name a list can have, and then the mode.
    setup.plant(
        BAR_KIND,
        list,
        &json!({"name": "Theirs", "rules": [["shred"]]}),
    );
    let listed = gate.unconfirmed();
    let bar = listed
        .iter()
        .find(|entry| entry.kind == SealedKind::BarList)
        .expect("listed");
    assert!(gate.confirm(gate.clicked(), bar));
    let shown = mode(&gate);
    assert!(shown.list.as_ref().expect("a list").stands);
    assert!(gate.confirm(gate.clicked(), &shown));
    assert!(only_bars(&gate));
    assert_eq!(setup.said().last(), Some(&LOCAL_ONLY_BAR));
}

/// Finding M3.2 of the review of the fixes of 25 December 2026: a newer entry
/// nobody sealed stands in front of the user's own, and the user switches it
/// off on the page "AI". The hook asks; the older one does not hold again.
///
/// Fails if `Gate::discard` deletes only the entry the page lists.
#[test]
fn switching_a_planted_mode_off_brings_no_older_one_back() {
    let setup = Setup::new(Vault::Open);
    let gate = setup.start();
    assert!(gate.local_hook_only_bar(gate.clicked(), None));
    let own = setup.live(LOCAL_MODE_KIND).remove(0);
    let mine = gate.add_bar_list("Mine").expect("a list");
    // The newest counts; of two of the same moment the one with the later id.
    let later = "ffffffffffffffffffffffffffffffff";
    assert!(own.as_str() < later);
    let planted = json!({"hooks_mode": "only_bar", "bar_set": mine});
    setup.plant(LOCAL_MODE_KIND, later, &planted);
    assert!(!only_bars(&gate));
    let listed = gate.unconfirmed();
    let shown = listed
        .iter()
        .find(|entry| entry.kind == SealedKind::LocalHookMode)
        .expect("listed");
    assert!(gate.discard(gate.clicked_away(shown), shown));
    assert_eq!(gate.local_hook_mode().says, None, "it asks");
    assert!(setup.live(LOCAL_MODE_KIND).is_empty());
}

/// Finding H4.3 of the review of the fixes of 25 December 2026: the user takes
/// something away while the log takes the entry that the mode goes on. It is not
/// written, and the log says last that the hook asks.
///
/// Fails if `Gate::local_hook_only_bar_by` or `Gate::confirm` leaves its entry
/// standing alone.
#[test]
fn a_mode_that_was_logged_and_not_written_is_logged_as_off() {
    let setup = Setup::new(Vault::Open);
    let gate = setup.start();
    let clicked = gate.clicked();
    let _ = gate.finish(gate.begin(UserChange::LocalHookAsks));
    assert!(!gate.local_hook_only_bar(clicked, None));
    assert_eq!(setup.said(), [LOCAL_ONLY_BAR, LOCAL_ASKS]);
    let planted = json!({"hooks_mode": "only_bar"});
    setup.plant(LOCAL_MODE_KIND, PLANTED, &planted);
    let shown = gate.unconfirmed().remove(0);
    let clicked = gate.clicked();
    let _ = gate.add_bar_rule("no list", &["make".to_owned()]);
    assert!(!gate.confirm(clicked, &shown));
    assert_eq!(setup.said()[3..], [LOCAL_ONLY_BAR, LOCAL_ASKS]);
}
