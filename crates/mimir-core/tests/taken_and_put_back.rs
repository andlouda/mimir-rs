//! What stands between a click that takes a right away and what a file says
//! at another moment: a developer entry that was planted and is gone again,
//! "off after every start" as a taking of its own, a level only its seal
//! keeps, and what waits for the next opening of the vault (`docs/SPEC.md`,
//! "Was der Nutzer am Zugang der KI ändert"; findings E1 to E4 of the third
//! review of 24 December 2026).

mod takings;

use mimir_core::access::{DeveloperMode, UserChange, DEVELOPER_KIND, PANE_LEVEL_KIND, RULE_KIND};
use mimir_core::seal::Reading;
use mimir_core::sets::PANE_SETS_KIND;
use mimir_proto::control::Level;

use takings::{give_everything, set_is_on, Setup, Vault, DEVELOPER_ON, PLANTED};

fn developer_on() -> serde_json::Value {
    serde_json::to_value(DEVELOPER_ON).unwrap()
}

/// What the open vault keeps of a level under this id.
fn kept_level(setup: &Setup, id: &str) -> Option<serde_json::Value> {
    let Reading::Open(opened) = setup.seals.reading() else {
        panic!("asked only while the vault is open");
    };
    opened.kept_of(PANE_LEVEL_KIND, id)
}

/// Finding E1: a developer entry planted before the start and deleted after
/// it was still what the page showed. It went back with the switch the user
/// pressed, and was sealed without a word in the log.
///
/// Fails if `Gate::developer_switches` gives what `Gate::use_store` read
/// from the file once the file is gone.
#[test]
fn the_switches_of_a_planted_developer_entry_that_is_gone_again_are_nobodys() {
    for vault in [Vault::Open, Vault::Absent, Vault::Ended] {
        for pressed in ["mode", "off at start"] {
            let mut setup = Setup::new(vault);
            setup.plant(DEVELOPER_KIND, PLANTED, &developer_on());
            let gate = setup.restart();
            setup.store.delete(DEVELOPER_KIND, PLANTED).unwrap();

            let shown = gate.developer_switches();
            assert_eq!(shown, DeveloperMode::default(), "{vault:?}, {pressed}");
            // The page as it was: every switch as shown, and the one the
            // user pressed.
            let sent = match pressed {
                "mode" => DeveloperMode { on: true, ..shown },
                _ => DeveloperMode {
                    off_at_start: true,
                    ..shown
                },
            };
            assert!(gate.set_developer_unticketed(sent), "{vault:?}, {pressed}");
            assert!(!gate.developer().ssh_free(), "{vault:?}, {pressed}");
            assert_eq!(gate.developer().on, pressed == "mode", "{vault:?}");
            let on = gate.developer().on;
            assert_eq!(
                setup.said().contains(&"developer_mode_on"),
                on,
                "{vault:?}: what is on is in the log"
            );
        }
    }
}

/// The rest of finding E1: the page sent every switch as it had read them,
/// and one read while the vault was locked was sent after it opened. Now it
/// sends the one switch the user pressed, and the gate puts it to what
/// counts at that moment.
///
/// Fails if `Gate::begin` takes the other switches from anywhere but
/// `Gate::developer_switches`, or if a change begun while the vault was
/// locked gives something because the vault opened before it was finished.
#[test]
fn a_click_changes_the_one_switch_that_was_pressed_and_no_other() {
    use mimir_core::access::DeveloperSwitch;

    // Planted, the vault locked: the page shows the switches of the file.
    let mut setup = Setup::new(Vault::Locked);
    setup.plant(DEVELOPER_KIND, PLANTED, &developer_on());
    let gate = setup.restart();
    setup.place.lock();
    assert_eq!(gate.developer_switches(), DEVELOPER_ON);
    // The vault opens, and the user presses "off after every start" on the
    // page as it still stands there.
    setup.place.unlock();
    let change = UserChange::DeveloperSwitch(DeveloperSwitch::OffAtStart, true);
    assert!(gate.finish(gate.begin_unticketed(change)));
    assert!(!gate.developer().on);
    assert!(!gate.developer_switches().ssh);
    assert!(setup.granting_seals().is_empty() || !gate.developer_switches().on);

    // The same press while it is locked, finished after it opened.
    let mut setup = Setup::new(Vault::Locked);
    setup.plant(DEVELOPER_KIND, PLANTED, &developer_on());
    let gate = setup.restart();
    setup.place.lock();
    let begun = gate.begin_unticketed(UserChange::DeveloperSwitch(
        DeveloperSwitch::OffAtStart,
        true,
    ));
    setup.place.unlock();
    let _ = gate.finish(begun);
    assert!(!gate.developer().on, "nobody ever switched it on");
    assert!(!gate.developer_switches().ssh);
    let said = setup.said();
    assert!(!said.contains(&"developer_mode_on"), "{said:?}");
}

/// Finding E2: "off after every start" was no taking. With the vault open a
/// later taking dropped it although the log said it was on; with the vault
/// locked it was answered with "done" and nothing was written.
///
/// Fails if `UserChange::takes` does not count it as one, or if
/// `Gate::lower_developer` does not write it.
#[test]
fn off_after_every_start_is_done_at_the_click() {
    let careful = DeveloperMode {
        off_at_start: true,
        ..DEVELOPER_ON
    };
    for vault in [Vault::Open, Vault::Absent, Vault::Locked] {
        let mut setup = Setup::new(vault);
        let gate = setup.start();
        let given = give_everything(&gate);
        setup.lock_if_locked();

        let begun = gate.begin_unticketed(UserChange::Developer(careful));
        // Another taking before the first one is finished.
        let rule = gate.begin_unticketed(UserChange::RuleRemoved(given.rule.clone()));
        assert!(gate.finish(begun), "{vault:?}");
        let _ = gate.finish(rule);
        let id = setup.live(DEVELOPER_KIND)[0].clone();
        let kept = setup.on_disk(DEVELOPER_KIND, &id).unwrap();
        assert_eq!(kept["off_at_start"], true, "{vault:?}: on the disk");
        drop(gate);

        let again = setup.restart();
        setup.open_again();
        assert!(!again.developer().on, "{vault:?}: off after the start");
    }
}

/// Finding E3: a level that only its seal still keeps (its file was deleted
/// outside) was raised at the click, before the log and with the vault
/// locked: the click wrote the higher level, and its seal went over the
/// lower one.
///
/// Fails if `Gate::level_at_most` looks at the files alone.
#[test]
fn a_level_only_its_seal_keeps_is_never_raised_at_the_click() {
    for locked in [false, true] {
        let setup = Setup::new(Vault::Locked);
        let gate = setup.start();
        assert!(gate.set_pane_level_unticketed(1, Level::Read));
        let id = setup.live(PANE_LEVEL_KIND)[0].clone();
        setup.store.delete(PANE_LEVEL_KIND, &id).unwrap();
        assert_eq!(gate.pane_level(1), Level::Read, "its seal keeps it");
        if locked {
            setup.place.lock();
        }

        let begun = gate.begin_unticketed(UserChange::PaneLevel {
            pane: 1,
            highest: Level::Write,
        });
        assert_eq!(gate.pane_level(1), Level::Read, "nothing at the click");
        assert!(setup.live(PANE_LEVEL_KIND).is_empty(), "nothing written");
        assert_eq!(gate.finish(begun), !locked);
        setup.place.unlock();
        let now = if locked { Level::Read } else { Level::Write };
        assert_eq!(gate.pane_level(1), now, "locked: {locked}");
        assert_eq!(setup.said().contains(&"pane_level_write"), !locked);
    }

    // A pane whose session was not known yet when its level was chosen.
    let setup = Setup::new(Vault::Open);
    let gate = setup.start();
    assert!(gate.set_pane_level_unticketed(1, Level::Read));
    let id = setup.live(PANE_LEVEL_KIND)[0].clone();
    setup.store.delete(PANE_LEVEL_KIND, &id).unwrap();
    let _ = gate.set_pane_level_unticketed(2, Level::Write);
    gate.set_pane_place(2, None, takings::SESSION.to_owned());
    assert_eq!(gate.pane_level(2), Level::Read);
    assert!(kept_level(&setup, &id).is_some_and(|kept| kept["highest"] == 1));
}

/// Finding E4: what the user lowered while the vault was locked got its seal
/// at the next opening only if the file still said so. Otherwise the seal of
/// before went, and with the file deleted there was no cap at all.
///
/// Fails if `apply` in `seal.rs` drops the seal of a kind that only takes
/// because its file changed.
#[test]
fn what_was_lowered_while_locked_holds_whatever_became_of_its_file() {
    for changed in ["deleted", "put back"] {
        let setup = Setup::new(Vault::Locked);
        let gate = setup.start();
        let given = give_everything(&gate);
        let level = setup.live(PANE_LEVEL_KIND)[0].clone();
        let old = setup.on_disk(PANE_LEVEL_KIND, &level).unwrap();
        let sets = setup.live(PANE_SETS_KIND)[0].clone();
        setup.place.lock();
        assert!(gate.set_pane_level_unticketed(1, Level::Read));
        let off = UserChange::PaneSet {
            pane: 1,
            set: given.set.clone(),
            on: false,
        };
        let _ = gate.finish(gate.begin_unticketed(off));
        if changed == "deleted" {
            setup.store.delete(PANE_LEVEL_KIND, &level).unwrap();
            setup.store.delete(PANE_SETS_KIND, &sets).unwrap();
        } else {
            setup.plant(PANE_LEVEL_KIND, &level, &old);
        }

        setup.place.unlock();
        assert_eq!(gate.pane_level(1), Level::Read, "{changed}");
        assert!(!set_is_on(&gate, 1, &given.set), "{changed}");
        assert!(kept_level(&setup, &level).is_some_and(|kept| kept["highest"] == 1));
        // And a rule is as before: nothing holds it but its entry.
        assert_eq!(gate.rules().len(), 1);
        assert_eq!(setup.live(RULE_KIND).len(), 1);
    }
}
