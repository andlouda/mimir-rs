//! Tests of a new key of the vault and of the number of its format, after
//! the review of the branch `p-vault-head` (27 December 2026): a crash with
//! every secret Mimir keeps for itself, a locked vault with one missing, an
//! older state put under an open vault, and format 4.
//!
//! No secret in this file is anyone's: the words are made up for the tests.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::tests::{crash_at_every_step, denies_all, put_all, Found};
use super::*;
use crate::limits::register::{Register, BARS_NAME, LIMITS_NAME};
use crate::limits::{Limits, Take};
use crate::log_ends::ENDS_NAME;
use crate::record_seal::RECORD_KEY;
use crate::seal::VaultSeals;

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

fn format_of(directory: &Path) -> u32 {
    let head: Head = serde_json::from_str(&head_text(directory)).unwrap();
    head.format
}

/// The directory of the entries the head names now.
fn entries_of(directory: &Path) -> PathBuf {
    let head: Head = serde_json::from_str(&head_text(directory)).unwrap();
    directory.join(head.entries_name())
}

fn add_key(vault: &Vault, pin: PinBound) -> Way {
    let question = KeyQuestion::for_new_key(vec![0xC0, 1]).unwrap();
    let answer = Secret::new(vec![5; KEY_LENGTH]);
    vault
        .add_protected_hardware_key(
            "Key",
            &question.credential,
            question.salt,
            &answer,
            pin,
            &denies_all(vault).unwrap(),
        )
        .unwrap()
}

/// What stands under the names of what came since the audit.
fn kept_since(vault: &Vault) -> Vec<Vec<u8>> {
    [LIMITS_NAME, BARS_NAME, ENDS_NAME]
        .iter()
        .map(|name| vault.get(&id(name)).unwrap().expect(name).expose().to_vec())
        .collect()
}

// L6. Fails if a step of a new key leaves a moment in which what the user
// restricted, what the logs ended with or the key of the record is in
// neither vault.
#[test]
fn a_crash_at_any_step_of_a_new_key_loses_nothing_mimir_keeps_for_itself() {
    let template = tempfile::tempdir().unwrap();
    let vault = Arc::new(Vault::open(template.path()));
    vault.set_up(&secret(MASTER)).unwrap();
    put_all(&vault);
    let register = Register::new(Arc::new(VaultSeals::new(vault.clone())));
    register.make(&Limits::default(), false).unwrap();
    register.take(&Take::HookAsks).unwrap();
    let ends = secret(r#"{"v":1,"logs":{},"record":{}}"#);
    vault.put(&id(ENDS_NAME), &ends).unwrap();
    vault
        .put(&id(RECORD_KEY), &Secret::new(vec![7; 32]))
        .unwrap();
    let before = kept_since(&vault);
    drop(register);
    drop(vault);

    crash_at_every_step(
        template.path(),
        |vault| vault.change_master_password(&secret(MASTER), &secret(NEW_MASTER), &[]),
        |vault| {
            let (master, found, record) = if vault.proves_master(&secret(MASTER)).is_ok() {
                (MASTER, Found::Old, RECORD_KEY.to_owned())
            } else {
                (NEW_MASTER, Found::New, format!("{RECORD_KEY_RETIRED}1"))
            };
            vault.unlock(&secret(master)).unwrap();
            assert_eq!(kept_since(vault), before);
            let key = vault
                .get(&id(&record))
                .unwrap()
                .expect("the key of the record");
            assert_eq!(key.expose(), [7; 32]);
            found
        },
    );
}

// M1. Fails if a new master password goes through on a locked vault with a
// secret of Mimir's own missing: nobody was told what is lost by it.
#[test]
fn a_locked_vault_with_an_own_secret_missing_gets_no_new_key() {
    for name in [LIMITS_NAME.to_owned(), format!("{RECORD_KEY_RETIRED}1")] {
        let place = tempfile::tempdir().unwrap();
        let directory = place.path().join("vault");
        let vault = Vault::open(&directory);
        vault.set_up(&secret(MASTER)).unwrap();
        put_all(&vault);
        vault.put(&id(&name), &secret("made up")).unwrap();
        vault.lock();
        fs::remove_file(entries_of(&directory).join(id(&name).file_name())).unwrap();
        let head = head_text(&directory);

        let change = || vault.change_master_password(&secret(MASTER), &secret(NEW_MASTER), &[]);
        assert_eq!(change(), Err(SecretError::Inconsistent), "{name}");
        assert!(vault.take_new_key_note().is_none());
        assert_eq!(head_text(&directory), head, "{name}: nothing was written");

        // Open, it goes through, and says what it gave up.
        vault.unlock(&secret(MASTER)).unwrap();
        assert_eq!(change(), Ok(()), "{name}");
        let note = vault.take_new_key_note().expect("a new key was made");
        assert_eq!(note.given_up, [given_up(&id(&name)).unwrap()], "{name}");
        assert!(vault.take_new_key_note().is_none(), "told once");

        // A locked vault that is whole gets its new master password.
        vault.lock();
        let back = vault.change_master_password(&secret(NEW_MASTER), &secret(MASTER), &[]);
        assert_eq!(back, Ok(()), "{name}");
        assert!(vault.take_new_key_note().unwrap().given_up.is_empty());
    }
}

// L2. An older state of the vault, which the same master password opens, is
// put in its place while the key is made from the password. Fails if
// `change_master_locked` goes by that head although the vault is open under
// another one.
#[test]
fn an_older_state_under_an_open_vault_is_not_given_a_new_key() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Vault::open(&directory);
    vault.set_up(&secret(MASTER)).unwrap();
    let name = id(LIMITS_NAME);
    vault.put(&name, &secret("not restricted yet")).unwrap();
    let older_head = head_text(&directory);
    let older_entry = fs::read(entries_of(&directory).join(name.file_name())).unwrap();
    // The same master password, and a new key of the vault.
    vault
        .change_master_password(&secret(MASTER), &secret(MASTER), &[])
        .unwrap();
    vault.put(&name, &secret("restricted")).unwrap();
    let newer_head = head_text(&directory);

    let (there, file) = (directory.clone(), name.file_name());
    vault.fault.when_before_lock(move || {
        let entries = there.join(ENTRIES);
        private_directory(&entries).unwrap();
        fs::write(entries.join(&file), &older_entry).unwrap();
        fs::write(there.join(HEAD), &older_head).unwrap();
    });
    let changed = vault.change_master_password(&secret(MASTER), &secret(NEW_MASTER), &[]);
    assert_eq!(changed, Err(SecretError::Locked));
    assert!(!vault.is_open());

    // The newer state is untouched beside it.
    fs::write(directory.join(HEAD), &newer_head).unwrap();
    let next = Vault::open(&directory);
    next.unlock(&secret(MASTER)).unwrap();
    assert_eq!(next.get(&name).unwrap().unwrap().expose(), b"restricted");
}

// M2. Fails if a vault that holds nothing an older build does not know
// leaves format 3, or if one that holds a retired key stays there.
#[test]
fn a_new_key_raises_the_format_only_with_something_older_builds_do_not_know() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Vault::open(&directory);
    vault.set_up(&secret(MASTER)).unwrap();
    put_all(&vault);
    assert_eq!(format_of(&directory), FORMAT);
    vault
        .change_master_password(&secret(MASTER), &secret(NEW_MASTER), &[])
        .unwrap();
    assert_eq!(format_of(&directory), FORMAT, "nothing new in it");

    vault
        .put(&id(RECORD_KEY), &Secret::new(vec![7; 32]))
        .unwrap();
    assert_eq!(format_of(&directory), FORMAT);
    vault
        .change_master_password(&secret(NEW_MASTER), &secret(MASTER), &[])
        .unwrap();
    assert_eq!(format_of(&directory), FOURTH_FORMAT, "a retired key");
    assert_eq!(vault.layout(), Ok(Layout::Current));
    let next = Vault::open(&directory);
    next.unlock(&secret(MASTER)).unwrap();
    assert_eq!(next.retired_under(RECORD_KEY_RETIRED).unwrap().len(), 1);
    assert!(next.findings().unwrap().is_clean());
    // It never goes back, and works as before.
    next.change_master_password(&secret(MASTER), &secret(NEW_MASTER), &[])
        .unwrap();
    assert_eq!(format_of(&directory), FOURTH_FORMAT);
}

// M2, for a key that is added: the vault keeps its key and gets the number.
// Fails if the head stays in format 3, if a way or a secret does not open
// after the change, or if the number is not part of what the proof is bound
// to (a head turned back to 3 would open).
#[test]
fn a_hardware_key_that_is_added_raises_the_format_and_nobody_turns_it_back() {
    for pin in [PinBound::Required, PinBound::Unknown] {
        let place = tempfile::tempdir().unwrap();
        let directory = place.path().join("vault");
        let vault = Vault::open(&directory);
        vault.set_up(&secret(MASTER)).unwrap();
        put_all(&vault);
        // Another window has it open in format 3.
        let other = Vault::open(&directory);
        other.unlock(&secret(MASTER)).unwrap();

        let way = add_key(&vault, pin);
        assert_eq!(format_of(&directory), FOURTH_FORMAT, "{pin:?}");
        assert!(vault.is_open());
        assert!(vault.findings().unwrap().is_clean());
        assert!(other.findings().unwrap().is_clean(), "the same key");
        let next = Vault::open(&directory);
        next.unlock(&secret(MASTER)).unwrap();
        assert!(next.findings().unwrap().is_clean());
        next.lock();
        let answer = Secret::new(vec![5; KEY_LENGTH]);
        assert_eq!(next.unlock_with_key(&way.id, &answer), Ok(()));
        next.lock();

        let real = head_text(&directory);
        let turned = real.replacen("\"format\": 4", "\"format\": 3", 1);
        assert_ne!(turned, real);
        fs::write(directory.join(HEAD), turned).unwrap();
        assert_eq!(
            next.unlock_with_key(&way.id, &answer),
            Err(SecretError::Wrong)
        );
        assert_eq!(next.unlock(&secret(MASTER)), Err(SecretError::Wrong));
        fs::write(directory.join(HEAD), real).unwrap();
        assert_eq!(next.unlock(&secret(MASTER)), Ok(()));
    }
}

// M2. Fails if a vault of format 2 gets the word about a PIN or the record
// of the ways: an older build would read the one as damage and take the
// other for a secret of the user's.
#[test]
fn a_vault_of_format_2_gets_nothing_an_older_build_does_not_know() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Vault::open(&directory);
    vault.set_up_second_format(&secret(MASTER)).unwrap();
    let way = add_key(&vault, PinBound::Required);
    assert_eq!(way.pin, Some(PinBound::Unknown), "told as unknown");
    vault
        .change_master_password(&secret(MASTER), &secret(NEW_MASTER), &[])
        .unwrap();
    assert_eq!(format_of(&directory), SECOND_FORMAT);
    assert!(!head_text(&directory).contains("\"pin\""));
    assert!(vault.kept().unwrap().is_empty());
}

// Fails if the number in the name of a planted file is asked for the next
// retired key: the largest one would stop every new key of the vault.
#[test]
fn a_planted_name_with_the_largest_number_stops_no_new_key() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Vault::open(&directory);
    vault.set_up(&secret(MASTER)).unwrap();
    vault
        .put(&id(RECORD_KEY), &Secret::new(vec![7; 32]))
        .unwrap();
    let planted = id(&format!("{RECORD_KEY_RETIRED}{}", u64::MAX));
    fs::write(entries_of(&directory).join(planted.file_name()), "planted").unwrap();
    vault
        .change_master_password(&secret(MASTER), &secret(NEW_MASTER), &[])
        .unwrap();
    let retired = vault.retired_under(RECORD_KEY_RETIRED).unwrap();
    assert_eq!(retired.len(), 1);
    assert_eq!(retired[0].0, 1);
}
