//! Mimir's client of the Secret Service API where only a page asks: lists
//! of what Mimir holds and the question whether a keyring is there
//! (`mimir_core::keyring_system`; `docs/SPEC.md`, "Der
//! System-Schlüsselbund als zweite Quelle"; findings VK-M3, VK-L2, VK-L3 and
//! VK-L4 of the review of 24 December 2026).
//!
//! As in `tests/keyring_system.rs`: a stand-in for the keyring that this
//! test serves itself, on a bus this test starts itself, never the session
//! bus of the user and never their keyring. Without `dbus-daemon` every
//! test here says "SKIPPED" where the check can see it
//! (`tests/support/secret_service.rs`) and checks nothing.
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
use mimir_core::keyring::{KeyringBackend, KeyringError, KeyringItem};
use mimir_core::keyring_system::{Patience, LISTS_AT_ONCE, MOST_AT_ONCE};
use secret_service::{private_bus, private_bus_that_can_start, serve};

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
