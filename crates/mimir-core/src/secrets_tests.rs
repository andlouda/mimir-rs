//! Tests of the vault that need its inside: a crash at each step of a new
//! key, vaults as the code of format 2 writes them, and the sealed index.
//! Everything happens in directories of its own that are removed after.
//!
//! No secret in this file is anyone's: the words are made up for the tests.

use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::Path;

use super::*;
use crate::hardware_key::{Attempt, Authenticator, Guard, KeyError};

const MASTER: &str = "not-a-real-master-password";
const NEW_MASTER: &str = "not-another-real-master-password";
const NOT_THE_MASTER: &str = "not-the-master-password";
const PIN: &str = "not-a-real-pin";

fn secret(text: &str) -> Secret {
    Secret::new(text.as_bytes().to_vec())
}

fn id(name: &str) -> SecretId {
    SecretId::new(name).expect("a usable name")
}

/// What the tests keep: the secrets of a profile's login and jump host,
/// and the seed of one of Mimir's SSH keys.
fn kept() -> Vec<(SecretId, &'static str)> {
    vec![
        (
            id("ssh/0123456789abcdef0123456789abcdef/login"),
            "made-up-login",
        ),
        (
            id("ssh/0123456789abcdef0123456789abcdef/jump"),
            "made-up-jump",
        ),
        (
            id("ssh-key/fedcba9876543210fedcba9876543210/seed"),
            "made-up-seed",
        ),
    ]
}

/// A made-up hardware key. Like `hmac-secret` it answers with a value of
/// its own secret and the salt it is asked: another salt, another answer.
struct MadeUpKey {
    seed: u8,
}

impl Authenticator for MadeUpKey {
    fn pin_tries_left(&mut self) -> Result<u32, KeyError> {
        Ok(8)
    }

    fn make_credential(
        &mut self,
        _pin: &Secret,
        _relying_party: &str,
        _name: &str,
    ) -> Result<Vec<u8>, KeyError> {
        Ok(vec![0xC0, self.seed])
    }

    fn answer(
        &mut self,
        _pin: &Secret,
        relying_party: &str,
        credential: &[u8],
        salt: &[u8; 32],
    ) -> Result<Secret, KeyError> {
        if relying_party != RELYING_PARTY || credential != [0xC0, self.seed] {
            return Err(KeyError::NotSupported);
        }
        Ok(made_up_answer(self.seed, salt))
    }
}

fn made_up_answer(seed: u8, salt: &[u8; 32]) -> Secret {
    Secret::new(hmac_sha256(&[seed; 32], salt).to_vec())
}

/// Asks the made-up key a question, through the guard, as the core does.
fn ask(question: &KeyQuestion) -> Secret {
    let seed = question.credential[1];
    let mut guard = Guard::new(MadeUpKey { seed });
    match guard.answer(
        &secret(PIN),
        false,
        &question.relying_party,
        &question.credential,
        &question.salt,
    ) {
        Attempt::Done(answer) => answer,
        other => panic!("{other:?}"),
    }
}

/// Adds the made-up key `seed` as a way into the open vault, as the core
/// does: a credential, then its answer to a salt nobody used before.
fn add_key(vault: &Vault, seed: u8) -> Way {
    let question = KeyQuestion::for_new_key(vec![0xC0, seed]).unwrap();
    let answer = ask(&question);
    vault
        .add_hardware_key(
            &format!("Key {seed}"),
            &question.credential,
            question.salt,
            &answer,
        )
        .unwrap()
}

/// What every hardware key of the vault but `leaving` answers for a new
/// key, each to the new salt the vault asks.
fn new_key_answers(vault: &Vault, leaving: Option<&str>) -> Vec<KeyAnswer> {
    vault
        .questions_for_new_key(leaving)
        .unwrap()
        .into_iter()
        .map(|(way, question)| KeyAnswer {
            way: way.id,
            answer: ask(&question),
            salt: question.salt,
        })
        .collect()
}

fn put_all(vault: &Vault) {
    for (id, value) in kept() {
        vault.put(&id, &secret(value)).unwrap();
    }
}

/// Every secret of the tests reads back as it was put.
fn reads_all(vault: &Vault) {
    for (id, value) in kept() {
        let found = vault
            .get(&id)
            .unwrap()
            .unwrap_or_else(|| panic!("{id:?} is gone"));
        assert_eq!(found.expose(), value.as_bytes(), "{id:?}");
    }
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    std::fs::set_permissions(to, std::fs::Permissions::from_mode(0o700)).unwrap();
    for found in std::fs::read_dir(from).unwrap() {
        let found = found.unwrap();
        let target = to.join(found.file_name());
        if found.file_type().unwrap().is_dir() {
            copy_tree(&found.path(), &target);
        } else {
            std::fs::copy(found.path(), &target).unwrap();
        }
    }
}

/// Everything in the directory of the vault but its head.
fn beside_the_head(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(directory)
        .unwrap()
        .map(|found| found.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name != HEAD)
        .collect();
    names.sort();
    names
}

fn head_text(directory: &Path) -> String {
    std::fs::read_to_string(directory.join(HEAD)).unwrap()
}

fn head_on_disk(directory: &Path) -> Head {
    serde_json::from_str(&head_text(directory)).unwrap()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Found {
    Old,
    New,
}

/// Runs `change` on a copy of the vault in `template`, once for each of its
/// steps, stopping there as if the machine had gone off, and then once to
/// its end. After every stop a new run finds one whole vault: `which` says
/// whether it is the old one or the new one (and fails if it is neither or
/// both) and leaves it open; every secret reads back from it, the index
/// and the files agree, and what the stop left beside it is gone.
fn crash_at_every_step(
    template: &Path,
    change: impl Fn(&Vault) -> Result<(), SecretError>,
    which: impl Fn(&Vault) -> Found,
) {
    let mut seen = Vec::new();
    for step in 1.. {
        assert!(step < 64, "the change never comes to an end");
        let place = tempfile::tempdir().unwrap();
        let directory = place.path().join("vault");
        copy_tree(template, &directory);
        let vault = Vault::open(&directory);
        vault.fault.stop_at(step);
        let result = change(&vault);
        let crashed = vault.fault.crashed();
        drop(vault);

        // The next run, as after a restart.
        let next = Vault::open(&directory);
        let found = which(&next);
        assert_eq!(next.state(), VaultState::Unlocked, "step {step}");
        reads_all(&next);
        assert!(next.findings().unwrap().is_clean(), "step {step}");
        let left = beside_the_head(&directory);
        assert_eq!(left.len(), 1, "step {step}: {left:?}");
        seen.push(found);
        if !crashed {
            assert_eq!(result, Ok(()), "step {step}");
            break;
        }
        assert!(result.is_err(), "step {step}");
    }
    // A stop early leaves the old vault, a stop late the new one; never
    // the old one again once the new one stood.
    assert!(seen.contains(&Found::Old), "{seen:?}");
    assert_eq!(seen.last(), Some(&Found::New), "{seen:?}");
    let first_new = seen.iter().position(|found| *found == Found::New).unwrap();
    assert!(
        seen[first_new..].iter().all(|found| *found == Found::New),
        "{seen:?}"
    );
}

// The sub-key.

#[test]
fn hmac_sha256_is_the_one_of_rfc_4231() {
    // Test case 2 of RFC 4231.
    let made = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
    assert_eq!(
        hex(made.as_slice()),
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );
}

#[test]
fn a_key_for_a_purpose_comes_from_the_open_vault_and_changes_with_its_key() {
    let place = tempfile::tempdir().unwrap();
    let vault = Vault::open(place.path());
    vault.set_up(&secret(MASTER)).unwrap();
    let rules = vault.purpose_key("approval rules").unwrap();
    assert_eq!(*vault.purpose_key("approval rules").unwrap(), *rules);
    assert_ne!(*vault.purpose_key("pane levels").unwrap(), *rules);
    assert_ne!(*vault.key().clone().unwrap(), *rules);

    vault
        .change_master_password(&secret(MASTER), &secret(NEW_MASTER), &[])
        .unwrap();
    assert_ne!(*vault.purpose_key("approval rules").unwrap(), *rules);
    vault.lock();
    assert_eq!(
        vault.purpose_key("approval rules").map(|_| ()),
        Err(SecretError::Locked)
    );
}

// A new key of the vault.

#[test]
fn after_another_master_password_the_old_head_and_the_old_password_open_nothing_of_the_vault() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Vault::open(&directory);
    vault.set_up(&secret(MASTER)).unwrap();
    put_all(&vault);
    let key = add_key(&vault, 1);
    let old_head = head_text(&directory);
    let old_key = vault.key().clone().unwrap();
    let old_question = vault.key_question(&key.id).unwrap();
    let old_answer = ask(&old_question);
    vault.lock();

    let answers = new_key_answers(&vault, None);
    vault
        .change_master_password(&secret(MASTER), &secret(NEW_MASTER), &answers)
        .unwrap();

    // The hardware key was asked a salt it never saw, and its answer to
    // the old one is no way in any more.
    let new_question = vault.key_question(&key.id).unwrap();
    assert_ne!(new_question.salt, old_question.salt);
    assert_eq!(
        vault.proves_key(&key.id, &old_answer),
        Err(SecretError::Wrong)
    );
    assert_eq!(vault.proves_key(&key.id, &ask(&new_question)), Ok(()));

    // Every secret is sealed under another key: the old key opens none.
    let head = head_on_disk(&directory);
    let entries = directory.join(head.entries_name());
    for (id, _) in kept() {
        let text = std::fs::read_to_string(entries.join(id.file_name())).unwrap();
        assert!(opened_entry(&old_key, &id, &text).is_none(), "{id:?}");
    }

    // Whoever kept the old head puts it back, pointed at the new secrets:
    // the old master password does not open it.
    let mut forged: serde_json::Value = serde_json::from_str(&old_head).unwrap();
    forged["entries"] = serde_json::Value::from(head.entries_name());
    std::fs::write(directory.join(HEAD), forged.to_string()).unwrap();
    let other = Vault::open(&directory);
    assert!(other.unlock(&secret(MASTER)).is_err());
    // As it was, it opens, and finds none of the secrets.
    std::fs::write(directory.join(HEAD), &old_head).unwrap();
    other.unlock(&secret(MASTER)).unwrap();
    for (id, _) in kept() {
        assert!(other.get(&id).unwrap().is_none(), "{id:?}");
    }
    assert_eq!(other.findings().unwrap().missing.len(), kept().len());
}

#[test]
fn after_a_way_is_removed_its_answer_opens_nothing_even_with_the_old_head() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Vault::open(&directory);
    vault.set_up(&secret(MASTER)).unwrap();
    put_all(&vault);
    let first = add_key(&vault, 1);
    let second = add_key(&vault, 2);
    let old_head = head_text(&directory);
    let leaving_answer = ask(&vault.key_question(&second.id).unwrap());

    // The master password stays: it is needed, as is the key that stays.
    let master = secret(MASTER);
    let answers = new_key_answers(&vault, Some(&second.id));
    let without_master = Proofs {
        master: None,
        keys: &answers,
    };
    assert_eq!(
        vault.remove_way(&second.id, &without_master),
        Err(SecretError::MasterNeeded)
    );
    let without_keys = Proofs {
        master: Some(&master),
        keys: &[],
    };
    assert_eq!(
        vault.remove_way(&second.id, &without_keys),
        Err(SecretError::KeysNeeded)
    );
    let wrong = secret(NOT_THE_MASTER);
    let wrong_master = Proofs {
        master: Some(&wrong),
        keys: &answers,
    };
    assert_eq!(
        vault.remove_way(&second.id, &wrong_master),
        Err(SecretError::Wrong)
    );
    assert_eq!(head_text(&directory), old_head);

    let proofs = Proofs {
        master: Some(&master),
        keys: &answers,
    };
    vault.remove_way(&second.id, &proofs).unwrap();
    reads_all(&vault);
    assert_eq!(
        vault.proves_key(&second.id, &leaving_answer),
        Err(SecretError::NoSuchWay)
    );
    // The key that stayed opens with its answer to its new salt.
    vault.lock();
    let question = vault.key_question(&first.id).unwrap();
    vault.unlock_with_key(&first.id, &ask(&question)).unwrap();
    reads_all(&vault);

    // The old head, pointed at the new secrets, does not open with the
    // removed key's answer.
    let head = head_on_disk(&directory);
    let mut forged: serde_json::Value = serde_json::from_str(&old_head).unwrap();
    forged["entries"] = serde_json::Value::from(head.entries_name());
    std::fs::write(directory.join(HEAD), forged.to_string()).unwrap();
    let other = Vault::open(&directory);
    assert!(other.unlock_with_key(&second.id, &leaving_answer).is_err());
}

#[test]
fn another_master_password_survives_a_crash_at_every_step() {
    let template = tempfile::tempdir().unwrap();
    let vault = Vault::open(template.path());
    vault.set_up(&secret(MASTER)).unwrap();
    put_all(&vault);
    add_key(&vault, 1);
    vault.lock();
    drop(vault);

    crash_at_every_step(
        template.path(),
        |vault| {
            let answers = new_key_answers(vault, None);
            vault.change_master_password(&secret(MASTER), &secret(NEW_MASTER), &answers)
        },
        |vault| {
            let old = vault.proves_master(&secret(MASTER)).is_ok();
            let new = vault.proves_master(&secret(NEW_MASTER)).is_ok();
            assert_ne!(old, new, "the old master password and the new one");
            let (master, found) = if old {
                (MASTER, Found::Old)
            } else {
                (NEW_MASTER, Found::New)
            };
            vault.unlock(&secret(master)).unwrap();
            // The hardware key opens the same vault, by its salt there.
            let way = vault.ways().unwrap()[1].id.clone();
            let question = vault.key_question(&way).unwrap();
            vault.proves_key(&way, &ask(&question)).unwrap();
            found
        },
    );
}

#[test]
fn removing_a_way_survives_a_crash_at_every_step() {
    let template = tempfile::tempdir().unwrap();
    let vault = Vault::open(template.path());
    vault.set_up(&secret(MASTER)).unwrap();
    put_all(&vault);
    add_key(&vault, 1);
    let leaving = add_key(&vault, 2).id;
    vault.lock();
    drop(vault);

    crash_at_every_step(
        template.path(),
        |vault| {
            vault.unlock(&secret(MASTER))?;
            let master = secret(MASTER);
            let answers = new_key_answers(vault, Some(&leaving));
            let proofs = Proofs {
                master: Some(&master),
                keys: &answers,
            };
            vault.remove_way(&leaving, &proofs)
        },
        |vault| {
            let ways = vault.ways().unwrap();
            let found = match ways.len() {
                3 => Found::Old,
                2 => Found::New,
                other => panic!("{other} ways"),
            };
            // Every key that is a way opens by the salt its head names.
            for way in ways.iter().filter(|way| way.kind == WayKind::HardwareKey) {
                let question = vault.key_question(&way.id).unwrap();
                vault.proves_key(&way.id, &ask(&question)).unwrap();
            }
            vault.unlock(&secret(MASTER)).unwrap();
            found
        },
    );
}

#[test]
fn the_takeover_survives_a_crash_at_every_step() {
    let template = tempfile::tempdir().unwrap();
    let vault = Vault::open(template.path());
    vault.set_up_second_format(&secret(MASTER)).unwrap();
    put_all(&vault);
    add_key(&vault, 1);
    vault.lock();
    drop(vault);

    crash_at_every_step(
        template.path(),
        |vault| {
            vault.unlock(&secret(MASTER))?;
            let master = secret(MASTER);
            let answers = new_key_answers(vault, None);
            vault.take_over(&Proofs {
                master: Some(&master),
                keys: &answers,
            })
        },
        |vault| {
            let found = match vault.layout().unwrap() {
                Layout::Old => Found::Old,
                Layout::Current => Found::New,
                Layout::NotSetUp => panic!("no vault"),
            };
            vault.unlock(&secret(MASTER)).unwrap();
            found
        },
    );
}

// The takeover of a vault of format 2.

#[test]
fn a_vault_of_format_2_is_taken_over_whole_and_only_when_asked() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Vault::open(&directory);
    vault.set_up_second_format(&secret(MASTER)).unwrap();
    put_all(&vault);
    let key = add_key(&vault, 1);
    vault.lock();
    let old_head = head_text(&directory);

    // Opened, it stays as it was: nothing happens by itself, and it works
    // as before.
    vault.unlock(&secret(MASTER)).unwrap();
    assert_eq!(vault.layout(), Ok(Layout::Old));
    reads_all(&vault);
    assert_eq!(vault.findings(), Ok(Findings::default()));
    assert_eq!(head_text(&directory), old_head);
    let old_key = vault.key().clone().unwrap();

    // Without the key's answer, without the master password, or with the
    // wrong one, nothing is written.
    let master = secret(MASTER);
    let answers = new_key_answers(&vault, None);
    let tries = [
        (Some(&master), &[][..], SecretError::KeysNeeded),
        (None, &answers[..], SecretError::MasterNeeded),
    ];
    for (given, keys, refused) in tries {
        let proofs = Proofs {
            master: given,
            keys,
        };
        assert_eq!(vault.take_over(&proofs), Err(refused));
    }
    let wrong = secret(NOT_THE_MASTER);
    let proofs = Proofs {
        master: Some(&wrong),
        keys: &answers,
    };
    assert_eq!(vault.take_over(&proofs), Err(SecretError::Wrong));
    assert_eq!(head_text(&directory), old_head);
    assert_eq!(beside_the_head(&directory), [ENTRIES]);

    let proofs = Proofs {
        master: Some(&master),
        keys: &answers,
    };
    vault.take_over(&proofs).unwrap();
    assert_eq!(vault.layout(), Ok(Layout::Current));
    reads_all(&vault);
    assert!(vault.findings().unwrap().is_clean());
    // The old files are gone once the new vault read back whole.
    let left = beside_the_head(&directory);
    assert_eq!(left.len(), 1, "{left:?}");
    assert_ne!(left[0], ENTRIES);
    // Under a new key.
    let head = head_on_disk(&directory);
    for (id, _) in kept() {
        let text =
            std::fs::read_to_string(directory.join(head.entries_name()).join(id.file_name()))
                .unwrap();
        assert!(opened_entry(&old_key, &id, &text).is_none(), "{id:?}");
    }

    // The next run opens it with either way, and there is nothing more to
    // take over.
    let next = Vault::open(&directory);
    next.unlock(&secret(MASTER)).unwrap();
    reads_all(&next);
    next.lock();
    let question = next.key_question(&key.id).unwrap();
    next.unlock_with_key(&key.id, &ask(&question)).unwrap();
    reads_all(&next);
    assert_eq!(
        next.take_over(&Proofs::default()),
        Err(SecretError::NothingToTakeOver)
    );
}

#[test]
fn a_vault_of_format_2_with_a_secret_that_does_not_open_is_not_taken_over() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Vault::open(&directory);
    vault.set_up_second_format(&secret(MASTER)).unwrap();
    put_all(&vault);
    // One file is changed: it would be lost, so nothing is done.
    let (broken, _) = kept().remove(1);
    let file = directory.join(ENTRIES).join(broken.file_name());
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace("\"sealed\": \"", "\"sealed\": \"00")).unwrap();
    let old_head = head_text(&directory);

    let master = secret(MASTER);
    let proofs = Proofs {
        master: Some(&master),
        keys: &[],
    };
    assert_eq!(vault.take_over(&proofs), Err(SecretError::Damaged));
    assert_eq!(head_text(&directory), old_head);
    assert_eq!(beside_the_head(&directory), [ENTRIES]);
    assert_eq!(vault.layout(), Ok(Layout::Old));
}

// The sealed index.

#[test]
fn an_old_copy_put_back_a_secret_taken_away_and_one_planted_are_named_and_refused() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Vault::open(&directory);
    vault.set_up(&secret(MASTER)).unwrap();
    put_all(&vault);
    let entries = directory.join(ENTRIES);
    let all = kept();
    let (login, jump) = (all[0].0.clone(), all[1].0.clone());

    // An old copy of a file, put back after the secret was written anew.
    let old_copy = std::fs::read(entries.join(login.file_name())).unwrap();
    vault.put(&login, &secret("made-up-login-changed")).unwrap();
    std::fs::write(entries.join(login.file_name()), &old_copy).unwrap();
    assert_eq!(vault.get(&login).map(|_| ()), Err(SecretError::Damaged));

    // A file taken away.
    std::fs::remove_file(entries.join(jump.file_name())).unwrap();
    assert_eq!(vault.get(&jump).map(|found| found.is_some()), Ok(false));

    // A file of another vault, under a name this one never had.
    let planted = id("ssh/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/login");
    let elsewhere = tempfile::tempdir().unwrap();
    let theirs = Vault::open(elsewhere.path());
    theirs.set_up(&secret(MASTER)).unwrap();
    theirs.put(&planted, &secret("made-up-planted")).unwrap();
    std::fs::copy(
        elsewhere.path().join(ENTRIES).join(planted.file_name()),
        entries.join(planted.file_name()),
    )
    .unwrap();
    assert_eq!(vault.get(&planted).map(|_| ()), Err(SecretError::Damaged));

    assert_eq!(
        vault.findings(),
        Ok(Findings {
            missing: vec![jump.clone()],
            rolled_back: vec![login.clone()],
            foreign: vec![planted.clone()],
            deleted_while_locked: Vec::new(),
        })
    );
    // No new key over that: it would carry some secrets and lose others.
    assert_eq!(
        vault.change_master_password(&secret(MASTER), &secret(NEW_MASTER), &[]),
        Err(SecretError::Inconsistent)
    );

    // What is named is deleted or put anew, and the vault is whole again.
    assert_eq!(vault.delete(&planted), Ok(true));
    vault.put(&login, &secret(all[0].1)).unwrap();
    vault.put(&jump, &secret(all[1].1)).unwrap();
    assert!(vault.findings().unwrap().is_clean());
    reads_all(&vault);
}

#[test]
fn a_secret_deleted_and_its_old_file_put_back_is_not_handed_out() {
    let place = tempfile::tempdir().unwrap();
    let vault = Vault::open(place.path());
    vault.set_up(&secret(MASTER)).unwrap();
    put_all(&vault);
    let (login, _) = kept().remove(0);
    let file = place.path().join(ENTRIES).join(login.file_name());
    let old_copy = std::fs::read(&file).unwrap();

    assert_eq!(vault.delete(&login), Ok(true));
    std::fs::write(&file, &old_copy).unwrap();
    assert_eq!(vault.get(&login).map(|_| ()), Err(SecretError::Damaged));
    assert_eq!(vault.findings().unwrap().foreign, vec![login.clone()]);
    // Put anew under the same name, it is a write with a number never
    // given before: the old file is refused still.
    vault.put(&login, &secret("made-up-login-again")).unwrap();
    std::fs::write(&file, &old_copy).unwrap();
    assert_eq!(vault.get(&login).map(|_| ()), Err(SecretError::Damaged));
    assert_eq!(vault.findings().unwrap().rolled_back, vec![login]);
}

#[test]
fn a_secret_deleted_while_the_vault_was_locked_is_told_and_then_taken_in() {
    let place = tempfile::tempdir().unwrap();
    let vault = Vault::open(place.path());
    vault.set_up(&secret(MASTER)).unwrap();
    put_all(&vault);
    let (jump, _) = kept().remove(1);

    vault.lock();
    assert_eq!(vault.delete(&jump), Ok(true));
    vault.unlock(&secret(MASTER)).unwrap();
    let found = vault.findings().unwrap();
    assert_eq!(found.deleted_while_locked, vec![jump.clone()]);
    assert!(found.is_clean());
    assert_eq!(vault.get(&jump).map(|found| found.is_some()), Ok(false));

    // The next write of the index takes it in; the note goes.
    let (login, value) = kept().remove(0);
    vault.put(&login, &secret(value)).unwrap();
    assert_eq!(vault.findings(), Ok(Findings::default()));
    vault.put(&jump, &secret("made-up-jump")).unwrap();
    reads_all(&vault);
    let notes = std::fs::read_dir(place.path().join(ENTRIES))
        .unwrap()
        .filter(|found| {
            found
                .as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(GONE_ENDING)
        })
        .count();
    assert_eq!(notes, 0);
}

#[test]
fn a_write_that_broke_off_between_index_and_file_is_no_attack() {
    let place = tempfile::tempdir().unwrap();
    let vault = Vault::open(place.path());
    vault.set_up(&secret(MASTER)).unwrap();
    put_all(&vault);
    let (login, value) = kept().remove(0);
    let key = vault.key().clone().unwrap();
    let head = vault.current_head().unwrap().unwrap();
    let entries = place.path().join(ENTRIES);

    // The index says a write is begun, and the machine went off before
    // the file: the old secret, and nothing wrong.
    let mut index = open_index(&key, &head).unwrap();
    let next = index.take().unwrap();
    let listed = index.find(&login).unwrap().clone();
    index.set(Listed {
        pending: Some(next),
        ..listed
    });
    vault.write_index(&key, &head, &index).unwrap();
    reads_all(&vault);
    assert!(vault.findings().unwrap().is_clean());

    // The file was written, and the machine went off before the index
    // took its number: the new secret, and nothing wrong.
    let Sealed { nonce, sealed } = seal(
        &key,
        b"made-up-login-new",
        entry_bound_to(&login, next).as_bytes(),
    )
    .unwrap();
    let entry = Entry {
        id: login.as_str().to_owned(),
        version: Some(next),
        nonce,
        sealed,
    };
    write_whole(&entries.join(login.file_name()), &as_text(&entry).unwrap()).unwrap();
    assert_eq!(
        vault.get(&login).unwrap().unwrap().expose(),
        b"made-up-login-new"
    );
    assert!(vault.findings().unwrap().is_clean());
    // The next write takes the number in, and writes the old value back.
    vault.put(&login, &secret(value)).unwrap();
    reads_all(&vault);
    assert!(vault.findings().unwrap().is_clean());
}

// What the head may say, and where the vault lies.

#[test]
fn a_head_that_names_another_relying_party_sends_nothing_to_a_key() {
    let place = tempfile::tempdir().unwrap();
    let vault = Vault::open(place.path());
    vault.set_up(&secret(MASTER)).unwrap();
    let key = add_key(&vault, 1);
    let answer = ask(&vault.key_question(&key.id).unwrap());
    vault.lock();

    let text = head_text(place.path());
    let other = text.replace(RELYING_PARTY, "example.com");
    assert_ne!(other, text);
    std::fs::write(place.path().join(HEAD), other).unwrap();
    assert_eq!(
        vault.key_question(&key.id).map(|_| ()),
        Err(SecretError::Damaged)
    );
    assert_eq!(
        vault.unlock_with_key(&key.id, &answer),
        Err(SecretError::Damaged)
    );
    assert_eq!(
        vault.questions_for_new_key(None).map(|_| ()),
        Err(SecretError::Damaged)
    );
    // The master password is another way, and still opens.
    assert_eq!(vault.unlock(&secret(MASTER)), Ok(()));
}

#[test]
fn the_directory_of_the_vault_is_its_owners_alone_and_no_link() {
    let place = tempfile::tempdir().unwrap();
    let real = place.path().join("real");
    let link = place.path().join("vault");
    std::fs::create_dir(&real).unwrap();
    symlink(&real, &link).unwrap();
    // A link in the place of the vault: nothing is made, nothing is read.
    let linked = Vault::open(&link);
    assert!(matches!(
        linked.set_up(&secret(MASTER)),
        Err(SecretError::Io(_))
    ));
    assert_eq!(std::fs::read_dir(&real).unwrap().count(), 0);

    // A directory open to others is closed to them before it is used.
    let directory = place.path().join("open");
    let vault = Vault::open(&directory);
    vault.set_up(&secret(MASTER)).unwrap();
    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o755)).unwrap();
    vault.ways().unwrap();
    let mode = std::fs::metadata(&directory).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o700);

    // A link where the vault was found before.
    std::fs::rename(&directory, real.join("moved")).unwrap();
    symlink(real.join("moved"), &directory).unwrap();
    assert!(matches!(vault.ways(), Err(SecretError::Io(_))));
    assert!(matches!(vault.kept(), Err(SecretError::Io(_))));
}
