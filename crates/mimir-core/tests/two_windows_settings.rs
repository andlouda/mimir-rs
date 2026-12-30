//! Two windows choose the time without use after which the vault locks itself,
//! and how much is recorded (`docs/SPEC.md`, "Die Stufe der Aufzeichnung dieses
//! Rechners trägt ein Siegel", "Zwei Fenster"; finding L13 of the review of
//! `2e04a65b..a121c498`). Both are sealed outside the gate.

use std::fs::File;
use std::sync::Arc;

use mimir_core::record_level::{self, standing_in};
use mimir_core::seal::{MemorySeals, Seals};
use mimir_core::store::Store;
use mimir_core::vault_lock::{self, choose_auto_lock, setting_in, AutoLockSetting};
use mimir_proto::{RecordLevel, VaultAutoLock};

struct Window {
    store: Arc<Store>,
    seals: Seals,
}

fn windows(directory: &tempfile::TempDir, vault: bool) -> [Window; 2] {
    let place = if vault {
        MemorySeals::open()
    } else {
        MemorySeals::not_set_up()
    };
    let others = place.another_window();
    if vault {
        others.unlock();
    }
    [place, others].map(|place| Window {
        store: Arc::new(Store::open(directory.path()).unwrap()),
        seals: Seals::new(place),
    })
}

/// Fails if a window lengthens the time past a shorter one it does not know of,
/// or if it can never do so again once it does.
#[test]
fn a_longer_time_does_not_go_over_a_shorter_one_of_another_window() {
    use VaultAutoLock::{After5Minutes, After60Minutes};
    for vault in [true, false] {
        let directory = tempfile::tempdir().unwrap();
        let [one, other] = windows(&directory, vault);
        let known = setting_in(&one.store, &one.seals);
        assert_eq!(known, AutoLockSetting::default());
        choose_auto_lock(&other.store, &other.seals, known, After5Minutes).unwrap();

        let refused = choose_auto_lock(&one.store, &one.seals, known, After60Minutes);
        let Err(vault_lock::NotChosen::ShorterElsewhere(now)) = refused else {
            panic!("vault {vault}: {refused:?}");
        };
        assert_eq!(now.chosen, After5Minutes, "vault {vault}");
        assert_eq!(
            setting_in(&other.store, &other.seals).chosen,
            After5Minutes,
            "vault {vault}"
        );
        // With that known it is a choice like every other.
        choose_auto_lock(&one.store, &one.seals, now, After60Minutes).unwrap();
        assert_eq!(setting_in(&one.store, &one.seals).chosen, After60Minutes);
    }
}

/// The same for the prompts, which are kept only where the user wants them.
#[test]
fn a_level_that_records_more_does_not_go_over_a_lower_one_of_another_window() {
    use RecordLevel::{Actions, Off, Prompts};
    for vault in [true, false] {
        let directory = tempfile::tempdir().unwrap();
        let [one, other] = windows(&directory, vault);
        record_level::choose(&other.store, &other.seals, Actions, Off).unwrap();

        let refused = record_level::choose(&one.store, &one.seals, Actions, Prompts);
        assert!(
            matches!(refused, Err(record_level::NotChosen::LessElsewhere)),
            "vault {vault}: {refused:?}"
        );
        assert_eq!(standing_in(&one.store, &one.seals).level, Off);
        record_level::choose(&one.store, &one.seals, Off, Prompts).unwrap();
        assert_eq!(standing_in(&one.store, &one.seals).level, Prompts);
    }
}

/// Another program holds the turn of all windows. Fails if the stricter choice
/// waits for it for good, or if the other one is written without it.
#[test]
fn without_the_turn_of_all_windows_only_the_stricter_choice_is_kept() {
    let directory = tempfile::tempdir().unwrap();
    let [one, _other] = windows(&directory, true);
    let (store, seals) = (&one.store, &one.seals);
    let known = setting_in(store, seals);
    let held = File::open(directory.path()).unwrap();
    held.lock().unwrap();

    let longer = choose_auto_lock(store, seals, known, VaultAutoLock::After60Minutes);
    assert!(matches!(longer, Err(vault_lock::NotChosen::NotAlone)));
    choose_auto_lock(store, seals, known, VaultAutoLock::After5Minutes).unwrap();
    let more = record_level::choose(store, seals, RecordLevel::Actions, RecordLevel::Prompts);
    assert!(matches!(more, Err(record_level::NotChosen::NotAlone)));
    record_level::choose(store, seals, RecordLevel::Actions, RecordLevel::Off).unwrap();

    held.unlock().unwrap();
    let kept = setting_in(store, seals).chosen;
    assert_eq!(kept, VaultAutoLock::After5Minutes);
    assert_eq!(standing_in(store, seals).level, RecordLevel::Off);
}
