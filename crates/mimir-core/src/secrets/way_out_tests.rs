//! Tests of the second review of 25 December 2026, VH2-M2 and VH2-M5:
//! every secret of Mimir's own has a way out when its file is gone, and
//! what the vault keeps of its ways (under its key) tells a changed name
//! or credential, stops a new key at a way that differs, and tells a
//! change that broke off from one made from outside.
//!
//! No secret in this file is anyone's: the words are made up for the tests.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::tests::denies_all;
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
        &denies_all(vault)?,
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
    let stayed = left
        .iter()
        .find(|way| way.id == second.id)
        .expect("it stays");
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

/// What became of the file of a secret while the vault was locked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spoiled {
    /// Deleted.
    Gone,
    /// There, and it does not open: one character of what is sealed in it
    /// is another (a disk fault; a file put in its place reads the same).
    Corrupt,
}

fn spoil(file: &Path, how: Spoiled) {
    if how == Spoiled::Gone {
        std::fs::remove_file(file).unwrap();
        return;
    }
    let mut entry: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let sealed = entry["sealed"].as_str().unwrap().to_owned();
    let last = if sealed.ends_with('0') { "1" } else { "0" };
    let changed = format!("{}{last}", &sealed[..sealed.len() - 1]);
    entry["sealed"] = serde_json::Value::from(changed);
    std::fs::write(file, entry.to_string()).unwrap();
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
    every_own_secret_spoiled(Spoiled::Gone);
}

// Third review of 25 December 2026, VH3-M3: the same for a file that is
// there and does not open. Before, a corrupt or replaced file of Mimir's
// own stopped every new key of the vault for good (no way removed, no
// master password changed), and the page offered nothing for it.
//
// Fails if `Vault::rekey` stops at a secret of Mimir's own that is
// `Foreign` or `RolledBack` instead of treating it as one that is gone.
#[test]
fn with_the_file_of_any_own_secret_corrupt_the_vault_opens_and_can_still_be_managed() {
    every_own_secret_spoiled(Spoiled::Corrupt);
}

fn every_own_secret_spoiled(how: Spoiled) {
    let mut names: Vec<String> = OWN.iter().map(|own| own.name.to_owned()).collect();
    names.push(format!("{RECORD_KEY_RETIRED}1"));
    for name in names {
        let place = tempfile::tempdir().unwrap();
        let directory = place.path().join("vault");
        let (vault, proved) = vault_with_every_own_secret(&directory);
        vault.lock();
        spoil(&file_of(&directory, &name), how);

        vault.unlock(&secret(MASTER)).unwrap();
        assert!(vault.is_open(), "{name}");
        // Until something is done about it, it is damaged: never "none".
        assert!(
            matches!(vault.get(&id(&name)), Err(SecretError::Damaged)),
            "{name}"
        );
        let found = vault.findings().unwrap();
        let (missing, foreign) = match how {
            Spoiled::Gone => (vec![id(&name)], Vec::new()),
            Spoiled::Corrupt => (Vec::new(), vec![id(&name)]),
        };
        assert_eq!(found.missing, missing, "{name}");
        assert_eq!(found.foreign, foreign, "{name}");
        // What a new key of the vault will make final is told beforehand.
        assert_eq!(
            vault.own_given_up().unwrap(),
            [given_up(&id(&name)).expect("one of Mimir's own")],
            "{name}"
        );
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

        // A lost retired key keeps its number: the key of the record that
        // was there gets the next one (review of the branch, L1).
        if name == format!("{RECORD_KEY_RETIRED}1") {
            let second = vault.get(&id(&format!("{RECORD_KEY_RETIRED}2"))).unwrap();
            assert_eq!(second.expect("the next number").expose(), b"made up");
        }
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
            let way = vault
                .ways()
                .unwrap()
                .into_iter()
                .find(|way| way.id == proved.id);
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

// Third review of 25 December 2026, "blind spots": a real keeper run over
// the mark. The key of the seals is gone, a new key of the vault leaves
// `GONE` in its place, and the seals read that as "unreadable", never as
// "none, make them"; the user's act writes real ones over it.
//
// Fails if `seal::read_kept` takes the mark for a key or for "never made",
// or if `Seals::start_anew` cannot write over it.
#[test]
fn the_seals_read_the_mark_of_a_gone_key_as_unreadable_and_are_made_anew_over_it() {
    use crate::seal::{SealState, Seals};
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Arc::new(Vault::open(&directory));
    vault.set_up(&secret(MASTER)).unwrap();
    let open = SealState::Open {
        rollback_checked: true,
    };
    assert_eq!(Seals::of_vault(vault.clone()).state(), open);
    vault.lock();
    std::fs::remove_file(file_of(&directory, crate::seal::KEY_NAME)).unwrap();
    vault.unlock(&secret(MASTER)).unwrap();
    assert_eq!(
        Seals::of_vault(vault.clone()).state(),
        SealState::Unreadable
    );

    vault
        .change_master_password(&secret(MASTER), &secret(NEW_MASTER), &[])
        .unwrap();
    let kept = vault
        .get(&id(crate::seal::KEY_NAME))
        .unwrap()
        .expect("the mark");
    assert_eq!(kept.expose(), GONE);
    // A fresh look, as after a start: still unreadable, nothing made.
    let seals = Seals::of_vault(vault.clone());
    assert_eq!(seals.state(), SealState::Unreadable);
    assert_eq!(
        vault
            .get(&id(crate::seal::KEY_NAME))
            .unwrap()
            .unwrap()
            .expose(),
        GONE
    );
    // The user's act.
    assert!(seals.start_anew());
    assert_eq!(seals.state(), open);
    assert_eq!(Seals::of_vault(vault.clone()).state(), open);
    assert!(vault.findings().unwrap().is_clean());
}
