//! Tests of a change of a secret in one turn (`change.rs`) under a head that
//! was swapped, and of the keepers of what the user restricted and of what
//! the logs ended with over the mark a new key of the vault leaves for a
//! secret that was gone (`own::GONE`).
//!
//! No secret in this file is anyone's: the words are made up for the tests.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::*;
use crate::limits::register::{Kept, Register, BARS_NAME, LIMITS_NAME};
use crate::limits::{Limits, Take};
use crate::log_ends::{ENDS_NAME, LOG_CUT};
use crate::seal::VaultSeals;

const MASTER: &str = "not-a-real-master-password";
const NEW_MASTER: &str = "not-another-real-master-password";
/// A head of format 1 with nothing in it that a key was needed for.
const FORGED: &str = r#"{"format":1,"key_from":"x","memory_kib":0,"passes":0,"lanes":0,"salt":"","check":{"nonce":"","sealed":""}}"#;

fn secret(text: &str) -> Secret {
    Secret::new(text.as_bytes().to_vec())
}

fn id(name: &str) -> SecretId {
    SecretId::new(name).expect("a usable name")
}

fn open_vault(directory: &Path) -> Arc<Vault> {
    let vault = Arc::new(Vault::open(directory));
    vault.set_up(&secret(MASTER)).unwrap();
    vault
}

/// The file of a secret in the directory of entries the head names now.
fn file_of(directory: &Path, name: &str) -> PathBuf {
    let head: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(directory.join(HEAD)).unwrap()).unwrap();
    let entries = head["entries"].as_str().unwrap_or(ENTRIES).to_owned();
    directory.join(entries).join(id(name).file_name())
}

// V-H1 for the way `main` got after the audit. Fails if `change_quietly` or
// `replace_lost_quietly` takes the key without a head it was proved against:
// the forged head has no index, so the register of what the user restricted
// would read as "never made" and be made anew.
#[test]
fn under_a_forged_head_nothing_is_read_or_made_in_one_turn() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = open_vault(&directory);
    let name = id(LIMITS_NAME);
    vault.put_quietly(&name, &secret("restricted")).unwrap();
    let file = file_of(&directory, LIMITS_NAME);
    let before = fs::read(&file).unwrap();
    let real_head = fs::read_to_string(directory.join(HEAD)).unwrap();

    type Way<'a> = (&'a str, Box<dyn Fn() -> Result<bool, SecretError> + 'a>);
    let ways: [Way<'_>; 2] = [
        (
            "change_quietly",
            Box::new(|| vault.change_quietly(&name, &mut |_| panic!("asked under a forged head"))),
        ),
        (
            "replace_lost_quietly",
            Box::new(|| vault.replace_lost_quietly(&name, &secret("nothing"), |_| false)),
        ),
    ];
    for (what, way) in &ways {
        fs::write(directory.join(HEAD), FORGED).unwrap();
        assert_eq!(way(), Err(SecretError::Locked), "{what}");
        assert!(!vault.is_open(), "{what}");
        assert_eq!(fs::read(&file).unwrap(), before, "{what} wrote");
        assert_eq!(
            fs::read_to_string(directory.join(HEAD)).unwrap(),
            FORGED,
            "{what} wrote the head"
        );
        fs::write(directory.join(HEAD), &real_head).unwrap();
        vault.unlock(&secret(MASTER)).unwrap();
        let kept = vault.get_quietly(&name).unwrap().unwrap();
        assert_eq!(kept.expose(), b"restricted", "after {what}");
    }
}

// The head is swapped after the read and before the write. Fails if the
// write reads the head again instead of using the one the key was proved
// against: it would go into the old form, beside the index, and the next
// opening would not find it.
#[test]
fn a_head_swapped_between_the_read_and_the_write_is_not_the_one_written_under() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = open_vault(&directory);
    let name = id(LIMITS_NAME);
    vault.put_quietly(&name, &secret("before")).unwrap();

    let changed = vault.change_quietly(&name, &mut |before| {
        assert_eq!(before.unwrap().expose(), b"before");
        fs::write(directory.join(HEAD), FORGED).unwrap();
        Some(secret("after"))
    });
    assert_eq!(changed, Ok(true));
    // The proved head stands again, with the write in its index.
    let kept = vault.get_quietly(&name).unwrap().unwrap();
    assert_eq!(kept.expose(), b"after");
    assert!(vault.findings().unwrap().is_clean());
    let next = Vault::open(&directory);
    next.unlock(&secret(MASTER)).unwrap();
    assert_eq!(next.get_quietly(&name).unwrap().unwrap().expose(), b"after");
}

// Fails if `replace_lost_quietly` writes over a secret that reads (another
// window made it a moment before), or stops at one that is gone.
#[test]
fn only_a_secret_that_is_lost_is_replaced() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = open_vault(&directory);
    let name = id(crate::record_seal::RECORD_KEY);
    let reads = |kept: &Secret| kept.expose() != GONE;
    let first = secret("the first key, made up");
    assert_eq!(vault.replace_lost_quietly(&name, &first, reads), Ok(true));
    let other = secret("another key, made up");
    assert_eq!(vault.replace_lost_quietly(&name, &other, reads), Ok(false));
    let kept = || vault.get_quietly(&name).unwrap().unwrap().expose().to_vec();
    assert_eq!(kept(), first.expose());

    fs::remove_file(file_of(&directory, crate::record_seal::RECORD_KEY)).unwrap();
    assert!(vault.get_quietly(&name).is_err());
    assert_eq!(vault.replace_lost_quietly(&name, &other, reads), Ok(true));
    assert_eq!(kept(), other.expose());
    vault
        .put_quietly(&name, &Secret::new(GONE.to_vec()))
        .unwrap();
    assert_eq!(vault.replace_lost_quietly(&name, &first, reads), Ok(true));
    assert_eq!(kept(), first.expose());
    assert!(vault.findings().unwrap().is_clean());
}

// What the user restricted, over a new key of the vault. Fails if the two
// secrets are not carried, or if one that was gone is left out: "none" reads
// as "nothing was restricted" where no mark says otherwise.
#[test]
fn what_was_restricted_is_carried_or_reads_as_unreadable_after_a_new_key() {
    for gone in [None, Some(LIMITS_NAME), Some(BARS_NAME)] {
        let place = tempfile::tempdir().unwrap();
        let directory = place.path().join("vault");
        let vault = open_vault(&directory);
        let register = || Register::new(Arc::new(VaultSeals::new(vault.clone())));
        let first = register();
        first.make(&Limits::default(), false).unwrap();
        first.take(&Take::HookAsks).unwrap();
        let before = first.read(false);
        assert!(matches!(before, Kept::Is(_)));
        if let Some(name) = gone {
            fs::remove_file(file_of(&directory, name)).unwrap();
            let given_up = vault.own_given_up().unwrap();
            assert_eq!(given_up, [GivenUp::Restrictions], "said before");
        }
        vault
            .change_master_password(&secret(MASTER), &secret(NEW_MASTER), &[])
            .unwrap();
        assert!(vault.findings().unwrap().is_clean());
        // A run that knows nothing of the register from before.
        let after = register().read(false);
        match gone {
            None => assert_eq!(after, before),
            Some(name) => {
                assert_eq!(after, Kept::Unreadable, "{name}");
                // The user's act writes over the mark.
                assert!(register().make_anew(&Limits::after_a_loss()));
                assert!(matches!(register().read(false), Kept::Is(_)));
            }
        }
    }
}

// What the logs ended with, over a new key of the vault. Fails if it is left
// out when it was gone: "none" reads as "never looked", and a log that was
// cut would go without a word.
#[test]
fn what_the_logs_ended_with_reads_as_cut_after_a_new_key_when_it_was_gone() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = open_vault(&directory);
    let seals = VaultSeals::new(vault.clone());
    let ends = secret(r#"{"v":1,"logs":{},"record":{}}"#);
    vault.put_quietly(&id(ENDS_NAME), &ends).unwrap();
    assert!(crate::log_ends::missing(&seals, &[], None).is_empty());
    vault
        .change_master_password(&secret(MASTER), &secret(NEW_MASTER), &[])
        .unwrap();
    assert!(
        crate::log_ends::missing(&seals, &[], None).is_empty(),
        "carried"
    );

    fs::remove_file(file_of(&directory, ENDS_NAME)).unwrap();
    assert_eq!(vault.own_given_up().unwrap(), [GivenUp::LogEnds]);
    vault
        .change_master_password(&secret(NEW_MASTER), &secret(MASTER), &[])
        .unwrap();
    assert!(vault.findings().unwrap().is_clean());
    assert_eq!(crate::log_ends::missing(&seals, &[], None), [LOG_CUT]);
}
