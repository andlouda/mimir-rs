//! A vault that is destroyed.

use super::*;

#[test]
fn a_vault_that_is_destroyed_is_gone_from_the_disk_and_its_place_takes_a_new_one() {
    let directory = tempfile::tempdir().unwrap();
    let place = directory.path().join("vault");
    // A vault has the name of its directory, set up or not, and one that
    // was never set up is not there to be destroyed.
    assert_eq!(Vault::open(&place).name(), "vault");
    assert_eq!(Vault::open(&place).destroy(), Err(SecretError::NotSetUp));
    assert!(!place.exists());

    let vault = set_up(&place);
    assert_eq!(vault.name(), "vault");
    let name = password_of(PROFILE);
    let other = id(&format!("ssh/{PROFILE}/passphrase"));
    vault.put(&name, &secret(PASSWORD)).unwrap();
    vault.put(&other, &secret("not-a-real-passphrase")).unwrap();
    add_key(&vault, 7);

    assert_eq!(vault.destroy(), Ok(Destroyed::Whole));

    // Nothing of it is left: not the head, not a secret, not the
    // directory.
    assert!(!place.exists());
    assert_eq!(vault.state(), VaultState::NotSetUp);
    assert_eq!(vault.kept(), Ok(Vec::new()));
    assert_eq!(vault.ways(), Err(SecretError::NotSetUp));
    assert_eq!(hands_out(&vault, &name), Err(SecretError::NotSetUp));
    assert_eq!(vault.unlock(&secret(MASTER)), Err(SecretError::NotSetUp));
    // What is gone is not destroyed a second time.
    assert_eq!(vault.destroy(), Err(SecretError::NotSetUp));

    // The place takes a new vault, which knows nothing of the old one.
    vault.set_up(&secret(NEW_MASTER)).unwrap();
    assert_eq!(vault.state(), VaultState::Unlocked);
    assert_eq!(kinds(&vault), [WayKind::MasterPassword]);
    assert_eq!(vault.kept(), Ok(Vec::new()));
    assert_eq!(vault.get(&name).unwrap().map(|_| ()), None);
}

#[test]
fn what_the_vault_did_not_write_stays_where_it_is_and_the_result_says_so() {
    let directory = tempfile::tempdir().unwrap();
    let place = directory.path().join("vault");
    let entries = place.join("secrets");
    let vault = set_up(&place);
    vault.put(&password_of(PROFILE), &secret(PASSWORD)).unwrap();
    // Somebody keeps things of their own in the directory of the vault: a
    // file beside the head, a file among the entries, and a directory
    // under a name an entry could have.
    let note = place.join("notes.txt");
    let stray = entries.join("NOT-AN-ENTRY.txt");
    let nested = entries.join("ssh.nested.json");
    std::fs::write(&note, "mine").unwrap();
    std::fs::write(&stray, "mine as well").unwrap();
    std::fs::create_dir(&nested).unwrap();
    // And two writes of the vault itself broke off once: what they had
    // written beside the head and beside an entry is still there.
    let half_a_head = place.join("vault.0123456789abcdef.new");
    let half_an_entry = entries.join(format!("ssh.{PROFILE}.password.0123456789abcdef.new"));
    std::fs::write(&half_a_head, "{").unwrap();
    std::fs::write(&half_an_entry, "{").unwrap();

    // A locked vault is destroyed like an open one: whoever may destroy
    // it is not asked for its key here.
    vault.lock();
    assert_eq!(vault.destroy(), Ok(Destroyed::SomethingStayed));

    // The vault is gone with everything it wrote, the halves included ...
    assert_eq!(vault.state(), VaultState::NotSetUp);
    assert!(!half_a_head.exists());
    assert!(!half_an_entry.exists());
    // ... and what was not its own is where it was, as it was.
    assert_eq!(files(&place), [note.clone(), stray.clone()]);
    assert_eq!(std::fs::read_to_string(&note).unwrap(), "mine");
    assert_eq!(std::fs::read_to_string(&stray).unwrap(), "mine as well");
    assert!(nested.is_dir());

    // The place still takes a new vault, beside what stayed.
    vault.set_up(&secret(NEW_MASTER)).unwrap();
    assert_eq!(vault.kept(), Ok(Vec::new()));
    assert_eq!(std::fs::read_to_string(&note).unwrap(), "mine");
}

#[test]
fn destroying_a_vault_follows_no_link_out_of_its_directory() {
    let directory = tempfile::tempdir().unwrap();
    let place = directory.path().join("vault");
    let outside = directory.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    // Outside the vault: a file under the name an entry could have, and
    // one under the name of a head.
    let entry_like = format!("ssh.{PROFILE}.passphrase.json");
    std::fs::write(outside.join(&entry_like), "not the vault's").unwrap();
    std::fs::write(outside.join("vault.json"), "not the vault's either").unwrap();

    let vault = set_up(&place);
    vault.put(&password_of(PROFILE), &secret(PASSWORD)).unwrap();
    let own_entry = place
        .join("secrets")
        .join(format!("ssh.{PROFILE}.password.json"));
    assert!(own_entry.is_file());
    // Among the entries a link to the file outside, under the name of an
    // entry; and in the directory of the vault a link to the directory
    // outside.
    let link_to_file = place.join("secrets").join(&entry_like);
    let link_to_directory = place.join("elsewhere");
    symlink(outside.join(&entry_like), &link_to_file).unwrap();
    symlink(&outside, &link_to_directory).unwrap();

    assert_eq!(vault.destroy(), Ok(Destroyed::SomethingStayed));

    // The vault is gone ...
    assert_eq!(vault.state(), VaultState::NotSetUp);
    assert!(!place.join("vault.json").exists());
    assert!(!own_entry.exists());
    // ... what the links lead to is as it was ...
    assert_eq!(
        std::fs::read_to_string(outside.join(&entry_like)).unwrap(),
        "not the vault's"
    );
    assert_eq!(
        std::fs::read_to_string(outside.join("vault.json")).unwrap(),
        "not the vault's either"
    );
    // ... and the links are where they were: the vault did not make them.
    assert!(link_to_file.is_symlink());
    assert!(link_to_directory.is_symlink());
}

#[test]
fn entries_behind_a_link_are_not_removed_through_it() {
    let directory = tempfile::tempdir().unwrap();
    let place = directory.path().join("vault");
    let outside = directory.path().join("outside");
    let vault = set_up(&place);
    let name = password_of(PROFILE);
    vault.put(&name, &secret(PASSWORD)).unwrap();
    assert_eq!(hands_out(&vault, &name), Ok(true));
    // Somebody moved the directory of the entries elsewhere and left a
    // link in its place. (Since 22 December 2026 the vault neither reads
    // nor writes through such a link; before, it did both.)
    std::fs::rename(place.join("secrets"), &outside).unwrap();
    symlink(&outside, place.join("secrets")).unwrap();
    let entry = outside.join(format!("ssh.{PROFILE}.password.json"));
    assert!(entry.is_file());
    assert!(matches!(vault.get(&name), Err(SecretError::Io(_))));
    assert!(matches!(
        vault.put(&name, &secret(PASSWORD)),
        Err(SecretError::Io(_))
    ));

    // ... and it deletes nothing through it: where a link leads is not
    // for the vault to empty. The head is gone, so what stays there is
    // sealed under a key that no way leads to any more, and the result
    // says that something stayed.
    assert_eq!(vault.destroy(), Ok(Destroyed::SomethingStayed));
    assert_eq!(vault.state(), VaultState::NotSetUp);
    assert!(!place.join("vault.json").exists());
    assert!(entry.is_file(), "the entry behind the link was removed");
    assert!(place.join("secrets").is_symlink());
}

#[test]
fn the_key_of_a_destroyed_vault_is_gone_from_memory() {
    let directory = tempfile::tempdir().unwrap();
    let place = directory.path().join("vault");
    let vault = set_up(&place);
    let name = password_of(PROFILE);
    vault.put(&name, &secret(PASSWORD)).unwrap();
    let before = snapshot(&place);
    assert_eq!(hands_out(&vault, &name), Ok(true));

    assert_eq!(vault.destroy(), Ok(Destroyed::Whole));
    assert_eq!(hands_out(&vault, &name), Err(SecretError::NotSetUp));

    // Somebody puts the files back as they were, from a copy. Had the key
    // stayed in memory, the vault would be open again at once and hand
    // the secret out. It is locked.
    mimir_testkit::private::create_dir_all(&place.join("secrets"));
    for (file, bytes) in &before {
        std::fs::write(file, bytes).unwrap();
    }
    assert_eq!(vault.state(), VaultState::Locked);
    assert_eq!(hands_out(&vault, &name), Err(SecretError::Locked));
    // And it is the vault it was: its master password opens it. So what
    // was put back is a vault, and "locked" above says what it seems to.
    assert_eq!(vault.unlock(&secret(MASTER)), Ok(()));
    assert_eq!(hands_out(&vault, &name), Ok(true));
}

#[test]
fn a_vault_whose_secrets_cannot_be_removed_has_lost_its_head_all_the_same() {
    // A run that breaks off in the middle of destroying a vault cannot be
    // staged here. What can be: a vault whose secrets do not go. The head
    // goes first, so what is left never looks like a vault that is intact
    // and merely empty; it is sealed files without the head that could
    // open them.
    let directory = tempfile::tempdir().unwrap();
    let place = directory.path().join("vault");
    let entries = place.join("secrets");
    let vault = set_up(&place);
    vault.put(&password_of(PROFILE), &secret(PASSWORD)).unwrap();
    // The directory of the entries takes no change.
    std::fs::set_permissions(&entries, std::fs::Permissions::from_mode(0o500)).unwrap();
    // Whoever may do anything on this machine is not held by that, and
    // then there is nothing to show here.
    let probe = entries.join("probe");
    let held = std::fs::write(&probe, "").is_err();
    let _ = std::fs::remove_file(&probe);

    let destroyed = vault.destroy();

    // Opened again, so that the directory of the test can be cleared.
    let _ = std::fs::set_permissions(&entries, std::fs::Permissions::from_mode(0o700));
    if held {
        assert_eq!(destroyed, Ok(Destroyed::SomethingStayed));
        assert!(!place.join("vault.json").exists());
        assert_eq!(vault.state(), VaultState::NotSetUp);
        assert_eq!(vault.ways(), Err(SecretError::NotSetUp));
        assert_eq!(files(&entries).len(), 1);
    }
}
