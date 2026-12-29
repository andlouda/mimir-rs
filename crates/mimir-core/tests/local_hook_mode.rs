//! What the checking hook of this machine does (`docs/SPEC.md`, "Nur sperren
//! auf diesem Rechner"): "only bar" asks less, so it is given only with the
//! open vault, the log and a list that carries its seal, and counts only with
//! its own; back to asking works always and at the click.

mod takings;

use mimir_core::access::{Gate, SealedKind, UserChange, LOCAL_ASKS, LOCAL_ONLY_BAR};
use mimir_core::bar_sets::{BAR_KIND, LOCAL_MODE_KIND};
use mimir_core::limits::register::LIMITS_NAME;
use mimir_core::seal::{HowKept, INDEX_NAME};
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
        let begun = gate.begin_unticketed(UserChange::LocalHookAsks);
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

/// "Asks again" is clicked while the vault is locked, Mimir ends, and somebody
/// puts the old entry back, whose seal still stands (step 8 of the register).
/// Fails if the word is kept by the missing entry alone, or if the user cannot
/// choose "only bar" again.
#[test]
fn asking_again_while_locked_holds_after_a_restart() {
    for confirmed in [false, true] {
        let mut setup = Setup::new(Vault::Locked);
        let gate = setup.start();
        gate.settle_seals();
        assert!(gate.local_hook_only_bar(gate.clicked(), None));
        let id = setup.live(LOCAL_MODE_KIND).remove(0);
        let old = setup.on_disk(LOCAL_MODE_KIND, &id).unwrap();
        setup.place.lock();
        assert_eq!(gate.local_hook_asks(), HowKept::Noted);
        drop(gate);
        setup.plant(LOCAL_MODE_KIND, &id, &old);

        let gate = setup.restart();
        setup.place.unlock();
        assert!(!only_bars(&gate), "opened");
        gate.settle_seals();
        assert!(!only_bars(&gate), "settled");
        let gate = setup.restart();
        assert!(!only_bars(&gate), "for good");
        let listed = gate.unconfirmed();
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!(listed[0].kind, SealedKind::LocalHookMode);
        if confirmed {
            assert!(gate.confirm(gate.clicked(), &listed[0]));
        } else {
            assert!(gate.local_hook_only_bar(gate.clicked(), None));
        }
        assert!(only_bars(&gate));
        assert!(gate.unconfirmed().is_empty());
        assert!(only_bars(&setup.restart()));
    }
}

/// The entry and its seal of before say "only bar", and a register alone says
/// that the hook asks: the one beside the vault, or the one in it. The vault
/// takes the first write of the index for the yes and nothing after it, so not
/// its register, which comes last. Fails if the hook then only bars: if
/// `Gate::confirm` says yes although `Gate::lift_hook_or_unseal` lifted nothing,
/// or if that one or `Gate::local_hook_only_bar_by` lifts the register first.
#[test]
fn a_yes_the_vault_takes_half_of_lifts_nothing() {
    for (confirmed, in_the_vault) in [(false, false), (false, true), (true, false), (true, true)] {
        let case = format!("confirmed: {confirmed}, in the vault: {in_the_vault}");
        let mut setup = Setup::new(Vault::Locked);
        let gate = setup.start();
        gate.settle_seals();
        assert!(gate.local_hook_only_bar(gate.clicked(), None));
        let id = setup.live(LOCAL_MODE_KIND).remove(0);
        let old = setup.on_disk(LOCAL_MODE_KIND, &id).unwrap();
        if in_the_vault {
            let place = setup.place.clone();
            let refuse = move || place.set_refuse_writes(true);
            setup.place.after_put(LIMITS_NAME, refuse);
            let _ = gate.local_hook_asks();
        } else {
            setup.place.lock();
            assert_eq!(gate.local_hook_asks(), HowKept::Noted);
        }
        drop(gate);
        setup.plant(LOCAL_MODE_KIND, &id, &old);
        let gate = setup.restart();
        if in_the_vault {
            setup.place.set_refuse_writes(false);
        } else {
            setup.place.unlock();
            gate.settle_seals();
        }
        let listed = gate.unconfirmed();
        assert_eq!(listed.len(), 1, "{case}: {listed:?}");
        assert!(!only_bars(&gate), "{case}");

        let place = setup.place.clone();
        let refuse = move || place.set_refuse_writes(true);
        setup.place.after_put(INDEX_NAME, refuse);
        let done = if confirmed {
            gate.confirm(gate.clicked(), &listed[0])
        } else {
            gate.local_hook_only_bar(gate.clicked(), None)
        };
        // Beside the vault nothing but the seal was missing: that yes is whole.
        let whole = confirmed && !in_the_vault;
        assert_eq!(done, whole, "{case}");
        assert_eq!(only_bars(&gate), whole, "{case}");
        setup.place.set_refuse_writes(false);
        assert_eq!(only_bars(&gate), whole, "{case}");
        let gate = setup.restart();
        assert_eq!(only_bars(&gate), whole, "{case}, restarted");
        // The next yes, taken whole, is one.
        assert!(gate.local_hook_only_bar(gate.clicked(), None), "{case}");
        assert!(only_bars(&gate), "{case}");
    }
}

/// The same where nothing but the register holds an entry down whose seal still
/// stands: the vault took the "no" of the register and refused the seal's end.
/// The yes goes seal first, register last, and the vault takes only the first
/// one or two of its writes: the new seal, then the end of the older one.
/// Fails if a yes that comes to nothing leaves the register lifted
/// (`Gate::local_hook_only_bar_by`), or its seal behind
/// (`Gate::lift_hook_or_unseal`): the hook only barred then, and the user was
/// told that it asks.
#[test]
fn a_yes_that_fails_gives_nothing_back_to_an_older_entry() {
    for taken in [1, 2] {
        let mut setup = Setup::new(Vault::Locked);
        let gate = setup.start();
        gate.settle_seals();
        assert!(gate.local_hook_only_bar(gate.clicked(), None));
        let id = setup.live(LOCAL_MODE_KIND).remove(0);
        let old = setup.on_disk(LOCAL_MODE_KIND, &id).unwrap();
        let place = setup.place.clone();
        setup
            .place
            .after_put(LIMITS_NAME, move || place.set_refuse_writes(true));
        let _ = gate.local_hook_asks();
        drop(gate);
        // The run ends before the vault takes writes again, so nobody remembers
        // that the seal has to go.
        setup.plant(LOCAL_MODE_KIND, &id, &old);
        let gate = setup.restart();
        assert!(!only_bars(&gate));
        setup.place.set_refuse_writes(false);

        let (next, full) = (setup.place.clone(), setup.place.clone());
        let refuse = move || full.set_refuse_writes(true);
        setup.place.after_put(INDEX_NAME, move || {
            if taken == 1 {
                refuse();
            } else {
                next.after_put(INDEX_NAME, refuse);
            }
        });
        assert!(!gate.local_hook_only_bar(gate.clicked(), None), "{taken}");
        assert!(!only_bars(&gate), "{taken}");
        setup.place.set_refuse_writes(false);
        assert!(!only_bars(&gate), "{taken}: the vault takes writes again");
        drop(gate);
        assert!(!only_bars(&setup.restart()), "{taken}: restarted");
    }
}

/// The register and the entry have to name the same list. Fails if a sealed
/// entry of before is enough.
#[test]
fn an_old_entry_with_its_seal_does_not_change_the_list_of_the_register() {
    let setup = Setup::new(Vault::Open);
    let gate = setup.start();
    gate.settle_seals();
    let mine = gate.add_bar_list("Mine").expect("a list");
    assert!(gate.local_hook_only_bar(gate.clicked(), None));
    assert!(gate.local_hook_only_bar(gate.clicked(), Some(&mine)));
    for id in setup.live(LOCAL_MODE_KIND) {
        setup.store.delete(LOCAL_MODE_KIND, &id).unwrap();
    }
    // The one the user changed, with a seal as an older index would have it.
    let old = json!({"hooks_mode": "only_bar"});
    setup.plant(LOCAL_MODE_KIND, PLANTED, &old);
    assert!(setup.seals.seal_written(LOCAL_MODE_KIND, PLANTED, &old));
    assert!(!only_bars(&gate));
}

/// How long "asks" holds, for whoever has to know it: also where it asked
/// already. Fails if "it did so before" and "it could not be written" are the
/// same answer.
#[test]
fn the_answer_to_asking_again_says_how_long_it_holds() {
    for (vault, wanted) in [
        (Vault::Open, HowKept::Sealed),
        (Vault::Locked, HowKept::Noted),
        (Vault::Absent, HowKept::Noted),
    ] {
        let setup = Setup::new(vault);
        let gate = setup.start();
        gate.settle_seals();
        assert!(gate.local_hook_only_bar(gate.clicked(), None));
        setup.lock_if_locked();
        assert_eq!(gate.local_hook_asks(), wanted, "{vault:?}");
        assert_eq!(gate.local_hook_asks(), wanted, "{vault:?}: once more");
    }

    // Without a vault, and the entry cannot go: the register beside says it.
    use std::os::unix::fs::PermissionsExt;
    let mut setup = Setup::new(Vault::Absent);
    let gate = setup.start();
    assert!(gate.local_hook_only_bar(gate.clicked(), None));
    let place = setup.directory.path().join(LOCAL_MODE_KIND);
    let mode = |mode| std::fs::set_permissions(&place, std::fs::Permissions::from_mode(mode));
    mode(0o500).unwrap();
    assert_eq!(gate.local_hook_asks(), HowKept::Noted);
    assert!(!only_bars(&gate));
    assert!(!only_bars(&setup.restart()));
    mode(0o700).unwrap();
    let gate = setup.restart();
    assert!(gate.local_hook_only_bar(gate.clicked(), None));
    assert!(only_bars(&setup.restart()));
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
    setup.plant(BAR_KIND, list, &json!({"name": "", "rules": [["shred"]]}));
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

/// The user confirms a newer entry on the page "AI" while their older one with
/// another list still counts. Fails if `Gate::confirm_local_mode` leaves the
/// older one: two that count and differ hold back both, and the user was told
/// that the mode is on.
#[test]
fn confirming_another_mode_ends_the_older_one() {
    let setup = Setup::new(Vault::Open);
    let gate = setup.start();
    assert!(gate.local_hook_only_bar(gate.clicked(), None));
    let mine = gate.add_bar_list("Mine").expect("a list");
    let later = "ffffffffffffffffffffffffffffffff";
    let planted = json!({"hooks_mode": "only_bar", "bar_set": mine});
    setup.plant(LOCAL_MODE_KIND, later, &planted);
    let listed = gate.unconfirmed();
    let shown = listed
        .iter()
        .find(|entry| entry.kind == SealedKind::LocalHookMode)
        .expect("listed");
    assert!(gate.confirm(gate.clicked(), shown));
    assert_eq!(setup.live(LOCAL_MODE_KIND), [later]);
    let mode = gate.local_hook_mode();
    assert!(mode.counts);
    assert_eq!(mode.says.expect("one").bar_set, Some(mine));
}

/// Finding C-1 of the review of `w-gv4b`: two entries with their seals name
/// different lists, and the register names one of them. Fails if the settling
/// chooses that one, or the newest (`Gate::settle_local_modes`), if the log does
/// not say once that the hook asks, or if the entry the register named holds
/// again once it is put back with its seal.
#[test]
fn of_two_sealed_modes_that_differ_the_settling_keeps_neither() {
    let mut setup = Setup::new(Vault::Open);
    let gate = setup.start();
    gate.settle_seals();
    let mine = gate.add_bar_list("Mine").expect("a list");
    assert!(gate.local_hook_only_bar(gate.clicked(), None));
    let own = setup.live(LOCAL_MODE_KIND).remove(0);
    let old = setup.on_disk(LOCAL_MODE_KIND, &own).unwrap();
    let planted = json!({"hooks_mode": "only_bar", "bar_set": mine});
    setup.plant(LOCAL_MODE_KIND, PLANTED, &planted);
    let sealed = |id: &str, value| setup.seals.seal_written(LOCAL_MODE_KIND, id, value);
    assert!(sealed(PLANTED, &planted));
    assert!(!only_bars(&gate), "in dispute");

    gate.settle_seals();
    assert!(setup.live(LOCAL_MODE_KIND).is_empty());
    assert_eq!(gate.local_hook_mode().says, None, "it asks");
    let asks = |setup: &Setup| {
        let said = setup.said();
        said.iter().filter(|word| **word == LOCAL_ASKS).count()
    };
    assert_eq!(asks(&setup), 1);
    setup.plant(LOCAL_MODE_KIND, &own, &old);
    assert!(sealed(&own, &old));
    assert!(!only_bars(&gate), "put back");
    gate.settle_seals();
    assert_eq!(asks(&setup), 1, "once");
    let gate = setup.restart();
    assert!(!only_bars(&gate), "restarted");

    // It waits on the page like one without its seal, and the user can choose.
    let listed = gate.unconfirmed();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert!(gate.confirm(gate.clicked(), &listed[0]));
    assert!(only_bars(&gate) && only_bars(&setup.restart()));
}

/// Two entries that say the very same are no dispute. Fails if the hook asks for
/// them, if both stay, or if the log says anything.
#[test]
fn of_two_modes_that_say_the_same_one_stays() {
    let setup = Setup::new(Vault::Open);
    let gate = setup.start();
    gate.settle_seals();
    assert!(gate.local_hook_only_bar(gate.clicked(), None));
    let own = setup.live(LOCAL_MODE_KIND).remove(0);
    let same = setup.on_disk(LOCAL_MODE_KIND, &own).unwrap();
    setup.plant(LOCAL_MODE_KIND, PLANTED, &same);
    assert!(setup.seals.seal_written(LOCAL_MODE_KIND, PLANTED, &same));
    let said = setup.said();
    assert!(only_bars(&gate));
    gate.settle_seals();
    assert_eq!(setup.live(LOCAL_MODE_KIND).len(), 1);
    assert!(only_bars(&gate));
    assert_eq!(setup.said(), said);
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
    let _ = gate.finish(gate.begin_unticketed(UserChange::LocalHookAsks));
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
