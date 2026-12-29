//! Tests of the vault that need its inside: a crash at each step of a new
//! key, vaults as the code of format 2 writes them, and the sealed index.
//! Everything happens in directories of its own that are removed after.
//!
//! No secret in this file is anyone's: the words are made up for the tests.

use std::cell::Cell;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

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
        // A device knows only the credentials it made.
        if relying_party != RELYING_PARTY || credential != [0xC0, self.seed] {
            return Err(KeyError::NotThisKey);
        }
        Ok(made_up_answer(self.seed, salt))
    }
}

fn made_up_answer(seed: u8, salt: &[u8; 32]) -> Secret {
    Secret::new(hmac_sha256(&[seed; 32], salt).to_vec())
}

/// Asks the made-up key a question, through the guard, as the core does.
pub(super) fn ask(question: &KeyQuestion) -> Secret {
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

/// Asks the made-up key `seed` for every hardware key of the vault, through
/// the guard, as the core does.
pub(super) fn told_apart(vault: &Vault, seed: u8) -> Result<Apart, NotApart<KeyError>> {
    let mut guard = Guard::new(MadeUpKey { seed });
    vault.tell_apart(|question| {
        let said = guard.answer(
            &secret(PIN),
            false,
            &question.relying_party,
            &question.credential,
            &question.salt,
        );
        if guard.not_this_key(&said) {
            return Ok(Mine::No);
        }
        match said {
            Attempt::Done(_) => Ok(Mine::Yes),
            Attempt::Refused { why, .. } => Err(why),
            Attempt::Held(held) => panic!("{held:?}"),
        }
    })
}

/// What a key says that is none of the vault's, for tests that have no
/// device to ask.
pub(super) fn denies_all(vault: &Vault) -> Result<Apart, SecretError> {
    vault
        .tell_apart(|_| Ok::<_, SecretError>(Mine::No))
        .map_err(|why| match why {
            NotApart::Vault(failure) | NotApart::Key(failure) => failure,
        })
}

/// Adds the made-up key `seed` as a way into the open vault, as the core
/// does: is it a way already, a credential, then its answer to a salt nobody
/// used before.
pub(super) fn add_key(vault: &Vault, seed: u8) -> Way {
    let apart = told_apart(vault, seed).unwrap();
    let question = KeyQuestion::for_new_key(vec![0xC0, seed]).unwrap();
    let answer = ask(&question);
    vault
        .add_protected_hardware_key(
            &format!("Key {seed}"),
            &question.credential,
            question.salt,
            &answer,
            PinBound::Unknown,
            &apart,
        )
        .unwrap()
}

/// What every hardware key of the vault but `leaving` answers for a new
/// key, each to the new salt the vault asks.
pub(super) fn new_key_answers(vault: &Vault, leaving: Option<&str>) -> Vec<KeyAnswer> {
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

pub(super) fn put_all(vault: &Vault) {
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
pub(super) enum Found {
    Old,
    New,
}

/// Runs `change` on a copy of the vault in `template`, once for each of its
/// steps, stopping there as if the machine had gone off, and then once to
/// its end. After every stop a new run finds one whole vault: `which` says
/// whether it is the old one or the new one (and fails if it is neither or
/// both) and leaves it open; every secret reads back from it, the index
/// and the files agree, and what the stop left beside it is gone.
pub(super) fn crash_at_every_step(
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
    let again = vault.purpose_key("approval rules").unwrap();
    assert_eq!(again.as_slice(), rules.as_slice());
    let other = vault.purpose_key("pane levels").unwrap();
    assert_ne!(other.as_slice(), rules.as_slice());
    assert_ne!(vault.key_in_memory().unwrap().as_slice(), rules.as_slice());

    vault
        .change_master_password(&secret(MASTER), &secret(NEW_MASTER), &[])
        .unwrap();
    let renewed = vault.purpose_key("approval rules").unwrap();
    assert_ne!(renewed.as_slice(), rules.as_slice());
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
    let old_key = vault.key_in_memory().unwrap();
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
    // Nor what the vault keeps of its ways since a hardware key is one.
    let mut wanted: Vec<SecretId> = kept().into_iter().map(|(id, _)| id).collect();
    wanted.push(SecretId::new(WAY_PINS).unwrap());
    let mut missing = other.findings().unwrap().missing;
    wanted.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    missing.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    assert_eq!(missing, wanted);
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
    let old_key = vault.key_in_memory().unwrap();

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
    // The wrong master password is counted beside the head (no secret);
    // nothing else was written.
    assert_eq!(beside_the_head(&directory), [ATTEMPTS, ENTRIES]);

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

// Mimir's own secrets (finding H3 of the third review): one that is gone
// is damaged, never absent, and a note of a deletion counts for nothing.

/// A vault of format 3 that is set up and open, with the key and the index
/// of the seals made by a first reading of the seals.
fn vault_with_seals(directory: &Path) -> Arc<Vault> {
    let vault = Arc::new(Vault::open(directory));
    vault.set_up(&secret(MASTER)).unwrap();
    let seals = crate::seal::Seals::of_vault(vault.clone());
    assert_eq!(
        seals.state(),
        crate::seal::SealState::Open {
            rollback_checked: true
        },
        "a vault that never had seals makes them"
    );
    vault
}

#[test]
fn the_key_of_the_seals_taken_away_is_damaged_and_never_made_anew() {
    let place = tempfile::tempdir().unwrap();
    let vault = vault_with_seals(place.path());
    let key = id(crate::seal::KEY_NAME);
    let file = place.path().join(ENTRIES).join(key.file_name());
    assert!(vault.get(&key).unwrap().is_some());

    // Whoever can write the files, without the vault, deletes the key.
    vault.lock();
    std::fs::remove_file(&file).unwrap();
    vault.unlock(&secret(MASTER)).unwrap();

    // The vault lists it: it is damaged, not "never made". (Before, the
    // vault said it was not there, and the seals made a new key with an
    // empty index over the old one, without a word.)
    assert_eq!(vault.get(&key).map(|_| ()), Err(SecretError::Damaged));
    assert_eq!(
        vault.get_quietly(&key).map(|_| ()),
        Err(SecretError::Damaged)
    );
    assert_eq!(vault.findings().unwrap().missing, vec![key.clone()]);
    // A new start of Mimir: the seals do not read, and nothing is made.
    let seals = crate::seal::Seals::of_vault(vault.clone());
    assert_eq!(seals.state(), crate::seal::SealState::Unreadable);
    assert!(std::fs::symlink_metadata(&file).is_err(), "no new key");
}

#[test]
fn a_note_of_a_deletion_takes_away_none_of_mimirs_own_secrets() {
    let place = tempfile::tempdir().unwrap();
    let vault = vault_with_seals(place.path());
    let index = id(crate::seal::INDEX_NAME);
    let entries = place.path().join(ENTRIES);
    let file = entries.join(index.file_name());

    // Mimir itself does not delete one of them while the vault is locked.
    vault.lock();
    assert_eq!(vault.delete(&index), Err(SecretError::Locked));
    assert!(file.exists());
    // Whoever can write the files leaves the note by hand.
    std::fs::write(entries.join(gone_note(&index)), b"").unwrap();
    vault.unlock(&secret(MASTER)).unwrap();

    // The note counts for nothing: the index of the seals is there, also
    // after a write of the vault's index, which takes notes in. (Before,
    // the vault said it was deleted while locked and handed out nothing,
    // and the next write removed the file and struck it from the index.)
    assert!(vault.get(&index).unwrap().is_some());
    let (login, value) = kept().remove(0);
    vault.put(&login, &secret(value)).unwrap();
    assert!(vault.get(&index).unwrap().is_some());
    assert!(file.exists());
    assert!(vault.findings().unwrap().is_clean());

    // With its file gone as well it is missing, a fault, and stays so
    // after the next write.
    std::fs::remove_file(&file).unwrap();
    assert_eq!(vault.get(&index).map(|_| ()), Err(SecretError::Damaged));
    let found = vault.findings().unwrap();
    assert_eq!(found.missing, vec![index.clone()]);
    assert!(found.deleted_while_locked.is_empty());
    vault.put(&login, &secret(value)).unwrap();
    assert_eq!(vault.get(&index).map(|_| ()), Err(SecretError::Damaged));
    let seals = crate::seal::Seals::of_vault(vault.clone());
    assert_eq!(seals.state(), crate::seal::SealState::Unreadable);
    assert!(!file.exists(), "no empty index takes its place");
}

#[test]
fn the_key_of_the_record_taken_away_is_damaged_not_absent() {
    let place = tempfile::tempdir().unwrap();
    let vault = Vault::open(place.path());
    vault.set_up(&secret(MASTER)).unwrap();
    let record = id(crate::record_seal::RECORD_KEY);
    // A made-up value: the record checks its length when it reads it.
    vault.put(&record, &secret("made-up-record-key")).unwrap();
    std::fs::remove_file(place.path().join(ENTRIES).join(record.file_name())).unwrap();
    // Before, `Ok(None)`: the record made a new key, and what was sealed
    // to the old one stayed unread without a fault being named.
    assert_eq!(
        vault.get_quietly(&record).map(|_| ()),
        Err(SecretError::Damaged)
    );
    // A secret of the user's that is gone is still "not there": the page
    // of the vault names it, and the user types it anew.
    let (login, value) = kept().remove(0);
    vault.put(&login, &secret(value)).unwrap();
    std::fs::remove_file(place.path().join(ENTRIES).join(login.file_name())).unwrap();
    assert_eq!(vault.get(&login).map(|found| found.is_some()), Ok(false));
    assert_eq!(vault.findings().unwrap().missing, vec![record, login]);
}

#[test]
fn the_own_secrets_are_the_names_mimir_keeps_for_itself() {
    for name in OWN_SECRETS {
        let named = SecretId::new(name).expect("a usable name");
        assert!(is_own(&named));
        assert!(!may_leave_in_export(&named), "{name}");
    }
    assert!(!is_own(&kept()[0].0));
}

#[test]
fn a_write_that_broke_off_between_index_and_file_is_no_attack() {
    let place = tempfile::tempdir().unwrap();
    let vault = Vault::open(place.path());
    vault.set_up(&secret(MASTER)).unwrap();
    put_all(&vault);
    let (login, value) = kept().remove(0);
    let key = vault.key_in_memory().unwrap();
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
    // Written as the vault writes it: with the lock on its directory.
    {
        let turn = vault.turn().unwrap();
        vault
            .write_index(turn.held().unwrap(), &key, &head, &index)
            .unwrap();
    }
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
    // A link in the place of the vault: nothing is made, nothing is read,
    // and the refusal says so instead of a failure of the system (finding
    // L7 of the second review; it was `SecretError::Io` before).
    let linked = Vault::open(&link);
    assert_eq!(
        linked.set_up(&secret(MASTER)),
        Err(SecretError::PlaceRefused)
    );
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
    assert_eq!(vault.ways().map(|_| ()), Err(SecretError::PlaceRefused));
    assert_eq!(vault.kept().map(|_| ()), Err(SecretError::PlaceRefused));
}

#[test]
fn a_file_system_without_hard_links_is_said_as_such() {
    // Finding L7 of the second review: a new key keeps the old head by a
    // hard link, and a file system that makes none (FAT answers `EPERM`)
    // was a bare failure of the system. No such file system can be made
    // here without `sudo`, so the reading of the answer is tested.
    for errno in [
        rustix::io::Errno::PERM,
        rustix::io::Errno::OPNOTSUPP,
        rustix::io::Errno::NOSYS,
    ] {
        let error = std::io::Error::from_raw_os_error(errno.raw_os_error());
        assert_eq!(hard_link_refusal(error), SecretError::NoHardLinks);
    }
    for errno in [rustix::io::Errno::NOSPC, rustix::io::Errno::ACCESS] {
        let error = std::io::Error::from_raw_os_error(errno.raw_os_error());
        assert!(matches!(hard_link_refusal(error), SecretError::Io(_)));
    }
}

// The lock (`docs/SPEC.md`, "Selbstsperre des Tresors").

const HALF_AN_HOUR: Duration = Duration::from_secs(30 * 60);

/// A copy of a secret held outside the vault, as the agent of a login or
/// the password helper holds one: it says whether it was ended.
#[derive(Default)]
struct MadeUpCopy {
    ended: AtomicBool,
}

impl HeldCopy for MadeUpCopy {
    fn end(&self) {
        self.ended.store(true, Ordering::SeqCst);
    }
}

impl MadeUpCopy {
    fn was_ended(&self) -> bool {
        self.ended.swap(false, Ordering::SeqCst)
    }
}

fn weak_copy(copy: &Arc<MadeUpCopy>) -> Weak<dyn HeldCopy> {
    let weak: Weak<MadeUpCopy> = Arc::downgrade(copy);
    weak
}

#[test]
fn the_open_vault_locks_after_its_time_without_use_and_a_locked_one_has_no_time() {
    let place = tempfile::tempdir().unwrap();
    let vault = Vault::open(place.path());
    vault.set_up(&secret(MASTER)).unwrap();
    let opened = Instant::now();

    assert!(!vault.idle_for(opened, HALF_AN_HOUR));
    let left = vault.locks_in(opened, HALF_AN_HOUR).unwrap();
    assert!(left > HALF_AN_HOUR - Duration::from_secs(60), "{left:?}");
    assert!(vault.idle_for(opened + HALF_AN_HOUR, HALF_AN_HOUR));
    assert_eq!(
        vault.locks_in(opened + 2 * HALF_AN_HOUR, HALF_AN_HOUR),
        Some(Duration::ZERO)
    );

    vault.lock();
    assert_eq!(vault.locks_in(opened, HALF_AN_HOUR), None);
    assert!(!vault.idle_for(opened + 10 * HALF_AN_HOUR, HALF_AN_HOUR));
}

#[test]
fn use_starts_the_time_anew_and_looking_does_not() {
    let place = tempfile::tempdir().unwrap();
    let vault = Vault::open(place.path());
    vault.set_up(&secret(MASTER)).unwrap();
    put_all(&vault);
    let (login, _) = kept().remove(0);
    // Every use so far was at or before this moment.
    let before = Instant::now();
    let over = |vault: &Vault| vault.locks_in(before + HALF_AN_HOUR, HALF_AN_HOUR);
    assert_eq!(over(&vault), Some(Duration::ZERO));

    // Looking at the vault is no use: its state, its ways, what it keeps,
    // what its index found, the key Mimir checks its own data with.
    std::thread::sleep(Duration::from_millis(20));
    let _ = vault.state();
    vault.ways().unwrap();
    vault.kept().unwrap();
    vault.findings().unwrap();
    vault.purpose_key("approval rules").unwrap();
    let _ = vault.master_wait();
    assert_eq!(over(&vault), Some(Duration::ZERO));

    // A secret read for a login is.
    vault.get(&login).unwrap().unwrap();
    assert!(over(&vault) > Some(Duration::ZERO));

    // So are a write, a deletion and an unlock, each by itself.
    let uses: [&dyn Fn(&Vault); 3] = [
        &|vault: &Vault| vault.put(&login, &secret("made-up-login-2")).unwrap(),
        &|vault: &Vault| assert_eq!(vault.delete(&login), Ok(true)),
        &|vault: &Vault| {
            vault.lock();
            vault.unlock(&secret(MASTER)).unwrap();
        },
    ];
    for use_it in uses {
        let before = Instant::now();
        std::thread::sleep(Duration::from_millis(20));
        use_it(&vault);
        assert!(
            vault.locks_in(before + HALF_AN_HOUR, HALF_AN_HOUR) > Some(Duration::ZERO),
            "a use starts the time anew"
        );
    }
}

#[test]
fn a_lock_wipes_the_key_the_answers_and_every_copy_that_is_held() {
    let place = tempfile::tempdir().unwrap();
    let vault = Vault::open(&place.path().join("vault"));
    vault.set_up(&secret(MASTER)).unwrap();
    add_key(&vault, 1);
    for answer in new_key_answers(&vault, None) {
        vault.keep_answer(answer);
    }
    assert_eq!(vault.answered().len(), 1);
    let copy = Arc::new(MadeUpCopy::default());
    let helper = Arc::new(MadeUpCopy::default());
    vault.hold(weak_copy(&copy));
    vault.tell_on_lock(weak_copy(&helper));

    vault.lock();
    assert!(vault.key().is_none());
    assert!(!vault.is_open());
    assert!(vault.answered().is_empty());
    assert!(vault.answers().is_empty());
    assert_eq!(vault.locks_in(Instant::now(), HALF_AN_HOUR), None);
    assert!(copy.was_ended(), "the copy a login held is wiped");
    assert!(helper.was_ended(), "the helper is told");

    // The next lock tells the helper again; the copy was ended once and is
    // forgotten.
    vault.unlock(&secret(MASTER)).unwrap();
    vault.lock();
    assert!(!copy.was_ended());
    assert!(helper.was_ended());

    // A copy handed to a vault that is locked already ends at once.
    let late = Arc::new(MadeUpCopy::default());
    vault.hold(weak_copy(&late));
    assert!(late.was_ended());

    // The end of the vault locks it as well.
    vault.unlock(&secret(MASTER)).unwrap();
    let last = Arc::new(MadeUpCopy::default());
    vault.hold(weak_copy(&last));
    vault.destroy().unwrap();
    assert!(last.was_ended());
    assert!(helper.was_ended());
}

/// A clock of the tests for the count of wrong master passwords, in
/// seconds since the Unix epoch, and a way to move it.
fn test_clock() -> (
    Arc<AtomicU64>,
    impl Fn() -> u64 + Clone + Send + Sync + 'static,
) {
    let now = Arc::new(AtomicU64::new(1_800_000_000));
    let read = {
        let now = Arc::clone(&now);
        move || now.load(Ordering::SeqCst)
    };
    (now, read)
}

/// Finding R5 of the audit of robustness: the wait after wrong master
/// passwords counted by the clock of the day alone, and whoever set that
/// clock ahead ended it. For what this run saw, the clock that cannot be
/// set counts beside it. No real time has to pass: the wait here is an
/// hour, and the test only looks that it is still there.
///
/// Fails without `.max(self.steady_wait())` in `master_attempt` and in
/// `master_wait`.
#[test]
fn a_clock_set_ahead_does_not_end_the_wait_for_wrong_master_passwords_of_this_run() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let (now, clock) = test_clock();
    let vault = Vault::open_with_clock_beside_the_steady_one(&directory, clock);
    vault.set_up(&secret(MASTER)).unwrap();
    vault.lock();
    // One wrong one short of the limit, kept as counted before; the next
    // wrong one reaches it and closes the way for an hour.
    vault.keep_attempts(Attempts {
        failed: CLOSED_AT - 1,
        last: 0,
    });
    assert_eq!(
        vault.unlock(&secret(NOT_THE_MASTER)),
        Err(SecretError::Wrong)
    );
    assert_eq!(vault.master_wait().seconds, CLOSED_SECONDS);

    // The clock of the day is set two hours ahead.
    now.fetch_add(2 * CLOSED_SECONDS, Ordering::SeqCst);

    let left = vault.master_wait().seconds;
    assert!(left > 0 && left <= CLOSED_SECONDS, "{left}");
    assert!(matches!(
        vault.unlock(&secret(MASTER)),
        Err(SecretError::TryLater { .. })
    ));
    assert_eq!(vault.state(), VaultState::Locked);
}

#[test]
fn wrong_master_passwords_make_the_next_try_wait_and_the_wait_survives_a_restart() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let (now, clock) = test_clock();
    let vault = Vault::open_with_clock(&directory, clock.clone());
    vault.set_up(&secret(MASTER)).unwrap();
    vault.lock();
    let wrong = secret(NOT_THE_MASTER);

    // Room for typing errors: no wait.
    for _ in 0..FREE_TRIES {
        assert_eq!(vault.unlock(&wrong), Err(SecretError::Wrong));
    }
    assert_eq!(
        vault.master_wait(),
        MasterWait {
            failed: FREE_TRIES,
            seconds: 0,
            closed: false
        }
    );
    // One more: the next try waits.
    assert_eq!(vault.unlock(&wrong), Err(SecretError::Wrong));
    assert_eq!(vault.master_wait().seconds, FIRST_WAIT_SECONDS);
    // Refused before any work is done with it, the right one too.
    let try_later = Err(SecretError::TryLater {
        seconds: FIRST_WAIT_SECONDS,
    });
    assert_eq!(vault.unlock(&secret(MASTER)), try_later);
    assert_eq!(vault.proves_master(&secret(MASTER)), try_later);
    assert_eq!(vault.state(), VaultState::Locked);

    // Another run on the same directory knows the count and the wait.
    drop(vault);
    let next = Vault::open_with_clock(&directory, clock.clone());
    assert_eq!(
        next.master_wait(),
        MasterWait {
            failed: FREE_TRIES + 1,
            seconds: FIRST_WAIT_SECONDS,
            closed: false
        }
    );
    assert_eq!(next.unlock(&secret(MASTER)), try_later);

    // The wait doubles with every wrong one.
    let mut waited = FIRST_WAIT_SECONDS;
    for _ in 0..3 {
        now.fetch_add(waited, Ordering::SeqCst);
        assert_eq!(next.unlock(&wrong), Err(SecretError::Wrong));
        assert_eq!(next.master_wait().seconds, 2 * waited);
        waited *= 2;
    }
    // Once it is over, the right one opens and the count is gone.
    now.fetch_add(waited, Ordering::SeqCst);
    assert_eq!(next.unlock(&secret(MASTER)), Ok(()));
    assert_eq!(next.master_wait(), MasterWait::default());
    assert!(!directory.join(ATTEMPTS).exists());
}

#[test]
fn the_waits_double_up_to_five_minutes_and_close_the_way_for_an_hour_at_the_limit() {
    for failed in 0..=FREE_TRIES {
        assert_eq!(wait_after(failed), 0, "{failed}");
    }
    let doubling: Vec<u64> = (FREE_TRIES + 1..FREE_TRIES + 10).map(wait_after).collect();
    assert_eq!(doubling, [2, 4, 8, 16, 32, 64, 128, 256, 300]);
    for failed in FREE_TRIES + 9..CLOSED_AT {
        assert_eq!(wait_after(failed), LONGEST_WAIT_SECONDS, "{failed}");
    }
    for failed in [CLOSED_AT, CLOSED_AT + 1, u32::MAX] {
        assert_eq!(wait_after(failed), CLOSED_SECONDS, "{failed}");
    }
}

#[test]
fn at_the_limit_the_master_password_waits_an_hour_and_a_hardware_key_still_opens() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let (now, clock) = test_clock();
    let vault = Vault::open_with_clock(&directory, clock);
    vault.set_up(&secret(MASTER)).unwrap();
    let key = add_key(&vault, 1);
    vault.lock();
    // As many wrong ones as the limit, as the file of an earlier run says.
    let at = now.load(Ordering::SeqCst);
    vault.keep_attempts(Attempts {
        failed: CLOSED_AT,
        last: at,
    });
    assert_eq!(
        vault.master_wait(),
        MasterWait {
            failed: CLOSED_AT,
            seconds: CLOSED_SECONDS,
            closed: true
        }
    );
    let closed = Err(SecretError::TryLater {
        seconds: CLOSED_SECONDS,
    });
    assert_eq!(vault.unlock(&secret(MASTER)), closed);
    assert_eq!(
        vault.change_master_password(&secret(MASTER), &secret(NEW_MASTER), &[]),
        closed
    );

    // Nobody locks the owner out by typing wrong passwords: the hardware
    // key opens, and that is the end of the count.
    let question = vault.key_question(&key.id).unwrap();
    vault.unlock_with_key(&key.id, &ask(&question)).unwrap();
    assert_eq!(vault.master_wait(), MasterWait::default());
    vault.lock();

    // Never for good: an hour later the master password is tried again.
    vault.keep_attempts(Attempts {
        failed: CLOSED_AT + 7,
        last: at,
    });
    now.fetch_add(CLOSED_SECONDS - 1, Ordering::SeqCst);
    assert_eq!(
        vault.unlock(&secret(MASTER)),
        Err(SecretError::TryLater { seconds: 1 })
    );
    now.fetch_add(1, Ordering::SeqCst);
    assert_eq!(vault.unlock(&secret(MASTER)), Ok(()));
    vault.lock();

    // A last wrong one in the future (a clock set back) waits no longer
    // than the wait itself, and then it is over.
    let at = now.load(Ordering::SeqCst);
    vault.keep_attempts(Attempts {
        failed: CLOSED_AT,
        last: at + 10 * CLOSED_SECONDS,
    });
    assert_eq!(vault.master_wait().seconds, CLOSED_SECONDS);
    now.fetch_add(CLOSED_SECONDS, Ordering::SeqCst);
    assert_eq!(vault.unlock(&secret(MASTER)), Ok(()));
}

#[test]
fn a_count_that_is_no_count_closes_the_way_for_a_while_and_not_for_good() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let (now, clock) = test_clock();
    let vault = Vault::open_with_clock(&directory, clock);
    vault.set_up(&secret(MASTER)).unwrap();
    vault.lock();
    std::fs::write(directory.join(ATTEMPTS), "not a count").unwrap();

    assert_eq!(
        vault.master_wait(),
        MasterWait {
            failed: CLOSED_AT,
            seconds: CLOSED_SECONDS,
            closed: true
        }
    );
    now.fetch_add(CLOSED_SECONDS, Ordering::SeqCst);
    assert_eq!(vault.unlock(&secret(MASTER)), Ok(()));
    assert!(!directory.join(ATTEMPTS).exists());
}

/// Finding L4 of the third review: a file of the count that is no count
/// closes the way of the master password, and whoever can write the
/// user's files can do that again and again. That cannot be told from the
/// user's own count, but it is never silent: the core is told every time,
/// and writes it into the log. A count beyond the limit is read as the
/// limit. Before, nobody was told, and the page showed the number in the
/// file.
#[test]
fn a_count_that_is_no_count_is_told_every_time_and_a_huge_one_is_the_limit() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let (_now, clock) = test_clock();
    let vault = Vault::open_with_clock(&directory, clock);
    let told = Arc::new(AtomicUsize::new(0));
    {
        let told = Arc::clone(&told);
        vault.when_attempts_are_damaged(Box::new(move || {
            told.fetch_add(1, Ordering::SeqCst);
        }));
    }
    vault.set_up(&secret(MASTER)).unwrap();
    vault.lock();

    std::fs::write(directory.join(ATTEMPTS), "not a count").unwrap();
    assert!(vault.master_wait().closed);
    assert_eq!(told.load(Ordering::SeqCst), 1);
    // Written back as a count: read again, it is no new finding.
    assert!(vault.master_wait().closed);
    assert_eq!(told.load(Ordering::SeqCst), 1);
    // Written again by somebody: told again.
    std::fs::write(directory.join(ATTEMPTS), "{").unwrap();
    assert!(vault.master_wait().closed);
    assert_eq!(told.load(Ordering::SeqCst), 2);

    std::fs::write(
        directory.join(ATTEMPTS),
        format!("{{\"failed\":{},\"last\":0}}", u32::MAX),
    )
    .unwrap();
    assert_eq!(vault.master_wait().failed, CLOSED_AT);
}

#[test]
fn every_wrong_master_password_is_counted_and_told_by_whatever_way_it_came() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let (_now, clock) = test_clock();
    let vault = Vault::open_with_clock(&directory, clock);
    let told = Arc::new(AtomicUsize::new(0));
    {
        let told = Arc::clone(&told);
        vault.when_master_is_wrong(Box::new(move || {
            told.fetch_add(1, Ordering::SeqCst);
        }));
    }
    vault.set_up(&secret(MASTER)).unwrap();
    add_key(&vault, 1);
    let wrong = secret(NOT_THE_MASTER);

    // To open, as a proof, as the old one of a change, as the proof of a
    // new key.
    assert_eq!(vault.proves_master(&wrong), Err(SecretError::Wrong));
    assert_eq!(
        vault.change_master_password(&wrong, &secret(NEW_MASTER), &[]),
        Err(SecretError::Wrong)
    );
    let answers = new_key_answers(&vault, None);
    let proofs = Proofs {
        master: Some(&wrong),
        keys: &answers,
    };
    let way = vault.ways().unwrap()[1].id.clone();
    let master_way = vault.ways().unwrap()[0].id.clone();
    assert_ne!(way, master_way);
    // A key is removed only with the master password: wrong here.
    let removed = vault.remove_way(&way, &proofs);
    assert_eq!(removed, Err(SecretError::Wrong));
    vault.lock();
    assert_eq!(vault.unlock(&wrong), Err(SecretError::Wrong));
    assert_eq!(told.load(Ordering::SeqCst), 4);
    assert_eq!(vault.master_wait().failed, 4);

    // A right one is not told, and a refusal to try is no wrong one.
    vault.keep_attempts(Attempts {
        failed: CLOSED_AT,
        last: (vault.wall)(),
    });
    assert!(matches!(
        vault.unlock(&secret(MASTER)),
        Err(SecretError::TryLater { .. })
    ));
    assert_eq!(told.load(Ordering::SeqCst), 4);
    vault.keep_attempts(Attempts::default());
    vault.unlock(&secret(MASTER)).unwrap();
    assert_eq!(told.load(Ordering::SeqCst), 4);
}

// The second review of the vault: two runs of Mimir on one vault (M4),
// notes of deletions (L1, L2), a new key that neither proves itself nor
// can be undone (L3), and a vault on hardware keys alone (L4).

#[test]
fn a_second_vault_on_the_same_directory_waits_while_the_first_holds_it() {
    let place = tempfile::tempdir().unwrap();
    let first = Vault::open(place.path());
    first.set_up(&secret(MASTER)).unwrap();
    put_all(&first);
    // Another run of Mimir: a vault of its own on the same directory.
    let second = Arc::new(Vault::open(place.path()));
    second.unlock(&secret(MASTER)).unwrap();

    // The first holds its turn, as it does for as long as it writes a new
    // key or reads the head it decides on.
    let turn = first.turn().unwrap();
    assert!(turn.held().is_ok());
    let written = Arc::new(AtomicBool::new(false));
    let writer = {
        let (second, written) = (second.clone(), written.clone());
        std::thread::spawn(move || {
            let (login, _) = kept().remove(0);
            let put = second.put(&login, &secret("made-up-login-changed"));
            written.store(true, Ordering::SeqCst);
            put
        })
    };
    std::thread::sleep(Duration::from_millis(300));
    // Before, the turn kept out only the threads of its own run: the
    // second wrote its index at once, over whatever the first was about
    // to write.
    assert!(
        !written.load(Ordering::SeqCst),
        "the second run wrote while the first held the vault"
    );
    drop(turn);
    writer.join().unwrap().unwrap();
    assert!(written.load(Ordering::SeqCst));

    // The first reads what the second wrote, and index and files agree.
    let (login, _) = kept().remove(0);
    assert_eq!(
        first.get(&login).unwrap().unwrap().expose(),
        b"made-up-login-changed"
    );
    assert!(first.findings().unwrap().is_clean());
}

/// Reading, changing and writing is one turn (`Vault::change_quietly`): what
/// another run writes meanwhile comes after it, and is not lost. Fails if the
/// turn is let go between the read and the write.
#[test]
fn a_change_holds_its_turn_from_the_read_to_the_write() {
    let place = tempfile::tempdir().unwrap();
    let first = Vault::open(place.path());
    first.set_up(&secret(MASTER)).unwrap();
    let name = id(crate::limits::register::LIMITS_NAME);
    let asked = Cell::new(0);
    let more = |before: Option<&Secret>, word: &str| {
        let mut text = before.map_or_else(Vec::new, |before| before.expose().to_vec());
        text.extend_from_slice(word.as_bytes());
        Some(Secret::new(text))
    };
    assert_eq!(
        first.change_quietly(&name, &mut |before| {
            assert!(before.is_none());
            more(before, "a")
        }),
        Ok(true)
    );
    let second = Arc::new(Vault::open(place.path()));
    second.unlock(&secret(MASTER)).unwrap();
    let mut other = None;
    let changed = first.change_quietly(&name, &mut |before| {
        asked.set(asked.get() + 1);
        let (second, name) = (second.clone(), name.clone());
        let (tell, told) = std::sync::mpsc::channel();
        other = Some(std::thread::spawn(move || {
            let changed = second.change_quietly(&name, &mut |before| more(before, "c"));
            let _ = tell.send(());
            changed
        }));
        assert!(
            told.recv_timeout(Duration::from_millis(300)).is_err(),
            "the other run wrote between the read and the write"
        );
        more(before, "b")
    });
    assert_eq!(changed, Ok(true));
    assert_eq!(other.unwrap().join().unwrap(), Ok(true));
    assert_eq!(asked.get(), 1);
    let kept = first.get_quietly(&name).unwrap().unwrap();
    assert_eq!(kept.expose(), b"abc");

    // Nothing made of it: nothing written.
    assert_eq!(first.change_quietly(&name, &mut |_| None), Ok(false));
    // One of Mimir's own that is gone is not made anew over the loss.
    std::fs::remove_file(place.path().join(ENTRIES).join(name.file_name())).unwrap();
    let over_the_loss = first.change_quietly(&name, &mut |_| panic!("asked over a loss"));
    assert_eq!(over_the_loss, Err(SecretError::Damaged));
    first.lock();
    let locked = first.change_quietly(&name, &mut |_| panic!("asked while locked"));
    assert_eq!(locked, Err(SecretError::Locked));
}

/// Finding M2 of the review of 26 December 2026: the third step of a write,
/// which only tidies the index, fails. The secret is in its place and counts,
/// so the write has happened: a yes that was called refused would hold, in
/// this run and in the next.
///
/// Fails if `Vault::put_listed` answers with the error of its last step.
#[test]
fn a_write_whose_last_step_fails_is_told_as_what_the_vault_reads() {
    use crate::limits::register::{Kept, Register};
    use crate::limits::{level, Give, Limits, Place, Shown, Take};
    use mimir_proto::control::Level;
    let place = tempfile::tempdir().unwrap();
    let vault = Arc::new(Vault::open(place.path()));
    vault.set_up(&secret(MASTER)).unwrap();
    let shown = Shown {
        place: Place {
            profile: None,
            session: "pane-1".to_owned(),
        },
        made: Some(1),
        ours: true,
        by_profile: std::collections::BTreeSet::new(),
    };
    let register = Register::new(Arc::new(crate::seal::VaultSeals::new(vault.clone())));
    register.make(&Limits::default(), false).unwrap();
    register
        .take(&Take::AtMost(shown.clone(), Level::Read))
        .unwrap();
    let highest = |vault: &Arc<Vault>| {
        let register = Register::new(Arc::new(crate::seal::VaultSeals::new(vault.clone())));
        match register.read(true) {
            Kept::Is(limits) => level(Some(&limits), &[], &shown),
            other => panic!("it reads: {other:?}"),
        }
    };
    assert_eq!(highest(&vault), Level::Read);

    vault.fault.fail_the_last_step();
    let give = Give::Level(shown.place.clone(), Level::Run);
    let told = register.give(&give, register.moment());
    assert_eq!(highest(&vault), Level::Run, "the file is in its place");
    assert_eq!(told, Ok(()), "and that is what is said");
    // The next run reads the same, and nothing is taken for an attack.
    let next = Arc::new(Vault::open(place.path()));
    next.unlock(&secret(MASTER)).unwrap();
    assert_eq!(highest(&next), Level::Run);
    register.take(&Take::HookAsks).unwrap();
    register
        .take(&Take::AtMost(shown.clone(), Level::Write))
        .unwrap();
    assert_eq!(highest(&next), Level::Write);
}

#[test]
fn a_run_whose_key_another_run_replaced_is_locked_and_opens_with_the_new_one() {
    let place = tempfile::tempdir().unwrap();
    let first = Vault::open(place.path());
    first.set_up(&secret(MASTER)).unwrap();
    put_all(&first);
    let second = Vault::open(place.path());
    second
        .change_master_password(&secret(MASTER), &secret(NEW_MASTER), &[])
        .unwrap();

    // The first still holds the old key, which opens nothing of the new
    // vault. Before, it stayed open and called every secret damaged (and
    // a removal of a way with it failed the same way).
    let (login, value) = kept().remove(0);
    assert_eq!(first.get(&login).map(|_| ()), Err(SecretError::Locked));
    assert!(!first.is_open());
    assert_eq!(first.put(&login, &secret(value)), Err(SecretError::Locked));
    // Opened again, with the new master password, it has the new key.
    first.unlock(&secret(NEW_MASTER)).unwrap();
    reads_all(&first);
    assert!(first.findings().unwrap().is_clean());
}

#[test]
fn a_deletion_while_locked_that_is_taken_in_is_told() {
    let place = tempfile::tempdir().unwrap();
    let vault = Vault::open(place.path());
    vault.set_up(&secret(MASTER)).unwrap();
    put_all(&vault);
    let told = Arc::new(AtomicUsize::new(0));
    {
        let told = told.clone();
        vault.when_deletions_are_taken_in(Box::new(move || {
            told.fetch_add(1, Ordering::SeqCst);
        }));
    }
    let (jump, _) = kept().remove(1);

    // Whoever can write the files leaves a note while the vault is
    // locked: an empty file, as Mimir's own notes are.
    vault.lock();
    std::fs::write(place.path().join(ENTRIES).join(gone_note(&jump)), b"").unwrap();
    vault.unlock(&secret(MASTER)).unwrap();
    assert_eq!(
        vault.findings().unwrap().deleted_while_locked,
        vec![jump.clone()]
    );
    assert_eq!(told.load(Ordering::SeqCst), 0, "named, not taken in yet");

    // The next write of the index takes it in: the file goes, and that is
    // told (the core writes it into the log). Before, the finding was gone
    // with that write and nothing said that a secret had been removed.
    let (login, value) = kept().remove(0);
    vault.put(&login, &secret(value)).unwrap();
    assert_eq!(told.load(Ordering::SeqCst), 1);
    assert!(!place.path().join(ENTRIES).join(jump.file_name()).exists());
    assert_eq!(vault.findings(), Ok(Findings::default()));
    // Nothing more to take in: nothing more is told.
    vault.put(&login, &secret(value)).unwrap();
    assert_eq!(told.load(Ordering::SeqCst), 1);
}

#[test]
fn a_note_that_does_not_go_refuses_a_new_write_of_its_secret() {
    let place = tempfile::tempdir().unwrap();
    let vault = Vault::open(place.path());
    vault.set_up(&secret(MASTER)).unwrap();
    put_all(&vault);
    let (jump, _) = kept().remove(1);
    let note = place.path().join(ENTRIES).join(gone_note(&jump));

    // Something stands under the name of a note that no removal of a file
    // takes away. (A note whose removal failed after it was taken in is
    // the same: it stays where the next write of its secret meets it.)
    std::fs::create_dir(&note).unwrap();
    std::fs::write(note.join("inside"), b"").unwrap();
    // Before, the write was taken and then read back as nothing: the note
    // made it one deleted while locked, and a note that is a file had the
    // next write of the index remove it.
    assert!(matches!(
        vault.put(&jump, &secret("made-up-jump-changed")),
        Err(SecretError::Io(_))
    ));

    // Nothing of the refused write was written.
    std::fs::remove_dir_all(&note).unwrap();
    reads_all(&vault);
    assert!(vault.findings().unwrap().is_clean());
    // With nothing in the way the write is taken.
    vault.put(&jump, &secret("made-up-jump-changed")).unwrap();
    assert_eq!(
        vault.get(&jump).unwrap().unwrap().expose(),
        b"made-up-jump-changed"
    );
}

#[test]
fn a_new_key_that_neither_proves_itself_nor_can_be_undone_locks_the_vault() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Vault::open(&directory);
    vault.set_up(&secret(MASTER)).unwrap();
    put_all(&vault);

    vault.fault.leave_unproved();
    assert_eq!(
        vault.change_master_password(&secret(MASTER), &secret(NEW_MASTER), &[]),
        Err(SecretError::NewKeyUnproved)
    );
    // Before, an error with the new head on disk and the old key in
    // memory: the vault stayed open and called every secret damaged.
    assert_eq!(vault.state(), VaultState::Locked);
    let (login, _) = kept().remove(0);
    assert_eq!(vault.get(&login).map(|_| ()), Err(SecretError::Locked));
    // The backup of the old head is still beside the new one.
    let left = beside_the_head(&directory);
    assert!(left.iter().any(|name| name.ends_with(".old")), "{left:?}");

    // What stands is the new vault (whole here: only its proof was made
    // to fail), and the new master password opens it.
    let next = Vault::open(&directory);
    next.unlock(&secret(NEW_MASTER)).unwrap();
    reads_all(&next);
    assert!(next.findings().unwrap().is_clean());
}

/// A vault with the master password, two made-up keys and the secrets of
/// the tests; the id of the way of the master password and the two keys.
fn vault_with_two_keys(directory: &Path) -> (Vault, String, Way, Way) {
    let vault = Vault::open(directory);
    vault.set_up(&secret(MASTER)).unwrap();
    put_all(&vault);
    let first = add_key(&vault, 1);
    let second = add_key(&vault, 2);
    let password = vault.ways().unwrap()[0].id.clone();
    assert_eq!(vault.ways().unwrap()[0].kind, WayKind::MasterPassword);
    (vault, password, first, second)
}

#[test]
fn a_vault_on_keys_alone_keeps_the_old_one_until_a_key_has_opened_the_new_one() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let (vault, password, first, _second) = vault_with_two_keys(&directory);

    let answers = new_key_answers(&vault, Some(&password));
    let proofs = Proofs {
        master: None,
        keys: &answers,
    };
    vault.remove_way(&password, &proofs).unwrap();
    let new_entries = head_on_disk(&directory).entries_name().to_owned();
    assert_ne!(new_entries, ENTRIES);
    // Before, the old entries and the backup of the old head were gone as
    // soon as the new vault had read back from memory's answers.
    let left = beside_the_head(&directory);
    assert!(left.contains(&ENTRIES.to_owned()), "{left:?}");
    assert!(left.iter().any(|name| name.ends_with(".old")), "{left:?}");

    // A key opens the new vault: now the old one goes.
    vault.lock();
    let question = vault.key_question(&first.id).unwrap();
    vault.unlock_with_key(&first.id, &ask(&question)).unwrap();
    reads_all(&vault);
    assert_eq!(beside_the_head(&directory), [new_entries]);
}

#[test]
fn keys_that_do_not_answer_again_as_they_did_for_a_new_key_lose_no_secret() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let (vault, password, first, second) = vault_with_two_keys(&directory);

    // Both keys answered the new salts with what they will not answer
    // again (as a key does that answers one way with its PIN and another
    // without): the new vault proves itself all the same, from memory.
    let answers: Vec<KeyAnswer> = vault
        .questions_for_new_key(Some(&password))
        .unwrap()
        .into_iter()
        .map(|(way, question)| KeyAnswer {
            way: way.id,
            answer: made_up_answer(0xEE, &question.salt),
            salt: question.salt,
        })
        .collect();
    let proofs = Proofs {
        master: None,
        keys: &answers,
    };
    vault.remove_way(&password, &proofs).unwrap();
    vault.lock();
    for way in [&first, &second] {
        let question = vault.key_question(&way.id).unwrap();
        assert_eq!(
            vault.unlock_with_key(&way.id, &ask(&question)),
            Err(SecretError::Wrong)
        );
    }

    // The old vault is still there. Its head put back by hand, the keys
    // open it with the salts they were asked before, and every secret is
    // in it. Before, the old entries were removed with the new key, and
    // every secret was lost.
    let backup = beside_the_head(&directory)
        .into_iter()
        .find(|name| name.ends_with(".old"))
        .expect("the backup of the old head");
    std::fs::rename(directory.join(&backup), directory.join(HEAD)).unwrap();
    let back = Vault::open(&directory);
    let question = back.key_question(&first.id).unwrap();
    back.unlock_with_key(&first.id, &ask(&question)).unwrap();
    reads_all(&back);
}

// The second version of the lock on the directory (23 December 2026): no
// Argon2id under the lock, a blocking wait with a bound, and a key made
// for a head that changed before the lock is made anew.

#[test]
fn no_lock_on_the_directory_is_held_while_a_key_is_made_from_a_master_password() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Vault::open(&directory);
    vault.set_up(&secret(MASTER)).unwrap();
    put_all(&vault);
    vault.lock();

    // Just before each Argon2id, another run takes the lock on the
    // directory and lets it go again. Before, the key was made with the
    // lock held, and the other run waited for all of it (a new master
    // password: two keys in a row).
    let free = Arc::new(std::sync::Mutex::new(Vec::new()));
    {
        let (directory, free) = (directory.clone(), free.clone());
        vault.fault.when_deriving(move || {
            let taken = VaultLock::take_within(&directory, Duration::from_millis(500));
            free.lock().unwrap().push(matches!(taken, Ok(Some(_))));
        });
    }
    vault.unlock(&secret(MASTER)).unwrap();
    vault
        .change_master_password(&secret(MASTER), &secret(NEW_MASTER), &[])
        .unwrap();
    // One key to open; the old and the new master password to change it.
    assert_eq!(*free.lock().unwrap(), [true, true, true]);

    // And what was done under the lock is whole.
    reads_all(&vault);
    let next = Vault::open(&directory);
    next.unlock(&secret(NEW_MASTER)).unwrap();
    reads_all(&next);
    assert!(next.findings().unwrap().is_clean());
}

#[test]
fn a_wait_for_the_lock_ends_when_it_is_let_go_and_at_its_bound_with_a_clear_error() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().to_owned();
    let held = VaultLock::take(&directory)
        .unwrap()
        .expect("a directory to lock");

    // The bound: then a reason of its own, not a word of the system. (A
    // short bound for the test; a turn waits `LOCK_WAIT`.)
    let began = Instant::now();
    assert!(matches!(
        VaultLock::take_within(&directory, Duration::from_millis(300)),
        Err(SecretError::Busy)
    ));
    let waited = began.elapsed();
    assert!(
        waited >= Duration::from_millis(300) && waited < Duration::from_secs(10),
        "{waited:?}"
    );

    // A waiter blocked in the lock has it as soon as the holder lets go:
    // no try now and then that a holder taking it again can slip past.
    let (taken, when) = std::sync::mpsc::channel();
    let waiter = {
        let directory = directory.clone();
        std::thread::spawn(move || {
            let lock = VaultLock::take_within(&directory, Duration::from_secs(30));
            let _ = taken.send(Instant::now());
            lock.map(|lock| lock.is_some())
        })
    };
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        when.try_recv().is_err(),
        "the waiter had the lock while it was held"
    );
    let let_go = Instant::now();
    drop(held);
    let got = when
        .recv_timeout(Duration::from_secs(10))
        .expect("the waiter got the lock");
    // Also no wait for the thread of the wait that gave up above: it got
    // the lock with nobody to hand it to, and let it go at once.
    assert!(
        got.duration_since(let_go) < Duration::from_secs(1),
        "{:?}",
        got.duration_since(let_go)
    );
    assert_eq!(waiter.join().unwrap(), Ok(true));
    // Nothing holds the directory any more.
    assert!(matches!(
        VaultLock::take_within(&directory, Duration::from_millis(500)),
        Ok(Some(_))
    ));
}

/// The threads of this process named as the waits for the lock are
/// (`/proc/self/task/*/comm`).
fn threads_waiting_for_a_lock() -> usize {
    std::fs::read_dir("/proc/self/task")
        .unwrap()
        .filter_map(|task| std::fs::read_to_string(task.ok()?.path().join("comm")).ok())
        .filter(|name| name.trim_end() == "vault-lock")
        .count()
}

/// Finding N12 of the fourth review: another program of the user's holds
/// the lock on the directory and never lets go. Every wait that gave up
/// left one more thread blocked in `flock`, with a handle, without end.
/// Now the next wait takes on the thread that is left, and there is one.
/// Runs against the code of before as well: there the count of the
/// threads grows by one per wait (twenty here).
#[test]
fn waits_for_a_lock_held_for_good_leave_no_more_threads_behind() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().to_owned();
    let held = VaultLock::take(&directory)
        .unwrap()
        .expect("a directory to lock");
    let before = threads_waiting_for_a_lock();
    for _ in 0..20 {
        assert!(matches!(
            VaultLock::take_within(&directory, Duration::from_millis(50)),
            Err(SecretError::Busy)
        ));
    }
    // Other tests of this program wait for locks of their own for a
    // moment; twenty left behind is what the code of before did.
    let after = threads_waiting_for_a_lock();
    assert!(after < before + 5, "{before} threads before, {after} after");

    // Let go: the lock is to be had again, and nothing waits any more.
    drop(held);
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        match VaultLock::take_within(&directory, Duration::from_millis(500)) {
            Ok(Some(_)) => break,
            _ if Instant::now() < until => std::thread::sleep(Duration::from_millis(20)),
            other => panic!(
                "the lock was not to be had again: {:?}",
                other.map(|lock| lock.is_some())
            ),
        }
    }
}

/// The same, by Mimir's own count: one thread in `flock` on the directory,
/// whatever the number of waits that gave up, and none once the holder
/// lets go; a wait that takes the thread on gets the lock the moment it is
/// let go.
#[test]
fn one_thread_at_most_waits_in_flock_on_a_directory_whose_lock_is_held() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().to_owned();
    let held = VaultLock::take(&directory)
        .unwrap()
        .expect("a directory to lock");
    assert_eq!(waiting_in_flock_on(&directory), (0, 0));
    for _ in 0..5 {
        assert!(matches!(
            VaultLock::take_within(&directory, Duration::from_millis(50)),
            Err(SecretError::Busy)
        ));
        // One thread, and nobody waits for it.
        assert_eq!(waiting_in_flock_on(&directory), (1, 1));
    }
    // A wait that takes it on is counted as waiting for it.
    let (taken, when) = std::sync::mpsc::channel();
    let waiter = {
        let directory = directory.clone();
        std::thread::spawn(move || {
            let lock = VaultLock::take_within(&directory, Duration::from_secs(30));
            let _ = taken.send(Instant::now());
            lock.map(|lock| lock.is_some())
        })
    };
    let until = Instant::now() + Duration::from_secs(10);
    while waiting_in_flock_on(&directory) != (1, 0) {
        assert!(
            Instant::now() < until,
            "{:?}",
            waiting_in_flock_on(&directory)
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let let_go = Instant::now();
    drop(held);
    let got = when
        .recv_timeout(Duration::from_secs(10))
        .expect("the waiter got the lock");
    assert!(got.duration_since(let_go) < Duration::from_secs(1));
    assert_eq!(waiter.join().unwrap(), Ok(true));
    assert_eq!(waiting_in_flock_on(&directory), (0, 0));
}

/// A vault in its own directory with the secrets of the tests, locked; and
/// the count of the rounds of [`Vault::after_deriving`], in which `between`
/// is called in the first round, after the keys are made and before the
/// lock is taken.
fn vault_changed_between(
    directory: &Path,
    between: impl FnOnce() + Send + 'static,
) -> (Vault, Arc<AtomicUsize>) {
    let vault = Vault::open(directory);
    vault.set_up(&secret(MASTER)).unwrap();
    put_all(&vault);
    vault.lock();
    let rounds = Arc::new(AtomicUsize::new(0));
    {
        let rounds = rounds.clone();
        let mut between = Some(between);
        vault.fault.when_before_lock(move || {
            rounds.fetch_add(1, Ordering::SeqCst);
            if let Some(between) = between.take() {
                between();
            }
        });
    }
    (vault, rounds)
}

#[test]
fn a_key_made_for_a_head_whose_ways_changed_before_the_lock_is_made_anew() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    // Between the key and the lock another run gives the vault a new key:
    // the same master password, under a new salt.
    let other = directory.clone();
    let (vault, rounds) = vault_changed_between(&directory, move || {
        Vault::open(&other)
            .change_master_password(&secret(MASTER), &secret(MASTER), &[])
            .unwrap();
    });
    vault.unlock(&secret(MASTER)).unwrap();
    // The key made for the old salt was not used: a second round made it
    // for the head as it is, and that key opens what is on disk.
    assert_eq!(rounds.load(Ordering::SeqCst), 2);
    reads_all(&vault);
    assert!(vault.findings().unwrap().is_clean());

    // The same for a new master password: nothing is written with what
    // was made for the old head.
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let other = directory.clone();
    let (vault, rounds) = vault_changed_between(&directory, move || {
        Vault::open(&other)
            .change_master_password(&secret(MASTER), &secret(MASTER), &[])
            .unwrap();
    });
    vault
        .change_master_password(&secret(MASTER), &secret(NEW_MASTER), &[])
        .unwrap();
    assert_eq!(rounds.load(Ordering::SeqCst), 2);
    let next = Vault::open(&directory);
    assert_eq!(next.unlock(&secret(MASTER)), Err(SecretError::Wrong));
    next.unlock(&secret(NEW_MASTER)).unwrap();
    reads_all(&next);
    assert!(next.findings().unwrap().is_clean());
}

#[test]
fn a_secret_written_while_a_key_was_made_costs_no_second_round_and_is_kept() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    // Another run writes a secret between the key and the lock: the head
    // has another index then, and the same ways.
    let (vault, rounds) = vault_changed_between(&directory, {
        let directory = directory.clone();
        move || {
            let other = Vault::open(&directory);
            other.unlock(&secret(MASTER)).unwrap();
            let (login, _) = kept().remove(0);
            other.put(&login, &secret("made-up-login-changed")).unwrap();
        }
    });
    vault
        .change_master_password(&secret(MASTER), &secret(NEW_MASTER), &[])
        .unwrap();
    // What the key was made from (the salt and the work of the way) did
    // not change: one round, and the new key carries the secret written.
    assert_eq!(rounds.load(Ordering::SeqCst), 1);
    let next = Vault::open(&directory);
    next.unlock(&secret(NEW_MASTER)).unwrap();
    let (login, _) = kept().remove(0);
    assert_eq!(
        next.get(&login).unwrap().unwrap().expose(),
        b"made-up-login-changed"
    );
    assert!(next.findings().unwrap().is_clean());
}
