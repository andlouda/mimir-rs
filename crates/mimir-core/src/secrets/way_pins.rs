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

//!
//! # The list of the ways
//!
//! Beside what each key granted, the same secret keeps **which ways there
//! are**: the id and the kind of each (review of 25 December 2026, VH-L1).
//! A head that reuses the real proof passes with any list of ways; nobody
//! can add a way that opens that way, but a way can be struck, or a line
//! added, without a trace. The list under the key of the vault is written
//! whenever the ways change (a key added, a way removed, a new key of the
//! vault), and the page names a head whose ways are others
//! ([`Vault::ways_changed`]). A vault that never had a hardware key keeps
//! no list: it has the one way of its master password, and nothing is
//! compared.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{
    Carried, HeadOnDisk, PinOnDisk, Secret, SecretError, SecretId, Turn, Use, Vault, VaultKey,
    WayKind, WayOnDisk,
};
use crate::hardware_key::PinBound;

/// The name of the list in the vault: one of Mimir's own secrets
/// (`secrets::OWN`), no key.
pub const WAY_PINS: &str = "mimir-way-pins";
/// The version of the list as it is written. Another is not read.
const VERSION: u32 = 1;

/// What is kept: for each way of a hardware key that said something of its
/// PIN, what it said; and, once the vault had a hardware key, the ways
/// there are.
#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Kept {
    v: u32,
    ways: BTreeMap<String, PinOnDisk>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    list: Option<Vec<ListedWay>>,
}

/// A way as the list names it. Sorted by id in the list.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ListedWay {
    id: String,
    /// `master_password` or `hardware_key`.
    kind: String,
}

/// The ways of a head as the list names them.
fn listed(ways: &[WayOnDisk]) -> Vec<ListedWay> {
    let mut list: Vec<ListedWay> = ways
        .iter()
        .map(|way| ListedWay {
            id: way.id().to_owned(),
            kind: match way.kind() {
                WayKind::MasterPassword => "master_password".to_owned(),
                WayKind::HardwareKey => "hardware_key".to_owned(),
            },
        })
        .collect();
    list.sort();
    list
}

fn has_hardware_key(ways: &[WayOnDisk]) -> bool {
    ways.iter().any(|way| way.kind() == WayKind::HardwareKey)
}

fn list_id() -> Result<SecretId, SecretError> {
    SecretId::new(WAY_PINS).ok_or(SecretError::Damaged)
}

/// What is kept for these ways from now on: of `before`, the words of the
/// ways that are still there; the list, if there was one or a hardware key
/// is among the ways.
fn kept_for(before: Kept, ways: &[WayOnDisk]) -> Kept {
    let mut pins = before.ways;
    pins.retain(|id, _| ways.iter().any(|way| way.id() == id));
    let list = (before.list.is_some() || has_hardware_key(ways)).then(|| listed(ways));
    Kept {
        v: VERSION,
        ways: pins,
        list,
    }
}

fn as_secret(kept: &Kept) -> Result<Secret, SecretError> {
    serde_json::to_vec(kept)
        .map(Secret::new)
        .map_err(|_| SecretError::Damaged)
}

fn read(kept: &Secret) -> Result<Kept, SecretError> {
    let kept: Kept = serde_json::from_slice(kept.expose()).map_err(|_| SecretError::Damaged)?;
    if kept.v != VERSION {
        return Err(SecretError::Damaged);
    }
    Ok(kept)
}

/// What a vault with a new key carries of this secret: the words of the
/// ways that stay, and the list of them. Takes the place of what `carried`
/// holds under the name, with a number of a write of its own. Nothing is
/// added to a vault that keeps none and has no hardware key.
pub(super) fn carried_with_ways(
    mut carried: Vec<Carried>,
    mut next: u64,
    ways: &[WayOnDisk],
) -> Result<(Vec<Carried>, u64), SecretError> {
    let id = list_id()?;
    let before = match carried.iter().position(|(known, _, _)| *known == id) {
        Some(at) => read(&carried.remove(at).1)?,
        None => Kept::default(),
    };
    let kept = kept_for(before, ways);
    if kept.list.is_none() && kept.ways.is_empty() {
        return Ok((carried, next));
    }
    next = next.checked_add(1).ok_or(SecretError::Damaged)?;
    carried.push((id, as_secret(&kept)?, next));
    Ok((carried, next))
}

impl Vault {
    fn kept_under(&self, key: &VaultKey, head: &HeadOnDisk) -> Result<Kept, SecretError> {
        match self.secret_under(key, head, &list_id()?)? {
            Some(kept) => read(&kept),
            None => Ok(Kept::default()),
        }
    }

    /// What each key granted, under this key and head; empty where the
    /// vault keeps none. One that does not read is an error, never an empty
    /// list: a new key would otherwise forget what every key granted.
    pub(super) fn pins_under(
        &self,
        key: &VaultKey,
        head: &HeadOnDisk,
    ) -> Result<BTreeMap<String, PinOnDisk>, SecretError> {
        Ok(self.kept_under(key, head)?.ways)
    }

    /// Notes under the key of the vault that its ways are `ways` from now
    /// on, and what the key of a new way granted (`granted`: its id and the
    /// word). With the turn in hand, and before the head with those ways is
    /// written; the head on disk has a new index afterwards (format 3), so
    /// whoever goes on reads it again. Writes nothing for a vault that
    /// keeps no list and gets no hardware key.
    pub(super) fn keep_ways(
        &self,
        turn: &Turn<'_>,
        key: &VaultKey,
        head: HeadOnDisk,
        ways: &[WayOnDisk],
        granted: Option<(&str, PinOnDisk)>,
    ) -> Result<(), SecretError> {
        let mut before = self.kept_under(key, &head)?;
        if let Some((id, pin)) = granted {
            before.ways.insert(id.to_owned(), pin);
        }
        let kept = kept_for(before, ways);
        if kept.list.is_none() && kept.ways.is_empty() {
            return Ok(());
        }
        self.put_under(turn, key, head, &list_id()?, &as_secret(&kept)?)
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

    /// Whether the ways in the head of the open vault are others than the
    /// vault keeps under its key (ids and kinds): somebody else changed the
    /// file. False where the vault keeps no list (it never had a hardware
    /// key), and for a vault of the first format. Looking is no use of the
    /// vault.
    pub fn ways_changed(&self) -> Result<bool, SecretError> {
        let turn = self.turn()?;
        let (key, head) = self.key_and_head(&turn, Use::Quiet)?;
        let kept = self.kept_under(&key, &head)?;
        Ok(match (&kept.list, &head) {
            (Some(list), HeadOnDisk::Now(head)) => *list != listed(&head.ways),
            (Some(_), HeadOnDisk::First(_)) | (None, _) => false,
        })
    }
}
