//! Tests of `set_master.rs` (`docs/SPEC.md`, "Jeder Zugang berechtigt"): a
//! hardware key that is a way in sets a master password, in a vault that has
//! none and in one that has another.
//!
//! No secret in this file is anyone's: the words are made up for the tests.

use std::path::Path;

use super::tests::{add_key, ask, crash_at_every_step, new_key_answers, put_all, Found};
use super::way_pins::WaysStand;
use super::*;

const MASTER: &str = "not-a-real-master-password";
const NEW_MASTER: &str = "not-another-real-master-password";

fn secret(text: &str) -> Secret {
    Secret::new(text.as_bytes().to_vec())
}

/// What the made-up key of this way answers to the question of its way.
fn answer(vault: &Vault, way: &str) -> Secret {
    ask(&vault.key_question(way).unwrap())
}

/// A vault with two keys and the secrets of the tests, with its master
/// password or without; and the ids of the keys.
fn vault_with_keys(directory: &Path, master: bool) -> (Vault, [String; 2]) {
    let vault = Vault::open(directory);
    vault.set_up(&secret(MASTER)).unwrap();
    put_all(&vault);
    let keys = [add_key(&vault, 1).id, add_key(&vault, 2).id];
    if !master {
        let password = vault.ways().unwrap()[0].id.clone();
        let answers = new_key_answers(&vault, Some(&password));
        let proofs = Proofs {
            master: None,
            keys: &answers,
        };
        vault.remove_way(&password, &proofs).unwrap();
        assert_eq!(vault.unlock(&secret(MASTER)), Err(SecretError::Wrong));
        // The new vault is opened by a key once, so the old one is gone.
        vault.lock();
        let way = &keys[0];
        vault.unlock_with_key(way, &answer(&vault, way)).unwrap();
    }
    (vault, keys)
}

// Fails if the way is not written (`change_master_locked` without the
// passwordless branch), if it does not open the vault, if a key that was
// there does not open it any more, or if the vault reads as changed.
#[test]
fn a_key_sets_a_master_password_where_there_is_none() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let (vault, keys) = vault_with_keys(&directory, false);

    // No answers for a new key of the vault: it keeps its key.
    let proof = answer(&vault, &keys[1]);
    assert_eq!(
        vault.set_master_by_key(&keys[1], &proof, &secret(NEW_MASTER), &[]),
        Ok(())
    );
    let ways = vault.ways().unwrap();
    assert_eq!(ways.len(), 3);
    assert_eq!(ways[0].kind, WayKind::MasterPassword);
    assert_eq!(vault.ways_stand(), Ok(WaysStand::Same));
    assert_eq!(vault.keys_apart().map(|ids| ids.len()), Ok(2));
    assert!(vault.findings().unwrap().is_clean());

    let next = Vault::open(&directory);
    assert_eq!(next.unlock(&secret(MASTER)), Err(SecretError::Wrong));
    assert_eq!(next.unlock(&secret(NEW_MASTER)), Ok(()));
    next.lock();
    for way in &keys {
        assert_eq!(next.proves_key(way, &answer(&next, way)), Ok(()));
    }
}

// Fails if a wrong answer, a way that is none, a short password or a locked
// vault gets one, or if the password is judged before the proof is.
#[test]
fn nothing_is_set_without_the_proof_and_a_password_that_would_do() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    for master in [false, true] {
        let directory = directory.with_extension(master.to_string());
        let (vault, keys) = vault_with_keys(&directory, master);
        let head = fs::read(directory.join(HEAD)).unwrap();
        let right = answer(&vault, &keys[0]);
        let other = answer(&vault, &keys[1]);
        let new = secret(NEW_MASTER);
        let set = |way: &str, answer: &Secret, new: &Secret| {
            let answers = new_key_answers(&vault, None);
            vault.set_master_by_key(way, answer, new, &answers)
        };
        assert_eq!(set(&keys[0], &other, &new), Err(SecretError::Wrong));
        assert_eq!(set("no-way", &right, &new), Err(SecretError::NoSuchWay));
        let short = secret("short");
        assert_eq!(set(&keys[0], &other, &short), Err(SecretError::Wrong));
        assert_eq!(
            set(&keys[0], &right, &short),
            Err(SecretError::WeakMasterPassword)
        );
        vault.lock();
        assert_eq!(set(&keys[0], &right, &new), Err(SecretError::Locked));
        assert_eq!(fs::read(directory.join(HEAD)).unwrap(), head, "{master}");
    }
}

// Fails if a key that proves itself changes only the way of the master
// password (no new key of the vault), or if a staying key without an answer
// does not stop it.
#[test]
fn a_new_master_password_by_key_is_a_new_key_of_the_vault() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let (vault, keys) = vault_with_keys(&directory, true);
    let head = fs::read(directory.join(HEAD)).unwrap();
    let old_key = vault.key_in_memory().unwrap();
    let old_salts: Vec<_> = keys
        .iter()
        .map(|way| vault.key_question(way).unwrap().salt)
        .collect();
    let proof = answer(&vault, &keys[0]);
    let new = secret(NEW_MASTER);

    // One of the two has not answered: nothing is written.
    let mut answers = new_key_answers(&vault, None);
    let last = answers.pop().unwrap();
    assert_eq!(
        vault.set_master_by_key(&keys[0], &proof, &new, &answers),
        Err(SecretError::KeysNeeded)
    );
    assert_eq!(fs::read(directory.join(HEAD)).unwrap(), head);

    answers.push(last);
    // A wrong master password typed before is over with it.
    let wrong = secret("not-the-master-password");
    assert_eq!(vault.proves_master(&wrong), Err(SecretError::Wrong));
    assert_eq!(
        vault.set_master_by_key(&keys[0], &proof, &new, &answers),
        Ok(())
    );
    assert_eq!(vault.master_wait().failed, 0);
    let now = vault.key_in_memory().unwrap();
    assert_ne!(now.as_slice(), old_key.as_slice());
    assert_eq!(
        vault.proves_master(&secret(MASTER)),
        Err(SecretError::Wrong)
    );
    assert_eq!(vault.proves_master(&new), Ok(()));
    for (way, old) in keys.iter().zip(old_salts) {
        assert_ne!(vault.key_question(way).unwrap().salt, old);
        assert_eq!(vault.proves_key(way, &answer(&vault, way)), Ok(()));
    }
    assert_eq!(vault.keys_apart().map(|ids| ids.len()), Ok(2));
    assert!(vault.findings().unwrap().is_clean());
}

// Fails if a stop between the record of the ways, the head and the end
// leaves a vault that neither state opens (`put_way_in`).
#[test]
fn setting_a_master_password_by_key_survives_a_stop_at_every_step() {
    for master in [false, true] {
        let place = tempfile::tempdir().unwrap();
        let template = place.path().join("vault");
        let (vault, keys) = vault_with_keys(&template, master);
        vault.lock();
        drop(vault);
        crash_at_every_step(
            &template,
            |vault| {
                let proof = answer(vault, &keys[0]);
                vault.unlock_with_key(&keys[0], &proof)?;
                let answers = if master {
                    new_key_answers(vault, None)
                } else {
                    Vec::new()
                };
                vault.set_master_by_key(&keys[0], &proof, &secret(NEW_MASTER), &answers)
            },
            |vault| {
                let new = vault.unlock(&secret(NEW_MASTER)).is_ok();
                if !new {
                    // The state of before, whole: what opened it opens it.
                    assert_eq!(vault.unlock(&secret(MASTER)).is_ok(), master);
                }
                for way in &keys {
                    let proof = answer(vault, way);
                    assert_eq!(vault.unlock_with_key(way, &proof), Ok(()));
                }
                assert_eq!(vault.keys_apart().map(|ids| ids.len()), Ok(2));
                if new {
                    Found::New
                } else {
                    Found::Old
                }
            },
        );
    }
}

// Fails if a vault of format 2, which changes in place and asks no key for a
// new salt, keeps the old master password.
#[test]
fn a_vault_of_format_2_takes_a_new_master_password_by_key_too() {
    let place = tempfile::tempdir().unwrap();
    let vault = Vault::open(&place.path().join("vault"));
    vault.set_up_second_format(&secret(MASTER)).unwrap();
    let key = add_key(&vault, 1).id;
    let proof = answer(&vault, &key);
    assert_eq!(
        vault.set_master_by_key(&key, &proof, &secret(NEW_MASTER), &[]),
        Ok(())
    );
    assert_eq!(
        vault.proves_master(&secret(MASTER)),
        Err(SecretError::Wrong)
    );
    assert_eq!(vault.proves_master(&secret(NEW_MASTER)), Ok(()));
}
