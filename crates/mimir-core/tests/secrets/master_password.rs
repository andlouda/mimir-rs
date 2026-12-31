//! Another master password, and what proves one.

use super::*;

const NOT_THE_MASTER: &str = "not-the-master-password";

/// Every file of the vault in `directory` but the count of wrong master
/// passwords (`attempts.json`), which a wrong one changes by design
/// (`docs/SPEC.md`, "Selbstsperre des Tresors").
fn snapshot_of_the_vault(directory: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    snapshot(directory)
        .into_iter()
        .filter(|(file, _)| file != &directory.join(mimir_core::secrets::ATTEMPTS))
        .collect()
}

/// How many wrong master passwords in a row the file beside the head
/// counts; 0 where there is no such file.
fn wrong_in_a_row(directory: &Path) -> u64 {
    match std::fs::read_to_string(directory.join(mimir_core::secrets::ATTEMPTS)) {
        Ok(text) => {
            let count: serde_json::Value = serde_json::from_str(&text).expect("a count");
            count["failed"].as_u64().expect("a number")
        }
        Err(_) => 0,
    }
}

/// The head of the vault in `directory`, as it is written.
fn head_of(directory: &Path) -> serde_json::Value {
    let text = std::fs::read_to_string(directory.join("vault.json")).unwrap();
    serde_json::from_str(&text).expect("a head")
}

#[test]
fn another_master_password_opens_the_vault_and_the_old_one_does_not_any_more() {
    let directory = tempfile::tempdir().unwrap();
    let vault = set_up(directory.path());
    let name = password_of(PROFILE);
    vault.put(&name, &secret(PASSWORD)).unwrap();
    let key = add_key(&vault, 7);
    let ways = vault.ways().unwrap();
    let entries = snapshot(&directory.path().join("secrets"));
    let before = head_of(directory.path());

    // A locked vault takes another master password, and stays locked.
    // Without the hardware key's answer for the new key nothing is done.
    vault.lock();
    assert_eq!(
        vault.change_master_password(&secret(MASTER), &secret(NEW_MASTER), &[]),
        Err(SecretError::KeysNeeded)
    );
    assert_eq!(head_of(directory.path()), before);
    let answers = answers_for_new_key(&vault, None, &[7]);
    assert_eq!(
        vault.change_master_password(&secret(MASTER), &secret(NEW_MASTER), &answers),
        Ok(())
    );
    assert_eq!(vault.state(), VaultState::Locked);

    // (Format 3, since 22 December 2026: before, the key of the vault and
    // every secret stayed as they were.) The vault has a new key: another
    // proof, every secret sealed anew in a new place, and both ways
    // wrapped anew, the hardware key under its answer to a new salt. Each
    // is still the same way, under the id it had.
    let after = head_of(directory.path());
    assert_ne!(after["check"], before["check"]);
    assert_ne!(after["entries"], before["entries"]);
    for at in 0..2 {
        assert_eq!(after["ways"][at]["id"], before["ways"][at]["id"]);
        assert_ne!(after["ways"][at]["salt"], before["ways"][at]["salt"]);
        assert_ne!(
            after["ways"][at]["wrapped"]["sealed"],
            before["ways"][at]["wrapped"]["sealed"]
        );
    }
    assert_eq!(vault.ways().unwrap(), ways);
    assert!(!directory.path().join("secrets").exists());
    let new_entries = directory
        .path()
        .join(after["entries"].as_str().expect("a directory of entries"));
    assert_ne!(snapshot(&new_entries).len(), 0);
    assert_ne!(snapshot(&new_entries)[0].1, entries[0].1);
    // Neither master password stands in a file, and nothing was left
    // beside the head.
    // (The third is what the vault keeps of its ways, since a hardware key
    // is one: 25 December 2026, finding VH-M2.)
    let all = files(directory.path());
    assert_eq!(all.len(), 3, "{all:?}");
    for own in ["vault.json", "mimir-way-pins.json", "password.json"] {
        let is_there = |file: &std::path::PathBuf| file.to_string_lossy().ends_with(own);
        assert!(all.iter().any(is_there), "{own}: {all:?}");
    }
    for file in &all {
        let bytes = std::fs::read(file).unwrap();
        assert!(!holds(&bytes, MASTER), "{}", file.display());
        assert!(!holds(&bytes, NEW_MASTER), "{}", file.display());
    }

    // The old one opens nothing any more; the new one opens the vault
    // with what was in it.
    assert_eq!(vault.unlock(&secret(MASTER)), Err(SecretError::Wrong));
    assert_eq!(vault.state(), VaultState::Locked);
    assert_eq!(vault.unlock(&secret(NEW_MASTER)), Ok(()));
    assert_eq!(hands_out(&vault, &name), Ok(true));

    // And the hardware key opens it as before.
    vault.lock();
    assert_eq!(vault.unlock_with_key(&key.id, &answer_of_key(7)), Ok(()));
    assert_eq!(hands_out(&vault, &name), Ok(true));
}

#[test]
fn a_wrong_old_master_password_or_a_new_one_that_is_too_short_changes_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let vault = set_up(directory.path());
    let name = password_of(PROFILE);
    vault.put(&name, &secret(PASSWORD)).unwrap();
    let before = snapshot(directory.path());

    // The old one is checked first: whoever does not know it is not even
    // told that the new one is too short.
    assert_eq!(
        vault.change_master_password(&secret(NOT_THE_MASTER), &secret("short"), &[]),
        Err(SecretError::Wrong)
    );
    // A new one that would not have been taken at set-up is not taken now.
    assert_eq!(
        vault.change_master_password(&secret(MASTER), &secret("eleven-char"), &[]),
        Err(SecretError::WeakMasterPassword)
    );
    assert_eq!(snapshot(directory.path()), before);

    // An open vault stays open through a change that is refused and
    // through one that is made.
    assert_eq!(vault.state(), VaultState::Unlocked);
    assert_eq!(
        vault.change_master_password(&secret(MASTER), &secret(NEW_MASTER), &[]),
        Ok(())
    );
    assert_eq!(vault.state(), VaultState::Unlocked);
    assert_eq!(hands_out(&vault, &name), Ok(true));
    vault.lock();
    assert_eq!(vault.unlock(&secret(NEW_MASTER)), Ok(()));
    assert_eq!(hands_out(&vault, &name), Ok(true));
}

#[test]
fn a_vault_without_a_master_password_takes_none_and_no_master_password_proves_anything_to_it() {
    let directory = tempfile::tempdir().unwrap();
    // No vault at all: there is nothing to change and nothing to prove,
    // and asking makes nothing.
    let nowhere = directory.path().join("none");
    let none = Vault::open(&nowhere);
    assert_eq!(
        none.change_master_password(&secret(MASTER), &secret(NEW_MASTER), &[]),
        Err(SecretError::NotSetUp)
    );
    assert_eq!(
        none.proves_master(&secret(MASTER)),
        Err(SecretError::NotSetUp)
    );
    assert_eq!(
        none.proves_key("0000000000000000", &answer_of_key(1)),
        Err(SecretError::NotSetUp)
    );
    assert!(!nowhere.exists());

    // A vault that hangs on two hardware keys and has let its master
    // password go.
    let place = directory.path().join("vault");
    let vault = set_up(&place);
    let password = vault.ways().unwrap()[0].id.clone();
    add_key(&vault, 1);
    add_key(&vault, 2);
    let answers = answers_for_new_key(&vault, Some(&password), &[1, 2]);
    let proofs = Proofs {
        master: None,
        keys: &answers,
    };
    vault.remove_way(&password, &proofs).unwrap();
    let before = snapshot(&place);

    // It has no master password to change: none comes back this way.
    assert_eq!(
        vault.change_master_password(&secret(MASTER), &secret(NEW_MASTER), &[]),
        Err(SecretError::NoSuchWay)
    );
    // And the master password it once had is no way in.
    assert_eq!(
        vault.proves_master(&secret(MASTER)),
        Err(SecretError::Wrong)
    );
    assert_eq!(snapshot(&place), before);
    assert_eq!(kinds(&vault), [WayKind::HardwareKey, WayKind::HardwareKey]);
}

#[test]
fn a_vault_of_the_first_format_takes_another_master_password_and_keeps_its_secrets() {
    let directory = mimir_testkit::private::tempdir();
    let name = password_of(PROFILE);
    first_format_vault(directory.path(), MASTER, &[(&name, PASSWORD)]);
    let before = snapshot(directory.path());
    let vault = Vault::open(directory.path());

    // A proof changes nothing about it: only opening moves it over. The
    // wrong old master password is counted beside it, and that is all.
    assert_eq!(vault.proves_master(&secret(MASTER)), Ok(()));
    assert_eq!(
        vault.change_master_password(&secret(NOT_THE_MASTER), &secret(NEW_MASTER), &[]),
        Err(SecretError::Wrong)
    );
    assert_eq!(snapshot_of_the_vault(directory.path()), before);
    assert_eq!(wrong_in_a_row(directory.path()), 1);
    assert_eq!(vault.state(), VaultState::Locked);

    // The change moves it over: the key its secrets are sealed under stays
    // the key of the vault, and the new master password is the way to it.
    assert_eq!(
        vault.change_master_password(&secret(MASTER), &secret(NEW_MASTER), &[]),
        Ok(())
    );
    assert_eq!(vault.state(), VaultState::Locked);
    assert_eq!(kinds(&vault), [WayKind::MasterPassword]);
    assert_eq!(vault.unlock(&secret(NEW_MASTER)), Ok(()));
    assert_eq!(hands_out(&vault, &name), Ok(true));
    // It can have more than one way in from now on.
    add_key(&vault, 3);
}

#[test]
fn a_proof_says_whether_something_is_a_way_in_and_neither_opens_nor_changes_the_vault() {
    let directory = tempfile::tempdir().unwrap();
    let vault = set_up(directory.path());
    let name = password_of(PROFILE);
    vault.put(&name, &secret(PASSWORD)).unwrap();
    let key = add_key(&vault, 7);
    let password_way = vault.ways().unwrap()[0].id.clone();
    vault.lock();
    let before = snapshot(directory.path());

    // The master password, and one that is not it.
    assert_eq!(vault.proves_master(&secret(MASTER)), Ok(()));
    assert_eq!(
        vault.proves_master(&secret(NOT_THE_MASTER)),
        Err(SecretError::Wrong)
    );
    // The answer of the key, that of another key, and half an answer.
    assert_eq!(vault.proves_key(&key.id, &answer_of_key(7)), Ok(()));
    assert_eq!(
        vault.proves_key(&key.id, &answer_of_key(8)),
        Err(SecretError::Wrong)
    );
    assert_eq!(
        vault.proves_key(&key.id, &Secret::new(vec![7; 16])),
        Err(SecretError::Wrong)
    );
    // A way that is not there, and the way of the master password asked
    // as if it were a key.
    for no_key in ["", "0000000000000000", &password_way] {
        assert_eq!(
            vault.proves_key(no_key, &answer_of_key(7)),
            Err(SecretError::NoSuchWay),
            "{no_key:?}"
        );
    }

    // A proof is no way in by itself: the vault is as locked as it was,
    // and not a byte of it is another. Only the wrong master password is
    // counted beside it (the right one before it counted nothing).
    assert_eq!(vault.state(), VaultState::Locked);
    assert_eq!(hands_out(&vault, &name), Err(SecretError::Locked));
    assert_eq!(snapshot_of_the_vault(directory.path()), before);
    assert_eq!(wrong_in_a_row(directory.path()), 1);

    // An open vault stays open, whatever a proof comes to.
    vault.unlock_with_key(&key.id, &answer_of_key(7)).unwrap();
    assert_eq!(
        vault.proves_master(&secret(NOT_THE_MASTER)),
        Err(SecretError::Wrong)
    );
    assert_eq!(
        vault.proves_key(&key.id, &answer_of_key(8)),
        Err(SecretError::Wrong)
    );
    assert_eq!(vault.proves_key(&key.id, &answer_of_key(7)), Ok(()));
    assert_eq!(vault.state(), VaultState::Unlocked);
    assert_eq!(hands_out(&vault, &name), Ok(true));
    // Opening with the key set the count back; the wrong master password
    // after it is counted anew.
    assert_eq!(snapshot_of_the_vault(directory.path()), before);
    assert_eq!(wrong_in_a_row(directory.path()), 1);
}
