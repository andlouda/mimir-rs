//! Tests of finding VH-M6 of the review of 25 December 2026: what the
//! change for V-H1 claims is pinned. The key of the open vault leaves its
//! memory in one place; and every way that needs the key locks the vault
//! under a head that was put in the place of the real one, whichever of
//! them comes first.
//!
//! No secret in this file is anyone's: the words are made up for the tests.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::*;
use crate::record::RecordVault;
use crate::seal::{SealState, Seals};

const MASTER: &str = "not-a-real-master-password";
const PASSPHRASE: &str = "not-a-real-passphrase-for-an-export";
const LOGIN: &str = "ssh/0123456789abcdef0123456789abcdef/login";
/// A head of format 1 with nothing in it that a key was needed for.
const FORGED: &str = r#"{"format":1,"key_from":"x","memory_kib":0,"passes":0,"lanes":0,"salt":"","check":{"nonce":"","sealed":""}}"#;

fn secret(text: &str) -> Secret {
    Secret::new(text.as_bytes().to_vec())
}

fn id(name: &str) -> SecretId {
    SecretId::new(name).expect("a usable name")
}

/// Every file below `directory` but the head, with what is in it.
fn all_but_the_head(directory: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(root: &Path, directory: &Path, found: &mut Vec<(String, Vec<u8>)>) {
        for entry in fs::read_dir(directory).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                walk(root, &path, found);
                continue;
            }
            let name = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            if name != HEAD && name != ATTEMPTS {
                found.push((name, fs::read(&path).unwrap()));
            }
        }
    }
    let mut found = Vec::new();
    walk(directory, directory, &mut found);
    found.sort();
    found
}

// The structure, read from the source. Fails if a second place hands the
// key of the open vault out (another `.key.share()` on what the mutex
// holds), or if something reads the mutex for more than "is there one".
#[test]
fn the_key_in_memory_is_handed_out_in_one_place() {
    let source = include_str!("../secrets.rs");
    // The one place, and the one of the tests.
    assert_eq!(source.matches("held.key.share()").count(), 1);
    assert_eq!(source.matches("open.key.share()").count(), 1);
    let one_place = source.find("held.key.share()").unwrap();
    let its_function = source[..one_place].rfind("\n    fn ").unwrap();
    assert!(source[its_function..].starts_with("\n    fn key_and_head("));
    let of_tests = source.find("open.key.share()").unwrap();
    let before = &source[of_tests.saturating_sub(200)..of_tests];
    assert!(before.contains("#[cfg(test)]"), "{before}");

    // Every look at the mutex of the key is one of these, and nothing else.
    let harmless = [
        ".is_some()",
        ".is_none()",
        ".take().is_some();",
        ";",
        ".as_ref().map(|open| open.key.share())",
    ];
    let mut looks = 0;
    for (at, _) in source.match_indices("self.key()") {
        let after = &source[at + "self.key()".len()..];
        assert!(
            harmless.iter().any(|ending| after.starts_with(ending)),
            "another use of the key in memory: {}",
            &after[..after.len().min(60)]
        );
        looks += 1;
    }
    assert!(looks >= 8, "the looks were found: {looks}");
    // What the mutex holds is bound to a name in three places: where a key
    // is kept, where it is handed out, and where a new one takes its place.
    assert_eq!(source.matches("let mut open = self.key();").count(), 3);
    // Second review of 25 December 2026, VH2-L7: the counts above look for
    // two names. A guard bound to another name, a second look at the mutex
    // itself, or a part of the vault with its own `impl Vault` passed
    // them. So: every `.key.share()` in the vault is one of four (the one
    // place, the one of the tests, and the two of the keys made from a
    // master password, which are no key of the vault), the mutex is locked
    // in one function, and no part of the vault looks at it at all.
    assert_eq!(source.matches(".key.share()").count(), 4);
    assert_eq!(source.matches("found.key.share()").count(), 2);
    assert_eq!(source.matches(".key.lock(").count(), 1);
    let locked = source.find(".key.lock(").unwrap();
    let its_function = source[..locked].rfind("\n    fn ").unwrap();
    assert!(source[its_function..].starts_with("\n    fn key("));
    for (name, part) in [
        ("apart.rs", include_str!("apart.rs")),
        ("set_master.rs", include_str!("set_master.rs")),
        ("keep_only.rs", include_str!("keep_only.rs")),
        ("way_pins.rs", include_str!("way_pins.rs")),
        ("open_key.rs", include_str!("open_key.rs")),
        ("own.rs", include_str!("own.rs")),
        ("key_material.rs", include_str!("key_material.rs")),
        ("change.rs", include_str!("change.rs")),
    ] {
        assert!(!part.contains(".key.share()"), "{name}");
        assert!(!part.contains(".key.lock("), "{name}");
        assert!(!part.contains("self.key()"), "{name}");
        assert!(!part.contains("key_in_memory"), "{name}");
    }
    // Nothing outside the vault and its parts names what the mutex holds.
    for (name, other) in [
        ("seal.rs", include_str!("../seal.rs")),
        ("record.rs", include_str!("../record.rs")),
        ("core.rs", include_str!("../core.rs")),
        ("askpass.rs", include_str!("../askpass.rs")),
    ] {
        assert!(!other.contains("OpenKey"), "{name}");
        assert!(!other.contains("key_in_memory"), "{name}");
    }
}

/// A vault of format 3 that is open, with a secret, the seals made and a
/// way of a hardware key; and what an export of it holds.
fn open_vault(directory: &Path, export: &Path) -> (Arc<Vault>, Exported) {
    let vault = Arc::new(Vault::open(directory));
    vault.set_up(&secret(MASTER)).unwrap();
    vault.put(&id(LOGIN), &secret("made-up-login")).unwrap();
    let open = SealState::Open {
        rollback_checked: true,
    };
    assert_eq!(Seals::of_vault(vault.clone()).state(), open);
    let answer = Secret::new(vec![5; KEY_LENGTH]);
    vault
        .add_hardware_key("Key", &[0xC0, 5], [5; KEY_LENGTH], &answer)
        .unwrap();
    assert_eq!(vault.export_to(export, &secret(PASSPHRASE)), Ok(1));
    let exported = read_export(export, &secret(PASSPHRASE)).unwrap();
    (vault, exported)
}

// Fails if one of these ways reaches the key, or anything of the vault,
// under a head that does not prove the key: each has to go through
// `Vault::key_and_head`, and each is the first to come here.
#[test]
fn every_way_that_needs_the_key_locks_the_vault_under_a_swapped_head() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let export = place.path().join("made-up.export");
    let (vault, exported) = open_vault(&directory, &export);
    let real_head = fs::read_to_string(directory.join(HEAD)).unwrap();
    let master = secret(MASTER);
    let proofs = Proofs {
        master: Some(&master),
        keys: &[],
    };
    let answer = Secret::new(vec![6; KEY_LENGTH]);
    let second_export = place.path().join("second.export");

    type Way<'a> = (&'a str, Box<dyn Fn(&Arc<Vault>) -> bool + 'a>);
    let ways: Vec<Way<'_>> = vec![
        ("get", Box::new(|vault| vault.get(&id(LOGIN)).is_err())),
        (
            "put",
            Box::new(|vault| vault.put(&id(LOGIN), &secret("another")).is_err()),
        ),
        (
            "change_quietly",
            Box::new(|vault| {
                vault
                    .change_quietly(&id(LOGIN), &mut |_| Some(secret("another")))
                    .is_err()
            }),
        ),
        (
            "delete",
            Box::new(|vault| vault.delete(&id(LOGIN)).is_err()),
        ),
        ("findings", Box::new(|vault| vault.findings().is_err())),
        (
            "purpose_key",
            Box::new(|vault| vault.purpose_key("approval rules").is_err()),
        ),
        (
            "room_for_key",
            Box::new(|vault| vault.room_for_key("Another key").is_err()),
        ),
        (
            "add_hardware_key",
            Box::new(|vault| {
                vault
                    .add_hardware_key("Another key", &[0xC0, 6], [6; KEY_LENGTH], &answer)
                    .is_err()
            }),
        ),
        // A proof does not hand the key out, but it counts only against the
        // head the key proves (finding H2 of the review of `ea61f7d0`).
        (
            "proves_master",
            Box::new(|vault| vault.proves_master(&master).is_err()),
        ),
        (
            "proves_key",
            Box::new(|vault| vault.proves_key("0123456789abcdef", &answer).is_err()),
        ),
        (
            "remove_way",
            Box::new(|vault| vault.remove_way("0123456789abcdef", &proofs).is_err()),
        ),
        (
            "keep_only_ways",
            Box::new(|vault| {
                let drop = ["0123456789abcdef".to_owned()];
                vault
                    .keep_only_ways(&drop, By::Master(&master), None, &[])
                    .is_err()
            }),
        ),
        (
            "take_over",
            Box::new(|vault| vault.take_over(&proofs).is_err()),
        ),
        (
            "export_to",
            Box::new(|vault| {
                vault
                    .export_to(&second_export, &secret(PASSPHRASE))
                    .is_err()
                    && !second_export.exists()
            }),
        ),
        (
            "plan_import",
            Box::new(|vault| vault.plan_import(&exported).is_err()),
        ),
        (
            "import",
            Box::new(|vault| vault.import(&exported, &[]).is_err()),
        ),
        ("kept_pins", Box::new(|vault| vault.kept_pins().is_err())),
        ("keys_apart", Box::new(|vault| vault.keys_apart().is_err())),
        (
            "tell_apart",
            Box::new(|vault| {
                let nobody = |_: &KeyQuestion| -> Result<Mine, ()> { panic!("no key is asked") };
                vault.tell_apart(nobody).is_err()
            }),
        ),
        (
            "given_up_unsaid",
            Box::new(|vault| vault.given_up_unsaid().is_err()),
        ),
        (
            "retired_under",
            Box::new(|vault| vault.retired_under(RECORD_KEY_RETIRED).is_err()),
        ),
        (
            "the seals, first",
            Box::new(|vault| {
                !matches!(
                    Seals::of_vault(vault.clone()).state(),
                    SealState::Open { .. }
                )
            }),
        ),
        (
            "the record, first",
            Box::new(|vault| RecordVault::record_key(&**vault).is_err()),
        ),
    ];
    for (what, way) in &ways {
        let before = all_but_the_head(&directory);
        fs::write(directory.join(HEAD), FORGED).unwrap();
        assert!(way(&vault), "{what} went through");
        assert!(!vault.is_open(), "{what} left the vault open");
        assert_eq!(
            all_but_the_head(&directory),
            before,
            "{what} wrote, made or removed something"
        );
        fs::write(directory.join(HEAD), &real_head).unwrap();
        vault.unlock(&secret(MASTER)).unwrap();
        assert_eq!(
            vault.get(&id(LOGIN)).unwrap().unwrap().expose(),
            b"made-up-login",
            "after {what}"
        );
    }
}

// A turn that waits for another Mimir at the lock on the directory reads
// the head only once it has the lock: a head swapped while it waited is
// the one it finds. Fails if the head were read, or the key handed out,
// before the lock is taken.
#[test]
fn a_turn_that_waited_for_the_lock_finds_the_head_swapped_meanwhile() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Arc::new(Vault::open(&directory));
    vault.set_up(&secret(MASTER)).unwrap();
    vault.put(&id(LOGIN), &secret("made-up-login")).unwrap();

    // Another Mimir holds the lock on the directory.
    let held = VaultLock::take(&directory).unwrap().expect("a directory");
    let waiting = {
        let vault = vault.clone();
        std::thread::spawn(move || vault.get(&id(LOGIN)).map(|_| ()))
    };
    // Until the turn is in `flock`: no moment is guessed, the waiters are
    // asked.
    let patience = Instant::now() + Duration::from_secs(60);
    while waiting_in_flock_on(&directory).0 == 0 {
        assert!(Instant::now() < patience, "the turn never waited");
        std::thread::yield_now();
    }
    fs::write(directory.join(HEAD), FORGED).unwrap();
    drop(held);
    assert_eq!(waiting.join().unwrap(), Err(SecretError::Locked));
    assert!(!vault.is_open());
}

// The limit that stays (`docs/SPEC.md`, "Löschen ohne Schlüssel"; review of
// 25 December 2026, VH-M3 and VH-L1): an older head of the same key is the
// same format, directory and proof, and is not told from the newest. What
// holds then is pinned here: the vault stays open, what the older index
// does not know is refused as foreign, and nothing is made.
#[test]
fn an_older_head_of_the_same_key_passes_and_what_it_does_not_know_is_refused() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Vault::open(&directory);
    vault.set_up(&secret(MASTER)).unwrap();
    vault.put(&id(LOGIN), &secret("made-up-login")).unwrap();
    let older = fs::read_to_string(directory.join(HEAD)).unwrap();
    let later = id("ssh/0123456789abcdef0123456789abcdef/jump");
    vault.put(&later, &secret("made-up-jump")).unwrap();

    fs::write(directory.join(HEAD), &older).unwrap();
    assert_eq!(
        vault.get(&id(LOGIN)).unwrap().unwrap().expose(),
        b"made-up-login"
    );
    assert!(vault.is_open(), "it proves the key, as the newest does");
    assert_eq!(vault.get(&later).map(|_| ()), Err(SecretError::Damaged));
    assert_eq!(vault.findings().unwrap().foreign, vec![later]);
}
