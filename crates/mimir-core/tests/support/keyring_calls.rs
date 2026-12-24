//! What the tests of Mimir's keyring client share
//! (`tests/keyring_system.rs`, `tests/keyring_lists.rs`): the names and
//! words they use, the bounds, and the calls of the client, made away from
//! the runtime that serves the stand-in.
//!
//! No secret in this file is anyone's: the words are made up for the tests.

#![allow(dead_code)]

use std::sync::Arc;
use std::time::Duration;

use mimir_core::keyring::{KeyringBackend, KeyringError, KeyringItem};
use mimir_core::keyring_system::{Patience, SystemKeyring};
use mimir_core::secrets::Secret;

use super::secret_service::Bus;

/// The mark of the instance these tests are.
pub const MARK: &str = "mimir-test";
pub const NAME: &str = "ssh/0123456789abcdef0123456789abcdef/login";
pub const OTHER_NAME: &str = "ssh/0123456789abcdef0123456789abcdef/jump";
pub const WORD: &[u8] = b"not-a-real-password";
pub const OTHER_WORD: &[u8] = b"not-a-real-password-either";
pub const LABEL: &str = "Mimir: Build box (SSH)";
pub const DH: &str = "dh-ietf1024-sha256-aes128-cbc-pkcs7";
/// Bounds short enough for a test, long enough for a loaded machine.
pub const CALL: Duration = Duration::from_secs(4);
pub const QUESTION: Duration = Duration::from_secs(2);
/// How long something that should come at once may take on the development
/// machine while a build runs beside the tests at low priority (finding
/// VK-L8: the first bounds here were one or two seconds). Where a test
/// tells "at once" from "after a bound was over", that bound is longer
/// than this.
pub const AT_ONCE: Duration = Duration::from_secs(6);

pub fn keyring(bus: &Bus) -> Arc<SystemKeyring> {
    keyring_with(
        bus,
        Patience {
            call: CALL,
            prompt: QUESTION,
        },
    )
}

pub fn keyring_with(bus: &Bus, patience: Patience) -> Arc<SystemKeyring> {
    Arc::new(SystemKeyring::at(&bus.address, MARK).with_patience(patience))
}

/// The calls of the backend block: away from the runtime that serves the
/// stand-in.
pub async fn away<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(work).await.unwrap()
}

pub async fn get(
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

pub async fn put(
    keyring: &Arc<SystemKeyring>,
    name: &'static str,
    word: &'static [u8],
) -> Result<(), KeyringError> {
    let keyring = Arc::clone(keyring);
    away(move || keyring.put_labelled(name, LABEL, &Secret::new(word.to_vec()))).await
}

pub async fn delete(
    keyring: &Arc<SystemKeyring>,
    name: &'static str,
) -> Result<bool, KeyringError> {
    let keyring = Arc::clone(keyring);
    away(move || keyring.delete(name)).await
}

pub async fn entries(keyring: &Arc<SystemKeyring>) -> Result<Vec<KeyringItem>, KeyringError> {
    let keyring = Arc::clone(keyring);
    away(move || keyring.entries()).await
}

pub async fn available(keyring: &Arc<SystemKeyring>) -> bool {
    let keyring = Arc::clone(keyring);
    away(move || keyring.available()).await
}

pub fn holds(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

pub const SEARCH: &str = "org.freedesktop.Secret.Service.SearchItems";
pub const OPEN_SESSION: &str = "org.freedesktop.Secret.Service.OpenSession";
pub const UNLOCK: &str = "org.freedesktop.Secret.Service.Unlock";
pub const CREATE: &str = "org.freedesktop.Secret.Collection.CreateItem";
pub const GET_SECRET: &str = "org.freedesktop.Secret.Item.GetSecret";
pub const PUT_QUESTION: &str = "org.freedesktop.Secret.Prompt.Prompt";
pub const DISMISS: &str = "org.freedesktop.Secret.Prompt.Dismiss";
