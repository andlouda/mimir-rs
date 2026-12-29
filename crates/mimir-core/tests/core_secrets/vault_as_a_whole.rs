//! The vault gets a new master password or new keys, or is deleted.

use super::*;

#[tokio::test]
async fn the_master_password_is_changed_with_the_old_one_and_the_vault_stays_as_it_was() {
    let directory = tempfile::tempdir().unwrap();
    let (data, place) = (
        directory.path().join("data"),
        directory.path().join("vault"),
    );
    // Without a place for a vault there is none to change.
    let bare = start(&data, None);
    let none = ask(&bare, change(MASTER, NEW_MASTER)).await;
    assert!(is_error(&none, ErrorCode::Unavailable), "{none:?}");
    timeout(PATIENCE, bare.stop()).await.unwrap();

    let core = start(&data, Some(&place));
    // Nor without a vault that is set up.
    let early = ask(&core, change(MASTER, NEW_MASTER)).await;
    assert!(is_error(&early, ErrorCode::Locked), "{early:?}");
    let profile = saved(&core, "Build box").await;
    assert_eq!(ask(&core, set_up()).await, Response::Done);
    let store = Request::StoreSecret {
        profile: profile.id.clone(),
        slot: SecretSlot::Login,
        secret: text(PASSWORD),
    };
    assert_eq!(ask(&core, store).await, Response::Done);
    let state = (
        VaultStatus::Unlocked,
        vec![kept(&profile, SecretSlot::Login)],
    );
    let all = ways(&core).await;

    // The old one is wrong: nothing changes. The new one is too short:
    // nothing changes either.
    let wrong = ask(&core, change(NOT_THE_MASTER, NEW_MASTER)).await;
    assert!(is_error(&wrong, ErrorCode::WrongSecret), "{wrong:?}");
    let short = ask(&core, change(MASTER, "eleven-char")).await;
    assert!(is_error(&short, ErrorCode::Invalid), "{short:?}");
    assert_eq!(vault(&core).await, state);

    // The change makes two keys from master passwords, so it may take
    // twice as long as opening the vault.
    assert_eq!(
        ask_for(PATIENCE * 2, &core, change(MASTER, NEW_MASTER)).await,
        Response::Done
    );
    // The vault is as it was: open, with what it keeps and its ways.
    assert_eq!(vault(&core).await, state);
    assert_eq!(ways(&core).await, all);

    // From now on the new one opens it, and the old one does not.
    lock(&core).await;
    let old = Request::UnlockVault {
        master: text(MASTER),
    };
    assert!(is_error(&ask(&core, old).await, ErrorCode::WrongSecret));
    let new = Request::UnlockVault {
        master: text(NEW_MASTER),
    };
    assert_eq!(ask(&core, new).await, Response::Done);
    assert_eq!(vault(&core).await, state);
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn the_vault_is_deleted_only_with_a_proof_and_its_name_typed_out() {
    let directory = tempfile::tempdir().unwrap();
    let (data, place) = (
        directory.path().join("data"),
        directory.path().join("vault"),
    );
    // Without a place for a vault there is none to delete.
    let bare = start(&data, None);
    let none = ask(&bare, delete(by_master(), "vault")).await;
    assert!(is_error(&none, ErrorCode::Unavailable), "{none:?}");
    timeout(PATIENCE, bare.stop()).await.unwrap();

    let core = start(&data, Some(&place));
    // Nor without a vault that is set up.
    let early = ask(&core, delete(by_master(), "vault")).await;
    assert!(is_error(&early, ErrorCode::Locked), "{early:?}");
    let profile = saved(&core, "Build box").await;
    assert_eq!(ask(&core, set_up()).await, Response::Done);
    let store = Request::StoreSecret {
        profile: profile.id.clone(),
        slot: SecretSlot::Login,
        secret: text(PASSWORD),
    };
    assert_eq!(ask(&core, store.clone()).await, Response::Done);
    let before = snapshot(&place);

    // The proof holds and the name is another one, or none: this is not
    // the vault the user means.
    for name in ["Vault", ""] {
        let refused = ask(&core, delete(by_master(), name)).await;
        assert!(
            is_error(&refused, ErrorCode::Invalid),
            "{name:?}: {refused:?}"
        );
    }
    assert_eq!(snapshot(&place), before);
    assert_eq!(
        vault(&core).await,
        (
            VaultStatus::Unlocked,
            vec![kept(&profile, SecretSlot::Login)]
        )
    );

    // The proof and the name: the vault is gone with everything in it,
    // and the answer is the state of a vault that was never set up.
    assert_eq!(
        ask(&core, delete(by_master(), "vault")).await,
        Response::Vault {
            status: VaultStatus::NotSetUp,
            kept: vec![],
            shell_settings: Vec::new(),
        }
    );
    assert!(!place.exists(), "something of the vault is left");
    assert_eq!(ways(&core).await, vec![]);
    // What is gone is not deleted a second time, and keeps nothing.
    let again = ask(&core, delete(by_master(), "vault")).await;
    assert!(is_error(&again, ErrorCode::Locked), "{again:?}");
    assert!(is_error(&ask(&core, store).await, ErrorCode::Locked));

    // The place takes a new vault, which knows nothing of the old one.
    let anew = Request::SetUpVault {
        master: text(NEW_MASTER),
    };
    assert_eq!(ask(&core, anew).await, Response::Done);
    assert_eq!(vault(&core).await, (VaultStatus::Unlocked, vec![]));
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn a_locked_vault_is_deleted_with_a_hardware_key_as_the_proof() {
    let directory = tempfile::tempdir().unwrap();
    let place = directory.path().join("vault");
    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    let (_, way) = set_up_with_key(&core).await;
    lock(&core).await;
    let before = snapshot(&place);

    // A proof by key is an attempt at the key like any other: what cannot
    // be a PIN is held, and a wrong PIN is refused by the key and costs a
    // try.
    assert_eq!(
        ask(&core, delete(by_key(&way, "123"), "vault")).await,
        key_held(KeyHeld::NotAPin, None)
    );
    assert_eq!(
        ask(&core, delete(by_key(&way, WRONG_PIN), "vault")).await,
        key_refused(KeyRefusal::WrongPin, Some(FULL - 1))
    );
    // The key proves it, and the name is not that of the vault.
    let named_wrong = ask(&core, delete(by_key(&way, PIN), "not-the-name")).await;
    assert!(
        is_error(&named_wrong, ErrorCode::Invalid),
        "{named_wrong:?}"
    );
    assert_eq!(snapshot(&place), before);
    assert_eq!(vault(&core).await.0, VaultStatus::Locked);

    // The key proves it, and the name is typed out: the vault is gone. It
    // did not have to be open for that.
    assert_eq!(
        ask(&core, delete(by_key(&way, PIN), "vault")).await,
        Response::Vault {
            status: VaultStatus::NotSetUp,
            kept: vec![],
            shell_settings: Vec::new(),
        }
    );
    assert!(!place.exists(), "something of the vault is left");
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn a_vault_takes_no_more_ways_than_it_has_room_for_and_gets_no_master_password_back() {
    let directory = tempfile::tempdir().unwrap();
    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    let (password, first) = set_up_with_key(&core).await;

    // Fourteen more ways, each for a device of its own, as the user plugs
    // one in after the other: sixteen ways are as many as a vault takes.
    // (Since 29 December 2026 the same device is no second way in; before,
    // this test added one device fifteen times.)
    let device = |number: u8| 100 + number;
    for number in 2..=15 {
        let name = format!("Key {number}");
        key.is_another_key_now(device(number));
        let added = ask(&core, add(by_master(), &name, PIN, false)).await;
        assert!(matches!(added, Response::VaultWays { .. }), "{added:?}");
    }
    key.is_another_key_now(7);
    let all = ways(&core).await;
    assert_eq!(all.len(), 16);
    // The master password first, then the keys in the order they came.
    assert_eq!(all[0].kind, VaultWayKind::MasterPassword);
    let names: Vec<&str> = all[1..].iter().map(|way| way.name.as_str()).collect();
    let mut expected = vec!["Desk key".to_owned()];
    expected.extend((2..=15).map(|number| format!("Key {number}")));
    assert_eq!(names, expected);

    // One more is refused once the proof holds, and the key is asked for
    // the proof and for nothing after it.
    let sent = key.pins().len();
    let full = ask(&core, add(by_key(&first, PIN), "One too many", PIN, false)).await;
    assert!(is_error(&full, ErrorCode::Invalid), "{full:?}");
    assert_eq!(key.pins().len(), sent + 1);
    assert_eq!(ways(&core).await, all);

    // With two keys and more the master password may go. (Since 22
    // December 2026, format 3:) the vault gets a new key with it, wrapped
    // for every key that stays, so each answers for it first; until then
    // nothing goes.
    let early = ask(&core, remove(by_key(&first, PIN), &password)).await;
    assert!(is_error(&early, ErrorCode::KeysNeeded), "{early:?}");
    assert_eq!(ways(&core).await, all);
    for (way, number) in all[1..].iter().zip(1u8..) {
        key.is_another_key_now(if number == 1 { 7 } else { device(number) });
        let answered = ask(
            &core,
            Request::AnswerForNewVaultKey {
                way: way.id.clone(),
                pin: text(PIN),
                confirmed: false,
            },
        )
        .await;
        assert!(
            matches!(answered, Response::VaultHealth { .. }),
            "{answered:?}"
        );
    }
    key.is_another_key_now(7);
    let removed = ask(&core, remove(by_key(&first, PIN), &password)).await;
    assert_eq!(
        removed,
        Response::VaultWays {
            name: "vault".to_owned(),
            ways: all[1..].to_vec(),
        }
    );
    // It does not come back by "changing" it: the vault has none.
    let none = ask(&core, change(MASTER, NEW_MASTER)).await;
    assert!(is_error(&none, ErrorCode::Invalid), "{none:?}");
    // And what was the master password proves nothing any more.
    let no_proof = ask(&core, remove(by_master(), &first)).await;
    assert!(is_error(&no_proof, ErrorCode::WrongSecret), "{no_proof:?}");
    assert_eq!(ways(&core).await.len(), 15);
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn a_new_master_password_waits_for_the_key_to_answer_and_the_key_opens_the_new_vault() {
    use mimir_proto::VaultLayout;
    let directory = tempfile::tempdir().unwrap();
    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    let (_password, way) = set_up_with_key(&core).await;

    // The vault gets a new key, wrapped for the key as well: without its
    // answer nothing changes.
    let early = ask(&core, change(MASTER, NEW_MASTER)).await;
    assert!(is_error(&early, ErrorCode::KeysNeeded), "{early:?}");
    match ask(&core, Request::VaultHealth {}).await {
        Response::VaultHealth { health } => {
            assert_eq!(health.layout, VaultLayout::Current);
            assert_eq!(health.keys_to_ask.len(), 1, "{health:?}");
            assert_eq!(health.keys_to_ask[0].id, way);
            assert!(health.keys_answered.is_empty(), "{health:?}");
        }
        other => panic!("no health: {other:?}"),
    }
    match ask(
        &core,
        Request::AnswerForNewVaultKey {
            way: way.clone(),
            pin: text(PIN),
            confirmed: false,
        },
    )
    .await
    {
        Response::VaultHealth { health } => {
            assert!(health.keys_to_ask.is_empty(), "{health:?}");
            assert_eq!(health.keys_answered, vec![way.clone()]);
        }
        other => panic!("the key did not answer: {other:?}"),
    }
    assert_eq!(ask(&core, change(MASTER, NEW_MASTER)).await, Response::Done);

    // The key opens the vault with its new salt.
    lock(&core).await;
    let again = ask(&core, unlock_with(&way, PIN, false)).await;
    assert!(opened(&again), "{again:?}");
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[test]
fn a_request_that_manages_the_vault_does_not_show_what_was_typed_when_it_is_printed() {
    let requests = [
        unlock_with("0123456789abcdef", PIN, false),
        add(by_master(), "Desk key", PIN, true),
        add(by_key("0123456789abcdef", WRONG_PIN), "Desk key", PIN, true),
        remove(by_key("0123456789abcdef", PIN), "fedcba9876543210"),
        remove(by_wrong_master(), "fedcba9876543210"),
        change(MASTER, NEW_MASTER),
        delete(by_master(), "vault"),
    ];
    for request in requests {
        for printed in [format!("{request:?}"), format!("{request:#?}")] {
            for typed in [MASTER, NEW_MASTER, NOT_THE_MASTER, PIN, WRONG_PIN] {
                assert!(!printed.contains(typed), "{typed:?} shows in {printed}");
            }
        }
    }
}

#[test]
fn the_settings_of_a_core_say_of_the_hardware_key_only_whether_there_is_one() {
    let with = CoreOptions {
        hardware_key: Some(Box::new(StandIn::new(7))),
        ..CoreOptions::default()
    };
    let printed = format!("{with:?}");
    assert!(printed.contains("hardware_key: true"), "{printed}");
    let without = format!("{:?}", CoreOptions::default());
    assert!(without.contains("hardware_key: false"), "{without}");
}

/// How many secrets the writing core stores, and how many new keys the
/// other core gives the vault meanwhile, in the test below.
const STORED: usize = 9;
const NEW_KEYS: usize = 3;

/// Finding M4 of the second review of the vault: two cores (two windows)
/// on one vault. One stores secrets, locking and opening the vault now and
/// then (an opening tidies what new keys left behind); the other gives the
/// vault a new key, again and again, by "changing" the master password to
/// itself. Before, nothing kept the two apart: one wrote its index over the
/// new head of the other, or tidied away the secrets of a new key it had
/// not seen, and the one with the old key in memory called every secret
/// damaged. Now each turn at the vault holds a lock on its directory, and
/// a core whose key was replaced is locked and opens again.
///
/// Afterwards, and after every new key, every secret that was stored reads
/// back as it was, and the index and the files agree: nothing is missing,
/// rolled back or foreign.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_cores_on_one_vault_lose_no_secret_while_one_gives_it_new_keys() {
    use mimir_core::askpass::secret_id;
    use mimir_core::secrets::{Secret, SecretSource, Vault};
    use std::sync::{Arc, Mutex};

    let directory = tempfile::tempdir().unwrap();
    let place = directory.path().join("vault");
    let writer = start(&directory.path().join("writer"), Some(&place));
    let changer = start(&directory.path().join("changer"), Some(&place));
    assert_eq!(ask(&writer, set_up()).await, Response::Done);
    let unlock = || Request::UnlockVault {
        master: text(MASTER),
    };
    assert_eq!(ask(&changer, unlock()).await, Response::Done);
    let mut profiles = Vec::new();
    for number in 0..STORED {
        profiles.push(saved(&writer, &format!("Box {number}")).await);
    }

    // What was stored, as the writer heard it: the name and the value.
    let stored: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    // Every stored secret reads back, and index and files agree.
    let check = |stored: &[(String, String)]| {
        let vault = Vault::open(&place);
        let master = Secret::new(MASTER.as_bytes().to_vec());
        vault.unlock(&master).unwrap();
        let found = vault.findings().unwrap();
        assert!(found.is_clean(), "{found:?}");
        assert!(found.foreign.is_empty(), "{found:?}");
        for (profile, value) in stored {
            let id = secret_id(profile, SecretSlot::Login).unwrap();
            let back = vault.get(&id).unwrap().expect("a stored secret is there");
            assert_eq!(back.expose(), value.as_bytes(), "{profile}");
        }
    };

    let writes = async {
        for (number, profile) in profiles.iter().enumerate() {
            // gitleaks:allow (test dummy, not a key)
            let value = format!("not-a-real-password-{number}");
            let store = Request::StoreSecret {
                profile: profile.id.clone(),
                slot: SecretSlot::Login,
                secret: text(&value),
            };
            let mut tries = 0;
            loop {
                tries += 1;
                assert!(tries <= 2 * NEW_KEYS + 2, "secret {number} never stored");
                let answer = ask(&writer, store.clone()).await;
                if answer == Response::Done {
                    break;
                }
                // The other core gave the vault a new key: the old one in
                // memory opens nothing, and this core locked its vault.
                assert!(is_error(&answer, ErrorCode::Locked), "{answer:?}");
                assert_eq!(ask(&writer, unlock()).await, Response::Done);
            }
            stored.lock().unwrap().push((profile.id.clone(), value));
            if number % 3 == 2 {
                lock(&writer).await;
                assert_eq!(ask(&writer, unlock()).await, Response::Done);
            }
        }
    };
    let new_keys = async {
        for _ in 0..NEW_KEYS {
            let answer = ask(&changer, change(MASTER, MASTER)).await;
            assert_eq!(answer, Response::Done);
            let seen = stored.lock().unwrap().clone();
            tokio::task::block_in_place(|| check(&seen));
        }
    };
    tokio::join!(writes, new_keys);

    let all = stored.lock().unwrap().clone();
    assert_eq!(all.len(), STORED);
    tokio::task::block_in_place(|| check(&all));
    timeout(PATIENCE, writer.stop()).await.unwrap();
    timeout(PATIENCE, changer.stop()).await.unwrap();
}
