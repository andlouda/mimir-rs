//! The same hardware key is no second way in, and the master password goes
//! only over keys that are different devices (`docs/SPEC.md`, "Derselbe
//! Hardware-Schlüssel wird nicht zweimal eingetragen").

use super::*;
use mimir_proto::{VaultHealth, KEY_ALREADY_A_WAY};

async fn health(core: &Core) -> VaultHealth {
    match ask(core, Request::VaultHealth {}).await {
        Response::VaultHealth { health } => *health,
        other => panic!("no health: {other:?}"),
    }
}

/// The ids of the hardware keys, sorted.
async fn key_ids(core: &Core) -> Vec<String> {
    let mut ids: Vec<String> = ways(core)
        .await
        .into_iter()
        .filter(|way| way.kind == VaultWayKind::HardwareKey)
        .map(|way| way.id)
        .collect();
    ids.sort();
    ids
}

async fn apart(core: &Core) -> Vec<String> {
    let mut ids = health(core).await.keys_apart;
    ids.sort();
    ids
}

/// Has the key that is plugged in answer for a new key of the vault.
async fn answers_for(core: &Core, way: &str) {
    let answered = Request::AnswerForNewVaultKey {
        way: way.to_owned(),
        pin: text(PIN),
        confirmed: false,
    };
    let answered = ask(core, answered).await;
    assert!(
        matches!(answered, Response::VaultHealth { .. }),
        "{answered:?}"
    );
}

/// Fails if `add_key` asks the key for nothing before it makes a
/// credential (`told_apart`): the device would be in the list twice.
#[tokio::test]
async fn the_same_device_is_no_second_way_in_and_nothing_is_made_on_it() {
    let directory = tempfile::tempdir().unwrap();
    let place = directory.path().join("vault");
    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    set_up_with_key(&core).await;
    let before = snapshot(&place);
    assert_eq!(key.named().len(), 1);
    let sent = key.pins().len();

    let again = ask(&core, add(by_master(), "Spare key", PIN, false)).await;
    match &again {
        Response::Error { code, message } => {
            assert_eq!(*code, ErrorCode::KeyAlreadyAWay);
            assert_eq!(message.strip_prefix(KEY_ALREADY_A_WAY), Some("Desk key"));
        }
        other => panic!("it went in twice: {other:?}"),
    }
    // One question, no second credential, and nothing written.
    assert_eq!(key.pins().len(), sent + 1);
    assert_eq!(key.named().len(), 1);
    assert_eq!(snapshot(&place), before);
    timeout(PATIENCE, core.stop()).await.unwrap();
}

/// Fails if another device is refused, or if what it denied is not kept
/// (`VaultHealth::keys_apart`), also after a restart.
#[tokio::test]
async fn another_device_goes_in_and_the_vault_keeps_that_it_is_another() {
    let directory = tempfile::tempdir().unwrap();
    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    let (password, first) = set_up_with_key(&core).await;
    key.is_another_key_now(8);
    let sent = key.pins().len();
    let second = add_the_key(&core).await;
    // Asked for the first key, then made and asked for its own.
    assert_eq!(key.pins().len(), sent + 3);
    assert_eq!(apart(&core).await, key_ids(&core).await);

    lock(&core).await;
    assert_eq!(apart(&core).await, Vec::<String>::new(), "locked");
    timeout(PATIENCE, core.stop()).await.unwrap();
    let core = start_with_key(directory.path(), &key);
    let open = ask(&core, unlock_with(&second, PIN, false)).await;
    assert!(opened(&open), "{open:?}");
    assert_eq!(apart(&core).await, key_ids(&core).await);

    // The master password goes, with the ordinary proofs, and each of the
    // two devices opens the vault by itself.
    answers_for(&core, &second).await;
    key.is_another_key_now(7);
    answers_for(&core, &first).await;
    let gone = ask(&core, remove(by_master(), &password)).await;
    assert!(matches!(gone, Response::VaultWays { .. }), "{gone:?}");
    // From now on no key is added: neither with a third device plugged in
    // nor with the proving one, and no key is asked for anything to find
    // that out. Fails if `add_key` does not ask `takes_a_key` before the
    // proof.
    let sent = key.pins().len();
    let made = key.named().len();
    for device in [7, 9] {
        key.is_another_key_now(device);
        for proof in [by_key(&first, PIN), by_master()] {
            let none = ask(&core, add(proof, "Third key", PIN, false)).await;
            assert!(is_error(&none, ErrorCode::NoFurtherKey), "{none:?}");
        }
    }
    assert_eq!((key.pins().len(), key.named().len()), (sent, made));
    assert_eq!(ways(&core).await.len(), 2);
    for (device, way) in [(7, &first), (8, &second)] {
        lock(&core).await;
        key.is_another_key_now(device);
        let open = ask(&core, unlock_with(way, PIN, false)).await;
        assert!(opened(&open), "{device}: {open:?}");
    }
    timeout(PATIENCE, core.stop()).await.unwrap();
}

/// Fails if anything but "not mine" lets the adding go on.
#[tokio::test]
async fn a_key_that_does_not_say_whether_it_is_a_way_is_not_added() {
    let directory = tempfile::tempdir().unwrap();
    let place = directory.path().join("vault");
    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    set_up_with_key(&core).await;
    key.is_another_key_now(8);
    let before = snapshot(&place);

    // Nobody touches it, and it fails in words of its own.
    for (said, told) in [
        (KeyError::NotTouched, KeyRefusal::NotTouched),
        (
            KeyError::Other(WORDS_OF_THE_KEY.to_owned()),
            KeyRefusal::Other,
        ),
    ] {
        key.says_to_the_next_right_pins(&[Some(said)]);
        assert_eq!(
            ask(&core, add(by_master(), "Spare key", PIN, false)).await,
            key_refused(told, Some(FULL))
        );
    }
    // The guard holds the PIN: only the reserve is left.
    key.another_program_leaves(RESERVE);
    assert_eq!(
        ask(&core, add(by_master(), "Spare key", PIN, true)).await,
        key_held(KeyHeld::Reserve, Some(RESERVE))
    );
    key.another_program_leaves(FULL);
    // A wrong PIN is one, and costs one try.
    assert_eq!(
        ask(&core, add(by_master(), "Spare key", WRONG_PIN, false)).await,
        key_refused(KeyRefusal::WrongPin, Some(FULL - 1))
    );
    assert_eq!(key.named().len(), 1, "nothing was made on it");
    assert_eq!(snapshot(&place), before);
    timeout(PATIENCE, core.stop()).await.unwrap();
}

/// Fails if only the ways of the head are asked: the head can be written
/// without a key.
#[tokio::test]
async fn a_device_whose_way_was_struck_from_the_file_is_known_all_the_same() {
    let directory = tempfile::tempdir().unwrap();
    let head = directory.path().join("vault").join("vault.json");
    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    set_up_with_key(&core).await;
    let text = std::fs::read_to_string(&head).unwrap();
    let mut struck: serde_json::Value = serde_json::from_str(&text).unwrap();
    struck["ways"].as_array_mut().unwrap().pop();
    std::fs::write(&head, struck.to_string()).unwrap();
    assert_eq!(ways(&core).await.len(), 1);

    let again = ask(&core, add(by_master(), "Spare key", PIN, false)).await;
    assert!(is_error(&again, ErrorCode::KeyAlreadyAWay), "{again:?}");
    assert_eq!(key.named().len(), 1);
    timeout(PATIENCE, core.stop()).await.unwrap();
}

/// Fails if the core lets the last master password go over keys it knows
/// nothing of, or holds a hardware key back by the same rule.
#[tokio::test]
async fn without_the_record_of_the_ways_the_master_password_stays_and_a_key_can_go() {
    let directory = tempfile::tempdir().unwrap();
    let place = directory.path().join("vault");
    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    let (password, first) = set_up_with_key(&core).await;
    key.is_another_key_now(8);
    let second = add_the_key(&core).await;
    let record = files(&place)
        .into_iter()
        .find(|file| file.ends_with("mimir-way-pins.json"))
        .expect("the record");
    std::fs::remove_file(record).unwrap();
    let before = snapshot(&place);

    assert!(health(&core).await.keys_apart.is_empty());
    let stays = ask(&core, remove(by_master(), &password)).await;
    assert!(is_error(&stays, ErrorCode::KeysNotApart), "{stays:?}");
    // A wrong proof is said first, as for everything else.
    let wrong = ask(&core, remove(by_wrong_master(), &password)).await;
    assert!(is_error(&wrong, ErrorCode::WrongSecret), "{wrong:?}");
    let ways_now = ways(&core).await;
    assert_eq!(ways_now.len(), 3);
    let head = |all: &[(PathBuf, Vec<u8>)]| {
        let head = all.iter().find(|(file, _)| file.ends_with("vault.json"));
        head.expect("the head").1.clone()
    };
    assert_eq!(head(&snapshot(&place)), head(&before));

    // A key that is lost goes, whatever is known of it.
    key.is_another_key_now(7);
    answers_for(&core, &first).await;
    let gone = ask(&core, remove(by_master(), &second)).await;
    assert!(matches!(gone, Response::VaultWays { .. }), "{gone:?}");
    timeout(PATIENCE, core.stop()).await.unwrap();
}

/// The gap a review of 25 December 2026 named (VH-M1): nothing drove
/// `add_key` with a key that answers the question without the PIN.
///
/// Fails if `add_key` keeps what the key claims instead of what it did
/// (`pin_proved`), or does not ask it at all.
#[tokio::test]
async fn what_a_key_does_without_its_pin_is_what_the_vault_keeps_of_it() {
    for (does, bound) in [
        (NoPin::AnswersTheSame, false),
        (NoPin::Refuses, true),
        // Nobody can say: told like "not bound", as this key claims nothing.
        (NoPin::NotTold, false),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let key = StandIn::new(7);
        key.asked_without_a_pin(does);
        let core = start_with_key(directory.path(), &key);
        let (_, way) = set_up_with_key(&core).await;
        let health = health(&core).await;
        let warned: Vec<String> = health.keys_without_pin.into_iter().map(|w| w.id).collect();
        let expected = if bound { Vec::new() } else { vec![way] };
        assert_eq!(warned, expected, "{does:?}");
        assert!(health.keys_pin_claimed.is_empty(), "{does:?}");
        assert!(health.keys_pin_changed.is_empty(), "{does:?}");
        timeout(PATIENCE, core.stop()).await.unwrap();
    }
}
