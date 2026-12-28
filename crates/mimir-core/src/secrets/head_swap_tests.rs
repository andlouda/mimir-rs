//! Tests of finding V-H1 of the audit of the vault (25 December 2026): the
//! head is swapped under an open vault, in every format, and the vault
//! locks instead of believing it. Everything happens in directories of its
//! own that are removed after.
//!
//! No secret in this file is anyone's: the words are made up for the tests.
//!
//! Every test here fails if `open_key::proved_by` takes a head without
//! opening its proof under the key in memory (as the two `_ => key` arms of
//! `get_with` and `put_as` did for a head of the first format), or if
//! `Vault::key_and_head` hands out the key where `proved_by` says no.

use std::path::Path;
use std::sync::Arc;

use super::*;
use crate::record::RecordVault;
use crate::seal::{SealState, Seals};

const MASTER: &str = "not-a-real-master-password";
const LOGIN: &str = "ssh/0123456789abcdef0123456789abcdef/login";

/// The head of the scenario of the audit: format 1, and nothing in it that
/// a key was needed for.
const FORGED: &str = r#"{"format":1,"key_from":"x","memory_kib":0,"passes":0,"lanes":0,"salt":"","check":{"nonce":"","sealed":""}}"#;

fn secret(text: &str) -> Secret {
    Secret::new(text.as_bytes().to_vec())
}

fn id(name: &str) -> SecretId {
    SecretId::new(name).expect("a usable name")
}

fn some_key() -> VaultKey {
    VaultKey::random().unwrap()
}

/// A way of a hardware key as a head holds it, wrapping `key`. No key of
/// the tests ever answers for it: a head only has to have a way.
fn some_way(key: &VaultKey, format: u32) -> WayOnDisk {
    let id = "0123456789abcdef".to_owned();
    WayOnDisk::HardwareKey {
        wrapped: seal(
            &some_key(),
            key.as_slice(),
            way_bound_to(&id, WayKind::HardwareKey, format).as_bytes(),
        )
        .unwrap(),
        id,
        name: "Key".to_owned(),
        relying_party: RELYING_PARTY.to_owned(),
        credential: "c001".to_owned(),
        salt: hex(&[7; KEY_LENGTH]),
        pin: None,
    }
}

/// The text of a head of the first format whose proof opens under `key`.
fn first_head(key: &VaultKey) -> String {
    let check = seal(key, CHECK, FIRST_CHECK_BOUND_TO).unwrap();
    serde_json::json!({
        "format": FIRST_FORMAT,
        "key_from": "argon2id",
        "memory_kib": MEMORY_KIB,
        "passes": PASSES,
        "lanes": LANES,
        "salt": hex(&[3; SALT_LENGTH]),
        "check": { "nonce": check.nonce, "sealed": check.sealed },
    })
    .to_string()
}

/// A head of format 2 whose proof opens under `key`.
fn second_head_of(key: &VaultKey) -> Head {
    Head {
        format: SECOND_FORMAT,
        entries: None,
        check: seal(key, CHECK, CHECK_BOUND_TO).unwrap(),
        ways: vec![some_way(key, SECOND_FORMAT)],
        index: None,
    }
}

/// A head of format 3 whose proof opens under `key`, over `entries`.
fn third_head_of(key: &VaultKey, entries: &str) -> Head {
    new_head(
        key,
        FORMAT,
        entries,
        vec![some_way(key, FORMAT)],
        &Index::default(),
    )
    .unwrap()
}

fn parsed_first(text: &str) -> HeadOnDisk {
    HeadOnDisk::First(serde_json::from_str(text).unwrap())
}

/// Every file below `directory` but the head, with what is in it: to show
/// that nothing was written and nothing was made.
fn all_but_the_head(directory: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(root: &Path, directory: &Path, found: &mut Vec<(String, Vec<u8>)>) {
        for entry in std::fs::read_dir(directory).unwrap() {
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
                found.push((name, std::fs::read(&path).unwrap()));
            }
        }
    }
    let mut found = Vec::new();
    walk(directory, directory, &mut found);
    found.sort();
    found
}

fn write_head_text(directory: &Path, text: &str) {
    std::fs::write(directory.join(HEAD), text).unwrap();
}

// The rule by itself.

#[test]
fn a_head_holds_only_if_it_proves_the_key_and_its_format_is_not_older() {
    let key = some_key();
    let other = some_key();
    // The heads of one key in the three formats, and those of another.
    let of_key = [
        parsed_first(&first_head(&key)),
        HeadOnDisk::Now(second_head_of(&key)),
        HeadOnDisk::Now(third_head_of(&key, ENTRIES)),
    ];
    let of_other = [
        parsed_first(&first_head(&other)),
        HeadOnDisk::Now(second_head_of(&other)),
        HeadOnDisk::Now(third_head_of(&other, ENTRIES)),
    ];
    let opened_from = |head: &HeadOnDisk| match head {
        HeadOnDisk::First(first) => OpenedFrom::of_first(first),
        HeadOnDisk::Now(head) => OpenedFrom::of(head),
    };
    for (opened, from_head) in of_key.iter().enumerate() {
        let from = opened_from(from_head);
        for (on_disk, head) in of_key.iter().enumerate() {
            let held = proved_by(&key, &from, head);
            assert_eq!(
                held.is_some(),
                on_disk >= opened,
                "opened in format {}, format {} on disk",
                opened + 1,
                on_disk + 1
            );
            // What holds is remembered as what the key opens now.
            if let Some(now) = held {
                assert_eq!(now, opened_from(head));
            }
        }
        for (on_disk, head) in of_other.iter().enumerate() {
            assert!(
                proved_by(&key, &from, head).is_none(),
                "opened in format {}, another key's format {} on disk",
                opened + 1,
                on_disk + 1
            );
        }
        // A head of the first format that nothing proves.
        assert!(proved_by(&key, &from, &parsed_first(FORGED)).is_none());
    }
    // In the same format it is the same head: not another proof of the same
    // key, and not another directory of entries.
    let from = opened_from(&of_key[2]);
    let again = HeadOnDisk::Now(third_head_of(&key, ENTRIES));
    assert!(proved_by(&key, &from, &again).is_none());
    // The name a new key gives its directory of entries: no secret.
    let directory_of_another_key = format!("{ENTRIES_PREFIX}{}", hex(&[0xA5; 8]));
    let elsewhere = HeadOnDisk::Now(third_head_of(&key, &directory_of_another_key));
    assert!(proved_by(&key, &from, &elsewhere).is_none());
    let from = opened_from(&of_key[1]);
    let again = HeadOnDisk::Now(second_head_of(&key));
    assert!(proved_by(&key, &from, &again).is_none());
    // The first head as it was opened, but for what is proved in it. Fails if
    // the head of a first format is known by the public part of its proof.
    let mut forged: FirstHead = serde_json::from_str(&first_head(&key)).unwrap();
    let from = OpenedFrom::of_first(&forged);
    forged.check.sealed = seal(&other, CHECK, FIRST_CHECK_BOUND_TO).unwrap().sealed;
    assert!(proved_by(&key, &from, &HeadOnDisk::First(forged)).is_none());
}

// The scenario of the audit, on the real vault with its seals.

#[test]
fn a_head_of_the_first_format_under_an_open_vault_locks_it_and_nothing_is_made() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Arc::new(Vault::open(&directory));
    vault.set_up(&secret(MASTER)).unwrap();
    let open = SealState::Open {
        rollback_checked: true,
    };
    assert_eq!(Seals::of_vault(vault.clone()).state(), open);
    let seal_key = id(crate::seal::KEY_NAME);
    let record = id(crate::record_seal::RECORD_KEY);
    vault
        .put_quietly(&record, &secret("made-up-record-key"))
        .unwrap();
    vault.put(&id(LOGIN), &secret("made-up-login")).unwrap();
    let real_head = std::fs::read_to_string(directory.join(HEAD)).unwrap();

    for forged in [FORGED.to_owned(), first_head(&some_key())] {
        let before = all_but_the_head(&directory);
        // The head alone is replaced.
        write_head_text(&directory, &forged);
        assert_eq!(
            vault.get_quietly(&seal_key).map(|_| ()),
            Err(SecretError::Locked)
        );
        assert!(!vault.is_open(), "the vault locked itself");
        // The seals and the record ask again, as the core does after an
        // opening: neither reads, and neither makes anything.
        assert!(!matches!(
            Seals::of_vault(vault.clone()).state(),
            SealState::Open { .. }
        ));
        assert!(RecordVault::record_key(&*vault).is_err());
        assert_eq!(
            vault.put_quietly(&record, &secret("another-made-up-key")),
            Err(SecretError::Locked)
        );
        assert_eq!(
            vault.put(&id(LOGIN), &secret("another-made-up-login")),
            Err(SecretError::Locked)
        );
        assert_eq!(
            all_but_the_head(&directory),
            before,
            "nothing was written, nothing was made"
        );

        // The real head again: it opens, and everything is as it was.
        write_head_text(&directory, &real_head);
        vault.unlock(&secret(MASTER)).unwrap();
        assert!(vault.get_quietly(&seal_key).unwrap().is_some());
        assert_eq!(Seals::of_vault(vault.clone()).state(), open);
        assert_eq!(
            vault.get(&record).unwrap().unwrap().expose(),
            b"made-up-record-key"
        );
        assert!(vault.findings().unwrap().is_clean());
    }

    // The same with the entries moved aside and an empty directory in their
    // place, as the scenario does for a vault that never got a new key:
    // nothing is made in the empty directory.
    let aside = directory.join("aside");
    std::fs::rename(directory.join(ENTRIES), &aside).unwrap();
    private_directory(&directory.join(ENTRIES)).unwrap();
    write_head_text(&directory, FORGED);
    assert_eq!(
        vault.get_quietly(&seal_key).map(|_| ()),
        Err(SecretError::Locked)
    );
    assert!(!matches!(
        Seals::of_vault(vault.clone()).state(),
        SealState::Open { .. }
    ));
    assert!(RecordVault::record_key(&*vault).is_err());
    assert_eq!(
        std::fs::read_dir(directory.join(ENTRIES)).unwrap().count(),
        0,
        "no key and no index were made anew"
    );
}

// The other formats.

#[test]
fn under_an_open_vault_of_format_2_an_older_or_a_foreign_head_locks_it() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Vault::open(&directory);
    vault.set_up_second_format(&secret(MASTER)).unwrap();
    vault.put(&id(LOGIN), &secret("made-up-login")).unwrap();
    let real_head = std::fs::read_to_string(directory.join(HEAD)).unwrap();
    let key = vault.key_in_memory().unwrap();
    let other = some_key();

    let swapped_in = [
        ("format 1, nothing proved", FORGED.to_owned()),
        // The head the vault had before it was moved over proves the same
        // key: the format never goes back under an open key.
        ("format 1, the same key", first_head(&key)),
        ("format 1, another key", first_head(&other)),
        (
            "format 2, another key",
            as_text(&second_head_of(&other)).unwrap(),
        ),
        (
            "format 3, another key",
            as_text(&third_head_of(&other, ENTRIES)).unwrap(),
        ),
    ];
    for (what, head) in swapped_in {
        let before = all_but_the_head(&directory);
        write_head_text(&directory, &head);
        assert_eq!(
            vault.get(&id(LOGIN)).map(|_| ()),
            Err(SecretError::Locked),
            "{what}"
        );
        assert!(!vault.is_open(), "{what}");
        assert_eq!(
            vault.put(&id(LOGIN), &secret("another-made-up-login")),
            Err(SecretError::Locked),
            "{what}"
        );
        assert_eq!(all_but_the_head(&directory), before, "{what}");
        write_head_text(&directory, &real_head);
        vault.unlock(&secret(MASTER)).unwrap();
        assert_eq!(
            vault.get(&id(LOGIN)).unwrap().unwrap().expose(),
            b"made-up-login",
            "{what}"
        );
    }
}

#[test]
fn a_vault_opened_in_the_first_format_keeps_to_heads_that_prove_its_key_and_never_goes_back() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    private_directory(&directory).unwrap();
    private_directory(&directory.join(ENTRIES)).unwrap();
    // A vault of the first format that was opened and could not be moved
    // over: its key in memory, its first head on disk.
    let key = some_key();
    let first = first_head(&key);
    write_head_text(&directory, &first);
    let vault = Vault::open(&directory);
    let opened_in_the_first_format = |vault: &Vault| {
        let HeadOnDisk::First(parsed) = parsed_first(&first) else {
            unreachable!("a head of the first format");
        };
        vault
            .keep_key(key.share(), OpenedFrom::of_first(&parsed))
            .unwrap();
    };
    opened_in_the_first_format(&vault);
    vault.put(&id(LOGIN), &secret("made-up-login")).unwrap();
    assert_eq!(
        vault.get(&id(LOGIN)).unwrap().unwrap().expose(),
        b"made-up-login"
    );

    // Another head of the first format, with nothing proved or with another
    // key's proof: locked.
    for forged in [FORGED.to_owned(), first_head(&some_key())] {
        write_head_text(&directory, &forged);
        assert_eq!(vault.get(&id(LOGIN)).map(|_| ()), Err(SecretError::Locked));
        assert!(!vault.is_open());
        write_head_text(&directory, &first);
        opened_in_the_first_format(&vault);
    }

    // Another Mimir moves the vault over to format 2 under the same key:
    // that is a newer format that proves the key, and the vault stays open.
    write_head_text(&directory, &as_text(&second_head_of(&key)).unwrap());
    assert_eq!(
        vault.get(&id(LOGIN)).unwrap().unwrap().expose(),
        b"made-up-login"
    );
    assert!(vault.is_open());
    // From then on the first head is an older format, though it proves the
    // key: it locks the vault.
    write_head_text(&directory, &first);
    assert_eq!(vault.get(&id(LOGIN)).map(|_| ()), Err(SecretError::Locked));
    assert!(!vault.is_open());
}

// Review of 25 December 2026, VH-L2. Fails if `Vault::key_and_head` answers
// "damaged" for a head that does not read and leaves the key in memory.
#[test]
fn a_head_that_does_not_read_under_an_open_vault_locks_it() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Vault::open(&directory);
    vault.set_up(&secret(MASTER)).unwrap();
    vault.put(&id(LOGIN), &secret("made-up-login")).unwrap();
    let real_head = std::fs::read_to_string(directory.join(HEAD)).unwrap();
    let not_heads = [
        "not a head at all".to_owned(),
        // A format this program does not know.
        real_head.replacen("\"format\": 3", "\"format\": 5", 1),
        // Cut in the middle.
        real_head[..real_head.len() / 2].to_owned(),
    ];
    for not_a_head in not_heads {
        let before = all_but_the_head(&directory);
        write_head_text(&directory, &not_a_head);
        assert_eq!(vault.get(&id(LOGIN)).map(|_| ()), Err(SecretError::Damaged));
        assert!(!vault.is_open(), "the key left the memory");
        assert_eq!(all_but_the_head(&directory), before);
        write_head_text(&directory, &real_head);
        vault.unlock(&secret(MASTER)).unwrap();
        assert_eq!(
            vault.get(&id(LOGIN)).unwrap().unwrap().expose(),
            b"made-up-login"
        );
    }
}

// Review of 25 December 2026, VH-L3. Fails if `Vault::delete` goes on as a
// deletion of a locked vault after the vault locked itself in that call:
// it then removed the file the foreign head pointed at, and answered `Ok`.
#[test]
fn a_deletion_under_a_replaced_head_deletes_nothing() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Vault::open(&directory);
    vault.set_up(&secret(MASTER)).unwrap();
    vault.put(&id(LOGIN), &secret("made-up-login")).unwrap();
    let real_head = std::fs::read_to_string(directory.join(HEAD)).unwrap();
    let before = all_but_the_head(&directory);
    for forged in [FORGED.to_owned(), first_head(&some_key())] {
        write_head_text(&directory, &forged);
        assert_eq!(vault.delete(&id(LOGIN)), Err(SecretError::Locked));
        assert!(!vault.is_open());
        assert_eq!(all_but_the_head(&directory), before, "nothing was removed");
        write_head_text(&directory, &real_head);
        vault.unlock(&secret(MASTER)).unwrap();
    }
    // A vault that is locked deletes as it always did: without a key.
    vault.lock();
    assert_eq!(vault.delete(&id(LOGIN)), Ok(true));
}

#[test]
fn a_head_taken_away_under_an_open_vault_locks_it() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Vault::open(&directory);
    vault.set_up(&secret(MASTER)).unwrap();
    vault.put(&id(LOGIN), &secret("made-up-login")).unwrap();
    let before = all_but_the_head(&directory);
    std::fs::remove_file(directory.join(HEAD)).unwrap();
    assert_eq!(
        vault.get(&id(LOGIN)).map(|_| ()),
        Err(SecretError::NotSetUp)
    );
    assert!(!vault.is_open(), "the key left the memory");
    assert_eq!(
        vault.put(&id(LOGIN), &secret("another-made-up-login")),
        Err(SecretError::NotSetUp)
    );
    assert_eq!(all_but_the_head(&directory), before);
}

// Finding H2 of the review of `ea61f7d0`. Fails if `proves_master` or
// `proves_key` takes the head on disk as it is under an open vault
// (`Vault::head_to_prove`): a foreign head with its own way in was a proof,
// and with the real head put back the vault was still open.
#[test]
fn a_proof_under_an_open_vault_counts_only_against_the_head_of_its_key() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Vault::open(&directory);
    vault.set_up(&secret(MASTER)).unwrap();
    vault.put(&id(LOGIN), &secret("made-up-login")).unwrap();
    let real_head = std::fs::read_to_string(directory.join(HEAD)).unwrap();

    // A vault of somebody else, with ways of their own.
    let theirs = place.path().join("theirs");
    let other = Vault::open(&theirs);
    let password = secret("not-the-password-of-this-vault");
    let answer = Secret::new(vec![9; KEY_LENGTH]);
    other.set_up(&password).unwrap();
    let way = other
        .add_hardware_key("Theirs", &[0xC0, 9], [9; KEY_LENGTH], &answer)
        .unwrap();
    let their_head = std::fs::read_to_string(theirs.join(HEAD)).unwrap();

    type Proof<'a> = (&'a str, Box<dyn Fn() -> Result<(), SecretError> + 'a>);
    let proofs: Vec<Proof<'_>> = vec![
        ("master", Box::new(|| vault.proves_master(&password))),
        ("key", Box::new(|| vault.proves_key(&way.id, &answer))),
    ];
    for (what, proof) in &proofs {
        write_head_text(&directory, &their_head);
        assert_eq!(proof(), Err(SecretError::Locked), "{what}");
        write_head_text(&directory, &real_head);
        assert!(!vault.is_open(), "{what}");
        assert_eq!(
            vault.room_for_key("Theirs"),
            Err(SecretError::Locked),
            "{what}"
        );
        // Their ways are none into this vault, and the own one still is.
        assert!(proof().is_err(), "{what}");
        vault.unlock(&secret(MASTER)).unwrap();
        assert!(proof().is_err(), "{what}");
        assert!(vault.is_open(), "{what}: a wrong proof locks nothing");
        assert_eq!(vault.proves_master(&secret(MASTER)), Ok(()), "{what}");
    }
}

#[test]
fn a_new_key_made_by_this_run_leaves_the_vault_open_under_its_new_head() {
    // The other side of the rule: what the key in memory opened is renewed
    // with the key. Fails if `Vault::rewrite` hands back the new key
    // without the head it wrote (the vault would lock at its next use).
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Vault::open(&directory);
    vault.set_up(&secret(MASTER)).unwrap();
    vault.put(&id(LOGIN), &secret("made-up-login")).unwrap();
    vault
        .change_master_password(
            &secret(MASTER),
            &secret("not-another-real-master-password"),
            &[],
        )
        .unwrap();
    assert_eq!(
        vault.get(&id(LOGIN)).unwrap().unwrap().expose(),
        b"made-up-login"
    );
    assert!(vault.is_open());
    assert!(vault.findings().unwrap().is_clean());

    // And the takeover of a vault of format 2.
    let directory = place.path().join("second");
    let vault = Vault::open(&directory);
    vault.set_up_second_format(&secret(MASTER)).unwrap();
    vault.put(&id(LOGIN), &secret("made-up-login")).unwrap();
    let master = secret(MASTER);
    vault
        .take_over(&Proofs {
            master: Some(&master),
            keys: &[],
        })
        .unwrap();
    assert_eq!(vault.layout(), Ok(Layout::Current));
    assert_eq!(
        vault.get(&id(LOGIN)).unwrap().unwrap().expose(),
        b"made-up-login"
    );
    assert!(vault.is_open());
}
