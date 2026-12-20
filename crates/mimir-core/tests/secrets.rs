//! The vault: secrets in a file of their own each, readable only with the
//! master password, and bound to the name they were put under.
//!
//! No secret in this file is anyone's: the words are made up for the tests.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use mimir_core::secrets::{Secret, SecretError, SecretId, SecretSource, Vault, VaultState};

const MASTER: &str = "not-a-real-master-password";
const PASSWORD: &str = "not-a-real-password";
const PROFILE: &str = "0123456789abcdef0123456789abcdef";

fn secret(text: &str) -> Secret {
    Secret::new(text.as_bytes().to_vec())
}

fn id(name: &str) -> SecretId {
    SecretId::new(name).expect("a usable name")
}

fn password_of(profile: &str) -> SecretId {
    id(&format!("ssh/{profile}/password"))
}

/// A vault in `directory` that is set up and open.
fn set_up(directory: &Path) -> Vault {
    let vault = Vault::open(directory);
    vault.set_up(&secret(MASTER)).expect("set up");
    vault
}

/// Every file below `directory`.
fn files(directory: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut left = vec![directory.to_owned()];
    while let Some(next) = left.pop() {
        for entry in std::fs::read_dir(&next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                left.push(path);
            } else {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

fn holds(bytes: &[u8], needle: &str) -> bool {
    bytes
        .windows(needle.len())
        .any(|window| window == needle.as_bytes())
}

#[test]
fn a_vault_that_was_never_set_up_says_so_and_keeps_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let vault = Vault::open(directory.path());

    assert_eq!(vault.state(), VaultState::NotSetUp);
    assert_eq!(
        vault.put(&password_of(PROFILE), &secret(PASSWORD)),
        Err(SecretError::NotSetUp)
    );
    assert_eq!(
        vault
            .get(&password_of(PROFILE))
            .map(|found| found.is_some()),
        Err(SecretError::NotSetUp)
    );
    assert_eq!(vault.kept(), Ok(Vec::new()));
    assert_eq!(vault.unlock(&secret(MASTER)), Err(SecretError::NotSetUp));
    // Asking made nothing.
    assert_eq!(files(directory.path()), Vec::<PathBuf>::new());
}

#[test]
fn a_secret_is_read_back_only_while_the_vault_is_open() {
    let directory = tempfile::tempdir().unwrap();
    let vault = set_up(directory.path());
    assert_eq!(vault.state(), VaultState::Unlocked);
    let name = password_of(PROFILE);

    vault.put(&name, &secret(PASSWORD)).unwrap();
    let found = vault.get(&name).unwrap().expect("it is there");
    assert_eq!(found.expose(), PASSWORD.as_bytes());
    assert_eq!(
        vault.get(&id("ssh/none/password")).unwrap().map(|_| ()),
        None
    );

    // Locked, nothing is read or written, and it is still known what is
    // kept: the page says "a password is kept" without the vault open.
    vault.lock();
    assert_eq!(vault.state(), VaultState::Locked);
    assert_eq!(
        vault.get(&name).map(|found| found.is_some()),
        Err(SecretError::Locked)
    );
    assert_eq!(
        vault.put(&name, &secret("another")),
        Err(SecretError::Locked)
    );
    assert_eq!(vault.kept(), Ok(vec![name.clone()]));

    // The wrong master password opens nothing.
    assert_eq!(
        vault.unlock(&secret("not-the-master-password")),
        Err(SecretError::Wrong)
    );
    assert_eq!(vault.state(), VaultState::Locked);
    assert_eq!(vault.unlock(&secret(MASTER)), Ok(()));
    let found = vault.get(&name).unwrap().expect("it is there");
    assert_eq!(found.expose(), PASSWORD.as_bytes());
}

#[test]
fn what_one_run_put_into_the_vault_the_next_run_finds() {
    let directory = tempfile::tempdir().unwrap();
    let name = password_of(PROFILE);
    set_up(directory.path())
        .put(&name, &secret(PASSWORD))
        .unwrap();

    // Another run: the vault is there and locked.
    let vault = Vault::open(directory.path());
    assert_eq!(vault.state(), VaultState::Locked);
    assert_eq!(vault.kept(), Ok(vec![name.clone()]));
    vault.unlock(&secret(MASTER)).unwrap();

    let found = vault.get(&name).unwrap().expect("it is there");
    assert_eq!(found.expose(), PASSWORD.as_bytes());
    // Putting again replaces, and only that one.
    let other = id(&format!("ssh/{PROFILE}/passphrase"));
    vault.put(&other, &secret("not-a-real-passphrase")).unwrap();
    vault.put(&name, &secret("not-the-first-password")).unwrap();
    assert_eq!(
        vault.get(&name).unwrap().unwrap().expose(),
        b"not-the-first-password"
    );
    assert_eq!(
        vault.get(&other).unwrap().unwrap().expose(),
        b"not-a-real-passphrase"
    );
    let mut kept = vec![name, other];
    kept.sort();
    assert_eq!(vault.kept(), Ok(kept));
}

#[test]
fn nothing_secret_stands_in_the_files_and_nobody_else_may_read_them() {
    let directory = tempfile::tempdir().unwrap();
    let place = directory.path().join("vault");
    let vault = set_up(&place);
    vault.put(&password_of(PROFILE), &secret(PASSWORD)).unwrap();

    let all = files(&place);
    assert!(all.len() >= 2, "a head and an entry: {all:?}");
    for file in &all {
        let bytes = std::fs::read(file).unwrap();
        assert!(!holds(&bytes, PASSWORD), "{}", file.display());
        assert!(!holds(&bytes, MASTER), "{}", file.display());
        let mode = std::fs::metadata(file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "{}", file.display());
    }
    let mode = std::fs::metadata(&place).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o700);
}

#[test]
fn a_secret_that_was_moved_under_another_name_is_not_handed_out() {
    let directory = tempfile::tempdir().unwrap();
    let vault = set_up(directory.path());
    let mine = password_of(PROFILE);
    let other = password_of("fedcba9876543210fedcba9876543210");
    vault.put(&mine, &secret(PASSWORD)).unwrap();
    vault
        .put(&other, &secret("not-the-other-password"))
        .unwrap();

    // Somebody who can write the files swaps two entries, names and all:
    // the password of one profile must not come out for the other.
    let entries: Vec<PathBuf> = files(directory.path())
        .into_iter()
        .filter(|file| holds(file.to_string_lossy().as_bytes(), "password"))
        .collect();
    assert_eq!(entries.len(), 2, "{entries:?}");
    let first = std::fs::read_to_string(&entries[0]).unwrap();
    let second = std::fs::read_to_string(&entries[1]).unwrap();
    let swapped = |text: &str| {
        text.replace(PROFILE, "#")
            .replace("fedcba9876543210fedcba9876543210", PROFILE)
            .replace('#', "fedcba9876543210fedcba9876543210")
    };
    std::fs::write(&entries[0], swapped(&second)).unwrap();
    std::fs::write(&entries[1], swapped(&first)).unwrap();

    for name in [&mine, &other] {
        assert!(
            matches!(vault.get(name), Err(SecretError::Damaged)),
            "{name:?}"
        );
    }
}

#[test]
fn an_entry_that_was_changed_on_disk_is_refused_and_not_guessed_at() {
    let directory = tempfile::tempdir().unwrap();
    let vault = set_up(directory.path());
    let name = password_of(PROFILE);
    vault.put(&name, &secret(PASSWORD)).unwrap();
    let entry = files(directory.path())
        .into_iter()
        .find(|file| holds(file.to_string_lossy().as_bytes(), "password"))
        .unwrap();

    // One character of what is sealed is another.
    let text = std::fs::read_to_string(&entry).unwrap();
    let at = text.rfind("\"sealed\"").unwrap() + 14;
    let mut changed = text.clone().into_bytes();
    changed[at] = if changed[at] == b'0' { b'1' } else { b'0' };
    std::fs::write(&entry, changed).unwrap();
    assert!(matches!(vault.get(&name), Err(SecretError::Damaged)));

    // And a file that is no entry at all.
    std::fs::write(&entry, "not json").unwrap();
    assert!(matches!(vault.get(&name), Err(SecretError::Damaged)));
    // What is listed as kept is what could be an entry.
    assert_eq!(vault.kept(), Ok(Vec::new()));
}

#[test]
fn a_secret_that_is_deleted_is_gone_from_the_disk() {
    let directory = tempfile::tempdir().unwrap();
    let vault = set_up(directory.path());
    let name = password_of(PROFILE);
    let stays = id(&format!("ssh/{PROFILE}/passphrase"));
    vault.put(&name, &secret(PASSWORD)).unwrap();
    vault.put(&stays, &secret("not-a-real-passphrase")).unwrap();
    let before = files(directory.path()).len();

    assert_eq!(vault.delete(&name), Ok(true));
    assert_eq!(vault.delete(&name), Ok(false), "it was gone already");

    assert_eq!(files(directory.path()).len(), before - 1);
    assert_eq!(vault.get(&name).unwrap().map(|_| ()), None);
    assert_eq!(vault.kept(), Ok(vec![stays]));
    // Deleting needs no open vault: whoever wants a secret gone does not
    // have to prove that they could read it.
    vault.lock();
    assert_eq!(
        vault.delete(&id(&format!("ssh/{PROFILE}/passphrase"))),
        Ok(true)
    );
    assert_eq!(vault.kept(), Ok(Vec::new()));
}

#[test]
fn a_vault_is_set_up_once_and_with_a_master_password_worth_the_name() {
    let directory = tempfile::tempdir().unwrap();
    let vault = Vault::open(directory.path());

    for weak in ["", "short", "eleven-char"] {
        assert_eq!(
            vault.set_up(&secret(weak)),
            Err(SecretError::WeakMasterPassword),
            "{weak:?}"
        );
    }
    assert_eq!(vault.state(), VaultState::NotSetUp);
    vault.set_up(&secret(MASTER)).unwrap();
    vault.put(&password_of(PROFILE), &secret(PASSWORD)).unwrap();

    // Setting up again would lock the old secrets out for good: refused,
    // by this vault and by another one over the same place.
    assert_eq!(
        vault.set_up(&secret("another-master-password")),
        Err(SecretError::AlreadySetUp)
    );
    assert_eq!(
        Vault::open(directory.path()).set_up(&secret("another-master-password")),
        Err(SecretError::AlreadySetUp)
    );
    assert_eq!(
        vault.get(&password_of(PROFILE)).unwrap().unwrap().expose(),
        PASSWORD.as_bytes()
    );
}

#[test]
fn a_head_that_asks_for_less_work_than_mimir_sets_is_not_trusted() {
    let directory = tempfile::tempdir().unwrap();
    set_up(directory.path());
    let head = files(directory.path())
        .into_iter()
        .find(|file| file.file_name().is_some_and(|name| name == "vault.json"))
        .expect("the head of the vault");
    let text = std::fs::read_to_string(&head).unwrap();
    assert!(text.contains("\"memory_kib\""), "{text}");

    // Somebody makes guessing the master password cheap for the next
    // time the file is written with it: the vault does not go along.
    let weaker = text.replacen("\"memory_kib\": 65536", "\"memory_kib\": 64", 1);
    assert_ne!(weaker, text, "{text}");
    std::fs::write(&head, weaker).unwrap();

    let vault = Vault::open(directory.path());
    assert_eq!(vault.unlock(&secret(MASTER)), Err(SecretError::Damaged));
    assert_eq!(vault.state(), VaultState::Locked);
}

#[test]
fn only_plain_names_name_a_secret() {
    for usable in [
        "ssh/0123456789abcdef0123456789abcdef/password",
        "ssh/0123456789abcdef0123456789abcdef/jump-passphrase",
        "api/provider_1",
        "a",
    ] {
        assert!(SecretId::new(usable).is_some(), "{usable:?}");
    }
    let long = "a".repeat(201);
    for unusable in [
        "",
        "/",
        "/leading",
        "trailing/",
        "double//slash",
        "..",
        "ssh/../password",
        "with space",
        "Capital",
        "dot.name",
        "nul\0",
        "umlaut-ä",
        long.as_str(),
    ] {
        assert!(SecretId::new(unusable).is_none(), "{unusable:?}");
    }
}

#[test]
fn a_secret_does_not_show_itself_when_it_is_printed() {
    let hidden = secret(PASSWORD);

    let printed = format!("{hidden:?}");

    assert!(!printed.contains(PASSWORD), "{printed}");
    assert!(!printed.contains("110"), "not as numbers either: {printed}");
    // A secret that is too large to be one is not taken.
    let directory = tempfile::tempdir().unwrap();
    let vault = set_up(directory.path());
    let huge = Secret::new(vec![b'x'; 64 * 1024 + 1]);
    assert_eq!(
        vault.put(&password_of(PROFILE), &huge),
        Err(SecretError::TooLarge)
    );
}

// The ways into the vault. A vault has a key of its own, and every way in
// wraps that key for itself: each opens the vault alone.

use mimir_core::secrets::{Way, WayKind};

/// What a hardware key answers for the vault: 32 bytes only that key can
/// make. Made up here.
fn answer_of_key(number: u8) -> Secret {
    Secret::new(vec![number; 32])
}

/// Adds a hardware key that answers with `answer_of_key(number)`.
fn add_key(vault: &Vault, number: u8) -> Way {
    vault
        .add_hardware_key(
            &format!("Key {number}"),
            &[0xC0, number, 0xDE],
            [number; 32],
            &answer_of_key(number),
        )
        .expect("the key is added")
}

fn kinds(vault: &Vault) -> Vec<WayKind> {
    vault.ways().unwrap().iter().map(|way| way.kind).collect()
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
    assert_eq!(vault.remove_way(&key.id), Err(SecretError::Locked));
    assert_eq!(vault.ways().unwrap().len(), 2);
}

#[test]
fn no_way_is_removed_if_the_vault_would_hang_on_too_little() {
    let directory = tempfile::tempdir().unwrap();
    let vault = set_up(directory.path());
    let password = vault.ways().unwrap()[0].id.clone();

    // The master password alone: it stays.
    assert_eq!(vault.remove_way(&password), Err(SecretError::TooFewWays));
    // With one key: the key may go, the master password may not, because
    // a single key would be all that is left.
    let first = add_key(&vault, 1);
    assert_eq!(vault.remove_way(&password), Err(SecretError::TooFewWays));
    assert_eq!(vault.remove_way(&first.id), Ok(()));
    assert_eq!(kinds(&vault), [WayKind::MasterPassword]);
    // With two keys the master password may go: one key lost or locked
    // still leaves the other.
    let first = add_key(&vault, 1);
    let second = add_key(&vault, 2);
    assert_eq!(vault.remove_way(&password), Ok(()));
    assert_eq!(kinds(&vault), [WayKind::HardwareKey, WayKind::HardwareKey]);
    // And then neither key may go.
    assert_eq!(vault.remove_way(&first.id), Err(SecretError::TooFewWays));
    assert_eq!(vault.remove_way(&second.id), Err(SecretError::TooFewWays));
    assert_eq!(
        vault.remove_way("0000000000000000"),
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

/// A vault as the first version of Mimir's vault wrote it: its key comes
/// straight from the master password. Built here from the format, with
/// the same primitives, so that this is a test of the format and not of
/// the code that reads it.
fn first_format_vault(directory: &Path, master: &str, kept: &[(&SecretId, &str)]) {
    use argon2::{Algorithm, Argon2, Params, Version};
    use chacha20poly1305::aead::{Aead, KeyInit, Payload};
    use chacha20poly1305::{XChaCha20Poly1305, XNonce};
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let salt = [0x5A_u8; 32];
    let mut key = [0_u8; 32];
    Argon2::new(
        Algorithm::Argon2id,
        Version::V0x13,
        Params::new(64 * 1024, 3, 1, Some(32)).unwrap(),
    )
    .hash_password_into(master.as_bytes(), &salt, &mut key)
    .unwrap();
    let cipher = XChaCha20Poly1305::new_from_slice(&key).unwrap();
    let seal = |nonce: [u8; 24], plain: &[u8], bound_to: &[u8]| {
        let sealed = cipher
            .encrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: plain,
                    aad: bound_to,
                },
            )
            .unwrap();
        (hex(&nonce), hex(&sealed))
    };
    std::fs::create_dir_all(directory.join("secrets")).unwrap();
    let (nonce, sealed) = seal([1; 24], b"mimir vault", b"mimir vault head 1");
    let head = format!(
        "{{\n  \"format\": 1,\n  \"key_from\": \"argon2id\",\n  \"memory_kib\": 65536,\n  \
         \"passes\": 3,\n  \"lanes\": 1,\n  \"salt\": \"{}\",\n  \"check\": {{\n    \
         \"nonce\": \"{nonce}\",\n    \"sealed\": \"{sealed}\"\n  }}\n}}\n",
        hex(&salt)
    );
    std::fs::write(directory.join("vault.json"), head).unwrap();
    for (number, (id, secret)) in kept.iter().enumerate() {
        let bound_to = format!("mimir vault secret 1\0{}", id.as_str());
        let (nonce, sealed) = seal(
            [number as u8 + 2; 24],
            secret.as_bytes(),
            bound_to.as_bytes(),
        );
        let entry = format!(
            "{{\"id\": \"{}\", \"nonce\": \"{nonce}\", \"sealed\": \"{sealed}\"}}",
            id.as_str()
        );
        let file = format!("{}.json", id.as_str().replace('/', "."));
        std::fs::write(directory.join("secrets").join(file), entry).unwrap();
    }
}

#[test]
fn a_vault_of_the_first_format_is_moved_over_when_it_is_opened_and_keeps_its_secrets() {
    let directory = tempfile::tempdir().unwrap();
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
