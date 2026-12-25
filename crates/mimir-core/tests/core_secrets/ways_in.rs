//! The ways into the vault: master password and hardware key.

use super::*;

#[tokio::test]
async fn the_ways_into_the_vault_are_told_without_a_secret_whether_it_is_open_or_not() {
    let directory = tempfile::tempdir().unwrap();
    // A core without a place for a vault has no ways to tell.
    let bare = start(&directory.path().join("data"), None);
    let none = ask(&bare, Request::VaultWays {}).await;
    assert!(is_error(&none, ErrorCode::Unavailable), "{none:?}");
    timeout(PATIENCE, bare.stop()).await.unwrap();

    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    // A vault that is not set up has its name and no way in.
    assert_eq!(ways(&core).await, vec![]);

    let (password, added) = set_up_with_key(&core).await;
    // The master password first, then the key, each as it is shown: which
    // way, of what kind, and what the user called it.
    let both = vec![
        VaultWay {
            id: password,
            kind: VaultWayKind::MasterPassword,
            name: String::new(),
        },
        VaultWay {
            id: added,
            kind: VaultWayKind::HardwareKey,
            name: "Desk key".to_owned(),
        },
    ];
    assert_eq!(ways(&core).await, both);
    // Locked, the list is the same: which ways there are is no secret.
    lock(&core).await;
    assert_eq!(ways(&core).await, both);
    timeout(PATIENCE, core.stop()).await.unwrap();

    // And the next run tells them before anything is opened.
    let core = start_with_key(directory.path(), &key);
    assert_eq!(vault(&core).await.0, VaultStatus::Locked);
    assert_eq!(ways(&core).await, both);
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn a_hardware_key_becomes_a_way_in_and_opens_the_vault_alone() {
    let directory = tempfile::tempdir().unwrap();
    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    let profile = saved(&core, "Build box").await;
    assert_eq!(ask(&core, set_up()).await, Response::Done);
    let store = Request::StoreSecret {
        profile: profile.id.clone(),
        slot: SecretSlot::Login,
        secret: text(PASSWORD),
    };
    assert_eq!(ask(&core, store).await, Response::Done);

    // The user proves that the vault is theirs, names the key and types
    // its PIN. The answer is the new list of ways, and the name is kept
    // as one plain line.
    let added = ask(&core, add(by_master(), "  Desk\nkey ", PIN, false)).await;
    let (name, all) = match added {
        Response::VaultWays { name, ways } => (name, ways),
        other => panic!("the key was not added: {other:?}"),
    };
    assert_eq!(name, "vault");
    assert_eq!(all.len(), 2, "{all:?}");
    assert_eq!(all[0].kind, VaultWayKind::MasterPassword);
    assert_eq!(all[1].kind, VaultWayKind::HardwareKey);
    assert_eq!(all[1].name, "Desk key");
    let way = all[1].id.clone();
    // Two calls went to the key, each with the PIN typed for this request:
    // one for a credential, in the name the vault asks keys in and under
    // the name of the vault, and one for the answer.
    assert_eq!(key.pins(), vec![PIN.as_bytes().to_vec(); 2]);
    assert_eq!(
        key.named(),
        vec![(RELYING_PARTY.to_owned(), "vault".to_owned())]
    );

    // Locked, the key opens the vault alone, and the answer is the state
    // of the vault as after opening it with the master password.
    lock(&core).await;
    assert_eq!(
        ask(&core, unlock_with(&way, PIN, false)).await,
        Response::Vault {
            status: VaultStatus::Unlocked,
            kept: vec![kept(&profile, SecretSlot::Login)],
            shell_settings: Vec::new(),
        }
    );
    timeout(PATIENCE, core.stop()).await.unwrap();

    // Nothing the core wrote anywhere holds the PIN, the master password
    // or the secret in the clear.
    for file in files(directory.path()) {
        let bytes = std::fs::read(&file).unwrap();
        for typed in [PIN, MASTER, PASSWORD] {
            let found = bytes
                .windows(typed.len())
                .any(|window| window == typed.as_bytes());
            assert!(!found, "{} holds {typed:?}", file.display());
        }
    }

    // The next run finds the vault locked and opens it with the key.
    let core = start_with_key(directory.path(), &key);
    assert_eq!(vault(&core).await.0, VaultStatus::Locked);
    let again = ask(&core, unlock_with(&way, PIN, false)).await;
    assert!(opened(&again), "{again:?}");

    // A way that is not there, and the way of the master password asked
    // as if it were a key: refused, and the key is not asked for anything.
    lock(&core).await;
    let sent = key.pins().len();
    for no_key in ["", "0000000000000000", all[0].id.as_str()] {
        let refused = ask(&core, unlock_with(no_key, PIN, false)).await;
        assert!(
            is_error(&refused, ErrorCode::Invalid),
            "{no_key:?}: {refused:?}"
        );
    }
    assert_eq!(key.pins().len(), sent);
    assert_eq!(vault(&core).await.0, VaultStatus::Locked);
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn the_core_says_that_the_key_waits_for_a_touch_each_time_a_pin_goes_to_it() {
    let directory = tempfile::tempdir().unwrap();
    let key = StandIn::new(7);
    let (core, mut events) = start_with_key_and_events(directory.path(), &key);

    // Setting the vault up and reading what the key says touch no key.
    assert_eq!(ask(&core, set_up()).await, Response::Done);
    key_status(&core).await;
    assert_eq!(touches_asked_for(&mut events, 0).await, 0);

    // Adding a key asks it twice, and the core says so twice: once for
    // the credential, once for the key's part of the vault key.
    let way = add_the_key(&core).await;
    assert_eq!(touches_asked_for(&mut events, 2).await, 2);
    assert_eq!(key.pins().len(), 2);

    // Opening with the key asks it once.
    lock(&core).await;
    let opened = ask(&core, unlock_with(&way, PIN, false)).await;
    assert!(
        matches!(
            opened,
            Response::Vault {
                status: VaultStatus::Unlocked,
                ..
            }
        ),
        "{opened:?}"
    );
    assert_eq!(touches_asked_for(&mut events, 1).await, 1);

    // A PIN that the guard holds reaches no key: nobody is told to touch.
    lock(&core).await;
    let held = ask(&core, unlock_with(&way, "123", false)).await;
    assert!(matches!(held, Response::KeyHeld { .. }), "{held:?}");
    assert_eq!(touches_asked_for(&mut events, 0).await, 0);
    assert_eq!(key.pins().len(), 3);

    // A wrong PIN went to the key, and the key may have blinked for it.
    let wrong = ask(&core, unlock_with(&way, WRONG_PIN, false)).await;
    assert!(matches!(wrong, Response::KeyRefused { .. }), "{wrong:?}");
    assert_eq!(touches_asked_for(&mut events, 1).await, 1);

    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn a_key_that_is_not_a_way_into_this_vault_neither_opens_it_nor_proves_anything() {
    let directory = tempfile::tempdir().unwrap();
    let place = directory.path().join("vault");
    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    let (_, way) = set_up_with_key(&core).await;
    lock(&core).await;
    let before = snapshot(&place);

    // Another key is plugged in, with the same PIN. It answers, and its
    // answer is not that of the key that was added.
    key.is_another_key_now(8);
    let wrong = ask(&core, unlock_with(&way, PIN, false)).await;
    assert!(is_error(&wrong, ErrorCode::WrongSecret), "{wrong:?}");
    assert_eq!(vault(&core).await.0, VaultStatus::Locked);
    // Neither is it a proof: the vault is not deleted on its word.
    let no_proof = ask(&core, delete(by_key(&way, PIN), "vault")).await;
    assert!(is_error(&no_proof, ErrorCode::WrongSecret), "{no_proof:?}");
    assert_eq!(snapshot(&place), before);

    // The key that was added opens the vault.
    key.is_another_key_now(7);
    let right = ask(&core, unlock_with(&way, PIN, false)).await;
    assert!(opened(&right), "{right:?}");
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn a_wrong_proof_changes_nothing_and_is_told_apart_from_a_wrong_name() {
    let directory = tempfile::tempdir().unwrap();
    let place = directory.path().join("vault");
    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    let (password, way) = set_up_with_key(&core).await;
    let before = snapshot(&place);
    let sent = key.pins().len();

    // A wrong proof with everything else wrong as well is a wrong proof
    // and nothing more: nothing else is judged before the proof holds, so
    // whoever cannot prove anything learns nothing about the vault.
    for request in [
        remove(by_wrong_master(), "no-such-way"),
        delete(by_wrong_master(), "not-the-name"),
        add(by_wrong_master(), " \n ", "123", false),
        change(NOT_THE_MASTER, "short"),
    ] {
        let refused = ask(&core, request).await;
        assert!(is_error(&refused, ErrorCode::WrongSecret), "{refused:?}");
    }
    // A hardware key as the proof: a way that is not there proves nothing,
    // and neither does the way of the master password asked as a key.
    for no_key in ["0000000000000000", password.as_str()] {
        let refused = ask(&core, delete(by_key(no_key, PIN), "not-the-name")).await;
        assert!(
            is_error(&refused, ErrorCode::WrongSecret),
            "{no_key:?}: {refused:?}"
        );
    }
    // No PIN left for the key in all of this.
    assert_eq!(key.pins().len(), sent);

    // With a proof that holds, the same requests are judged by what they
    // ask for, and the answer is another one: a wrong name is not a wrong
    // proof.
    let named_wrong = ask(&core, delete(by_master(), "not-the-name")).await;
    assert!(
        is_error(&named_wrong, ErrorCode::Invalid),
        "{named_wrong:?}"
    );
    let no_such_way = ask(&core, remove(by_key(&way, PIN), "no-such-way")).await;
    assert!(
        is_error(&no_such_way, ErrorCode::Invalid),
        "{no_such_way:?}"
    );

    // And nothing was changed by any of it.
    assert_eq!(snapshot(&place), before);
    assert_eq!(vault(&core).await.0, VaultStatus::Unlocked);
    assert_eq!(ways(&core).await.len(), 2);
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn the_last_way_is_not_removed_and_a_key_beside_a_master_password_is() {
    let directory = tempfile::tempdir().unwrap();
    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    let (password, way) = set_up_with_key(&core).await;
    let both = ways(&core).await;

    // With one key beside it the master password does not go, whichever
    // way proves it: a single key would be all that is left.
    for proof in [by_master(), by_key(&way, PIN)] {
        let last = ask(&core, remove(proof, &password)).await;
        assert!(is_error(&last, ErrorCode::TooFewWays), "{last:?}");
    }
    // A way that is not there cannot go.
    let none = ask(&core, remove(by_key(&way, PIN), "0000000000000000")).await;
    assert!(is_error(&none, ErrorCode::Invalid), "{none:?}");
    // A proof by key is an attempt at the key like any other: it is held
    // where the guard holds it, and refused where the key refuses.
    assert_eq!(
        ask(&core, remove(by_key(&way, "123"), &way)).await,
        key_held(KeyHeld::NotAPin, None)
    );
    assert_eq!(
        ask(&core, remove(by_key(&way, WRONG_PIN), &way)).await,
        key_refused(KeyRefusal::WrongPin, Some(FULL - 1))
    );
    assert_eq!(ways(&core).await, both);

    // A locked vault lets no way go, whatever is proved to it.
    lock(&core).await;
    let locked = ask(&core, remove(by_key(&way, PIN), &way)).await;
    assert!(is_error(&locked, ErrorCode::Locked), "{locked:?}");
    assert_eq!(ways(&core).await, both);
    let again = ask(&core, unlock_with(&way, PIN, false)).await;
    assert!(opened(&again), "{again:?}");

    // (Since 22 December 2026, format 3:) the vault gets a new key when a
    // way goes, and the master password that stays wraps it. So a proof by
    // the key alone is not enough while a master password stays: the
    // master password is asked for, and nothing goes.
    let by_the_key = ask(&core, remove(by_key(&way, PIN), &way)).await;
    assert!(
        is_error(&by_the_key, ErrorCode::MasterNeeded),
        "{by_the_key:?}"
    );
    assert_eq!(ways(&core).await, both);
    // The key goes, proved with the master password, which stays as the
    // way back. The answer is the list that is left.
    assert_eq!(
        ask(&core, remove(by_master(), &way)).await,
        Response::VaultWays {
            name: "vault".to_owned(),
            ways: vec![both[0].clone()],
        }
    );
    // Now the master password is the last way, and stays.
    let last = ask(&core, remove(by_master(), &password)).await;
    assert!(is_error(&last, ErrorCode::TooFewWays), "{last:?}");
    assert_eq!(ways(&core).await, vec![both[0].clone()]);

    // The key that is gone opens nothing and proves nothing any more.
    lock(&core).await;
    let gone = ask(&core, unlock_with(&way, PIN, false)).await;
    assert!(is_error(&gone, ErrorCode::Invalid), "{gone:?}");
    let no_proof = ask(&core, delete(by_key(&way, PIN), "vault")).await;
    assert!(is_error(&no_proof, ErrorCode::WrongSecret), "{no_proof:?}");
    assert_eq!(vault(&core).await.0, VaultStatus::Locked);
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn adding_a_key_with_a_wrong_pin_adds_no_way_and_costs_exactly_one_try() {
    let directory = tempfile::tempdir().unwrap();
    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    assert_eq!(ask(&core, set_up()).await, Response::Done);
    let only = ways(&core).await;
    assert_eq!(only.len(), 1);

    // The key says that the PIN is wrong. That was the first of the two
    // calls; the second is not made with a PIN that is known to be wrong.
    assert_eq!(
        ask(&core, add(by_master(), "Desk key", WRONG_PIN, false)).await,
        key_refused(KeyRefusal::WrongPin, Some(FULL - 1))
    );
    assert_eq!(key.left(), FULL - 1);
    assert_eq!(key.pins(), vec![WRONG_PIN.as_bytes().to_vec()]);
    assert_eq!(ways(&core).await, only);

    // At the reserve nothing is sent: not the right PIN, not with the
    // user's yes.
    key.another_program_leaves(RESERVE);
    assert_eq!(
        ask(&core, add(by_master(), "Desk key", PIN, true)).await,
        key_held(KeyHeld::Reserve, Some(RESERVE))
    );
    // One try above it nothing is sent without the user's yes.
    key.another_program_leaves(ASK_BELOW - 1);
    assert_eq!(
        ask(&core, add(by_master(), "Desk key", PIN, false)).await,
        key_held(KeyHeld::Unconfirmed, Some(ASK_BELOW - 1))
    );
    assert_eq!(key.pins().len(), 1);
    assert_eq!(key.left(), ASK_BELOW - 1);
    assert_eq!(ways(&core).await, only);

    // With the yes the key becomes a way in, and has all its tries again.
    let added = ask(&core, add(by_master(), "Desk key", PIN, true)).await;
    assert!(
        matches!(&added, Response::VaultWays { ways, .. } if ways.len() == 2),
        "{added:?}"
    );
    assert_eq!(key.pins().len(), 3);
    assert_eq!(key.left(), FULL);
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn a_key_that_fails_at_its_second_call_becomes_no_way_in() {
    let directory = tempfile::tempdir().unwrap();
    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    assert_eq!(ask(&core, set_up()).await, Response::Done);
    let only = ways(&core).await;

    // The key makes its credential, and nobody touches it for its answer.
    // The answer says what the key said, and no way is added.
    key.says_to_the_next_right_pins(&[None, Some(KeyError::NotTouched)]);
    assert_eq!(
        ask(&core, add(by_master(), "Desk key", PIN, false)).await,
        key_refused(KeyRefusal::NotTouched, Some(FULL))
    );
    assert_eq!(key.pins().len(), 2);
    assert_eq!(ways(&core).await, only);

    // The key makes its credential, and before it is asked for its answer
    // another program uses its tries up, down to the reserve. The second
    // call is held like any other, and no way is added.
    key.another_program_leaves_after_the_next_credential(RESERVE);
    assert_eq!(
        ask(&core, add(by_master(), "Desk key", PIN, true)).await,
        key_held(KeyHeld::Reserve, Some(RESERVE))
    );
    assert_eq!(key.pins().len(), 3);
    assert_eq!(ways(&core).await, only);
    key.another_program_leaves(FULL);

    // A name that is none is judged once the proof holds and before the
    // key is asked for anything.
    let nameless = ask(&core, add(by_master(), " \n\t ", PIN, false)).await;
    assert!(is_error(&nameless, ErrorCode::Invalid), "{nameless:?}");
    // A locked vault takes no key, and no key is touched to find out.
    lock(&core).await;
    let locked = ask(&core, add(by_master(), "Desk key", PIN, false)).await;
    assert!(is_error(&locked, ErrorCode::Locked), "{locked:?}");
    assert_eq!(key.pins().len(), 3);
    assert_eq!(ways(&core).await, only);
    timeout(PATIENCE, core.stop()).await.unwrap();
}
