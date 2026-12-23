//! The system's keyring through the Secret Service API of D-Bus, with the
//! crate `secret-service` (blocking calls; the core calls a source of
//! secrets on a thread of its own).
//!
//! Built only with the feature `system-keyring` of `mimir-core`, which
//! also needs the crate itself as a dependency: see `docs/BLOCKED.md`,
//! "Vault-Export, -Import und Schlüsselbund: Entscheidungen beim Bau". No
//! test uses this module; tests give [`crate::keyring::Keyring`] a
//! stand-in and never touch the keyring of the user.
//!
//! Every call opens its own connection, so that a keyring that appears
//! or is opened while Mimir runs is found. The session with the keyring
//! is encrypted (`EncryptionType::Dh`): a secret does not cross the bus
//! in clear.

use std::collections::HashMap;

use secret_service::blocking::SecretService;
use secret_service::{EncryptionType, Error};

use crate::keyring::{KeyringBackend, KeyringError};
use crate::secrets::Secret;

/// The attribute every secret of this instance carries in the keyring:
/// another instance neither finds, lists nor deletes them.
fn application() -> &'static str {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(|| crate::instance::current().keyring_application())
}

/// The keyring of the session of this user.
pub struct SystemKeyring;

impl SystemKeyring {
    /// Whether a keyring answers right now. Asks nothing that opens it.
    pub fn reachable() -> bool {
        SecretService::connect(EncryptionType::Dh).is_ok()
    }
}

/// The kind of a failure, and nothing the keyring said.
fn failure(error: Error) -> KeyringError {
    match error {
        Error::Locked | Error::Prompt | Error::PromptDisconnected => KeyringError::Locked,
        Error::Unavailable | Error::Zbus(_) | Error::ZbusFdo(_) => KeyringError::Missing,
        _ => KeyringError::Refused,
    }
}

fn connect() -> Result<SecretService<'static>, KeyringError> {
    SecretService::connect(EncryptionType::Dh).map_err(failure)
}

/// The attributes of the secret of this name.
fn attributes(id: &str) -> HashMap<&str, &str> {
    HashMap::from([("application", application()), ("id", id)])
}

impl KeyringBackend for SystemKeyring {
    fn get(&self, id: &str) -> Result<Option<Secret>, KeyringError> {
        let service = connect()?;
        let found = service.search_items(attributes(id)).map_err(failure)?;
        let Some(item) = found.unlocked.first().or(found.locked.first()) else {
            return Ok(None);
        };
        // A locked item asks the user through the keyring's own question;
        // dismissed, it stays locked and that is said.
        item.ensure_unlocked().map_err(failure)?;
        let secret = item.get_secret().map_err(failure)?;
        Ok(Some(Secret::new(secret)))
    }

    fn put(&self, id: &str, secret: &Secret) -> Result<(), KeyringError> {
        let service = connect()?;
        let collection = service.get_default_collection().map_err(failure)?;
        collection.ensure_unlocked().map_err(failure)?;
        let label = format!("Mimir: {id}");
        collection
            .create_item(&label, attributes(id), secret.expose(), true, "text/plain")
            .map_err(failure)?;
        Ok(())
    }

    fn delete(&self, id: &str) -> Result<bool, KeyringError> {
        let service = connect()?;
        let found = service.search_items(attributes(id)).map_err(failure)?;
        let mut deleted = false;
        for item in found.unlocked.iter().chain(found.locked.iter()) {
            item.delete().map_err(failure)?;
            deleted = true;
        }
        Ok(deleted)
    }

    fn kept(&self) -> Result<Vec<String>, KeyringError> {
        let service = connect()?;
        let found = service
            .search_items(HashMap::from([("application", application())]))
            .map_err(failure)?;
        let mut kept = Vec::new();
        // The attributes of an item can be read while it is locked.
        for item in found.unlocked.iter().chain(found.locked.iter()) {
            if let Some(id) = item.get_attributes().map_err(failure)?.remove("id") {
                kept.push(id);
            }
        }
        Ok(kept)
    }
}
