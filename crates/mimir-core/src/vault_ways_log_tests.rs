//! Tests of what the log says of a change of the ways (`vault_ways_log.rs`).

use super::*;

// Fails if a change of the ways made while they read "changed" or
// "lost" has no word, if adding a key while they read "changed" is not
// the confirmation, or if a word is not one the log takes.
#[test]
fn a_change_while_the_ways_are_not_vouched_for_has_its_word() {
    assert_eq!(
        word_of(Some(WaysStand::Changed), Act::KeyAdded),
        Some(WAYS_CONFIRMED)
    );
    assert_eq!(
        word_of(Some(WaysStand::Changed), Act::NewKey),
        Some(CHANGED_WHILE_DIFFERING)
    );
    for act in [Act::KeyAdded, Act::NewKey] {
        assert_eq!(
            word_of(Some(WaysStand::Lost), act),
            Some(CHANGED_WHILE_LOST)
        );
        assert_eq!(word_of(Some(WaysStand::Same), act), None);
        assert_eq!(word_of(Some(WaysStand::Interrupted), act), None);
        assert_eq!(word_of(None, act), None);
    }
    for word in WORDS {
        assert!(crate::audit::VAULT_ACTIONS.contains(&word), "{word}");
    }
}

// Fails if an answer of the hardware key that held the request back or
// refused it is taken for a change that was made: the log would say that
// the user confirmed the ways although nothing happened.
#[test]
fn a_key_that_was_held_or_refused_changed_nothing() {
    let refused = [
        Response::KeyHeld {
            why: mimir_proto::KeyHeld::Reserve,
            tries: None,
        },
        Response::KeyRefused {
            why: mimir_proto::KeyRefusal::WrongPin,
            tries: Some(5),
        },
    ];
    for answer in refused {
        assert!(is_refusal(&answer), "{answer:?}");
    }
    assert!(!is_refusal(&Response::Done));
}

// Finding L1 of the review of `ea61f7d0`. Two requests give the vault a new key,
// and the second one begins before the first has read what its key gave up.
// Fails if `around` drops what is there when it begins (`take_new_key_note`
// before the change), or if a second note takes the place of the first
// (`Vault::new_key_notes`): the word was never written.
#[test]
fn what_another_new_key_said_is_written_by_whoever_comes_first() {
    use crate::secrets::Secret;
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Vault::open(&directory);
    let master = Secret::new(b"not-a-real-master-password".to_vec());
    let next = Secret::new(b"not-another-real-master-password".to_vec());
    vault.set_up(&master).unwrap();
    let answer = Secret::new(vec![1; 32]);
    vault
        .add_hardware_key("Key", &[0xC0, 1], [1; 32], &answer)
        .unwrap();
    // Somebody strikes the key out of the head.
    let head = directory.join("vault.json");
    let text = std::fs::read_to_string(&head).unwrap();
    let mut struck: serde_json::Value = serde_json::from_str(&text).unwrap();
    struck["ways"].as_array_mut().unwrap().pop();
    std::fs::write(&head, struck.to_string()).unwrap();
    assert_eq!(vault.ways_stand(), Ok(WaysStand::Changed));

    let log = SecurityLog::open(&place.path().join("audit"));
    vault.change_master_password(&master, &next, &[]).unwrap();
    around(Some(&vault), &log, Act::NewKey, || {
        vault.change_master_password(&next, &master, &[]).unwrap();
        Response::Done
    });
    let read = log.log().unwrap().recent(10).unwrap();
    let words: Vec<_> = read.entries.into_iter().map(|entry| entry.tool).collect();
    assert_eq!(words, [CHANGED_WHILE_DIFFERING]);
    assert!(vault.take_new_key_note().is_none(), "told once");
}

// Finding L2 of the review of `ea61f7d0`: the run ends between the new key
// and the log. Fails if the next opening does not write what was given up
// (`left_unsaid`, called by `vault_changes::opened`), writes it twice, or if
// `around` leaves behind what it has written.
#[test]
fn what_a_new_key_gave_up_is_said_by_the_next_opening_and_once() {
    use crate::secrets::{Secret, SecretId, SecretSource};
    use crate::vault_changes::{opened, VaultChange};
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let master = Secret::new(b"not-a-real-master-password".to_vec());
    let next = Secret::new(b"not-another-real-master-password".to_vec());
    let marks = SecretId::new(crate::record::ISOLATION_MARKS).unwrap();
    let log = SecurityLog::open(&place.path().join("audit"));
    let words = || {
        let read = log.log().unwrap().recent(20).unwrap();
        let words = read.entries.into_iter().map(|entry| entry.tool);
        words.collect::<Vec<_>>()
    };
    let lose_the_marks = |vault: &Vault| {
        vault
            .put(&marks, &Secret::new(b"made up".to_vec()))
            .unwrap();
        let text = std::fs::read_to_string(directory.join("vault.json")).unwrap();
        let head: serde_json::Value = serde_json::from_str(&text).unwrap();
        let entries = directory.join(head["entries"].as_str().unwrap());
        std::fs::remove_file(entries.join("record.isolation.json")).unwrap();
    };
    let vault = Vault::open(&directory);
    vault.set_up(&master).unwrap();
    lose_the_marks(&vault);
    vault.change_master_password(&master, &next, &[]).unwrap();
    // The program ends here.
    drop(vault);
    assert_eq!(words(), Vec::<String>::new());

    let vault = Vault::open(&directory);
    let open = |vault: &Vault| {
        opened(&log, Some(vault), VaultChange::OpenedByMaster, || {
            vault.unlock(&next).unwrap();
            Response::Done
        })
    };
    let said = "vault_given_up_isolation_marks";
    open(&vault);
    assert_eq!(words(), ["vault_opened_master", said]);
    vault.lock();
    open(&vault);
    let once = ["vault_opened_master", said, "vault_opened_master"];
    assert_eq!(words(), once);

    // Where the run goes on, it is written after the new key, and nothing is
    // left for the next opening.
    lose_the_marks(&vault);
    around(Some(&vault), &log, Act::NewKey, || {
        vault.change_master_password(&next, &next, &[]).unwrap();
        Response::Done
    });
    assert_eq!(words().last().map(String::as_str), Some(said));
    assert!(vault.given_up_unsaid().unwrap().is_empty());
}

// Fails if a key that was refused while the ways read "changed" is logged as
// the user's confirmation of the list, or if one that was added is not.
#[test]
fn a_key_that_was_refused_confirms_nothing() {
    use crate::secrets::Secret;
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Vault::open(&directory);
    let master = Secret::new(b"not-a-real-master-password".to_vec());
    vault.set_up(&master).unwrap();
    for number in [1, 2] {
        let answer = Secret::new(vec![number; 32]);
        vault
            .add_hardware_key("Key", &[0xC0, number], [number; 32], &answer)
            .unwrap();
    }
    // Somebody strikes the last way out of the head.
    let head = directory.join("vault.json");
    let text = std::fs::read_to_string(&head).unwrap();
    let mut struck: serde_json::Value = serde_json::from_str(&text).unwrap();
    struck["ways"].as_array_mut().unwrap().pop();
    std::fs::write(&head, struck.to_string()).unwrap();
    assert_eq!(vault.ways_stand(), Ok(WaysStand::Changed));

    let log = SecurityLog::open(&place.path().join("audit"));
    let words = || {
        let read = log.log().unwrap().recent(10).unwrap();
        let words = read.entries.into_iter().map(|entry| entry.tool);
        words.collect::<Vec<_>>()
    };
    let refused = Response::KeyHeld {
        why: mimir_proto::KeyHeld::Reserve,
        tries: None,
    };
    around(Some(&vault), &log, Act::KeyAdded, || refused);
    assert_eq!(words(), Vec::<String>::new());
    around(Some(&vault), &log, Act::KeyAdded, || Response::Done);
    assert_eq!(words(), [WAYS_CONFIRMED]);
}
