//! Tests of finding V-M2 of the audit of the vault (25 December 2026): a
//! way of a hardware key keeps what the key said of its PIN, a new key of
//! the vault keeps it as it is, and nobody who writes the head can make a
//! way say more than its key granted.
//!
//! No secret in this file is anyone's: the words are made up for the tests.

use super::tests::denies_all;
use super::way_pins::WaysStand;
use super::*;

const MASTER: &str = "not-a-real-master-password";
const NEW_MASTER: &str = "not-another-real-master-password";

fn secret(text: &str) -> Secret {
    Secret::new(text.as_bytes().to_vec())
}

/// What the made-up key `seed` answers to a salt: like `hmac-secret`,
/// another salt gives another answer.
fn answer_of(seed: u8, salt: &[u8; KEY_LENGTH]) -> Secret {
    Secret::new(hmac_sha256(&[seed; KEY_LENGTH], salt).to_vec())
}

/// Adds the made-up key `seed` with what it said of its PIN.
fn add_key(vault: &Vault, seed: u8, pin: Option<PinBound>) -> Way {
    let question = KeyQuestion::for_new_key(vec![0xC0, seed]).unwrap();
    let answer = answer_of(seed, &question.salt);
    let name = format!("Key {seed}");
    match pin {
        Some(pin) => vault.add_protected_hardware_key(
            &name,
            &question.credential,
            question.salt,
            &answer,
            pin,
            &denies_all(vault).unwrap(),
        ),
        None => vault.add_hardware_key(&name, &question.credential, question.salt, &answer),
    }
    .unwrap()
}

/// What every key answers to the question for a new key of the vault.
fn answers_for_a_new_key(vault: &Vault) -> Vec<KeyAnswer> {
    vault
        .questions_for_new_key(None)
        .unwrap()
        .into_iter()
        .map(|(way, question)| KeyAnswer {
            way: way.id,
            answer: answer_of(question.credential[1], &question.salt),
            salt: question.salt,
        })
        .collect()
}

fn pins(vault: &Vault) -> Vec<Option<PinBound>> {
    vault
        .ways()
        .unwrap()
        .into_iter()
        .map(|way| way.pin)
        .collect()
}

/// Whether the made-up key `seed` still opens by its way.
fn opens(vault: &Vault, way: &Way, seed: u8) -> Result<(), SecretError> {
    let question = vault.key_question(&way.id)?;
    vault.proves_key(&way.id, &answer_of(seed, &question.salt))
}

// Fails if `Vault::add_protected_hardware_key` does not keep `pin` with the
// way, if `WayOnDisk::told` does not say it, or if `wrapped_anew` drops it
// (or changes it) when the vault gets a new key.
#[test]
fn a_way_keeps_what_its_key_said_of_the_pin_also_under_a_new_key_of_the_vault() {
    let place = tempfile::tempdir().unwrap();
    let vault = Vault::open(&place.path().join("vault"));
    vault.set_up(&secret(MASTER)).unwrap();
    let required = add_key(&vault, 1, Some(PinBound::Required));
    let by_version = add_key(&vault, 2, Some(PinBound::ByVersion));
    let no = add_key(&vault, 3, Some(PinBound::No));
    // Added as before this was recorded: nothing is known, and nothing is
    // written for it.
    let unknown = add_key(&vault, 4, None);
    assert_eq!(required.pin, Some(PinBound::Required));
    assert_eq!(unknown.pin, Some(PinBound::Unknown));
    let said = vec![
        None,
        Some(PinBound::Required),
        Some(PinBound::ByVersion),
        Some(PinBound::No),
        Some(PinBound::Unknown),
    ];
    assert_eq!(pins(&vault), said, "the master password first");
    let head = std::fs::read_to_string(place.path().join("vault").join(HEAD)).unwrap();
    assert_eq!(head.matches("\"pin\"").count(), 3, "none for the unknown");

    // A new key of the vault: every way is wrapped anew, and says of its
    // PIN what it said.
    let answers = answers_for_a_new_key(&vault);
    vault
        .change_master_password(&secret(MASTER), &secret(NEW_MASTER), &answers)
        .unwrap();
    assert_eq!(pins(&vault), said);
    for (way, seed) in [(&required, 1), (&by_version, 2), (&no, 3), (&unknown, 4)] {
        assert_eq!(opens(&vault, way, seed), Ok(()), "key {seed}");
    }
}

// Fails if `key_way_bound_to` leaves what the way says of its PIN out of
// what the wrapped key is bound to: the head is read without a key, and a
// line changed in it would take the warning from the page.
#[test]
fn nobody_who_writes_the_head_makes_a_way_say_more_of_its_pin_than_its_key_did() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Vault::open(&directory);
    vault.set_up(&secret(MASTER)).unwrap();
    let way = add_key(&vault, 3, Some(PinBound::No));
    assert_eq!(opens(&vault, &way, 3), Ok(()));
    let real = std::fs::read_to_string(directory.join(HEAD)).unwrap();
    let with_pin = |pin: Option<&str>| {
        let mut head: serde_json::Value = serde_json::from_str(&real).unwrap();
        let ways = head["ways"].as_array_mut().unwrap();
        let key = ways
            .iter_mut()
            .find(|way| way["kind"] == "hardware_key")
            .unwrap()
            .as_object_mut()
            .unwrap();
        match pin {
            Some(pin) => key.insert("pin".to_owned(), serde_json::Value::from(pin)),
            None => key.remove("pin"),
        };
        std::fs::write(directory.join(HEAD), head.to_string()).unwrap();
    };

    for claimed in [Some("required"), Some("by_version"), None] {
        with_pin(claimed);
        // The page would be told what the file says, and the way opens
        // nothing any more: the change does not go unseen.
        assert_eq!(
            opens(&vault, &way, 3),
            Err(SecretError::Wrong),
            "{claimed:?}"
        );
    }
    // The vault keeps under its key what the key granted, whatever the
    // head says.
    assert_eq!(vault.kept_pins().unwrap().get(&way.id), Some(&PinBound::No));
    // A word that is none is a head that is none.
    with_pin(Some("always"));
    assert_eq!(vault.ways().map(|_| ()), Err(SecretError::Damaged));
    // As it was written, it opens.
    with_pin(Some("no"));
    assert_eq!(opens(&vault, &way, 3), Ok(()));
    assert_eq!(pins(&vault), vec![None, Some(PinBound::No)]);
}

// Review of 25 December 2026, VH-M2. Fails if `wrapped_anew` takes what a
// way says of its PIN from the head (`pin: *pin`) instead of from what the
// vault keeps under its key: the forged word would be bound into the new
// wrapping and be genuine from then on.
#[test]
fn a_forged_word_in_the_head_is_not_made_genuine_by_a_new_key_of_the_vault() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Vault::open(&directory);
    vault.set_up(&secret(MASTER)).unwrap();
    let way = add_key(&vault, 3, Some(PinBound::No));
    // Added as before this was recorded: the vault keeps nothing for it.
    let old = add_key(&vault, 4, None);

    // Whoever can write the directory calls both bound.
    let real = std::fs::read_to_string(directory.join(HEAD)).unwrap();
    let mut head: serde_json::Value = serde_json::from_str(&real).unwrap();
    for forged in head["ways"].as_array_mut().unwrap() {
        if forged["kind"] == "hardware_key" {
            let fields = forged.as_object_mut().unwrap();
            fields.insert("pin".to_owned(), serde_json::Value::from("required"));
        }
    }
    std::fs::write(directory.join(HEAD), head.to_string()).unwrap();
    // The head says so, and the vault knows better.
    let bound = Some(PinBound::Required);
    assert_eq!(pins(&vault), vec![None, bound, bound]);
    let kept = vault.kept_pins().unwrap();
    assert_eq!(kept.get(&way.id), Some(&PinBound::No));
    assert_eq!(kept.get(&old.id), None);
    assert_eq!(opens(&vault, &way, 3), Err(SecretError::Wrong));

    // A new key of the vault: the ways are wrapped with what the vault
    // keeps. They open again, and say what their keys granted.
    let answers = answers_for_a_new_key(&vault);
    vault
        .change_master_password(&secret(MASTER), &secret(NEW_MASTER), &answers)
        .unwrap();
    assert_eq!(
        pins(&vault),
        vec![None, Some(PinBound::No), Some(PinBound::Unknown)]
    );
    assert_eq!(opens(&vault, &way, 3), Ok(()));
    assert_eq!(opens(&vault, &old, 4), Ok(()));
    assert_eq!(
        vault.kept_pins().unwrap().get(&way.id),
        Some(&PinBound::No),
        "the list went along under the new key"
    );
    assert!(vault.findings().unwrap().is_clean());
}

// Review of 25 December 2026, VH-L1. Fails if the vault does not keep which
// ways there are under its key (`way_pins::begin_ways`), or if
// `Vault::ways_stand` takes any list of ways in a head that reuses the
// real proof.
#[test]
fn a_way_struck_from_the_head_or_a_line_added_to_it_is_told() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Vault::open(&directory);
    vault.set_up(&secret(MASTER)).unwrap();
    // Only its master password, and no list: nothing is compared, and
    // setting a vault up writes nothing beside its head.
    assert_eq!(vault.ways_stand(), Ok(WaysStand::Same));
    assert!(vault.kept().unwrap().is_empty());

    let first = add_key(&vault, 1, Some(PinBound::Required));
    let _second = add_key(&vault, 2, None);
    assert_eq!(vault.ways_stand(), Ok(WaysStand::Same));
    let real = std::fs::read_to_string(directory.join(HEAD)).unwrap();
    let with_ways = |change: &dyn Fn(&mut Vec<serde_json::Value>)| {
        let mut head: serde_json::Value = serde_json::from_str(&real).unwrap();
        change(head["ways"].as_array_mut().unwrap());
        std::fs::write(directory.join(HEAD), head.to_string()).unwrap();
    };

    // A way struck: the proof of the head is the real one, so the vault
    // stays open, and says that its ways are others.
    with_ways(&|ways| {
        ways.pop();
    });
    assert_eq!(vault.ways().unwrap().len(), 2);
    assert_eq!(vault.ways_stand(), Ok(WaysStand::Changed));
    assert!(vault.is_open());
    // A line added (a copy of a way under another id).
    with_ways(&|ways| {
        let mut added = ways[1].clone();
        added["id"] = serde_json::Value::from(hex(&[0xA5; 8]));
        ways.push(added);
    });
    assert_eq!(vault.ways_stand(), Ok(WaysStand::Changed));
    // As Mimir wrote it.
    std::fs::write(directory.join(HEAD), &real).unwrap();
    assert_eq!(vault.ways_stand(), Ok(WaysStand::Same));

    // A new key of the vault, and a way removed by it: the list follows.
    let answers = answers_for_a_new_key(&vault);
    let kept: Vec<KeyAnswer> = answers
        .into_iter()
        .filter(|answer| answer.way != first.id)
        .collect();
    let master = secret(MASTER);
    let proofs = Proofs {
        master: Some(&master),
        keys: &kept,
    };
    vault.remove_way(&first.id, &proofs).unwrap();
    assert_eq!(vault.ways().unwrap().len(), 2);
    assert_eq!(vault.ways_stand(), Ok(WaysStand::Same));
    assert!(
        vault.kept_pins().unwrap().is_empty(),
        "the word of the way that went is gone"
    );
    assert!(vault.findings().unwrap().is_clean());
}
