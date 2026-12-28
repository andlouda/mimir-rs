//! The user's own settings presets in the gate, the label of the chosen one
//! and what holds right now (`docs/SPEC.md`, "Eigene Vorlagen" and "Geändert
//! oder nicht"; `docs/VORLAGEN-BAUPLAN.md`, V6 and V7): a preset nobody
//! vouches for is never used, confirming one applies nothing, and a planted
//! label changes nothing but a name.

use mimir_core::access::{AccessSettings, Gate, NotSaved, OwnStanding, SealedKind, Unconfirmed};
use mimir_core::audit::{AuditLog, PRESET_ACTIONS};
use mimir_core::bar_sets::LOCAL_MODE_KIND;
use mimir_core::presets::plan::{Gives, HookEntry, Item, Posture};
use mimir_core::presets::{
    BuiltIn, OwnPreset, Preset, PresetId, Standing, ACTIVE_KIND, MAX_OWN, PRESET_KIND,
};
use mimir_core::store::Store;
use mimir_proto::control::Levels;
use mimir_proto::{RecordLevel, VaultAutoLock};
use serde_json::{json, Value};

mod takings;

use takings::{Setup, Vault, DEVELOPER_ON, EVERY_VAULT, PLANTED};

const FITS: HookEntry = HookEntry::Fits;

fn posture(gate: &Gate) -> Posture {
    gate.posture(FITS)
}

/// What the page shows before saving.
fn now_as_preset(gate: &Gate) -> Preset {
    posture(gate)
        .as_preset()
        .expect("all of it is known")
        .preset
}

fn save(gate: &Gate, name: &str) -> Result<String, NotSaved> {
    let shown = now_as_preset(gate);
    gate.save_preset(gate.clicked(), name, "", FITS, &shown)
}

fn own(id: &str) -> PresetId {
    PresetId::Own(id.to_owned())
}

fn standing(gate: &Gate, id: &str) -> Option<OwnStanding> {
    let listed = gate.own_presets().into_iter().find(|own| own.id == id)?;
    Some(listed.standing)
}

fn waiting(gate: &Gate, id: &str) -> Option<Unconfirmed> {
    (gate.unconfirmed().into_iter())
        .find(|entry| entry.kind == SealedKind::Preset && entry.id == id)
}

/// The widest preset there is, as somebody else would write it.
fn planted() -> Value {
    let own = OwnPreset::named("Mine", "", BuiltIn::OpenDevelopment.preset()).unwrap();
    serde_json::to_value(own).unwrap()
}

/// Where the entries of this vault count after a restart by themselves.
fn lasts(vault: Vault) -> bool {
    vault != Vault::Ended
}

#[test]
fn a_saved_preset_says_what_held_and_counts_after_a_restart() {
    for vault in [Vault::Open, Vault::Absent, Vault::Ended] {
        let mut setup = Setup::new(vault);
        let gate = setup.start();
        let shown = now_as_preset(&gate);
        let id = save(&gate, "Review evenings").expect("saved");
        assert_eq!(gate.preset_that_counts(&own(&id)), Some(shown), "{vault:?}");

        let gate = setup.restart_whole();
        let counts = gate.preset_that_counts(&own(&id));
        assert_eq!(counts, lasts(vault).then_some(shown), "{vault:?}");
        assert!(standing(&gate, &id).is_some());
    }
}

/// Fails if the page may hand in a preset the gate did not read itself.
#[test]
fn what_is_saved_is_what_holds_and_what_was_shown() {
    let setup = Setup::new(Vault::Open);
    let gate = setup.start();
    let shown = now_as_preset(&gate);
    gate.set_settings(AccessSettings {
        enabled: true,
        levels: Levels {
            read: true,
            navigate: false,
            write: false,
            run: false,
        },
    });
    let saved = gate.save_preset(gate.clicked(), "Old", "", FITS, &shown);
    assert_eq!(saved, Err(NotSaved::Changed));
    assert_eq!(setup.live(PRESET_KIND), Vec::<String>::new());
}

/// Fails if whether a preset counts is asked only where something opens.
#[test]
fn without_its_seal_a_preset_cannot_be_used_at_all() {
    for vault in EVERY_VAULT {
        let setup = Setup::new(vault);
        let gate = setup.start();
        setup.plant(PRESET_KIND, PLANTED, &planted());
        setup.lock_if_locked();
        assert_eq!(gate.preset_that_counts(&own(PLANTED)), None, "{vault:?}");
        let stands = standing(&gate, PLANTED).expect("listed");
        if vault == Vault::Locked {
            assert!(matches!(stands, OwnStanding::NotTold(_)));
        } else {
            assert!(matches!(stands, OwnStanding::Unconfirmed(_)), "{vault:?}");
        }
    }
}

/// A saved one that was changed behind the window's back is nobody's word.
#[test]
fn a_changed_preset_waits_for_the_user_again() {
    let setup = Setup::new(Vault::Open);
    let gate = setup.start();
    let id = save(&gate, "Mine").expect("saved");
    setup.plant(PRESET_KIND, &id, &planted());
    assert_eq!(gate.preset_that_counts(&own(&id)), None);
    assert!(waiting(&gate, &id).is_some());
}

#[test]
fn confirming_a_preset_applies_nothing_and_is_logged() {
    for vault in [Vault::Open, Vault::Absent] {
        let setup = Setup::new(vault);
        let gate = setup.start();
        setup.plant(PRESET_KIND, PLANTED, &planted());
        let before = posture(&gate);
        let shown = waiting(&gate, PLANTED).expect("listed");
        assert!(gate.confirm(gate.clicked(), &shown), "{vault:?}");
        assert_eq!(posture(&gate), before);
        assert_eq!(gate.chosen_preset(), None);
        assert_eq!(
            gate.preset_that_counts(&own(PLANTED)),
            Some(BuiltIn::OpenDevelopment.preset())
        );
        assert!(setup.said().contains(&"preset_confirmed"));
    }
}

#[test]
fn a_damaged_preset_is_listed_never_confirmed_and_can_be_deleted() {
    let mut wrong = planted();
    wrong["holds"]["opens_the_vault"] = json!(true);
    let mut nameless = planted();
    nameless["name"] = json!("");
    for value in [wrong, nameless, json!({"name": "Mine"}), json!(7)] {
        let setup = Setup::new(Vault::Absent);
        let gate = setup.start();
        setup.plant(PRESET_KIND, PLANTED, &value);
        assert_eq!(standing(&gate, PLANTED), Some(OwnStanding::Damaged));
        assert!(waiting(&gate, PLANTED).is_none(), "{value}");
        assert_eq!(gate.preset_that_counts(&own(PLANTED)), None);
        assert!(gate.remove_preset(PLANTED));
        assert_eq!(gate.own_presets(), []);
    }
}

/// A file that is no entry at all.
#[test]
fn a_file_that_does_not_read_is_listed_and_can_be_deleted() {
    let setup = Setup::new(Vault::Open);
    let gate = setup.start();
    setup.plant(PRESET_KIND, PLANTED, &planted());
    let directory = setup.directory.path().join(PRESET_KIND);
    std::fs::write(directory.join(format!("{PLANTED}.json")), b"{").unwrap();
    assert_eq!(standing(&gate, PLANTED), Some(OwnStanding::Damaged));
    assert!(gate.remove_preset(PLANTED));
    assert_eq!(gate.own_presets(), []);
}

/// Deleting always goes, and a copy of the file put back gives nothing.
#[test]
fn a_deleted_preset_stays_deleted() {
    for vault in EVERY_VAULT {
        let mut setup = Setup::new(vault);
        let gate = setup.start();
        let id = save(&gate, "Mine").expect("saved");
        assert!(gate.note_chosen_preset(&own(&id)));
        assert_eq!(gate.chosen_preset(), Some(own(&id)));
        let copy = setup.on_disk(PRESET_KIND, &id).expect("kept");
        let before = posture(&gate);
        setup.lock_if_locked();
        assert!(gate.remove_preset(&id), "{vault:?}");
        assert!(!gate.remove_preset(&id));
        assert_eq!(gate.chosen_preset(), None, "the label of a preset gone");
        setup.open_again();
        assert_eq!(
            posture(&gate),
            before,
            "deleting changes nothing that holds"
        );

        let _ = gate.settle_seals();
        setup.plant(PRESET_KIND, &id, &copy);
        assert_eq!(gate.preset_that_counts(&own(&id)), None, "{vault:?}");
        let gate = setup.restart_whole();
        assert_eq!(gate.preset_that_counts(&own(&id)), None, "{vault:?}");
    }
}

#[test]
fn no_more_than_so_many_and_none_while_the_vault_is_locked() {
    let setup = Setup::new(Vault::Locked);
    let gate = setup.start();
    for number in 0..MAX_OWN {
        save(&gate, &format!("Number {number}")).expect("room");
    }
    assert_eq!(save(&gate, "One more"), Err(NotSaved::Full));
    let first = gate.own_presets()[0].id.clone();
    assert!(gate.remove_preset(&first));
    let shown = now_as_preset(&gate);
    setup.lock_if_locked();
    let saved = gate.save_preset(gate.clicked(), "One more", "", FITS, &shown);
    assert_eq!(saved, Err(NotSaved::VaultLocked));
    assert_eq!(gate.own_presets().len(), MAX_OWN - 1);
}

#[test]
fn another_name_keeps_what_the_preset_holds() {
    let setup = Setup::new(Vault::Open);
    let gate = setup.start();
    let id = save(&gate, "Mine").expect("saved");
    let holds = gate.preset_that_counts(&own(&id));
    assert_eq!(
        gate.rename_preset(gate.clicked(), &id, " \u{202e} ", ""),
        Err(NotSaved::NoName)
    );
    assert_eq!(
        gate.rename_preset(gate.clicked(), PLANTED, "Other", ""),
        Err(NotSaved::NoSuchPreset)
    );
    assert_eq!(
        gate.rename_preset(gate.clicked(), &id, "Other", "for reviews"),
        Ok(())
    );
    assert_eq!(gate.preset_that_counts(&own(&id)), holds);
    let Some(OwnStanding::Counts(own)) = standing(&gate, &id) else {
        panic!("it counts");
    };
    assert_eq!(
        (own.name.as_str(), own.note.as_str()),
        ("Other", "for reviews")
    );
}

/// Fails if a yes from before the user took something away still saves.
#[test]
fn what_was_taken_away_since_the_click_keeps_a_preset_from_being_saved() {
    let setup = Setup::new(Vault::Open);
    let gate = setup.start();
    let shown = now_as_preset(&gate);
    let clicked = gate.clicked();
    gate.taken_away();
    let saved = gate.save_preset(clicked, "Mine", "", FITS, &shown);
    assert_eq!(saved, Err(NotSaved::NotKept));
    assert_eq!(setup.live(PRESET_KIND), Vec::<String>::new());
}

/// "Open development" ends with its run, and the entry stays as it is: a
/// second window may still run with it.
#[test]
fn open_development_is_everyday_after_a_restart() {
    for vault in EVERY_VAULT {
        let mut setup = Setup::new(vault);
        let gate = setup.start();
        assert_eq!(gate.chosen_preset(), None);
        let open = PresetId::BuiltIn(BuiltIn::OpenDevelopment);
        assert!(gate.note_chosen_preset(&open));
        assert_eq!(gate.chosen_preset(), Some(open.clone()));

        setup.lock_if_locked();
        let second = setup.restart_whole();
        let everyday = PresetId::BuiltIn(BuiltIn::Everyday);
        assert_eq!(second.chosen_preset(), Some(everyday), "{vault:?}");
        assert_eq!(gate.chosen_preset(), Some(open), "the first window");
        let entries = setup.live(ACTIVE_KIND);
        assert_eq!(entries.len(), 1);
        assert_eq!(
            setup.on_disk(ACTIVE_KIND, &entries[0]),
            Some(json!({"preset": "open_development"}))
        );
    }
}

/// Whoever plants a name gets a wrong name with every difference beside it.
#[test]
fn a_planted_name_changes_nothing_but_the_name() {
    for word in ["observe", "production", "everyday", "open_development"] {
        let mut setup = Setup::new(Vault::Open);
        let before = posture(&setup.start());
        setup.plant(ACTIVE_KIND, PLANTED, &json!({ "preset": word }));
        let gate = setup.restart_whole();
        assert!(gate.chosen_preset().is_some(), "{word}");
        assert_eq!(posture(&gate), before, "{word}");
    }
    for value in [
        json!({"preset": "everything"}),
        json!({"preset": "observe", "level": 4}),
        json!("observe"),
        json!({"preset": PLANTED}),
    ] {
        let mut setup = Setup::new(Vault::Open);
        setup.plant(ACTIVE_KIND, PLANTED, &value);
        assert_eq!(setup.restart_whole().chosen_preset(), None, "{value}");
    }
}

#[test]
fn what_holds_is_read_from_the_gate_and_opens_only_with_the_open_vault() {
    for (vault, gives) in [
        (Vault::Open, Gives::Possible),
        (Vault::Locked, Gives::VaultLocked),
        (Vault::Absent, Gives::Possible),
        (Vault::Ended, Gives::Possible),
    ] {
        let setup = Setup::new(vault);
        let gate = setup.start();
        assert!(gate.set_developer_unticketed(DEVELOPER_ON));
        setup.lock_if_locked();
        let now = posture(&gate);
        assert_eq!(now.gives, gives, "{vault:?}");
        assert_eq!(now.levels, Some(gate.settings().levels));
        assert_eq!(now.standing, Some(Standing::Counts));
        assert_eq!(now.record, RecordLevel::Actions);
        let is_there = matches!(vault, Vault::Open | Vault::Locked);
        let lock = is_there.then_some(VaultAutoLock::After30Minutes);
        assert_eq!(now.vault_lock, lock, "{vault:?}");
        // Also while the locked vault keeps the mode from counting: opened,
        // it would count again.
        assert_eq!(now.developer, Some(DEVELOPER_ON), "{vault:?}");
        let looser = (BuiltIn::Production.preset().plan(&now)).deviation().looser;
        for item in [Item::Developer, Item::DeveloperSsh, Item::Standing] {
            assert!(looser.contains(&item), "{vault:?}: {item:?}");
        }
    }
}

/// While the vault is locked "only bar" does not count, and it will again
/// once it is open: the posture says so, or a preset would leave it standing.
#[test]
fn a_hook_that_only_bars_is_said_also_with_the_vault_locked() {
    let setup = Setup::new(Vault::Locked);
    let gate = setup.start();
    assert!(posture(&gate).hook_asks);
    assert!(gate.local_hook_only_bar(gate.clicked(), None));
    assert!(!posture(&gate).hook_asks);
    setup.lock_if_locked();
    assert!(!posture(&gate).hook_asks);
    setup.open_again();

    // One nobody vouches for does not count, and never will by itself.
    let setup = Setup::new(Vault::Open);
    let gate = setup.start();
    let mode = json!({ "hooks_mode": "only_bar" });
    setup.plant(LOCAL_MODE_KIND, PLANTED, &mode);
    assert!(posture(&gate).hook_asks);
}

/// The log on disk takes the words, with the id and never the name.
#[test]
fn no_name_and_no_note_gets_into_the_log() {
    let directory = tempfile::tempdir().unwrap();
    let logs = tempfile::tempdir().unwrap();
    let log = std::sync::Arc::new(AuditLog::open(logs.path()).unwrap());
    let gate = Gate::with_clock(std::sync::Arc::new(takings::Window), log.clone(), || {
        1_766_160_000_000
    });
    let store = std::sync::Arc::new(Store::open(directory.path()).unwrap());
    gate.use_store(store, directory.path().to_owned());
    let shown = now_as_preset(&gate);
    let id = gate
        .save_preset(gate.clicked(), "Zebra", "Giraffe", FITS, &shown)
        .expect("saved");
    assert!(gate.remove_preset(&id));

    let read = log.recent(20).unwrap();
    assert_eq!(read.damaged, 0);
    let named = Some(format!("preset:{id}"));
    let said: Vec<_> = (read.entries.iter())
        .map(|entry| (entry.tool.as_str(), entry.allowed_by.clone()))
        .collect();
    assert_eq!(
        said,
        [("preset_saved", named.clone()), ("preset_removed", named)]
    );
    assert!(said.iter().all(|(word, _)| PRESET_ACTIONS.contains(word)));
    let mut written = String::new();
    for file in std::fs::read_dir(logs.path()).unwrap() {
        let path = file.unwrap().path();
        if path.is_file() {
            written += &String::from_utf8_lossy(&std::fs::read(path).unwrap());
        }
    }
    assert!(written.contains(&id));
    assert!(!written.contains("Zebra") && !written.contains("Giraffe"));
}
