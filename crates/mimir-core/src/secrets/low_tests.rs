//! Tests of the low findings of the audit of the vault (25 December 2026):
//! V-L2 (a new key takes deletions while locked in, and tells of it), V-L3
//! (the first head is written whole), V-L5 (one way of a master password
//! at most) and V-L6 (random bytes from `getrandom(2)`).
//!
//! No secret in this file is anyone's: the words are made up for the tests.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use super::*;

const MASTER: &str = "not-a-real-master-password";
const NEW_MASTER: &str = "not-another-real-master-password";
const LOGIN: &str = "ssh/0123456789abcdef0123456789abcdef/login";
const JUMP: &str = "ssh/0123456789abcdef0123456789abcdef/jump";

fn secret(text: &str) -> Secret {
    Secret::new(text.as_bytes().to_vec())
}

fn id(name: &str) -> SecretId {
    SecretId::new(name).expect("a usable name")
}

fn names_in(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(directory)
        .unwrap()
        .map(|found| found.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

// V-L2. Fails if `Vault::rekey` does not settle the index before it reads
// what to carry (the call of `settled` at its start): the secret then went
// with the old directory, and nobody was told.
#[test]
fn a_new_key_takes_deletions_while_locked_in_and_tells_of_it() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Vault::open(&directory);
    let told = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&told);
    vault.when_deletions_are_taken_in(Box::new(move || {
        counted.fetch_add(1, Ordering::SeqCst);
    }));
    vault.set_up(&secret(MASTER)).unwrap();
    vault.put(&id(LOGIN), &secret("made-up-login")).unwrap();
    vault.put(&id(JUMP), &secret("made-up-jump")).unwrap();
    vault.lock();
    // Deleted while locked: a note beside the entries, which anybody who
    // can write the directory could have left as well.
    assert_eq!(vault.delete(&id(LOGIN)), Ok(true));
    assert_eq!(told.load(Ordering::SeqCst), 0);

    vault
        .change_master_password(&secret(MASTER), &secret(NEW_MASTER), &[])
        .unwrap();
    assert_eq!(told.load(Ordering::SeqCst), 1, "told once, by the new key");

    vault.unlock(&secret(NEW_MASTER)).unwrap();
    assert_eq!(
        vault.get(&id(LOGIN)).map(|found| found.is_some()),
        Ok(false)
    );
    assert_eq!(
        vault.get(&id(JUMP)).unwrap().unwrap().expose(),
        b"made-up-jump"
    );
    let found = vault.findings().unwrap();
    assert!(found.is_clean() && found.deleted_while_locked.is_empty());
    assert_eq!(told.load(Ordering::SeqCst), 1);
    // No note went along into the new directory of entries.
    let head = vault.current_head().unwrap().unwrap();
    let entries = names_in(&directory.join(head.entries_name()));
    assert!(
        entries.iter().all(|name| !name.ends_with(GONE_ENDING)),
        "{entries:?}"
    );
}

// V-L3. Fails if `write_new_whole` writes the file in its place (a crash
// then leaves a head that was begun), takes the place of a file that is
// there (a rename), or leaves what it wrote beside it.
#[test]
fn the_first_head_is_written_whole_beside_its_place_and_never_over_one() {
    let place = tempfile::tempdir().unwrap();
    let file = place.path().join(HEAD);
    write_new_whole(&file, "the first").unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "the first");
    assert_eq!(names_in(place.path()), vec![HEAD.to_owned()]);
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    // A second one is refused, and the first stays as it is.
    assert_eq!(
        write_new_whole(&file, "another"),
        Err(SecretError::AlreadySetUp)
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), "the first");
    assert_eq!(names_in(place.path()), vec![HEAD.to_owned()]);

    // A vault that is set up has its head and its entries, and nothing
    // that a write left beside them.
    let directory = place.path().join("vault");
    let vault = Vault::open(&directory);
    vault.set_up(&secret(MASTER)).unwrap();
    assert_eq!(
        names_in(&directory),
        vec![ENTRIES.to_owned(), HEAD.to_owned()]
    );
    assert_eq!(
        vault.set_up(&secret(MASTER)),
        Err(SecretError::AlreadySetUp)
    );
}

// V-L5. Fails if `Head::is_whole` takes any number of ways of a master
// password (`passwords <= 1`): each would cost an unlock one Argon2id at
// the work the file asks for.
#[test]
fn a_head_with_two_ways_of_a_master_password_is_no_head() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Vault::open(&directory);
    vault.set_up(&secret(MASTER)).unwrap();
    vault.lock();
    let real = fs::read_to_string(directory.join(HEAD)).unwrap();
    let mut head: serde_json::Value = serde_json::from_str(&real).unwrap();
    let ways = head["ways"].as_array_mut().unwrap();
    let mut second = ways[0].clone();
    second["id"] = serde_json::Value::from("0123456789abcdef");
    ways.push(second);
    fs::write(directory.join(HEAD), head.to_string()).unwrap();

    assert_eq!(vault.ways().map(|_| ()), Err(SecretError::Damaged));
    assert_eq!(vault.unlock(&secret(MASTER)), Err(SecretError::Damaged));
    assert_eq!(vault.master_wait().failed, 0, "no try was counted");
    // As Mimir wrote it, it opens.
    fs::write(directory.join(HEAD), &real).unwrap();
    assert_eq!(vault.unlock(&secret(MASTER)), Ok(()));
}

// V-L6. Fails if `fill_random` leaves bytes as they were (a short answer
// of the system taken for a full one).
#[test]
fn random_bytes_fill_all_of_what_is_asked_for() {
    fill_random(&mut []).unwrap();
    // More than the 256 bytes the system always gives in one answer.
    let mut many = [0u8; 1024];
    fill_random(&mut many).unwrap();
    for quarter in many.chunks(256) {
        assert!(quarter.iter().any(|byte| *byte != 0));
    }
    let first = random::<32>().unwrap();
    let second = random::<32>().unwrap();
    assert_ne!(first, second);
    let key = VaultKey::random().unwrap();
    let other = VaultKey::random().unwrap();
    assert_ne!(key.as_slice(), other.as_slice());
}
