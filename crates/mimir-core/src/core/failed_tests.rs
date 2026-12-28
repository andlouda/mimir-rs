//! What a core that failed leaves behind of the vault: nothing (finding R1
//! of the seventh review).

use std::time::Duration;

use super::*;
use crate::screen_lock::Seen;
use crate::seal::Reading;
use crate::vault_lock::OpenWithTheCore;
use crate::vault_watch::next_seen;

const MASTER: &str = "not-a-real-master-password";

/// Before: the vault stayed open for the rest of the run, with nothing left
/// that would lock it, and the window was told only that the core failed.
/// Fails without `vault.end(…)` in `run`, and without the word being sent
/// at once by `LockTeller::end`.
#[tokio::test]
async fn a_core_that_fails_locks_the_vault_before_it_says_so() {
    let place = tempfile::tempdir().unwrap();
    let (core, mut events) = Core::start(CoreOptions {
        vault: Some(place.path().join("vault")),
        data: Some(place.path().join("data")),
        ..CoreOptions::default()
    });
    let master = SecretText::new(MASTER.to_owned());
    assert_eq!(
        core.request(Request::SetUpVault { master }).await,
        Response::Done
    );
    let seals = core.seals();
    assert!(matches!(seals.reading(), Reading::Open(_)));

    assert!(core.envelopes.send(Envelope::Panic).await.is_ok());
    let mut told = Vec::new();
    while !told.contains(&Event::CoreFailed {}) {
        let event = tokio::time::timeout(Duration::from_secs(20), events.recv()).await;
        told.push(event.expect("told in time").expect("told before the end"));
    }

    let locked = Event::VaultLocked {
        why: VaultLockReason::CoreEnded,
    };
    assert!(told.contains(&locked), "the lock comes first: {told:?}");
    assert!(
        matches!(seals.reading(), Reading::Withheld(_)),
        "whoever still holds the vault finds it locked"
    );
}

/// An opening that is under way when the core ends (a key is made from the
/// master password on a thread of its own) must not open the vault again.
/// Fails if `Vault::keep_key` does not ask whether the vault is locked for
/// good, or if the end of the core only calls `Vault::lock`.
#[test]
fn a_vault_locked_with_the_core_does_not_open_again_in_this_run() {
    let place = tempfile::tempdir().unwrap();
    let vault = Arc::new(Vault::open(&place.path().join("vault")));
    let master = Secret::new(MASTER.as_bytes().to_vec());
    vault.set_up(&master).unwrap();
    assert!(vault.is_open());

    // However the task of the core ends, what it held is dropped.
    drop(OpenWithTheCore::new(Some(Arc::clone(&vault)), None));

    assert!(!vault.is_open());
    assert!(matches!(vault.unlock(&master), Err(SecretError::Locked)));
    assert!(!vault.is_open());
    // The vault itself is whole: the next run opens it.
    let next = Vault::open(&place.path().join("vault"));
    next.unlock(&master).unwrap();
    assert!(next.is_open());
}

/// A watcher of logind that is gone hears no screen lock. Before, the core
/// went on as if it did, and "only on screen lock and suspend" kept the
/// vault open for good. Fails if `next_seen` waits for ever instead. (The
/// watch over the vault asks it now, on its own thread: `crate::vault_watch`.)
#[tokio::test]
async fn a_watcher_that_ended_is_told_as_one_that_hears_nothing() {
    let (seen, receiver) = mpsc::channel(1);
    let mut watcher = Some(receiver);
    drop(seen);
    let told = tokio::time::timeout(Duration::from_secs(20), next_seen(&mut watcher)).await;
    assert!(matches!(told, Ok(Seen::Watching(false))), "{told:?}");
    assert!(watcher.is_none());
}
