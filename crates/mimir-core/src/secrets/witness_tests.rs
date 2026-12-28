//! Tests of finding VH-M3 of the review of 25 December 2026: the key and
//! the index of the seals taken away from the directory of the vault are
//! not taken for "never made" while a witness outside the vault says that
//! they were made.
//!
//! No secret in this file is anyone's: the words are made up for the tests.

use std::path::Path;
use std::sync::Arc;

use super::*;
use crate::seal::{Reading, SealState, Seals};
use crate::vault_marker::{seals_made_in, SEALS_FILE};
use crate::vault_seen::VaultSeen;

const MASTER: &str = "not-a-real-master-password";

fn secret(text: &str) -> Secret {
    Secret::new(text.as_bytes().to_vec())
}

/// The seals as the program reads them: with the places of the witness.
fn seals(vault: &Arc<Vault>, witness: &Path) -> Seals {
    Seals::of_vault_witnessed(vault.clone(), VaultSeen::new(), vec![witness.to_owned()])
}

fn names_in(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(directory)
        .unwrap()
        .map(|found| found.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

// Fails if `seal::read_kept` takes "no key and no index" for "never made"
// whatever the witness says (the arm `(None, _) if vault.seals_witnessed()`).
// In a vault of format 2 that needed no trick with the head at all.
#[test]
fn the_entries_of_a_vault_of_format_2_moved_aside_do_not_get_new_seals() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let witness = place.path().join("data");
    private_directory(&witness).unwrap();
    let vault = Arc::new(Vault::open(&directory));
    vault.set_up_second_format(&secret(MASTER)).unwrap();
    assert!(!seals_made_in(std::slice::from_ref(&witness)));
    let open = SealState::Open {
        rollback_checked: false,
    };
    assert_eq!(seals(&vault, &witness).state(), open, "made at first");
    assert!(
        witness.join(SEALS_FILE).exists(),
        "and said outside the vault"
    );

    // Whoever can write the directory moves the entries aside while the
    // vault is locked, and leaves an empty directory.
    vault.lock();
    let aside = directory.join("aside");
    fs::rename(directory.join(ENTRIES), &aside).unwrap();
    private_directory(&directory.join(ENTRIES)).unwrap();
    vault.unlock(&secret(MASTER)).unwrap();
    assert_eq!(seals(&vault, &witness).state(), SealState::Unreadable);
    assert!(
        names_in(&directory.join(ENTRIES)).is_empty(),
        "nothing made"
    );
    // The vault stays open: the user makes the seals anew, or puts the
    // entries back.
    assert!(vault.is_open());
    // And everything is read as strictly as while the vault is locked: it
    // is the one restrictive reading (no entry counts, whatever it grants),
    // not a state of its own with rules of its own. Fails if seals that
    // were taken away were read as "no vault" or as open with nothing in
    // them, under which entries count.
    let taken_away = seals(&vault, &witness);
    assert!(matches!(
        taken_away.reading(),
        Reading::Withheld(SealState::Unreadable)
    ));
    assert!(taken_away.unreadable_now());
    // Only the user's act makes them anew, and that seals nothing.
    assert!(taken_away.start_anew());
    assert!(matches!(taken_away.reading(), Reading::Open(_)));
    vault.lock();
    fs::remove_dir_all(directory.join(ENTRIES)).unwrap();
    private_directory(&directory.join(ENTRIES)).unwrap();
    vault.unlock(&secret(MASTER)).unwrap();

    vault.lock();
    fs::remove_dir(directory.join(ENTRIES)).unwrap();
    fs::rename(&aside, directory.join(ENTRIES)).unwrap();
    vault.unlock(&secret(MASTER)).unwrap();
    assert_eq!(seals(&vault, &witness).state(), open, "as they were");
}

// The same in format 3, where it takes the head as it stood before the
// seals were made (it proves the same key) and an emptied directory.
#[test]
fn the_first_head_of_a_vault_put_back_over_emptied_entries_gets_no_new_seals() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let witness = place.path().join("data");
    private_directory(&witness).unwrap();
    let vault = Arc::new(Vault::open(&directory));
    vault.set_up(&secret(MASTER)).unwrap();
    let first_head = fs::read_to_string(directory.join(HEAD)).unwrap();
    let open = SealState::Open {
        rollback_checked: true,
    };
    assert_eq!(seals(&vault, &witness).state(), open);
    let entries_before = names_in(&directory.join(ENTRIES));
    assert!(!entries_before.is_empty());

    vault.lock();
    let aside = directory.join("aside");
    fs::rename(directory.join(ENTRIES), &aside).unwrap();
    private_directory(&directory.join(ENTRIES)).unwrap();
    fs::write(directory.join(HEAD), &first_head).unwrap();
    vault.unlock(&secret(MASTER)).unwrap();
    assert_eq!(seals(&vault, &witness).state(), SealState::Unreadable);
    assert!(
        names_in(&directory.join(ENTRIES)).is_empty(),
        "nothing made"
    );

    // Without the witness this is a vault that never had seals, and gets
    // them: the limit the witness is there for.
    assert_eq!(Seals::of_vault(vault.clone()).state(), open);
}

// A vault that is set up after the user ended one here starts without the
// witness, so that its seals are made.
#[test]
fn the_witness_goes_with_the_marker_when_the_user_ends_the_vault() {
    let place = tempfile::tempdir().unwrap();
    let witness = place.path().join("data");
    private_directory(&witness).unwrap();
    crate::vault_marker::note_seals_made(std::slice::from_ref(&witness));
    assert!(seals_made_in(std::slice::from_ref(&witness)));
    crate::vault_marker::VaultMarkers::new([witness.clone()])
        .remove()
        .unwrap();
    assert!(!seals_made_in(&[witness]));
}
