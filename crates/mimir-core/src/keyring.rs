//! The system's keyring as a source of secrets (`docs/SPEC.md`, "Der
//! System-Schlüsselbund als zweite Quelle").
//!
//! [`Keyring`] is the source a profile names as `keyring`. It talks to the
//! keyring through a [`KeyringBackend`]: the real one speaks the Secret
//! Service API of D-Bus (`crate::keyring_system`, built with the feature
//! `system-keyring`); tests give it a stand-in, or the real one on a bus of
//! their own, and never touch the keyring of the user.
//!
//! A secret lies in the keyring under the attributes `application=<the
//! instance's mark>` (`mimir`, or `mimir-<name>`) and `id=<name of the
//! secret>`. A keyring that cannot be reached, is locked, refuses or does
//! not answer in time is said as such ([`SecretError::KeyringMissing`],
//! [`SecretError::KeyringLocked`], [`SecretError::KeyringRefused`],
//! [`SecretError::KeyringSlow`]); no other source stands in for it.
//!
//! # What never goes there
//!
//! The keyring is a place for the secrets of SSH profiles that name it,
//! and for nothing else. The master password of the vault, the answers of
//! its hardware keys, Mimir's own secrets ([`crate::secrets::OWN_SECRETS`]:
//! the key of the seals, the key of the record) and the secret parts of
//! Mimir's SSH keys are refused here, whoever asks ([`may_be_kept`]): the
//! keyring opens with the login to the desktop, and nothing that opens
//! with it may open the vault or vouch for a right.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use mimir_proto::KeyringOwner;
use tokio::sync::{oneshot, Notify};

use crate::secrets::{Secret, SecretError, SecretId, SecretSource, MAX_SECRET};

/// What the keyring is called in a profile.
pub const KEYRING: &str = "keyring";

/// The longest description of an entry, in characters.
pub const MAX_LABEL: usize = 120;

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
    /// The keyring did not answer within the time Mimir waits for it.
    #[error("the keyring did not answer in time")]
    Slow,
}

/// An entry of Mimir's in the keyring as anybody may know it: its name and
/// its description. Never its value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyringItem {
    /// The name of the secret (the attribute `id`).
    pub id: String,
    /// The description the entry carries in the keyring (its label), as
    /// the keyring gave it: data, shown as one plain line ([`plain_label`]).
    pub label: String,
}

/// What a keyring has to know of the core before it believes that whoever
/// answers as the keyring is one (finding KR-M1).
///
/// On the session bus the keyring is whoever owns its name. An agent in a
/// local pane is a program of this user and can take that name; Mimir would
/// then offer it as a keyring and hand it the password the user types. So
/// the keyring asks where Mimir's panes are and uses no keyring from there.
pub trait KeyringGuard: Send + Sync {
    /// The numbers of the processes below which everything belongs to a
    /// pane of Mimir's although it does not descend from this process: the
    /// sessions Mimir keeps in its own tmux server. `None` if that cannot
    /// be said now; then no keyring is used.
    ///
    /// Answered from beside the caller, which bounds its wait.
    fn session_roots(&self) -> oneshot::Receiver<Option<Vec<u32>>>;

    /// A keyring of this owner was not used, for the log.
    fn refused(&self, owner: &KeyringOwner);
}

/// One question to a source of secrets, as whoever asked it holds it: it
/// says who answered, and it can be called off. A keyring may have its own
/// question on the screen for up to a minute; when the login it is for has
/// ended, that question has to go at once and not when the minute is over
/// (finding KR-M4).
#[derive(Debug, Default)]
pub struct Asking {
    answered_by: Mutex<Option<String>>,
    off: AtomicBool,
    told: Notify,
}

impl Asking {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Nobody waits for the answer any more. A source that can stop does.
    /// Said once, it stays said.
    pub fn call_off(&self) {
        self.off.store(true, Ordering::SeqCst);
        self.told.notify_waiters();
    }

    pub fn is_called_off(&self) -> bool {
        self.off.load(Ordering::SeqCst)
    }

    /// Waits until it is called off. It may be called off from any thread.
    pub async fn called_off(&self) {
        loop {
            // Made before the look: a word that comes between the look and
            // the wait wakes it all the same.
            let told = self.told.notified();
            if self.is_called_off() {
                return;
            }
            told.await;
        }
    }

    /// Says which program answers, before it is asked for anything.
    pub fn answers(&self, program: &str) {
        *self
            .answered_by
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(program.to_owned());
    }

    /// Which program answered as the keyring ([`KeyringOwner::program`]);
    /// `None` if none was found or the source is no keyring.
    pub fn answered_by(&self) -> Option<String> {
        self.answered_by
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// The way to a keyring: the things a source of secrets does, by the name
/// of the secret.
pub trait KeyringBackend: Send + Sync {
    /// The secret of this name, or `None` if the keyring has none.
    fn get(&self, id: &str) -> Result<Option<Secret>, KeyringError>;
    /// Keeps the secret under this name, in the place of what was there.
    fn put(&self, id: &str, secret: &Secret) -> Result<(), KeyringError>;
    /// Deletes the secret of this name. `false` if there was none.
    fn delete(&self, id: &str) -> Result<bool, KeyringError>;
    /// The names of Mimir's secrets in the keyring, in any order.
    fn kept(&self) -> Result<Vec<String>, KeyringError>;

    /// The same as [`Self::get`] for a caller that wants to know who
    /// answered and may call the question off. It returns once nothing of
    /// the question is left on the screen.
    fn get_for(&self, id: &str, asking: &Arc<Asking>) -> Result<Option<Secret>, KeyringError> {
        let _ = asking;
        self.get(id)
    }

    /// Hands over what the core knows of its panes. Called once, before
    /// anything else is asked.
    fn guard_with(&self, guard: Arc<dyn KeyringGuard>) {
        let _ = guard;
    }

    /// Who answers as the keyring right now, for the user to see. Starts
    /// and opens nothing. `None` where nobody does or it is not known.
    fn owner(&self) -> Option<KeyringOwner> {
        None
    }

    /// The same as [`Self::put`], with a description the user can read in
    /// the program that shows them their keyring. A backend that has no
    /// room for one keeps the secret without it.
    fn put_labelled(&self, id: &str, label: &str, secret: &Secret) -> Result<(), KeyringError> {
        let _ = label;
        self.put(id, secret)
    }

    /// Mimir's entries in the keyring, each with its description, in any
    /// order. Never opens the keyring and never reads a value. A backend
    /// that knows no descriptions names the entries without one.
    fn entries(&self) -> Result<Vec<KeyringItem>, KeyringError> {
        Ok(self
            .kept()?
            .into_iter()
            .map(|id| KeyringItem {
                id,
                label: String::new(),
            })
            .collect())
    }

    /// Whether a keyring could answer right now. Asks nothing that opens
    /// or starts it. May wait for the bus, for a short and bounded time.
    fn available(&self) -> bool {
        true
    }
}

/// The system's keyring as a source of secrets.
pub struct Keyring {
    backend: Box<dyn KeyringBackend>,
}

impl Keyring {
    pub fn new(backend: Box<dyn KeyringBackend>) -> Self {
        Self { backend }
    }

    /// Whether a keyring could answer right now ([`KeyringBackend::available`]).
    pub fn available(&self) -> bool {
        self.backend.available()
    }

    /// Who answers as the keyring right now ([`KeyringBackend::owner`]).
    pub fn owner(&self) -> Option<KeyringOwner> {
        self.backend.owner()
    }

    /// What Mimir holds in the keyring: every entry under this instance's
    /// mark, with its description, sorted by name. Never a value, and the
    /// keyring is not opened for it. An entry whose name is none Mimir
    /// gives a secret is listed all the same: it is there under Mimir's
    /// mark, and the list is for the user to see everything that is.
    pub fn entries(&self) -> Result<Vec<KeyringItem>, SecretError> {
        let mut entries: Vec<KeyringItem> = self
            .backend
            .entries()
            .map_err(failure)?
            .into_iter()
            .map(|item| KeyringItem {
                id: plain_label(&item.id),
                label: plain_label(&item.label),
            })
            .collect();
        entries.sort_by(|a, b| (&a.id, &a.label).cmp(&(&b.id, &b.label)));
        entries.dedup();
        Ok(entries)
    }
}

/// Whether a secret of this name may lie in the keyring: the secrets of
/// SSH profiles, and nothing else (the one rule that also decides what
/// leaves the vault in an export, [`crate::secrets::may_leave_in_export`]).
/// Never one of Mimir's own secrets, never the secret part of an SSH key
/// of Mimir's, never anything that opens the vault.
pub fn may_be_kept(id: &SecretId) -> bool {
    !crate::secrets::is_own(id)
        && crate::secrets::may_leave_in_export(id)
        && crate::askpass::profile_secret(id).is_some()
}

/// A description as one plain line of at most [`MAX_LABEL`] characters:
/// what goes into the keyring as a label, and what a label read from the
/// keyring is shown as. No line break and no control character survives.
pub fn plain_label(text: &str) -> String {
    let plain: String = text
        .chars()
        .map(|character| {
            if character.is_whitespace() {
                ' '
            } else {
                character
            }
        })
        .filter(|character| !character.is_control())
        .collect();
    let words: Vec<&str> = plain.split(' ').filter(|word| !word.is_empty()).collect();
    words.join(" ").chars().take(MAX_LABEL).collect()
}

fn failure(error: KeyringError) -> SecretError {
    match error {
        KeyringError::Missing => SecretError::KeyringMissing,
        KeyringError::Locked => SecretError::KeyringLocked,
        KeyringError::Refused => SecretError::KeyringRefused,
        KeyringError::Slow => SecretError::KeyringSlow,
    }
}

impl SecretSource for Keyring {
    fn name(&self) -> &'static str {
        KEYRING
    }

    fn get(&self, id: &SecretId) -> Result<Option<Secret>, SecretError> {
        self.get_for(id, &Asking::new())
    }

    fn get_for(
        &self,
        id: &SecretId,
        asking: &Arc<Asking>,
    ) -> Result<Option<Secret>, SecretError> {
        if !may_be_kept(id) {
            return Ok(None);
        }
        let found = self
            .backend
            .get_for(id.as_str(), asking)
            .map_err(failure)?;
        match found {
            // What the keyring holds under Mimir's name is data: a secret
            // larger than any Mimir keeps is not taken.
            Some(secret) if secret.expose().len() > MAX_SECRET => Err(SecretError::TooLarge),
            found => Ok(found),
        }
    }

    fn put(&self, id: &SecretId, secret: &Secret) -> Result<(), SecretError> {
        self.put_described(id, secret, "")
    }

    fn put_described(
        &self,
        id: &SecretId,
        secret: &Secret,
        description: &str,
    ) -> Result<(), SecretError> {
        // Nothing of Mimir's own, and nothing that opens the vault, is
        // ever written here, whoever asks.
        if !may_be_kept(id) {
            return Err(SecretError::KeyringRefused);
        }
        if secret.expose().len() > MAX_SECRET {
            return Err(SecretError::TooLarge);
        }
        let label = plain_label(description);
        if label.is_empty() {
            self.backend.put(id.as_str(), secret).map_err(failure)
        } else {
            self.backend
                .put_labelled(id.as_str(), &label, secret)
                .map_err(failure)
        }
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
