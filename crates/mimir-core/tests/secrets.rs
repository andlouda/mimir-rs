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
