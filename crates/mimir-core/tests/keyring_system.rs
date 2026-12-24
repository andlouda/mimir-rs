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

#[path = "support/secret_service.rs"]
mod secret_service;

use std::sync::Arc;
use std::time::{Duration, Instant};

use mimir_core::keyring::{KeyringBackend, KeyringError, KeyringItem};
use mimir_core::keyring_system::{Patience, SystemKeyring, LISTS_AT_ONCE, MOST_AT_ONCE};
use mimir_core::secrets::Secret;
use secret_service::{private_bus, private_bus_that_can_start, serve, Asked, Bus};

/// The mark of the instance these tests are.
const MARK: &str = "mimir-test";
const NAME: &str = "ssh/0123456789abcdef0123456789abcdef/login";
const OTHER_NAME: &str = "ssh/0123456789abcdef0123456789abcdef/jump";
const WORD: &[u8] = b"not-a-real-password";
const OTHER_WORD: &[u8] = b"not-a-real-password-either";
const LABEL: &str = "Mimir: Build box (SSH)";
const DH: &str = "dh-ietf1024-sha256-aes128-cbc-pkcs7";
/// Bounds short enough for a test, long enough for a loaded machine.
const CALL: Duration = Duration::from_secs(4);
const QUESTION: Duration = Duration::from_secs(2);
/// How long something that should come at once may take on the development
/// machine while a build runs beside the tests at low priority (finding
/// VK-L8: the first bounds here were one or two seconds). Where a test
/// tells "at once" from "after a bound was over", that bound is longer
/// than this.
const AT_ONCE: Duration = Duration::from_secs(6);

fn keyring(bus: &Bus) -> Arc<SystemKeyring> {
    keyring_with(
        bus,
        Patience {
            call: CALL,
            prompt: QUESTION,
        },
    )
}

fn keyring_with(bus: &Bus, patience: Patience) -> Arc<SystemKeyring> {
    Arc::new(SystemKeyring::at(&bus.address, MARK).with_patience(patience))
}

/// The calls of the backend block: away from the runtime that serves the
/// stand-in.
async fn away<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(work).await.unwrap()
}

async fn get(
    keyring: &Arc<SystemKeyring>,
    name: &'static str,
) -> Result<Option<Vec<u8>>, KeyringError> {
    let keyring = Arc::clone(keyring);
    away(move || {
        keyring
            .get(name)
            .map(|found| found.map(|secret| secret.expose().to_vec()))
    })
    .await
}

async fn put(
    keyring: &Arc<SystemKeyring>,
    name: &'static str,
    word: &'static [u8],
) -> Result<(), KeyringError> {
    let keyring = Arc::clone(keyring);
    away(move || keyring.put_labelled(name, LABEL, &Secret::new(word.to_vec()))).await
}

async fn delete(keyring: &Arc<SystemKeyring>, name: &'static str) -> Result<bool, KeyringError> {
    let keyring = Arc::clone(keyring);
    away(move || keyring.delete(name)).await
}

async fn entries(keyring: &Arc<SystemKeyring>) -> Result<Vec<KeyringItem>, KeyringError> {
    let keyring = Arc::clone(keyring);
    away(move || keyring.entries()).await
}

async fn available(keyring: &Arc<SystemKeyring>) -> bool {
    let keyring = Arc::clone(keyring);
    away(move || keyring.available()).await
}

fn holds(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

const SEARCH: &str = "org.freedesktop.Secret.Service.SearchItems";
const OPEN_SESSION: &str = "org.freedesktop.Secret.Service.OpenSession";
const UNLOCK: &str = "org.freedesktop.Secret.Service.Unlock";
const CREATE: &str = "org.freedesktop.Secret.Collection.CreateItem";
const GET_SECRET: &str = "org.freedesktop.Secret.Item.GetSecret";
const PUT_QUESTION: &str = "org.freedesktop.Secret.Prompt.Prompt";
const DISMISS: &str = "org.freedesktop.Secret.Prompt.Dismiss";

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

/// Finding VK-M3 (a): on a desktop where the bus can start the keyring's
/// service but it is not running, a list starts nothing. The keyring is
/// offered (it could answer), and what Mimir holds in it is "no keyring
/// answers" until something the user asked for has started it. The names
/// looked at before a login of a profile that names the keyring are such a
/// thing, and do start it.
///
/// The "service" this bus can start is a script of the test that writes
/// down that it was started; no keyring is anywhere near.
///
/// Would fail if: the calls of `Ask::Entries` or `Ask::Available` went out
/// without `NO_AUTO_START` (`Client::call_starting_nothing`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_list_never_starts_the_service_of_the_keyring() {
    use std::os::unix::fs::PermissionsExt;
    let place = tempfile::tempdir().unwrap();
    let started = place.path().join("started");
    let program = place.path().join("not-a-keyring");
    std::fs::write(
        &program,
        format!(
            "#!/bin/sh\necho started >> '{}'\nexit 1\n",
            started.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
    let Some(bus) = private_bus_that_can_start(&program).await else {
        return;
    };
    let keyring = keyring(&bus);
    // It could answer: the bus can start it.
    assert!(available(&keyring).await);
    assert_eq!(entries(&keyring).await, Err(KeyringError::Missing));
    assert!(available(&keyring).await);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        !started.exists(),
        "a list started the service of the keyring"
    );

    // The connect of a profile that names the keyring may start it.
    let names = {
        let keyring = Arc::clone(&keyring);
        away(move || keyring.kept()).await
    };
    assert!(names.is_err(), "the script is no keyring: {names:?}");
    let began = Instant::now();
    while !started.exists() {
        assert!(
            began.elapsed() < Duration::from_secs(20),
            "the harness cannot start anything: the test above proved nothing"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Finding VK-M3 (b): lists have a turn of their own. Behind a keyring that
/// answers nothing, any number of lists leaves every turn of the logins
/// free: at most one list is under way, the others come back at once, and
/// a login's read still gets its turn (it waits its own bound, instead of
/// being refused at once).
///
/// Would fail if: `SystemKeyring::ask` counted lists and logins together,
/// or `entries` started a list behind one that is under way.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lists_behind_a_keyring_that_hangs_take_no_turn_of_a_login() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let service = serve(&bus).await;
    service.state().silent = true;
    let patience = Patience {
        call: Duration::from_secs(3),
        prompt: QUESTION,
    };
    let keyring = keyring_with(&bus, patience);
    let lists: Vec<_> = (0..MOST_AT_ONCE + 4)
        .map(|_| {
            let keyring = Arc::clone(&keyring);
            tokio::task::spawn_blocking(move || keyring.entries())
        })
        .collect();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(keyring.lists_under_way() <= LISTS_AT_ONCE);
    assert_eq!(keyring.under_way(), 0, "a list took a turn of the logins");
    let began = Instant::now();
    assert_eq!(get(&keyring, NAME).await, Err(KeyringError::Slow));
    assert!(
        began.elapsed() >= Duration::from_secs(2),
        "the read was refused a turn: {:?}",
        began.elapsed()
    );
    for list in lists {
        assert_eq!(list.await.unwrap(), Err(KeyringError::Slow));
    }
    assert_eq!(keyring.lists_under_way(), 0);
}

/// A list is believed for a few seconds: pages that ask again and again
/// cost the keyring one search, and what Mimir itself keeps or forgets
/// there is seen at once.
///
/// Would fail if: `SystemKeyring::entries` asked the bus every time, or
/// `put_labelled` and `delete` left the last list standing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_list_is_asked_for_once_and_made_anew_after_a_change() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let service = serve(&bus).await;
    let keyring = keyring(&bus);
    for _ in 0..5 {
        assert_eq!(entries(&keyring).await, Ok(Vec::new()));
    }
    assert_eq!(service.state().called(SEARCH), 1);
    assert_eq!(put(&keyring, NAME, WORD).await, Ok(()));
    let listed = entries(&keyring).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(delete(&keyring, NAME).await, Ok(true));
    assert_eq!(entries(&keyring).await, Ok(Vec::new()));
}

/// Finding VK-L2: an item that is gone by the time its attributes are read
/// (deleted between the search and the read) is skipped. The entries that
/// are there are still read and listed.
///
/// Would fail if: `Client::items_of` or `Client::entries` gave up on the
/// first item whose attributes cannot be read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_item_that_is_gone_since_the_search_fails_neither_the_read_nor_the_list() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let service = serve(&bus).await;
    {
        let mut state = service.state();
        state.ghosts = vec![format!("{}/gone", secret_service::COLLECTION)];
        state.plant(LABEL, &[("application", MARK), ("id", NAME)], WORD);
    }
    let keyring = keyring(&bus);
    assert_eq!(get(&keyring, NAME).await, Ok(Some(WORD.to_vec())));
    assert_eq!(
        entries(&keyring).await,
        Ok(vec![KeyringItem {
            id: NAME.to_owned(),
            label: LABEL.to_owned(),
        }])
    );
    assert_eq!(delete(&keyring, NAME).await, Ok(true));
}

/// Finding VK-L3: a reply larger than anything Mimir could have asked for
/// is refused before it is decoded: whoever owns the name of the keyring
/// decides what it sends, not how much of it Mimir takes apart.
///
/// Would fail if: `Client::call_to` handed on a reply of any size.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reply_larger_than_anything_asked_for_is_refused() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let service = serve(&bus).await;
    {
        let mut state = service.state();
        state.plant(LABEL, &[("application", MARK), ("id", NAME)], WORD);
        state.floods = true;
    }
    let keyring = keyring(&bus);
    assert_eq!(entries(&keyring).await, Err(KeyringError::Refused));
    assert_eq!(get(&keyring, NAME).await, Err(KeyringError::Refused));
    let state = service.state();
    assert_eq!(state.called(GET_SECRET), 0);
    assert_eq!(state.called("org.freedesktop.DBus.Properties.Get"), 0);
}

/// Finding VK-L4: "no keyring" is believed only from the bus. While a list
/// is under way behind a keyring that hangs, the question whether a
/// keyring is there gets no turn; the last answer of the bus stands, and
/// the keyring is not taken away from the form or skipped when a profile
/// is deleted.
///
/// Would fail if: `SystemKeyring::available` kept "no" for an answer that
/// did not come from the bus (a turn refused, a bound that was over).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_question_that_got_no_turn_does_not_make_the_keyring_go_away() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let service = serve(&bus).await;
    let patience = Patience {
        call: AT_ONCE * 3,
        prompt: QUESTION,
    };
    let keyring = keyring_with(&bus, patience);
    assert!(available(&keyring).await, "the bus said yes");
    // A list hangs and holds the one turn of the lists, for longer than
    // the answer above is believed.
    service.state().silent = true;
    let hanging = {
        let keyring = Arc::clone(&keyring);
        tokio::task::spawn_blocking(move || keyring.entries())
    };
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert_eq!(keyring.lists_under_way(), 1, "the list is still under way");
    let began = Instant::now();
    assert!(
        available(&keyring).await,
        "a refused turn was taken for a no"
    );
    assert!(began.elapsed() < AT_ONCE);
    assert_eq!(hanging.await.unwrap(), Err(KeyringError::Slow));
}
