//! The system's keyring as a source of secrets (`docs/SPEC.md`, "Der
//! System-Schlüsselbund als zweite Quelle").
//!
//! [`Keyring`] is the source a profile names as `keyring`. It talks to the
//! keyring through a [`KeyringBackend`]: the real one speaks the Secret
//! Service API of D-Bus (`crate::keyring_system`, built only with the
//! feature `system-keyring`); tests give it a stand-in and never touch the
//! keyring of the user.
//!
//! A secret lies in the keyring under the attributes `application=mimir`
//! and `id=<name of the secret>`. A keyring that cannot be reached, is
//! locked or refuses is said as such ([`SecretError::KeyringMissing`],
//! [`SecretError::KeyringLocked`], [`SecretError::KeyringRefused`]); no
//! other source stands in for it.

use crate::secrets::{Secret, SecretError, SecretId, SecretSource, MAX_SECRET};

/// What the keyring is called in a profile.
pub const KEYRING: &str = "keyring";

/// Why the keyring did not do what it was asked. Never more words than
/// the kind: what the keyring says of itself could name a secret.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum KeyringError {
    /// There is no keyring, or no connection to it.
    #[error("the keyring cannot be reached")]
    Missing,
    /// The keyring is locked, or the user dismissed its question to open.
    #[error("the keyring is locked")]
    Locked,
    #[error("the keyring refused")]
    Refused,
}

/// The way to a keyring: the four things a source of secrets does, by the
/// name of the secret.
pub trait KeyringBackend: Send + Sync {
    /// The secret of this name, or `None` if the keyring has none.
    fn get(&self, id: &str) -> Result<Option<Secret>, KeyringError>;
    /// Keeps the secret under this name, in the place of what was there.
    fn put(&self, id: &str, secret: &Secret) -> Result<(), KeyringError>;
    /// Deletes the secret of this name. `false` if there was none.
    fn delete(&self, id: &str) -> Result<bool, KeyringError>;
    /// The names of Mimir's secrets in the keyring, in any order.
    fn kept(&self) -> Result<Vec<String>, KeyringError>;
}

/// The system's keyring as a source of secrets.
pub struct Keyring {
    backend: Box<dyn KeyringBackend>,
}

impl Keyring {
    pub fn new(backend: Box<dyn KeyringBackend>) -> Self {
        Self { backend }
    }
}

fn failure(error: KeyringError) -> SecretError {
    match error {
        KeyringError::Missing => SecretError::KeyringMissing,
        KeyringError::Locked => SecretError::KeyringLocked,
        KeyringError::Refused => SecretError::KeyringRefused,
    }
}

impl SecretSource for Keyring {
    fn name(&self) -> &'static str {
        KEYRING
    }

    fn get(&self, id: &SecretId) -> Result<Option<Secret>, SecretError> {
        let found = self.backend.get(id.as_str()).map_err(failure)?;
        match found {
            // What the keyring holds under Mimir's name is data: a secret
            // larger than any Mimir keeps is not taken.
            Some(secret) if secret.expose().len() > MAX_SECRET => Err(SecretError::TooLarge),
            found => Ok(found),
        }
    }

    fn put(&self, id: &SecretId, secret: &Secret) -> Result<(), SecretError> {
        if secret.expose().len() > MAX_SECRET {
            return Err(SecretError::TooLarge);
        }
        self.backend.put(id.as_str(), secret).map_err(failure)
    }

    fn delete(&self, id: &SecretId) -> Result<bool, SecretError> {
        self.backend.delete(id.as_str()).map_err(failure)
    }

    fn kept(&self) -> Result<Vec<SecretId>, SecretError> {
        let mut kept: Vec<SecretId> = self
            .backend
            .kept()
            .map_err(failure)?
            .iter()
            .filter_map(|name| SecretId::new(name))
            .collect();
        kept.sort();
        kept.dedup();
        Ok(kept)
    }
}
