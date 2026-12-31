//! The ways into the vault, and the first format of its head.

use super::*;

/// The master password as what a way that stays brings for a new key of
/// the vault.
fn master_proof() -> Proofs<'static> {
    static MASTER_SECRET: std::sync::OnceLock<Secret> = std::sync::OnceLock::new();
    Proofs {
        master: Some(MASTER_SECRET.get_or_init(|| secret(MASTER))),
        keys: &[],
    }
}

#[test]
fn a_new_vault_has_one_way_in_and_says_which_without_its_key() {
    let directory = tempfile::tempdir().unwrap();
    assert_eq!(
        Vault::open(directory.path()).ways(),
        Err(SecretError::NotSetUp)
    );
    let vault = set_up(directory.path());
    assert_eq!(kinds(&vault), [WayKind::MasterPassword]);

    // Which ways there are can be read while the vault is locked, by this
    // run and by the next.
    vault.lock();
    assert_eq!(kinds(&vault), [WayKind::MasterPassword]);
    assert_eq!(
        kinds(&Vault::open(directory.path())),
        [WayKind::MasterPassword]
    );
}

#[test]
fn a_hardware_key_is_a_way_of_its_own_that_opens_the_vault_alone() {
    let directory = tempfile::tempdir().unwrap();
    let vault = set_up(directory.path());
    vault.put(&password_of(PROFILE), &secret(PASSWORD)).unwrap();

    let key = add_key(&vault, 7);
    assert_eq!(key.kind, WayKind::HardwareKey);
    assert_eq!(key.name, "Key 7");
    assert_eq!(
        kinds(&vault),
        [WayKind::MasterPassword, WayKind::HardwareKey]
    );

    // The next run asks the vault what to ask the key, and opens with the
    // key's answer, without the master password.
    let next = Vault::open(directory.path());
    let question = next.key_question(&key.id).unwrap();
    assert_eq!(question.credential, [0xC0, 7, 0xDE]);
    assert_eq!(question.salt, [7; 32]);
    assert!(!question.relying_party.is_empty());
    assert_eq!(next.unlock_with_key(&key.id, &answer_of_key(7)), Ok(()));
    assert_eq!(next.state(), VaultState::Unlocked);
    assert_eq!(
        next.get(&password_of(PROFILE)).unwrap().unwrap().expose(),
        PASSWORD.as_bytes()
    );
    // And the master password still opens it.
    next.lock();
    assert_eq!(next.unlock(&secret(MASTER)), Ok(()));
}

#[test]
fn another_keys_answer_or_half_an_answer_opens_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let vault = set_up(directory.path());
    let key = add_key(&vault, 7);
    let other = add_key(&vault, 8);
    vault.lock();

    assert_eq!(
        vault.unlock_with_key(&key.id, &answer_of_key(8)),
        Err(SecretError::Wrong)
    );
    assert_eq!(
        vault.unlock_with_key(&key.id, &Secret::new(vec![7; 16])),
        Err(SecretError::Wrong)
    );
    // The answer of a key opens by that key's way only.
    assert_eq!(
        vault.unlock_with_key(&other.id, &answer_of_key(7)),
        Err(SecretError::Wrong)
    );
    assert_eq!(vault.state(), VaultState::Locked);
    // A way that is not there, and the way of the master password asked
    // as if it were a key.
    let password_way = vault.ways().unwrap()[0].id.clone();
    for no_key in ["", "0000000000000000", &password_way] {
        assert_eq!(
            vault.unlock_with_key(no_key, &answer_of_key(7)),
            Err(SecretError::NoSuchWay),
            "{no_key:?}"
        );
        assert_eq!(
            vault.key_question(no_key).map(|_| ()),
            Err(SecretError::NoSuchWay),
            "{no_key:?}"
        );
    }
}

#[test]
fn ways_are_added_and_removed_only_while_the_vault_is_open() {
    let directory = tempfile::tempdir().unwrap();
    let vault = set_up(directory.path());
    let key = add_key(&vault, 7);
    vault.lock();

    let added = vault.add_hardware_key("Key 9", &[9], [9; 32], &answer_of_key(9));
    assert_eq!(added.map(|_| ()), Err(SecretError::Locked));
    assert_eq!(
        vault.remove_way(&key.id, &master_proof()),
        Err(SecretError::Locked)
    );
    assert_eq!(vault.ways().unwrap().len(), 2);
}

#[test]
fn no_way_is_removed_if_the_vault_would_hang_on_too_little() {
    let directory = tempfile::tempdir().unwrap();
    let vault = set_up(directory.path());
    let password = vault.ways().unwrap()[0].id.clone();

    // The master password alone: it stays.
    assert_eq!(
        vault.remove_way(&password, &master_proof()),
        Err(SecretError::TooFewWays)
    );
    // With one key: the key may go, the master password may not, because
    // a single key would be all that is left.
    let first = add_key(&vault, 1);
    assert_eq!(
        vault.remove_way(&password, &Proofs::default()),
        Err(SecretError::TooFewWays)
    );
    assert_eq!(vault.remove_way(&first.id, &master_proof()), Ok(()));
    assert_eq!(kinds(&vault), [WayKind::MasterPassword]);
    // With two keys the master password may go: one key lost or locked
    // still leaves the other. Both keys answer for the new key.
    let first = add_key(&vault, 1);
    let second = add_key(&vault, 2);
    let answers = answers_for_new_key(&vault, Some(&password), &[1, 2]);
    let proofs = Proofs {
        master: None,
        keys: &answers,
    };
    assert_eq!(vault.remove_way(&password, &proofs), Ok(()));
    assert_eq!(kinds(&vault), [WayKind::HardwareKey, WayKind::HardwareKey]);
    // And then neither key may go.
    assert_eq!(
        vault.remove_way(&first.id, &Proofs::default()),
        Err(SecretError::TooFewWays)
    );
    assert_eq!(
        vault.remove_way(&second.id, &Proofs::default()),
        Err(SecretError::TooFewWays)
    );
    assert_eq!(
        vault.remove_way("0000000000000000", &Proofs::default()),
        Err(SecretError::NoSuchWay)
    );

    // What was removed opens nothing any more.
    vault.lock();
    assert_eq!(vault.unlock(&secret(MASTER)), Err(SecretError::Wrong));
    assert_eq!(vault.unlock_with_key(&second.id, &answer_of_key(2)), Ok(()));
}

#[test]
fn the_head_holds_nothing_a_way_in_is_made_of() {
    let directory = tempfile::tempdir().unwrap();
    let vault = set_up(directory.path());
    // The salt a key is asked with is no secret and stands in the head;
    // the key's answer is another matter.
    vault
        .add_hardware_key(
            "Key",
            &[0xC0, 0xDE],
            [0x11; 32],
            &Secret::new(vec![0xAB; 32]),
        )
        .unwrap();

    // Neither the master password nor the answer of the key, in any form
    // the head writes bytes in.
    let answer_as_hex = "ab".repeat(32);
    for file in files(directory.path()) {
        let bytes = std::fs::read(&file).unwrap();
        assert!(!holds(&bytes, MASTER), "{}", file.display());
        assert!(!holds(&bytes, &answer_as_hex), "{}", file.display());
        let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "{}", file.display());
    }
}

#[test]
fn the_name_of_a_key_is_one_plain_line_and_a_key_needs_what_makes_it_one() {
    let directory = tempfile::tempdir().unwrap();
    let vault = set_up(directory.path());

    let named = vault
        .add_hardware_key(
            "  My\u{1b}[31m key\nat the desk  ",
            &[1],
            [1; 32],
            &answer_of_key(1),
        )
        .unwrap();
    assert_eq!(named.name, "My[31m key at the desk");
    // No credential, or an answer that is none: not a key.
    let no_credential = vault.add_hardware_key("Key", &[], [2; 32], &answer_of_key(2));
    assert_eq!(no_credential.map(|_| ()), Err(SecretError::Damaged));
    let short = vault.add_hardware_key("Key", &[2], [2; 32], &Secret::new(vec![2; 31]));
    assert_eq!(short.map(|_| ()), Err(SecretError::Damaged));
    assert_eq!(vault.ways().unwrap().len(), 2);
}

#[test]
fn a_vault_of_the_first_format_is_moved_over_when_it_is_opened_and_keeps_its_secrets() {
    let directory = mimir_testkit::private::tempdir();
    let id = password_of(PROFILE);
    first_format_vault(directory.path(), MASTER, &[(&id, PASSWORD)]);
    let head = || std::fs::read_to_string(directory.path().join("vault.json")).unwrap();
    let before = head();

    // It says what it is while it is locked, and a wrong master password
    // changes nothing about it.
    let vault = Vault::open(directory.path());
    assert_eq!(vault.state(), VaultState::Locked);
    assert_eq!(kinds(&vault), [WayKind::MasterPassword]);
    assert_eq!(
        vault.unlock(&secret("not-the-master-password")),
        Err(SecretError::Wrong)
    );
    assert_eq!(head(), before);

    // The right one opens it and moves it over: from now on it can have
    // more than one way in.
    assert_eq!(vault.unlock(&secret(MASTER)), Ok(()));
    assert_ne!(head(), before);
    assert_eq!(
        vault.get(&id).unwrap().unwrap().expose(),
        PASSWORD.as_bytes()
    );
    let key = add_key(&vault, 3);

    // The next run opens it either way, and the secret is the one that
    // was sealed before the move.
    let next = Vault::open(directory.path());
    assert_eq!(next.unlock(&secret(MASTER)), Ok(()));
    assert_eq!(
        next.get(&id).unwrap().unwrap().expose(),
        PASSWORD.as_bytes()
    );
    next.lock();
    assert_eq!(next.unlock_with_key(&key.id, &answer_of_key(3)), Ok(()));
    assert_eq!(
        next.get(&id).unwrap().unwrap().expose(),
        PASSWORD.as_bytes()
    );
}
