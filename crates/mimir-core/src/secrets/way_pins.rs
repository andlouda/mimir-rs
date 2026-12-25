//! What each hardware key granted for its PIN, kept under the key of the
//! vault.
//!
//! A way of a hardware key says in the head what binds the PIN of the key
//! into its credential (`pin`). The head is read without a key, so that
//! word is a hint and nothing more: whoever can write the directory of the
//! vault can change `"no"` into `"required"`, and the warning on the page
//! is gone at once. The wrapped key of the way is bound to the word, so the
//! way then opens nothing; but the next new key of the vault wrapped the way
//! anew from the head, and made the forged word genuine (review of 25
//! December 2026, VH-M2).
//!
//! So the truth is kept where only the key of the vault writes: one of
//! Mimir's own secrets ([`WAY_PINS`]), a small list of the ways and what
//! each key granted, written when a key is added.
//!
//! - **A new key of the vault wraps every way with what this list says**,
//!   never with what the head says. A way the list does not know says
//!   nothing of its PIN afterwards ("unknown", which the page tells as "not
//!   bound").
//! - **The page warns if either says "not bound"**, and names a way whose
//!   head says something else than the list: that file was changed
//!   ([`Vault::kept_pins`]; the core compares, `core::vault_health`).
//! - While the vault is locked only the head can be read: its word is told
//!   as the hint it is, and compared when the vault opens.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{
    HeadOnDisk, PinOnDisk, Secret, SecretError, SecretId, Turn, Use, Vault, VaultKey,
};
use crate::hardware_key::PinBound;

/// The name of the list in the vault: one of Mimir's own secrets
/// (`secrets::OWN`), no key.
pub const WAY_PINS: &str = "mimir-way-pins";
/// The version of the list as it is written. Another is not read.
const VERSION: u32 = 1;

/// The list as it is kept: the id of each way of a hardware key that said
/// something of its PIN, with what it said.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Kept {
    v: u32,
    ways: BTreeMap<String, PinOnDisk>,
}

fn list_id() -> Result<SecretId, SecretError> {
    SecretId::new(WAY_PINS).ok_or(SecretError::Damaged)
}

impl Vault {
    /// The list under this key and head; empty where the vault keeps none.
    /// One that does not read is an error, never an empty list: a new key
    /// would otherwise forget what every key granted.
    pub(super) fn pins_under(
        &self,
        key: &VaultKey,
        head: &HeadOnDisk,
    ) -> Result<BTreeMap<String, PinOnDisk>, SecretError> {
        let Some(kept) = self.secret_under(key, head, &list_id()?)? else {
            return Ok(BTreeMap::new());
        };
        let kept: Kept =
            serde_json::from_slice(kept.expose()).map_err(|_| SecretError::Damaged)?;
        if kept.v != VERSION {
            return Err(SecretError::Damaged);
        }
        Ok(kept.ways)
    }

    /// Notes under the key of the vault what the key of the way `id`
    /// granted. With the turn in hand; the head on disk has a new index
    /// afterwards (format 3), so whoever goes on reads it again.
    pub(super) fn keep_pin(
        &self,
        turn: &Turn<'_>,
        key: &VaultKey,
        head: HeadOnDisk,
        id: &str,
        pin: PinOnDisk,
    ) -> Result<(), SecretError> {
        let mut ways = self.pins_under(key, &head)?;
        ways.insert(id.to_owned(), pin);
        let kept = Kept { v: VERSION, ways };
        let text = serde_json::to_vec(&kept).map_err(|_| SecretError::Damaged)?;
        self.put_under(turn, key, head, &list_id()?, &Secret::new(text))
    }

    /// What the open vault keeps, under its key, of what each hardware key
    /// granted for its PIN, by the ids of the ways. A way that is not in it
    /// said nothing. Looking is no use of the vault.
    pub fn kept_pins(&self) -> Result<BTreeMap<String, PinBound>, SecretError> {
        let turn = self.turn()?;
        let (key, head) = self.key_and_head(&turn, Use::Quiet)?;
        Ok(self
            .pins_under(&key, &head)?
            .into_iter()
            .map(|(id, pin)| (id, PinOnDisk::told(Some(pin))))
            .collect())
    }
}
