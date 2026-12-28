//! What the user takes away while the vault is locked and that is no level: a
//! set in a pane, and a rule more in a bar list (`docs/SPEC.md`, "Das Register
//! neben dem Tresor", step 6 of the register). Their entries said it alone, so
//! whoever put the old file back had the set on again and the rule out.

mod takings;

use mimir_core::access::{Gate, UserChange};
use mimir_core::bar_sets::{read_bar, BAR_KIND};
use mimir_core::seal::{Seals, BESIDE_KIND};
use mimir_core::sets::PANE_SETS_KIND;
use mimir_judge::bar;
use mimir_proto::control::Level;
use serde_json::Value;
use takings::{set_is_on, words, Setup, Vault};

/// The one live entry of a kind.
fn only(setup: &Setup, kind: &str) -> (String, Value) {
    let ids = setup.live(kind);
    assert_eq!(ids.len(), 1, "{kind}");
    let value = setup.on_disk(kind, &ids[0]).unwrap();
    (ids[0].clone(), value)
}

fn bars(setup: &Setup, list: &str, rule: &str) -> bool {
    read_bar(&setup.store, &setup.seals, Some(list)).contains(&words(rule))
}

fn set_off(gate: &Gate, set: &str) {
    let off = UserChange::PaneSet {
        pane: 1,
        set: set.to_owned(),
        on: false,
    };
    let _ = gate.finish(gate.begin_unticketed(off));
}

/// Two sets are on, one goes off while the vault is locked, Mimir ends, and the
/// old file is put back: it fits its seal. Fails if the word is kept by the
/// entry alone (`limits_say_beside`), if more goes off than was asked, or if
/// the user cannot switch it on again.
#[test]
fn a_set_switched_off_while_locked_stays_off_when_the_old_file_comes_back() {
    for looked in [true, false] {
        let case = format!("this run saw the vault open: {looked}");
        let mut setup = Setup::new(Vault::Locked);
        let gate = setup.start();
        gate.settle_seals();
        let [goes, stays] = ["One", "Two"].map(|name| {
            let set = gate.add_set(gate.clicked(), name).expect("a set");
            assert!(gate.set_pane_set_unticketed(1, &set, true));
            set
        });
        let (id, old) = only(&setup, PANE_SETS_KIND);
        setup.place.lock();
        let gate = if looked { gate } else { setup.restart() };
        set_off(&gate, &goes);
        drop(gate);
        setup.plant(PANE_SETS_KIND, &id, &old);

        let gate = setup.restart();
        setup.place.unlock();
        assert!(!set_is_on(&gate, 1, &goes), "{case}: opened");
        gate.settle_seals();
        assert!(setup.live(BESIDE_KIND).is_empty(), "{case}: taken in");
        let gate = setup.restart();
        assert!(!set_is_on(&gate, 1, &goes), "{case}: for good");
        assert!(set_is_on(&gate, 1, &stays), "{case}: nobody took this one");
        assert!(gate.set_pane_set_unticketed(1, &goes, true), "{case}");
        let gate = setup.restart();
        assert!(set_is_on(&gate, 1, &goes) && set_is_on(&gate, 1, &stays));
    }
}

/// The same for a rule of a bar list. Fails if the register beside the vault
/// does not keep it, if `read_bar` does not ask the registers, or if the one in
/// the vault does not take it in.
#[test]
fn a_rule_put_in_while_locked_holds_when_the_old_list_comes_back() {
    let mut setup = Setup::new(Vault::Locked);
    let gate = setup.start();
    gate.settle_seals();
    let list = gate.add_bar_list("Mine").expect("a list");
    assert!(gate.remove_bar_rule(gate.clicked(), &list, &words("dd")));
    let (_, old) = only(&setup, BAR_KIND);
    setup.place.lock();
    assert!(gate.add_bar_rule(&list, &words("make clean")));
    drop(gate);
    setup.plant(BAR_KIND, &list, &old);

    let gate = setup.restart();
    assert!(bars(&setup, &list, "make clean"), "locked");
    setup.place.unlock();
    assert!(bars(&setup, &list, "make clean"), "opened");
    gate.settle_seals();
    assert!(setup.live(BESIDE_KIND).is_empty(), "taken in");
    let gate = setup.restart();
    assert!(bars(&setup, &list, "make clean"), "for good");
    assert!(
        !bars(&setup, &list, "dd"),
        "what the user took out stays out"
    );

    // The page shows it, and the user can take it out although the entry and
    // the seal know nothing of it.
    let shown = gate.bar_lists().remove(0).rules;
    assert!(shown.contains(&words("make clean")));
    let older = gate.clicked();
    assert!(gate.add_bar_rule(&list, &words("make install")));
    assert!(!gate.remove_bar_rule(older, &list, &words("make clean")));
    assert!(bars(&setup, &list, "make clean"), "a later no came first");
    assert!(gate.remove_bar_rule(gate.clicked(), &list, &words("make clean")));
    let _ = setup.restart();
    assert!(!bars(&setup, &list, "make clean"));
    assert!(bars(&setup, &list, "make install"));
}

/// Deleting a list takes it out of the register as well. Fails if a rule only
/// the register knew bars on under its id, for good and without a row.
#[test]
fn a_deleted_list_leaves_no_rule_in_a_register() {
    let mut setup = Setup::new(Vault::Locked);
    let gate = setup.start();
    gate.settle_seals();
    let list = gate.add_bar_list("Mine").expect("a list");
    let (_, old) = only(&setup, BAR_KIND);
    setup.place.lock();
    assert!(gate.add_bar_rule(&list, &words("make clean")));
    setup.plant(BAR_KIND, &list, &old);
    let gate = setup.restart();
    setup.place.unlock();
    gate.settle_seals();
    assert!(bars(&setup, &list, "make clean"));
    assert!(gate.remove_bar_list(gate.clicked(), &list));
    let mut own = bar::destructive();
    own.sort();
    let holds = |setup: &Setup| read_bar(&setup.store, &setup.seals, Some(&list));
    assert_eq!(holds(&setup), own);
    let _ = setup.restart();
    assert_eq!(holds(&setup), own, "restarted");
}

/// The end of a vault takes the lists along. Fails if the draft has the
/// sessions alone.
#[test]
fn a_rule_outlives_the_vault_without_its_entry() {
    let mut setup = Setup::new(Vault::Open);
    let gate = setup.start();
    gate.settle_seals();
    let list = gate.add_bar_list("Mine").expect("a list");
    let (_, old) = only(&setup, BAR_KIND);
    assert!(gate.add_bar_rule(&list, &words("make clean")));
    assert!(setup.seals.note_end(&setup.store));
    setup.place.remove();
    setup.seals.vault_ended();
    setup.vault = Vault::Ended;
    setup.plant(BAR_KIND, &list, &old);
    assert!(bars(&setup, &list, "make clean"), "in this run");
    let _ = setup.restart();
    assert!(bars(&setup, &list, "make clean"), "in the next");
    assert!(!setup.seals.take_limits_lost(), "nothing was lost");
}

/// A rule goes into the second secret of the register alone. Fails if a window
/// that is open does not see that another one wrote it, or if a locked one goes
/// on by a copy that is not the last word any more.
#[test]
fn a_rule_put_in_by_another_window_is_seen_in_this_one() {
    let setup = Setup::new(Vault::Open);
    let gate = setup.start();
    gate.settle_seals();
    let list = gate.add_bar_list("Mine").expect("a list");
    assert!(gate.add_bar_rule(&list, &words("make clean")));
    let place = setup.place.another_window();
    place.unlock();
    let other = setup.start();
    other.use_seals(Seals::new(place));
    let (_, old) = only(&setup, BAR_KIND);
    assert_eq!(gate.pane_level(1), Level::Run);

    assert!(other.add_bar_rule(&list, &words("make install")));
    setup.plant(BAR_KIND, &list, &old);
    assert!(bars(&setup, &list, "make install"));
    setup.place.lock();
    assert_eq!(gate.pane_level(1), Level::Run, "nothing changed since");
    assert!(other.add_bar_rule(&list, &words("make all")));
    assert_eq!(gate.pane_level(1), Level::Read, "nobody knows what");
    setup.place.unlock();
    assert_eq!(gate.pane_level(1), Level::Run);
}
