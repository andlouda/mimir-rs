//! Tests of the second review of 25 December 2026, VH2-M2 and VH2-M5:
//! every secret of Mimir's own has a way out when its file is gone, and
//! what the vault keeps of its ways (under its key) tells a changed name
//! or credential, stops a new key at a way that differs, and tells a
//! change that broke off from one made from outside.
//!
//! No secret in this file is anyone's: the words are made up for the tests.

use std::path::{Path, PathBuf};

use super::way_pins::WaysStand;
use super::*;

const MASTER: &str = "not-a-real-master-password";
const NEW_MASTER: &str = "not-another-real-master-password";

fn secret(text: &str) -> Secret {
    Secret::new(text.as_bytes().to_vec())
}

fn id(name: &str) -> SecretId {
    SecretId::new(name).expect("a usable name")
}

/// What the made-up key `seed` answers to a salt.
fn answer_of(seed: u8, salt: &[u8; KEY_LENGTH]) -> Secret {
    Secret::new(hmac_sha256(&[seed; KEY_LENGTH], salt).to_vec())
}

fn add_key(vault: &Vault, seed: u8, pin: PinBound) -> Result<Way, SecretError> {
    let question = KeyQuestion::for_new_key(vec![0xC0, seed]).unwrap();
    let answer = answer_of(seed, &question.salt);
    vault.add_protected_hardware_key(
        &format!("Key {seed}"),
        &question.credential,
        question.salt,
        &answer,
        pin,
    )
}

/// What every key that stays answers to the question for a new key.
fn answers(vault: &Vault, leaving: Option<&str>) -> Vec<KeyAnswer> {
    vault
        .questions_for_new_key(leaving)
        .unwrap()
        .into_iter()
        .map(|(way, question)| KeyAnswer {
            way: way.id,
            answer: answer_of(question.credential[1], &question.salt),
            salt: question.salt,
        })
        .collect()
}

fn remove_way(vault: &Vault, master: &str, way: &str) -> Result<(), SecretError> {
    let keys = answers(vault, Some(way));
    let master = secret(master);
    let proofs = Proofs {
        master: Some(&master),
        keys: &keys,
    };
    vault.remove_way(way, &proofs)
}

/// The file of a secret in the directory of entries the head names now.
fn file_of(directory: &Path, name: &str) -> PathBuf {
    let head: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(directory.join(HEAD)).unwrap()).unwrap();
    let entries = head["entries"].as_str().unwrap_or(ENTRIES).to_owned();
    directory.join(entries).join(id(name).file_name())
}

/// Writes the head with its ways changed, as somebody who can write the
/// file does: the proof and everything else stay the real ones.
fn with_ways(directory: &Path, change: &dyn Fn(&mut Vec<serde_json::Value>)) {
    let real = std::fs::read_to_string(directory.join(HEAD)).unwrap();
    let mut head: serde_json::Value = serde_json::from_str(&real).unwrap();
    change(head["ways"].as_array_mut().unwrap());
    std::fs::write(directory.join(HEAD), head.to_string()).unwrap();
}

// VH2-M5 and, for the way out, the third review (VH3-M1): the record tells
// a swapped name, and it stops nothing. Before, a new key of the vault
// stopped while a way that stays differed: with two names swapped no way
// could be removed and the master password could not be changed, and the
// stop guarded nothing the proofs of the ways do not guard. The
// expectations of `Inconsistent` are gone for that reason.
//
// Fails if the record of the ways compares only ids and kinds
// (`way_pins::digest`), if `Vault::ways_for_new_key` stops a new key at a
// way that differs, if it carries the PIN word of such a way, or if a way
// whose key does not answer for the credential in the head can stay.
#[test]
fn swapped_names_are_told_and_the_user_removes_either_way_with_the_key_that_answers() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Vault::open(&directory);
    vault.set_up(&secret(MASTER)).unwrap();
    let first = add_key(&vault, 1, PinBound::Required).unwrap();
    let second = add_key(&vault, 2, PinBound::Required).unwrap();
    assert_eq!(vault.ways_stand(), Ok(WaysStand::Same));
    assert_eq!(vault.ways_differing(), Ok(Vec::new()));

    // The names of the two keys swapped in the head.
    with_ways(&directory, &|ways| {
        let (one, two) = (ways[1]["name"].clone(), ways[2]["name"].clone());
        ways[1]["name"] = two;
        ways[2]["name"] = one;
    });
    // Told, and both named.
    assert_eq!(vault.ways_stand(), Ok(WaysStand::Changed));
    let mut differing = vault.ways_differing().unwrap();
    differing.sort();
    let mut both = vec![first.id.clone(), second.id.clone()];
    both.sort();
    assert_eq!(differing, both);

    // The way that stays must prove itself for the credential the head
    // gives it: without the answer of its key, no new key of the vault.
    let master = secret(MASTER);
    let nobody = Proofs {
        master: Some(&master),
        keys: &[],
    };
    assert_eq!(
        vault.remove_way(&first.id, &nobody),
        Err(SecretError::KeysNeeded)
    );
    assert_eq!(vault.ways().unwrap().len(), 3);

    // The user's way out: either entry is removed, with the key that
    // really answers for the one that stays.
    remove_way(&vault, MASTER, &first.id).unwrap();
    assert_eq!(vault.ways_stand(), Ok(WaysStand::Same));
    assert_eq!(vault.ways_differing(), Ok(Vec::new()));
    let left = vault.ways().unwrap();
    assert_eq!(left.len(), 2);
    // Of the PIN of the way that differed and stayed, nothing is known:
    // not the record's word, not the head's.
    let stayed = left.iter().find(|way| way.id == second.id).expect("it stays");
    assert_eq!(stayed.pin, Some(PinBound::Unknown));
    assert_eq!(vault.kept_pins().unwrap().get(&second.id), None);
    // And the master password can be changed.
    let keys = answers(&vault, None);
    assert_eq!(
        vault.change_master_password(&secret(MASTER), &secret(NEW_MASTER), &keys),
        Ok(())
    );
    assert!(vault.findings().unwrap().is_clean());
}

// VH2-M5. Fails if a change of the ways that never reached the head reads
// as "changed from outside" (`Vault::ways_stand` without the pending note),
// or if the note of a change that did reach the head reads as a change.
#[test]
fn a_change_of_the_ways_that_broke_off_is_interrupted_and_not_changed() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Vault::open(&directory);
    vault.set_up(&secret(MASTER)).unwrap();
    let first = add_key(&vault, 1, PinBound::Required).unwrap();
    assert_eq!(vault.ways_stand(), Ok(WaysStand::Same));

    // The record says what is about to come, and the head never gets it (a
    // crash, a full disk).
    {
        let turn = vault.turn().unwrap();
        let (key, head) = vault.ways_to_change(&turn).unwrap();
        let fewer: Vec<WayOnDisk> = head
            .ways
            .iter()
            .filter(|way| way.id() != first.id)
            .cloned()
            .collect();
        vault
            .begin_ways(&turn, &key, HeadOnDisk::Now(head), &fewer, None)
            .unwrap();
    }
    assert_eq!(vault.ways_stand(), Ok(WaysStand::Interrupted));
    assert_eq!(vault.ways_differing(), Ok(Vec::new()));

    // The head got it, and the record was not finished: the same.
    with_ways(&directory, &|ways| {
        ways.pop();
    });
    assert_eq!(vault.ways_stand(), Ok(WaysStand::Same));
    // Anything else in the head is a change.
    with_ways(&directory, &|ways| {
        let length = ways[0]["salt"].as_str().unwrap().len();
        ways[0]["salt"] = serde_json::Value::from("a".repeat(length));
    });
    assert_eq!(vault.ways_stand(), Ok(WaysStand::Changed));

    // The next change of the ways leaves no note behind.
    let place = tempfile::tempdir().unwrap();
    let vault = Vault::open(&place.path().join("vault"));
    vault.set_up(&secret(MASTER)).unwrap();
    add_key(&vault, 1, PinBound::Required).unwrap();
    add_key(&vault, 2, PinBound::No).unwrap();
    assert_eq!(vault.ways_stand(), Ok(WaysStand::Same));
    assert!(vault.findings().unwrap().is_clean());
}

/// A vault with two hardware keys and every secret of Mimir's own in it,
/// as their keepers would have written them (the contents are made up but
/// for the record of the ways and the marks).
fn vault_with_every_own_secret(directory: &Path) -> (Vault, Way) {
    let vault = Vault::open(directory);
    vault.set_up(&secret(MASTER)).unwrap();
    let proved = add_key(&vault, 1, PinBound::Proved).unwrap();
    add_key(&vault, 2, PinBound::No).unwrap();
    for own in &OWN {
        if own.name == WAY_PINS {
            continue;
        }
        vault.put(&id(own.name), &secret("made up")).unwrap();
    }
    vault
        .put(&id(&format!("{RECORD_KEY_RETIRED}1")), &secret("made up"))
        .unwrap();
    assert!(vault.findings().unwrap().is_clean());
    (vault, proved)
}

// VH2-M2: one test for every secret of Mimir's own. Its file is deleted
// while the vault is locked; the vault still opens, and every act of
// managing it still has a path: a key added, a way removed, the master
// password changed.
//
// Fails if `Vault::rekey` stops at a missing secret of Mimir's own
// (`own::carried_for_the_gone`), if the record of the ways that is gone is
// an error instead of a state (`way_pins::Kept::lost`), or if a new secret
// is added to `OWN` whose `when_gone` does not hold.
#[test]
fn with_the_file_of_any_own_secret_gone_the_vault_opens_and_can_still_be_managed() {
    let mut names: Vec<String> = OWN.iter().map(|own| own.name.to_owned()).collect();
    names.push(format!("{RECORD_KEY_RETIRED}1"));
    for name in names {
        let place = tempfile::tempdir().unwrap();
        let directory = place.path().join("vault");
        let (vault, proved) = vault_with_every_own_secret(&directory);
        vault.lock();
        std::fs::remove_file(file_of(&directory, &name)).unwrap();

        vault.unlock(&secret(MASTER)).unwrap();
        assert!(vault.is_open(), "{name}");
        // Until something is done about it, it is damaged: never "none".
        assert!(
            matches!(vault.get(&id(&name)), Err(SecretError::Damaged)),
            "{name}"
        );
        assert_eq!(vault.findings().unwrap().missing, [id(&name)], "{name}");
        if name == WAY_PINS {
            assert_eq!(vault.ways_stand(), Ok(WaysStand::Lost));
        }

        // A key added.
        let third = add_key(&vault, 3, PinBound::Required);
        assert!(third.is_ok(), "{name}: {third:?}");
        // A way removed (a new key of the vault).
        let removed = remove_way(&vault, MASTER, &third.unwrap().id);
        assert_eq!(removed, Ok(()), "{name}");
        // The master password changed (another new key).
        let keys = answers(&vault, None);
        assert_eq!(
            vault.change_master_password(&secret(MASTER), &secret(NEW_MASTER), &keys),
            Ok(()),
            "{name}"
        );
        assert!(vault.is_open(), "{name}");
        assert!(vault.findings().unwrap().is_clean(), "{name}");

        // What stands in its place.
        let now = vault.get(&id(&name));
        if name == crate::record::ISOLATION_MARKS {
            // Never "none": that would read as "no pane was ever
            // isolated". The strictest reading that ends.
            let kept = now.unwrap().expect("its strictest reading");
            let marks: serde_json::Value = serde_json::from_slice(kept.expose()).unwrap();
            assert!(marks["floor"].as_u64().unwrap() > 0);
        } else if name == WAY_PINS {
            // Written anew from the head, and of the PIN of a key from
            // before nothing is known: not what the head says of it, which
            // whoever deleted the record could have written (third review
            // of 25 December 2026, VH3-M5; before, the head's word was kept
            // as a claim). Fails if the head's `pin` is taken for a lost
            // record.
            assert_eq!(vault.ways_stand(), Ok(WaysStand::Same));
            assert_eq!(vault.kept_pins().unwrap().get(&proved.id), None);
            let way = vault.ways().unwrap().into_iter().find(|way| way.id == proved.id);
            assert_eq!(way.expect("the way stays").pin, Some(PinBound::Unknown));
        } else if matches!(when_gone(&id(&name)), Some(WhenGone::MarkedGone { .. })) {
            // A key or an index: its keeper must never find "none" and
            // make a new one without a word. The mark is no key and reads
            // as none; the user's act writes a real one over it.
            assert_eq!(now.unwrap().expect("the mark").expose(), GONE, "{name}");
        } else {
            // Left out: "none" opens nothing and makes nothing.
            assert!(matches!(now, Ok(None)), "{name}");
        }
    }
}
