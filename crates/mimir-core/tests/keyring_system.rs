//! Mimir's client of the Secret Service API
//! (`mimir_core::keyring_system`; `docs/SPEC.md`, "Der
//! System-Schlüsselbund als zweite Quelle") against a stand-in for the
//! keyring that this test serves itself, on a bus this test starts itself
//! (`tests/support/secret_service.rs`).
//!
//! Never the session bus of the user and never their keyring: the bus is a
//! `dbus-daemon` of the test that can start no service, its address is
//! handed to the client in the test (`SystemKeyring::at`), and the address
//! of the real session bus is not even in the environment
//! (`tests/session_bus.rs`).
//!
//! Without `dbus-daemon` every test here that needs the bus prints
//! "SKIPPED" and passes without having checked anything.
//!
//! No secret in this file is anyone's: the words are made up for the tests.
#![cfg(feature = "system-keyring")]

#[path = "support/keyring_calls.rs"]
mod keyring_calls;
#[path = "support/secret_service.rs"]
mod secret_service;

use std::sync::Arc;
use std::time::{Duration, Instant};

use keyring_calls::*;
use mimir_core::keyring::{Asking, KeyringBackend, KeyringError, KeyringItem};
use mimir_core::keyring_system::{Patience, SystemKeyring, MOST_AT_ONCE};
use mimir_core::secrets::Secret;
use secret_service::{private_bus, serve, Asked};

/// The whole life of a secret: kept under Mimir's two attributes with its
/// description, read back, listed by name and description, replaced, and
/// deleted. On the bus it was sealed every time, and only the encrypted
/// session was ever asked for.
///
/// Would fail if: `Client::put` or `Client::get` sent or took the secret
/// outside the session's cipher, opened a session `plain`, wrote other
/// attributes than `application` and `id`, or `put` did not replace.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_secret_is_kept_read_listed_replaced_and_deleted_and_never_crosses_the_bus_in_clear() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let service = serve(&bus).await;
    let keyring = keyring(&bus);
    assert!(available(&keyring).await);
    assert_eq!(get(&keyring, NAME).await, Ok(None));
    assert_eq!(entries(&keyring).await, Ok(Vec::new()));

    assert_eq!(put(&keyring, NAME, WORD).await, Ok(()));
    {
        let state = service.state();
        assert_eq!(state.items.len(), 1);
        let item = &state.items[0];
        assert_eq!(item.secret, WORD, "the keyring opened what Mimir sealed");
        assert_eq!(item.label, LABEL);
        let mut attributes: Vec<(&str, &str)> = item
            .attributes
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        attributes.sort_unstable();
        assert_eq!(attributes, [("application", MARK), ("id", NAME)]);
    }
    assert_eq!(get(&keyring, NAME).await, Ok(Some(WORD.to_vec())));
    assert_eq!(
        entries(&keyring).await,
        Ok(vec![KeyringItem {
            id: NAME.to_owned(),
            label: LABEL.to_owned(),
        }])
    );
    {
        let keyring = Arc::clone(&keyring);
        assert_eq!(
            away(move || keyring.kept()).await,
            Ok(vec![NAME.to_owned()])
        );
    }

    // Another value under the same name takes the place of the first.
    assert_eq!(put(&keyring, NAME, OTHER_WORD).await, Ok(()));
    assert_eq!(service.state().items.len(), 1);
    assert_eq!(get(&keyring, NAME).await, Ok(Some(OTHER_WORD.to_vec())));

    {
        let state = service.state();
        assert!(!state.algorithms.is_empty());
        assert!(
            state.algorithms.iter().all(|algorithm| algorithm == DH),
            "{:?}",
            state.algorithms
        );
        // Two secrets came in and two went out, and none of it in clear.
        assert_eq!(state.on_the_bus.len(), 4);
        for crossed in &state.on_the_bus {
            assert!(!holds(crossed, WORD) && !holds(crossed, OTHER_WORD));
        }
    }

    assert_eq!(delete(&keyring, NAME).await, Ok(true));
    assert!(service.state().items.is_empty());
    assert_eq!(get(&keyring, NAME).await, Ok(None));
    assert_eq!(delete(&keyring, NAME).await, Ok(false));
}

/// A keyring that speaks only the session `plain` is refused: Mimir asks
/// for the encrypted session, hears "not supported", and neither asks for
/// `plain` nor sends or reads a secret.
///
/// Would fail if: `Client::session` fell back to `plain` where the
/// encrypted session is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_keyring_that_speaks_only_plain_is_refused_and_gets_no_secret() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let service = serve(&bus).await;
    {
        let mut state = service.state();
        state.plain_only = true;
        state.plant(LABEL, &[("application", MARK), ("id", OTHER_NAME)], WORD);
    }
    let keyring = keyring(&bus);
    assert_eq!(put(&keyring, NAME, WORD).await, Err(KeyringError::Refused));
    assert_eq!(get(&keyring, OTHER_NAME).await, Err(KeyringError::Refused));
    let state = service.state();
    assert_eq!(state.algorithms, [DH, DH]);
    assert!(state.on_the_bus.is_empty());
    assert_eq!(state.called(CREATE), 0);
    assert_eq!(state.called(GET_SECRET), 0);
    assert_eq!(state.items.len(), 1);
}

/// What another instance of Mimir keeps, and what lies under another
/// name, is never read, listed or deleted, even by a keyring whose search
/// returns everything it has: the attributes of every item are read and
/// compared by Mimir itself.
///
/// Would fail if: `Client::items_of` or `Client::entries` believed what
/// `SearchItems` returns, or the mark of the instance were left out of the
/// attributes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_entries_of_another_instance_and_of_another_name_are_left_alone() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let service = serve(&bus).await;
    {
        let mut state = service.state();
        state.search_returns_everything = true;
        state.plant(
            "of production",
            &[("application", "mimir"), ("id", NAME)],
            OTHER_WORD,
        );
        state.plant(
            "of dev",
            &[("application", "mimir-dev"), ("id", NAME)],
            OTHER_WORD,
        );
        state.plant(
            "of this one",
            &[("application", MARK), ("id", OTHER_NAME)],
            OTHER_WORD,
        );
        state.plant("of another program", &[("service", "mail")], OTHER_WORD);
    }
    let keyring = keyring(&bus);
    assert_eq!(get(&keyring, NAME).await, Ok(None));
    assert_eq!(
        entries(&keyring).await,
        Ok(vec![KeyringItem {
            id: OTHER_NAME.to_owned(),
            label: "of this one".to_owned(),
        }])
    );
    assert_eq!(delete(&keyring, NAME).await, Ok(false));
    assert_eq!(service.state().items.len(), 4);
    assert_eq!(service.state().called(GET_SECRET), 0);

    // Its own entry under that name is the one it reads and deletes.
    assert_eq!(put(&keyring, NAME, WORD).await, Ok(()));
    assert_eq!(get(&keyring, NAME).await, Ok(Some(WORD.to_vec())));
    assert_eq!(delete(&keyring, NAME).await, Ok(true));
    let state = service.state();
    assert_eq!(state.items.len(), 4);
    assert!(state.items.iter().all(|item| item.secret == OTHER_WORD));
}

/// Two entries under Mimir's mark and one name: which one is meant is not
/// guessed. Reading is refused, and forgetting removes both.
///
/// Would fail if: `Client::get` took the first of several.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_entries_under_one_name_are_refused_until_they_are_forgotten() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let service = serve(&bus).await;
    {
        let mut state = service.state();
        state.plant("one", &[("application", MARK), ("id", NAME)], WORD);
        state.plant("two", &[("application", MARK), ("id", NAME)], OTHER_WORD);
    }
    let keyring = keyring(&bus);
    assert_eq!(get(&keyring, NAME).await, Err(KeyringError::Refused));
    assert_eq!(service.state().called(GET_SECRET), 0);
    assert_eq!(delete(&keyring, NAME).await, Ok(true));
    assert!(service.state().items.is_empty());
}

/// A locked keyring is asked to open, puts its own question, and the
/// secret is read once the user opened it. Mimir puts the question once.
///
/// Would fail if: `Client::unlock` did not have the keyring put its
/// question, or `Client::prompt` did not wait for its end.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_locked_keyring_puts_its_own_question_and_opens() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let service = serve(&bus).await;
    {
        let mut state = service.state();
        state.plant(LABEL, &[("application", MARK), ("id", NAME)], WORD);
        state.locked = true;
        state.asked = Some(Asked::Opens);
    }
    let keyring = keyring(&bus);
    assert_eq!(get(&keyring, NAME).await, Ok(Some(WORD.to_vec())));
    assert_eq!(service.state().called(PUT_QUESTION), 1);
    assert_eq!(service.state().called(DISMISS), 0);
}

/// A question the user dismisses leaves the keyring locked, and Mimir says
/// "locked": nothing is read and nothing is kept.
///
/// Would fail if: a dismissed question were taken for an opened keyring,
/// or `IsLocked` were not told apart from other refusals in `kind_of`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dismissed_question_leaves_the_keyring_locked() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let service = serve(&bus).await;
    {
        let mut state = service.state();
        state.plant(LABEL, &[("application", MARK), ("id", NAME)], WORD);
        state.locked = true;
        state.asked = Some(Asked::Dismisses);
    }
    let keyring = keyring(&bus);
    assert_eq!(get(&keyring, NAME).await, Err(KeyringError::Locked));
    assert_eq!(
        put(&keyring, OTHER_NAME, WORD).await,
        Err(KeyringError::Locked)
    );
    let state = service.state();
    assert_eq!(state.called(GET_SECRET), 0);
    assert_eq!(state.called(CREATE), 0);
    assert_eq!(state.items.len(), 1);
}

/// A question nobody answers ends when Mimir's patience for it is over:
/// Mimir dismisses the question, says that the keyring did not answer in
/// time, and is back well within its bounds.
///
/// Would fail if: `Client::prompt` waited without a bound, or left the
/// keyring's question standing when it gave up.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_question_nobody_answers_ends_in_time_and_is_dismissed() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let service = serve(&bus).await;
    {
        let mut state = service.state();
        state.plant(LABEL, &[("application", MARK), ("id", NAME)], WORD);
        state.locked = true;
        state.asked = Some(Asked::Silent);
    }
    let keyring = keyring(&bus);
    let began = Instant::now();
    assert_eq!(get(&keyring, NAME).await, Err(KeyringError::Slow));
    let took = began.elapsed();
    assert!(took >= QUESTION, "{took:?}");
    // Not by the bound of the whole call, which is much later.
    assert!(took < QUESTION + CALL * 4, "{took:?}");
    assert_eq!(service.state().called(PUT_QUESTION), 1);
    assert_eq!(service.state().called(DISMISS), 1);
    assert_eq!(keyring.under_way(), 0);
}

/// With no patience for a question, none is put: a locked keyring is
/// "locked" at once.
///
/// Would fail if: `Client::prompt` put the question before it looked at
/// the patience.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_no_patience_for_a_question_none_is_put() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let service = serve(&bus).await;
    {
        let mut state = service.state();
        state.plant(LABEL, &[("application", MARK), ("id", NAME)], WORD);
        state.locked = true;
        state.asked = Some(Asked::Opens);
    }
    let keyring = keyring_with(
        &bus,
        Patience {
            call: CALL,
            prompt: Duration::ZERO,
        },
    );
    assert_eq!(get(&keyring, NAME).await, Err(KeyringError::Locked));
    assert_eq!(service.state().called(PUT_QUESTION), 0);
    assert!(service.state().locked);
}

/// Listing what Mimir holds never opens the keyring: no unlock, no
/// question, no session, no value. The names and descriptions of a locked
/// keyring are told all the same.
///
/// Would fail if: `Client::entries` (or `kept`, or `available`) unlocked,
/// opened a session or read a secret.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn listing_opens_nothing_and_reads_no_value() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let service = serve(&bus).await;
    {
        let mut state = service.state();
        state.plant(LABEL, &[("application", MARK), ("id", NAME)], WORD);
        state.locked = true;
        state.asked = Some(Asked::Opens);
    }
    let keyring = keyring(&bus);
    assert!(available(&keyring).await);
    assert_eq!(
        entries(&keyring).await,
        Ok(vec![KeyringItem {
            id: NAME.to_owned(),
            label: LABEL.to_owned(),
        }])
    );
    let state = service.state();
    assert!(state.locked);
    for call in [UNLOCK, PUT_QUESTION, OPEN_SESSION, GET_SECRET, CREATE] {
        assert_eq!(state.called(call), 0, "{call}");
    }
    assert_eq!(state.called(SEARCH), 1);
}

/// A description goes into the keyring as one plain line: no line break
/// and no control character of a profile's name reaches the program that
/// shows the user their keyring.
///
/// Would fail if: `SystemKeyring::put_labelled` passed the label on as it
/// came.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_description_is_kept_as_one_plain_line() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let service = serve(&bus).await;
    let keyring = keyring(&bus);
    let stored = {
        let keyring = Arc::clone(&keyring);
        away(move || {
            keyring.put_labelled(
                NAME,
                "Mimir: Build\nbox\u{1b}[31m  (SSH)\u{7}",
                &Secret::new(WORD.to_vec()),
            )
        })
        .await
    };
    assert_eq!(stored, Ok(()));
    assert_eq!(service.state().items[0].label, "Mimir: Build box[31m (SSH)");
}

/// A bus without a keyring: none is offered, every call says "missing" at
/// once, and nothing is started. (The bus of the tests could start nothing
/// either: it knows no service, which this checks as well.)
///
/// Would fail if: `kind_of` did not tell "nobody has this name" from a
/// refusal, or `Client::available` asked the bus to start the keyring.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bus_without_a_keyring_has_none_and_nothing_is_started() {
    let Some(bus) = private_bus().await else {
        return;
    };
    // The harness itself: this bus can start no service at all, so no
    // call of a test can ever bring the real keyring daemon up.
    let connection = zbus::connection::Builder::address(bus.address.as_str())
        .build()
        .await
        .unwrap();
    let startable = connection
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "ListActivatableNames",
            &(),
        )
        .await
        .unwrap()
        .body()
        .deserialize::<Vec<String>>()
        .unwrap();
    assert!(
        startable.iter().all(|name| name == "org.freedesktop.DBus"),
        "the bus of the tests could start: {startable:?}"
    );

    let keyring = keyring(&bus);
    let began = Instant::now();
    assert!(!available(&keyring).await);
    assert_eq!(get(&keyring, NAME).await, Err(KeyringError::Missing));
    assert_eq!(entries(&keyring).await, Err(KeyringError::Missing));
    assert_eq!(put(&keyring, NAME, WORD).await, Err(KeyringError::Missing));
    assert_eq!(delete(&keyring, NAME).await, Err(KeyringError::Missing));
    // Five questions, none of which waited for its bound.
    assert!(began.elapsed() < CALL * 3, "{:?}", began.elapsed());
}

/// No bus at all (a machine without a desktop session): the same answer,
/// at once.
///
/// Would fail if: `Client::connect` waited for a bus that is not there, or
/// told its absence as anything but "missing".
#[test]
fn without_a_bus_the_keyring_is_missing_at_once() {
    let place = tempfile::tempdir().unwrap();
    let address = format!("unix:path={}", place.path().join("no-bus").display());
    let keyring = SystemKeyring::at(&address, MARK);
    let began = Instant::now();
    assert!(!keyring.available());
    assert_eq!(
        keyring.get(NAME).map(|found| found.is_some()),
        Err(KeyringError::Missing)
    );
    assert_eq!(keyring.kept(), Err(KeyringError::Missing));
    assert!(began.elapsed() < AT_ONCE * 3, "{:?}", began.elapsed());
}

/// A keyring that answers nothing: every call ends when its bound is over
/// and says so, no thread stays behind, and while as many calls as Mimir
/// allows at once are waiting, one more is refused at once instead of
/// waiting too.
///
/// Would fail if: a call of `Client` had no bound, `SystemKeyring::ask`
/// waited for its thread without one, or `Turn::take` let every caller in.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_keyring_that_does_not_answer_is_slow_and_never_piles_threads_up() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let service = serve(&bus).await;
    service.state().silent = true;
    let patience = Patience {
        call: AT_ONCE * 3,
        prompt: QUESTION,
    };
    let keyring = keyring_with(&bus, patience);
    let began = Instant::now();
    let waiting: Vec<_> = (0..MOST_AT_ONCE)
        .map(|_| {
            let keyring = Arc::clone(&keyring);
            tokio::task::spawn_blocking(move || keyring.get(NAME).map(|found| found.is_some()))
        })
        .collect();
    // All of them are under way before the first one's bound is over.
    while keyring.under_way() < MOST_AT_ONCE {
        assert!(began.elapsed() < AT_ONCE, "they never started");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let asked = Instant::now();
    assert_eq!(get(&keyring, NAME).await, Err(KeyringError::Slow));
    assert!(asked.elapsed() < AT_ONCE, "one more waited");
    for call in waiting {
        assert_eq!(call.await.unwrap(), Err(KeyringError::Slow));
    }
    // One bound of a call each, side by side, and not the sum of them.
    let took = began.elapsed();
    assert!(took >= patience.call, "{took:?}");
    assert!(took < patience.call * 2, "{took:?}");
    assert_eq!(keyring.under_way(), 0);
    assert!(service.state().on_the_bus.is_empty());
}

/// A keyring that answers the key exchange with a public value that makes
/// the key guessable (1) gets no secret: the session is refused.
///
/// Would fail if: `Exchange::key_with` took any value, or `Client::put`
/// went on without a key.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_exchange_that_would_make_the_key_guessable_is_refused() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let service = serve(&bus).await;
    service.state().public_value = Some(vec![1]);
    let keyring = keyring(&bus);
    assert_eq!(put(&keyring, NAME, WORD).await, Err(KeyringError::Refused));
    let state = service.state();
    assert_eq!(state.called(CREATE), 0);
    assert!(state.on_the_bus.is_empty());
}

/// A keyring without a default collection has no place for a secret, and
/// Mimir makes none (that would ask the user for a new password in the
/// keyring's name): refused, and said.
///
/// Would fail if: `Client::put` created a collection, or wrote to the
/// path "/".
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_default_collection_nothing_is_kept_and_none_is_made() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let service = serve(&bus).await;
    service.state().no_collection = true;
    let keyring = keyring(&bus);
    assert_eq!(put(&keyring, NAME, WORD).await, Err(KeyringError::Refused));
    let state = service.state();
    assert_eq!(
        state.calls,
        ["org.freedesktop.Secret.Service.ReadAlias"],
        "nothing but the question for the default collection"
    );
}

/// Finding KR-M2: an entry the keyring does not let Mimir read is still
/// there. Forgetting it is an error and never "there was none", and neither
/// reading nor listing says that there is nothing.
///
/// Would fail if: `Client::attributes_if_there` skipped an item for any
/// other reason than that it is gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_entry_that_cannot_be_read_is_never_said_to_be_gone() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let service = serve(&bus).await;
    {
        let mut state = service.state();
        let path = state.plant(LABEL, &[("application", MARK), ("id", NAME)], WORD);
        state.denied = vec![path];
    }
    let keyring = keyring(&bus);
    assert_eq!(delete(&keyring, NAME).await, Err(KeyringError::Refused));
    assert_eq!(get(&keyring, NAME).await, Err(KeyringError::Refused));
    assert_eq!(entries(&keyring).await, Err(KeyringError::Refused));
    assert_eq!(service.state().items.len(), 1);
}

/// Finding KR-M2: a locked keyring is asked to open before something is
/// forgotten in it. If the user opens it the entry goes; if not, Mimir says
/// "locked", and the entry is still there.
///
/// Would fail if: `Client::delete` called `Delete` without `unlock`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_locked_keyring_is_asked_to_open_before_it_forgets() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let service = serve(&bus).await;
    {
        let mut state = service.state();
        state.plant(LABEL, &[("application", MARK), ("id", NAME)], WORD);
        state.locked = true;
        state.asked = Some(Asked::Dismisses);
    }
    let keyring = keyring(&bus);
    assert_eq!(delete(&keyring, NAME).await, Err(KeyringError::Locked));
    assert_eq!(service.state().items.len(), 1);
    assert_eq!(service.state().called(PUT_QUESTION), 1);
    service.state().asked = Some(Asked::Opens);
    assert_eq!(delete(&keyring, NAME).await, Ok(true));
    assert!(service.state().items.is_empty());
    assert_eq!(service.state().called(PUT_QUESTION), 2);
}

/// Reads away from the runtime, for a caller that may call it off.
fn reading_for(
    keyring: &Arc<SystemKeyring>,
    asking: &Arc<Asking>,
) -> tokio::task::JoinHandle<Result<bool, KeyringError>> {
    let (keyring, asking) = (Arc::clone(keyring), Arc::clone(asking));
    tokio::task::spawn_blocking(move || {
        keyring
            .get_for(NAME, &asking)
            .map(|found| found.is_some())
    })
}

/// Finding KR-M4: a login that ends while the keyring's question is on the
/// screen calls it off, and the question goes at once, long before the
/// patience for it is over. The turn is free again.
///
/// Would fail if: `Client::prompt` waited for the end of the question
/// alone, or `Client::take_back` could be called off itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_question_that_is_called_off_is_dismissed_at_once() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let service = serve(&bus).await;
    {
        let mut state = service.state();
        state.plant(LABEL, &[("application", MARK), ("id", NAME)], WORD);
        state.locked = true;
        state.asked = Some(Asked::Silent);
    }
    let keyring = keyring_with(
        &bus,
        Patience {
            call: CALL,
            prompt: AT_ONCE * 10,
        },
    );
    let asking = Asking::new();
    let reading = reading_for(&keyring, &asking);
    let began = Instant::now();
    while service.state().called(PUT_QUESTION) == 0 {
        assert!(began.elapsed() < AT_ONCE * 3, "no question was put");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(service.state().called(DISMISS), 0);
    let called_off = Instant::now();
    asking.call_off();
    assert_eq!(reading.await.unwrap(), Err(KeyringError::Slow));
    assert!(called_off.elapsed() < AT_ONCE, "{:?}", called_off.elapsed());
    assert_eq!(service.state().called(DISMISS), 1);
    assert_eq!(service.state().called(GET_SECRET), 0);
    assert_eq!(keyring.under_way(), 0);
}

/// The same behind a keyring that answers nothing: the turn of a login that
/// ended is free at once, and one that was called off before it began asks
/// the keyring nothing.
///
/// Would fail if: `Client::call_to` or `Client::connect` waited for their
/// bound alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_read_that_is_called_off_gives_its_turn_back() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let service = serve(&bus).await;
    service.state().silent = true;
    let keyring = keyring_with(
        &bus,
        Patience {
            call: AT_ONCE * 10,
            prompt: QUESTION,
        },
    );
    let asking = Asking::new();
    let reading = reading_for(&keyring, &asking);
    let began = Instant::now();
    while service.state().called(SEARCH) == 0 {
        assert!(began.elapsed() < AT_ONCE * 3, "nothing was asked");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let called_off = Instant::now();
    asking.call_off();
    assert_eq!(reading.await.unwrap(), Err(KeyringError::Slow));
    assert!(called_off.elapsed() < AT_ONCE, "{:?}", called_off.elapsed());
    assert_eq!(keyring.under_way(), 0);

    assert_eq!(
        reading_for(&keyring, &asking).await.unwrap(),
        Err(KeyringError::Slow)
    );
    assert_eq!(service.state().called(SEARCH), 1);
}
