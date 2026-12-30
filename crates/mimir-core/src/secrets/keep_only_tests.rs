//! Tests of `keep_only.rs` (`docs/SPEC.md`, "Nur behalten, was da ist"):
//! with one way that is there the others go in one step, and nothing goes
//! that was not named.
//!
//! No secret in this file is anyone's: the words are made up for the tests.

use std::path::Path;
use std::sync::Arc;

use super::tests::{add_key, ask, crash_at_every_step, new_key_answers, put_all, Found};
use super::way_pins::WaysStand;
use super::*;
use crate::limits::register::{Kept, Register};
use crate::limits::{Limits, Take};
use crate::seal::VaultSeals;

const MASTER: &str = "not-a-real-master-password";
const NEW_MASTER: &str = "not-another-real-master-password";

fn secret(text: &str) -> Secret {
    Secret::new(text.as_bytes().to_vec())
}

fn head(directory: &Path) -> String {
    fs::read_to_string(directory.join(HEAD)).unwrap()
}

/// What the made-up key of this way answers to the question of its way.
fn answer(vault: &Vault, way: &str) -> Secret {
    ask(&vault.key_question(way).unwrap())
}

/// What the keys of these ways answer for a new key; nobody has the others.
fn answers_of(vault: &Vault, here: &[&str]) -> Vec<KeyAnswer> {
    let mut answers = new_key_answers(vault, None);
    answers.retain(|answer| here.contains(&answer.way.as_str()));
    answers
}

/// The ids of the ways of a vault: the master password, and two keys that
/// are known to be different devices.
struct Ids {
    master: String,
    here: String,
    lost: String,
}

fn vault_with_two_keys(directory: &Path) -> (Vault, Ids) {
    let vault = Vault::open(directory);
    vault.set_up(&secret(MASTER)).unwrap();
    put_all(&vault);
    let ids = Ids {
        master: vault.ways().unwrap()[0].id.clone(),
        here: add_key(&vault, 1).id,
        lost: add_key(&vault, 2).id,
    };
    (vault, ids)
}

/// Keeps what is left without `drop`, proved by the key that is here.
fn by_the_key(
    vault: &Vault,
    ids: &Ids,
    drop: &[&String],
    new: Option<&str>,
) -> Result<(), SecretError> {
    let proof = answer(vault, &ids.here);
    let by = By::Key {
        way: &ids.here,
        answer: &proof,
    };
    let drop: Vec<String> = drop.iter().map(|id| (*id).clone()).collect();
    let new = new.map(secret);
    let answers = answers_of(vault, &[&ids.here]);
    vault.keep_only_ways(&drop, by, new.as_ref(), &answers)
}

// The case the act is for: the master password is forgotten, and a key is
// lost. Fails if either still opens the vault, also with the head of before,
// if the key that is here does not, or if anything the vault keeps is lost.
// Named among the dropped or not, the old master password goes.
#[test]
fn one_key_that_is_here_sets_a_password_and_drops_the_key_that_is_lost() {
    for master_named in [false, true] {
        let place = tempfile::tempdir().unwrap();
        let directory = place.path().join("vault");
        let (vault, ids) = vault_with_two_keys(&directory);
        let vault = Arc::new(vault);
        let register = || Register::new(Arc::new(VaultSeals::new(vault.clone())));
        register().make(&Limits::default(), false).unwrap();
        register().take(&Take::HookAsks).unwrap();
        let restricted = register().read(false);
        assert!(matches!(restricted, Kept::Is(_)));
        // Another window has the vault open.
        let second = Vault::open(&directory);
        second.unlock(&secret(MASTER)).unwrap();
        let old_head = head(&directory);
        let old_key = vault.key_in_memory().unwrap();
        let lost_answer = answer(&vault, &ids.lost);
        let old_answer = answer(&vault, &ids.here);

        let mut drop = vec![&ids.lost];
        if master_named {
            drop.push(&ids.master);
        }
        assert_eq!(
            by_the_key(&vault, &ids, &drop, Some(NEW_MASTER)),
            Ok(()),
            "{master_named}"
        );

        let ways = vault.ways().unwrap();
        assert_eq!(ways.len(), 2);
        assert_eq!(ways[0].kind, WayKind::MasterPassword);
        assert_eq!(ways[0].id != ids.master, master_named);
        assert_eq!(ways[1].id, ids.here);
        assert_ne!(
            vault.key_in_memory().unwrap().as_slice(),
            old_key.as_slice()
        );
        assert_eq!(vault.ways_stand(), Ok(WaysStand::Same));
        assert_eq!(vault.keys_apart(), Ok(vec![ids.here.clone()]));
        assert!(vault.findings().unwrap().is_clean());
        assert_eq!(register().read(false), restricted);
        assert_eq!(vault.proves_master(&secret(NEW_MASTER)), Ok(()));
        assert_eq!(
            vault.proves_master(&secret(MASTER)),
            Err(SecretError::Wrong)
        );
        let now = answer(&vault, &ids.here);
        assert_eq!(vault.proves_key(&ids.here, &now), Ok(()));
        assert_eq!(
            vault.proves_key(&ids.here, &old_answer),
            Err(SecretError::Wrong)
        );
        assert_eq!(
            vault.proves_key(&ids.lost, &lost_answer),
            Err(SecretError::NoSuchWay)
        );

        // The other window is locked out, and gets in by the new password.
        assert!(second.findings().is_err());
        assert!(!second.is_open());
        assert_eq!(second.unlock(&secret(NEW_MASTER)), Ok(()));
        second.lock();

        // The old head, pointed at the secrets of now: no old way opens it.
        // As it was, it opens and finds nothing.
        vault.lock();
        let entries: serde_json::Value = serde_json::from_str(&head(&directory)).unwrap();
        let mut forged: serde_json::Value = serde_json::from_str(&old_head).unwrap();
        forged["entries"] = entries["entries"].clone();
        fs::write(directory.join(HEAD), forged.to_string()).unwrap();
        let thief = Vault::open(&directory);
        assert!(thief.unlock(&secret(MASTER)).is_err());
        assert!(thief.unlock_with_key(&ids.lost, &lost_answer).is_err());
        fs::write(directory.join(HEAD), &old_head).unwrap();
        let thief = Vault::open(&directory);
        if thief.unlock_with_key(&ids.lost, &lost_answer).is_ok() {
            assert!(!thief.findings().unwrap().missing.is_empty());
        }
    }
}

// Fails if one of the refusals is not there or writes something.
#[test]
fn what_would_be_left_has_to_be_enough_and_nothing_goes_unnamed() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let (vault, ids) = vault_with_two_keys(&directory);
    let before = head(&directory);
    let Ids { master, here, lost } = &ids;
    let nobody = "0123456789abcdef".to_owned();
    let new = Some(NEW_MASTER);

    type Case<'a> = (&'a str, Vec<&'a String>, Option<&'a str>, SecretError);
    let cases: Vec<Case<'_>> = vec![
        // One key alone.
        ("alone", vec![master, lost], None, SecretError::TooFewWays),
        // A key or a master password that stays and was not named.
        ("a key unnamed", vec![], new, SecretError::KeysNeeded),
        ("unnamed", vec![lost], None, SecretError::MasterNeeded),
        ("both keys", vec![master], None, SecretError::KeysNeeded),
        // No way, beside one that is.
        ("no way", vec![lost, &nobody], new, SecretError::NoSuchWay),
        // Nothing of what is there, also with a new password.
        (
            "all",
            vec![master, here, lost],
            new,
            SecretError::TooFewWays,
        ),
        // The one that proves goes, and another stays.
        ("the proof", vec![here], new, SecretError::TooFewWays),
        (
            "short",
            vec![lost],
            Some("short"),
            SecretError::WeakMasterPassword,
        ),
    ];
    for (what, drop, new, refused) in cases {
        assert_eq!(by_the_key(&vault, &ids, &drop, new), Err(refused), "{what}");
        assert_eq!(head(&directory), before, "{what}");
        assert!(vault.is_open(), "{what}");
    }

    // A proof that is none, whatever stays.
    let wrong = answer(&vault, lost);
    let answers = answers_of(&vault, &[here]);
    let new = secret(NEW_MASTER);
    let gone = [lost.clone()];
    let by = By::Key {
        way: here,
        answer: &wrong,
    };
    let said = vault.keep_only_ways(&gone, by, Some(&new), &answers);
    assert_eq!(said, Err(SecretError::Wrong));
    let by = By::Master(&new);
    let said = vault.keep_only_ways(&gone, by, Some(&new), &answers);
    assert_eq!(said, Err(SecretError::Wrong), "the new one proves nothing");
    let right = answer(&vault, here);
    vault.lock();
    let by = By::Key {
        way: here,
        answer: &right,
    };
    let said = vault.keep_only_ways(&gone, by, Some(&new), &answers);
    assert_eq!(said, Err(SecretError::Locked));
    assert_eq!(head(&directory), before);
}

// Two keys and no master password, once with keys that are known to be
// different devices and once with one that nobody asked. Fails if the gate
// (`keys_stand_alone`) is not on this way, or stands where it should not.
#[test]
fn keys_alone_are_left_only_if_they_are_known_apart() {
    for known in [false, true] {
        let place = tempfile::tempdir().unwrap();
        let vault = Vault::open(&place.path().join("vault"));
        vault.set_up(&secret(MASTER)).unwrap();
        let master = vault.ways().unwrap()[0].id.clone();
        let first = add_key(&vault, 1).id;
        let second = if known {
            add_key(&vault, 2).id
        } else {
            let question = KeyQuestion::for_new_key(vec![0xC0, 2]).unwrap();
            let answer = ask(&question);
            vault
                .add_hardware_key("Key 2", &question.credential, question.salt, &answer)
                .unwrap()
                .id
        };
        let lost = add_key(&vault, 3).id;
        let proof = answer(&vault, &first);
        let by = By::Key {
            way: &first,
            answer: &proof,
        };
        let answers = answers_of(&vault, &[&first, &second]);
        let kept = vault.keep_only_ways(&[master, lost], by, None, &answers);
        if known {
            assert_eq!(kept, Ok(()));
            assert_eq!(vault.keys_apart().map(|ids| ids.len()), Ok(2));
        } else {
            assert_eq!(kept, Err(SecretError::KeysNotApart));
            assert_eq!(vault.ways().unwrap().len(), 4);
        }
    }
}

// The master password is known, and both keys are lost. Fails if it cannot
// stay as it is, or if it is taken without being right.
#[test]
fn the_master_password_that_is_known_drops_every_key() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let (vault, ids) = vault_with_two_keys(&directory);
    let gone = [ids.here.clone(), ids.lost.clone()];
    let wrong = secret("not-the-master-password");
    let said = vault.keep_only_ways(&gone, By::Master(&wrong), None, &[]);
    assert_eq!(said, Err(SecretError::Wrong));
    assert_eq!(vault.master_wait().failed, 1);
    let right = secret(MASTER);
    let said = vault.keep_only_ways(&gone, By::Master(&right), None, &[]);
    assert_eq!(said, Ok(()));
    assert_eq!(vault.ways().unwrap().len(), 1);
    assert_eq!(vault.proves_master(&right), Ok(()));
}

// A vault on keys alone, one of them lost: the new master password is a way
// of its own there. Fails if it is not written with the new key.
#[test]
fn a_vault_without_a_password_gets_one_as_the_lost_key_goes() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let (vault, ids) = vault_with_two_keys(&directory);
    let answers = new_key_answers(&vault, Some(&ids.master));
    let proofs = Proofs {
        master: None,
        keys: &answers,
    };
    vault.remove_way(&ids.master, &proofs).unwrap();
    assert_eq!(
        by_the_key(&vault, &ids, &[&ids.lost], None),
        Err(SecretError::TooFewWays)
    );
    assert_eq!(
        by_the_key(&vault, &ids, &[&ids.lost], Some(NEW_MASTER)),
        Ok(())
    );
    vault.lock();
    let next = Vault::open(&directory);
    assert_eq!(next.unlock(&secret(NEW_MASTER)), Ok(()));
    assert_eq!(next.ways().unwrap().len(), 2);
    assert_eq!(next.ways_stand(), Ok(WaysStand::Same));
}

// Fails if a stop at any step leaves a vault that is neither the old one
// with its old ways nor the new one.
#[test]
fn keeping_only_some_ways_survives_a_stop_at_every_step() {
    let place = tempfile::tempdir().unwrap();
    let template = place.path().join("vault");
    let (vault, ids) = vault_with_two_keys(&template);
    vault.lock();
    drop(vault);
    crash_at_every_step(
        &template,
        |vault| {
            vault.unlock_with_key(&ids.here, &answer(vault, &ids.here))?;
            by_the_key(vault, &ids, &[&ids.lost], Some(NEW_MASTER))
        },
        |vault| {
            if vault.unlock(&secret(NEW_MASTER)).is_ok() {
                assert_eq!(vault.ways().unwrap().len(), 2);
                return Found::New;
            }
            let lost = answer(vault, &ids.lost);
            assert_eq!(vault.unlock_with_key(&ids.lost, &lost), Ok(()));
            assert_eq!(vault.unlock(&secret(MASTER)), Ok(()));
            assert_eq!(vault.ways().unwrap().len(), 3);
            Found::Old
        },
    );
}

// The head of somebody else's vault, or the one of before a new key, is put
// in the place of the real one while the vault is open. Fails if the act goes
// by the head as it lies there (`found`) and not by the one its key proves.
#[test]
fn under_a_head_that_is_not_its_own_the_open_vault_locks_and_keeps_all() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let (vault, ids) = vault_with_two_keys(&directory);
    let rolled_back = head(&directory);
    let answers = new_key_answers(&vault, None);
    let same = secret(MASTER);
    vault
        .change_master_password(&same, &same, &answers)
        .unwrap();
    let real = head(&directory);

    let theirs = place.path().join("theirs");
    let (_, their_ids) = vault_with_two_keys(&theirs);
    let foreign = head(&theirs);

    for (what, swapped, lost) in [
        ("rolled back", &rolled_back, &ids.lost),
        ("foreign", &foreign, &their_ids.lost),
    ] {
        fs::write(directory.join(HEAD), swapped).unwrap();
        // The master password is right for that head, too.
        let gone = [lost.clone()];
        let new = secret(NEW_MASTER);
        let said = vault.keep_only_ways(&gone, By::Master(&same), Some(&new), &[]);
        assert_eq!(said, Err(SecretError::Locked), "{what}");
        assert!(!vault.is_open(), "{what}");
        assert_eq!(&head(&directory), swapped, "{what}");
        fs::write(directory.join(HEAD), &real).unwrap();
        vault.unlock(&same).unwrap();
        assert_eq!(vault.ways().unwrap().len(), 3, "{what}");
        assert!(vault.findings().unwrap().is_clean(), "{what}");
    }
}

// Fails if a vault of the older format gets a new key here: its takeover is
// the owner's word alone.
#[test]
fn a_vault_of_format_2_is_not_taken_over_by_this() {
    let place = tempfile::tempdir().unwrap();
    let vault = Vault::open(&place.path().join("vault"));
    vault.set_up_second_format(&secret(MASTER)).unwrap();
    let key = add_key(&vault, 1).id;
    let master = secret(MASTER);
    let said = vault.keep_only_ways(&[key], By::Master(&master), None, &[]);
    assert_eq!(said, Err(SecretError::Inconsistent));
    assert_eq!(vault.layout(), Ok(Layout::Old));
}
