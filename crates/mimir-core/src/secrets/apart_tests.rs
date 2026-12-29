//! Tests of `apart.rs` (`docs/SPEC.md`, "Derselbe Hardware-Schlüssel wird
//! nicht zweimal eingetragen"): the same device is no second way in, what
//! that check found is kept under the key of the vault, and the last master
//! password goes only over keys that are known to be different devices.
//!
//! No secret in this file is anyone's: the words are made up for the tests.
//! The keys are made up, and each knows only the credential it made.

use std::path::{Path, PathBuf};

use super::tests::{
    add_key, crash_at_every_step, denies_all, new_key_answers, put_all, told_apart, Found,
};
use super::way_pins::WaysStand;
use super::*;
use crate::hardware_key::KeyError;
use crate::record::ISOLATION_MARKS;

const MASTER: &str = "not-a-real-master-password";
const NEW_MASTER: &str = "not-another-real-master-password";

fn secret(text: &str) -> Secret {
    Secret::new(text.as_bytes().to_vec())
}

fn id(name: &str) -> SecretId {
    SecretId::new(name).expect("a usable name")
}

fn head_text(directory: &Path) -> String {
    fs::read_to_string(directory.join(HEAD)).unwrap()
}

fn head_of(directory: &Path) -> Head {
    serde_json::from_str(&head_text(directory)).unwrap()
}

/// The file of a secret in the directory of entries the head names now.
fn file_of(directory: &Path, name: &str) -> PathBuf {
    directory
        .join(head_of(directory).entries_name())
        .join(id(name).file_name())
}

/// Changes the ways in the head, as somebody who can write the file does.
fn with_ways(directory: &Path, change: &dyn Fn(&mut Vec<serde_json::Value>)) {
    let mut head: serde_json::Value = serde_json::from_str(&head_text(directory)).unwrap();
    change(head["ways"].as_array_mut().unwrap());
    fs::write(directory.join(HEAD), head.to_string()).unwrap();
}

fn set_up(directory: &Path) -> (Vault, String) {
    let vault = Vault::open(directory);
    vault.set_up(&secret(MASTER)).unwrap();
    let password = vault.ways().unwrap()[0].id.clone();
    (vault, password)
}

fn sorted(mut ids: Vec<String>) -> Vec<String> {
    ids.sort();
    ids
}

/// Removes a way with everything a new key of the vault asks for.
fn remove(vault: &Vault, way: &str) -> Result<(), SecretError> {
    let answers = new_key_answers(vault, Some(way));
    let master = secret(MASTER);
    let proofs = Proofs {
        master: Some(&master),
        keys: &answers,
    };
    vault.remove_way(way, &proofs)
}

fn is_a_way_already(told: Result<Apart, NotApart<KeyError>>, expected: &str) -> bool {
    matches!(
        told,
        Err(NotApart::Vault(SecretError::KeyAlreadyAWay { name })) if name == expected
    )
}

/// The record as the program wrote it before 29 December 2026 (version 2),
/// in its order and without the fields it did not have: built here from the
/// format, not by the code that reads it.
fn record_of_version_2(directory: &Path, pins: &[(&str, &str)]) -> String {
    let mut pins: Vec<String> = pins
        .iter()
        .map(|(way, pin)| format!(r#""{way}":"{pin}""#))
        .collect();
    pins.sort();
    let mut list: Vec<(String, String)> = head_of(directory)
        .ways
        .iter()
        .map(|way| {
            let (kind, said) = match way {
                WayOnDisk::MasterPassword {
                    id,
                    key_from,
                    memory_kib,
                    passes,
                    lanes,
                    salt,
                    ..
                } => (
                    "master_password",
                    format!("{id}\0{key_from}\0{memory_kib}\0{passes}\0{lanes}\0{salt}"),
                ),
                WayOnDisk::HardwareKey {
                    id,
                    name,
                    relying_party,
                    credential,
                    salt,
                    ..
                } => (
                    "hardware_key",
                    format!("{id}\0{name}\0{relying_party}\0{credential}\0{salt}"),
                ),
            };
            let digest = hex(&Sha256::digest(format!("{kind}\0{said}").as_bytes()));
            let way = way.id().to_owned();
            let line = format!(r#"{{"id":"{way}","kind":"{kind}","digest":"{digest}"}}"#);
            (way, line)
        })
        .collect();
    list.sort();
    let list: Vec<String> = list.into_iter().map(|(_, line)| line).collect();
    format!(
        r#"{{"v":2,"ways":{{{}}},"list":[{}]}}"#,
        pins.join(","),
        list.join(",")
    )
}

/// Leaves the vault with the record of a program from before.
fn as_before(vault: &Vault, directory: &Path, pins: &[(&str, &str)]) {
    let record = record_of_version_2(directory, pins);
    vault.put(&id(WAY_PINS), &secret(&record)).unwrap();
}

// Fails if `Vault::tell_apart` takes a key that answers for another one, or
// if anything is written on the way.
#[test]
fn the_device_of_a_way_is_known_again_and_nothing_is_written() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let (vault, _) = set_up(&directory);
    // The first key is asked nothing: there is none it could be.
    add_key(&vault, 1);
    add_key(&vault, 2);
    let head = head_text(&directory);
    let record = fs::read(file_of(&directory, WAY_PINS)).unwrap();

    for (seed, name) in [(1, "Key 1"), (2, "Key 2")] {
        assert!(is_a_way_already(told_apart(&vault, seed), name), "{name}");
    }
    assert!(told_apart(&vault, 3).is_ok());
    assert_eq!(head_text(&directory), head);
    assert_eq!(fs::read(file_of(&directory, WAY_PINS)).unwrap(), record);
    let said = SecretError::KeyAlreadyAWay {
        name: "Key 1".to_owned(),
    };
    assert_eq!(
        said.to_string().strip_prefix(mimir_proto::KEY_ALREADY_A_WAY),
        Some("Key 1"),
        "the page reads the name out of the words"
    );
}

// Fails if `tell_apart` goes on after a key that could not tell, or takes
// that for "not mine".
#[test]
fn a_key_that_cannot_tell_ends_the_asking() {
    let place = tempfile::tempdir().unwrap();
    let (vault, _) = set_up(&place.path().join("vault"));
    add_key(&vault, 1);
    add_key(&vault, 2);
    let mut asked = 0;
    let told = vault.tell_apart(|_| {
        asked += 1;
        Err(KeyError::NotTouched)
    });
    assert!(matches!(told, Err(NotApart::Key(KeyError::NotTouched))));
    assert_eq!(asked, 1);
}

// Fails if only the ways of the head are asked (`known_keys` without the
// record): the head is written without a key, so whoever strikes a way
// would let its device in a second time.
#[test]
fn a_way_struck_from_the_head_is_asked_all_the_same() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let (vault, _) = set_up(&directory);
    add_key(&vault, 1);
    add_key(&vault, 2);
    with_ways(&directory, &|ways| {
        ways.pop();
    });
    assert_eq!(vault.ways().unwrap().len(), 2);
    assert_eq!(vault.ways_stand(), Ok(WaysStand::Changed));

    assert!(is_a_way_already(told_apart(&vault, 2), "Key 2"));
    // Another device goes in, and the ways are the ones of the head then.
    let third = add_key(&vault, 3);
    assert_eq!(vault.ways_stand(), Ok(WaysStand::Same));
    assert_eq!(vault.ways().unwrap().last(), Some(&third));
}

// Fails if a key that another window added after the asking is not missed
// (`Apart::covers`): the new key was never asked for it.
#[test]
fn a_key_added_by_another_window_meanwhile_stops_the_adding() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let (vault, _) = set_up(&directory);
    let other = Vault::open(&directory);
    other.unlock(&secret(MASTER)).unwrap();

    let apart = denies_all(&vault).unwrap();
    add_key(&other, 1);
    let head = head_text(&directory);
    let answer = Secret::new(vec![2; KEY_LENGTH]);
    let salt = [2; KEY_LENGTH];
    let add = |apart: &Apart| {
        vault.add_protected_hardware_key(
            "Key 2",
            &[0xC0, 2],
            salt,
            &answer,
            PinBound::Proved,
            apart,
        )
    };
    assert_eq!(add(&apart), Err(SecretError::Busy));
    assert_eq!(head_text(&directory), head);
    // Asked again, it goes in.
    assert!(add(&denies_all(&vault).unwrap()).is_ok());
}

// Fails if the last master password goes without a look at the keys
// (`Vault::keys_stand_alone`), if one of a pair that was never asked counts
// as apart, or if a hardware key is held back by the same rule.
#[test]
fn the_last_master_password_waits_for_keys_that_are_known_apart() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let (vault, password) = set_up(&directory);
    let first = add_key(&vault, 1);
    let second = add_key(&vault, 2);
    let both = sorted(vec![first.id.clone(), second.id.clone()]);
    assert_eq!(vault.keys_apart().map(sorted), Ok(both.clone()));

    // As the program before left it: read, and nothing known of the keys.
    as_before(&vault, &directory, &[(first.id.as_str(), "proved")]);
    assert_eq!(vault.ways_stand(), Ok(WaysStand::Same));
    let pins = vault.kept_pins().unwrap();
    assert_eq!(pins.get(&first.id), Some(&PinBound::Proved));
    assert_eq!(vault.keys_apart(), Ok(Vec::new()));
    let head = head_text(&directory);
    // Said before anything else is asked for.
    assert_eq!(
        vault.remove_way(&password, &Proofs::default()),
        Err(SecretError::KeysNotApart)
    );
    assert_eq!(remove(&vault, &password), Err(SecretError::KeysNotApart));
    assert_eq!(head_text(&directory), head);

    // A third device is asked for both of them. The two old ones are still
    // not told apart, so the three do not carry the vault.
    let third = add_key(&vault, 3);
    assert_eq!(vault.keys_apart(), Ok(vec![third.id.clone()]));
    assert_eq!(remove(&vault, &password), Err(SecretError::KeysNotApart));

    // One of the old ones goes, whatever is known of it; what is left is
    // known to be two devices, also under the new key of the vault.
    assert_eq!(remove(&vault, &second.id), Ok(()));
    let both = sorted(vec![first.id, third.id]);
    assert_eq!(vault.keys_apart().map(sorted), Ok(both.clone()));
    assert_eq!(remove(&vault, &password), Ok(()));
    assert_eq!(vault.keys_apart().map(sorted), Ok(both));
}

// Fails if a record that is gone, or a credential changed in the head, is
// read as "different devices".
#[test]
fn without_the_record_or_against_it_nothing_is_known_of_the_keys() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let (vault, password) = set_up(&directory);
    add_key(&vault, 1);
    add_key(&vault, 2);

    with_ways(&directory, &|ways| {
        ways[1]["credential"] = serde_json::Value::from("c0ff");
    });
    assert_eq!(vault.keys_apart(), Ok(Vec::new()));
    assert_eq!(
        vault.remove_way(&password, &Proofs::default()),
        Err(SecretError::KeysNotApart)
    );
    // A key added now denied a credential nobody vouches for: that says
    // nothing, and it stays so once the record follows the head.
    let third = add_key(&vault, 3);
    assert_eq!(vault.ways_stand(), Ok(WaysStand::Same));
    assert!(!vault.keys_apart().unwrap().contains(&third.id));

    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let (vault, password) = set_up(&directory);
    add_key(&vault, 1);
    add_key(&vault, 2);
    fs::remove_file(file_of(&directory, WAY_PINS)).unwrap();
    assert_eq!(vault.ways_stand(), Ok(WaysStand::Lost));
    assert_eq!(vault.keys_apart(), Ok(Vec::new()));
    assert_eq!(
        vault.remove_way(&password, &Proofs::default()),
        Err(SecretError::KeysNotApart)
    );
    // The device of a way is still known again: the head names it.
    assert!(is_a_way_already(told_apart(&vault, 1), "Key 1"));
}

// Fails if a new key of the vault drops what the keys denied
// (`way_pins::carried_with_ways`).
#[test]
fn a_new_key_of_the_vault_takes_along_which_keys_are_apart() {
    let place = tempfile::tempdir().unwrap();
    let (vault, _) = set_up(&place.path().join("vault"));
    let keys: Vec<Way> = [1, 2, 3].map(|seed| add_key(&vault, seed)).to_vec();
    let answers = new_key_answers(&vault, None);
    vault
        .change_master_password(&secret(MASTER), &secret(NEW_MASTER), &answers)
        .unwrap();
    let all = sorted(keys.iter().map(|way| way.id.clone()).collect());
    assert_eq!(vault.keys_apart().map(sorted), Ok(all));
    // The new salts are in the record as well: the device is known again.
    assert!(is_a_way_already(told_apart(&vault, 2), "Key 2"));
}

// A vault of format 2 keeps no record, so its keys are never known apart.
// Fails if the gate stands only on the way to a new key.
#[test]
fn a_vault_of_format_2_keeps_its_last_master_password_too() {
    let place = tempfile::tempdir().unwrap();
    let vault = Vault::open(&place.path().join("vault"));
    vault.set_up_second_format(&secret(MASTER)).unwrap();
    add_key(&vault, 1);
    let second = add_key(&vault, 2);
    let password = vault.ways().unwrap()[0].id.clone();
    assert_eq!(
        vault.remove_way(&password, &Proofs::default()),
        Err(SecretError::KeysNotApart)
    );
    assert_eq!(vault.remove_way(&second.id, &Proofs::default()), Ok(()));
}

// Fails if a stop between the record, the head and the end of the adding
// leaves keys that count as apart without being ways, or a device that
// cannot be added any more although it is no way.
#[test]
fn adding_a_key_survives_a_stop_at_every_step() {
    let template = tempfile::tempdir().unwrap();
    let (vault, _) = set_up(template.path());
    put_all(&vault);
    add_key(&vault, 1);
    vault.lock();
    drop(vault);

    crash_at_every_step(
        template.path(),
        |vault| {
            vault.unlock(&secret(MASTER))?;
            let answer = Secret::new(vec![2; KEY_LENGTH]);
            vault
                .add_protected_hardware_key(
                    "Key 2",
                    &[0xC0, 2],
                    [2; KEY_LENGTH],
                    &answer,
                    PinBound::Proved,
                    &denies_all(vault)?,
                )
                .map(|_| ())
        },
        |vault| {
            vault.unlock(&secret(MASTER)).unwrap();
            let ways = vault.ways().unwrap().len();
            assert_eq!(vault.keys_apart().unwrap().len(), ways - 1);
            if ways == 2 {
                assert!(told_apart(vault, 2).is_ok(), "it is no way");
                Found::Old
            } else {
                assert!(is_a_way_already(told_apart(vault, 2), "Key 2"));
                Found::New
            }
        },
    );
}

// Finding L2 of the review of `ea61f7d0`. Fails if what a new key gave up is
// not kept with it (`way_pins::carried_with_ways`), if the next new key
// drops it, or if it stays once the log has it.
#[test]
fn what_a_new_key_gave_up_is_kept_until_the_log_has_it() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    // A vault without a hardware key keeps no record otherwise.
    let (vault, _) = set_up(&directory);
    vault.put(&id(ISOLATION_MARKS), &secret("made up")).unwrap();
    fs::remove_file(file_of(&directory, ISOLATION_MARKS)).unwrap();
    vault
        .change_master_password(&secret(MASTER), &secret(NEW_MASTER), &[])
        .unwrap();
    drop(vault);

    // The run ended here, before the log.
    let next = Vault::open(&directory);
    next.unlock(&secret(NEW_MASTER)).unwrap();
    let lost = [GivenUp::IsolationMarks];
    assert_eq!(next.given_up_unsaid().unwrap(), lost);
    next.change_master_password(&secret(NEW_MASTER), &secret(MASTER), &[])
        .unwrap();
    assert_eq!(next.given_up_unsaid().unwrap(), lost);
    assert_eq!(next.ways_stand(), Ok(WaysStand::Same));
    next.given_up_is_said(&lost).unwrap();
    assert!(next.given_up_unsaid().unwrap().is_empty());
    assert!(next.findings().unwrap().is_clean());
}

/// Leaves the first write of this secret without its last step, takes its
/// file away, and says how it reads then. Afterwards it is written again,
/// and nothing is missed.
fn begun_and_gone(name: &str) -> Result<bool, SecretError> {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let (vault, _) = set_up(&directory);
    vault.fault.fail_the_last_step();
    vault.put(&id(name), &secret("made up")).unwrap();
    let there = vault.get(&id(name)).unwrap().expect("it is in its place");
    assert_eq!(there.expose(), b"made up", "{name}");
    fs::remove_file(file_of(&directory, name)).unwrap();

    let read = vault.get(&id(name)).map(|found| found.is_some());
    let missing = vault.findings().unwrap().missing;
    let expected = if read.is_err() {
        vec![id(name)]
    } else {
        Vec::new()
    };
    assert_eq!(missing, expected, "{name}: told where it is missed");
    vault.put(&id(name), &secret("anew")).unwrap();
    assert!(vault.findings().unwrap().is_clean(), "{name}");
    read
}

// Finding L3 of the review of `ea61f7d0`. Fails if `judge` calls the marks
// of isolation "never there" when their first write was begun and their
// file is gone: that reads as "never isolated".
#[test]
fn the_marks_of_isolation_are_missed_when_the_file_of_their_first_write_is_gone() {
    assert_eq!(begun_and_gone(ISOLATION_MARKS), Err(SecretError::Damaged));
    // A secret of the user's is simply not there, as before.
    let login = "ssh/0123456789abcdef0123456789abcdef/login";
    assert_eq!(begun_and_gone(login), Ok(false));
}

// The whole table, as a list of its own: a secret that is added, or whose
// line is changed, is decided here again. Fails if `judge` does not go by
// `WhenBegun`, or if the key of the record, the seals or the register read
// as lost after a power cut at their first write.
#[test]
fn every_own_secret_reads_after_a_begun_first_write_as_the_table_says() {
    use crate::limits::register::{BARS_NAME, LIMITS_NAME};
    let expected = [
        (crate::seal::KEY_NAME, false),
        (crate::seal::INDEX_NAME, false),
        (crate::seal::STRICT_NAME, false),
        (crate::record_seal::RECORD_KEY, false),
        (WAY_PINS, true),
        (ISOLATION_MARKS, true),
        (LIMITS_NAME, false),
        (BARS_NAME, false),
        (crate::log_ends::ENDS_NAME, true),
    ];
    assert_eq!(OWN_SECRETS.to_vec(), expected.map(|(name, _)| name));
    for (own, (name, missed)) in OWN.iter().zip(expected) {
        let (says_missing, why) = match own.when_begun {
            WhenBegun::Missing { why } => (true, why),
            WhenBegun::Absent { why } => (false, why),
        };
        assert_eq!(says_missing, missed, "{name}");
        assert!(!why.is_empty(), "{name}");
        let read = begun_and_gone(name);
        let as_said = if missed {
            Err(SecretError::Damaged)
        } else {
            Ok(false)
        };
        assert_eq!(read, as_said, "{name}");
    }
    let retired = format!("{RECORD_KEY_RETIRED}1");
    assert_eq!(begun_and_gone(&retired), Err(SecretError::Damaged));
}

// Fails if a vault without a master password says that it has room for a
// key (`takes_a_key`, `room_for_key`), or if one with a master password, or
// a head that does not read, is refused for that.
#[test]
fn only_a_vault_with_a_master_password_takes_a_further_key() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let (vault, password) = set_up(&directory);
    let first = add_key(&vault, 1);
    add_key(&vault, 2);
    assert_eq!(vault.takes_a_key(), Ok(()));
    assert_eq!(vault.room_for_key("Key 3"), Ok(()));
    assert_eq!(remove(&vault, &password), Ok(()));
    assert_eq!(vault.takes_a_key(), Err(SecretError::NoFurtherKey));
    assert_eq!(
        vault.room_for_key("Key 3"),
        Err(SecretError::NoFurtherKey)
    );
    assert!(vault.ways().unwrap().contains(&first));
    // Locked, it is known as well: the head says it without a key.
    vault.lock();
    assert_eq!(vault.takes_a_key(), Err(SecretError::NoFurtherKey));
    fs::write(directory.join(HEAD), "no head").unwrap();
    assert_eq!(vault.takes_a_key(), Ok(()), "for the proof to judge");
}
