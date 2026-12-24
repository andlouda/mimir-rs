//! The entries that say that a pane runs or ran isolated: one entry of the
//! store per pane (`docs/SPEC.md`, "Vermerk: lief isoliert", "Der Eintrag
//! eines Panes"; findings R3-M4 and R3-H2 of the review of the third
//! round).
//!
//! They document, for the user to read, also with a locked vault. Nothing
//! from the pane is in one: no session, no project, no directory, no
//! fingerprint. What hides a session from a client are the marks in the
//! vault (`super::marks`); an entry that is deleted or changed costs a
//! line of this documentation and no mark.
//!
//! One thing an entry does beyond documenting, and it only ever hides:
//! while it is not `resolved`, not everything of its isolation is in the
//! marks yet, and clients are told nothing of its machine.
//!
//! The seal of an entry stands in the entry: HMAC under the key of the
//! fingerprints over a fixed word, the id and the fields. Not in the index
//! of the seals of the vault, which holds 300 seals in one secret, while
//! these entries come with every isolated pane of every start.

use mimir_proto::{IsolatedPaneRecord, PaneId};
use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;

use crate::secrets::{hex, hmac_sha256};
use crate::store::{Entry, Store};

/// The kind of the entries in the store.
pub const KIND: &str = "isolated_pane";
/// How many entries are kept: beyond, the oldest that have ended and are
/// resolved get a deletion mark.
pub const MAX_PANE_RECORDS: usize = 2000;
/// The most entries one answer shows.
pub const MAX_SHOWN: usize = 500;
/// What every seal of an entry is bound to, first in its message.
const BOUND_TO: &[u8] = b"mimir isolated pane record 1";

/// An entry as it is written. Exactly these fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaneEntry {
    /// The number of the pane.
    pub pane: u64,
    /// The session the pane is held in, by the name Mimir gave it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_in: Option<String>,
    /// The id of the profile of its host; `None` for this machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Since when it is isolated, by the clock of this machine.
    pub since_ms: u64,
    /// Until when; `None` while it is, and for a pane that went while
    /// Mimir did not run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_ms: Option<u64>,
    /// When the user lifted a mark that came from this entry last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lifted_ms: Option<u64>,
    /// A time of the machine of the pane, by that machine's clock: what
    /// was changed there before it is in the marks, as far as it is to be.
    /// `None` where the machine could not be listed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_ms: Option<u64>,
    /// Everything of this isolation is in the marks.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub resolved: bool,
    /// The seal over the fields above, in hex; `None` while no key was
    /// there to make one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seal: Option<String>,
}

impl PaneEntry {
    /// The message the seal is made over: [`BOUND_TO`], the id, and every
    /// field in this order, each part with its length before it, a field
    /// that is not there as one byte 0 and one that is as a byte 1 and
    /// its value.
    fn message(&self, id: &str) -> Vec<u8> {
        let mut message = Vec::new();
        let mut part = |bytes: &[u8]| {
            message.extend_from_slice(&(bytes.len() as u64).to_be_bytes());
            message.extend_from_slice(bytes);
        };
        let number = |value: Option<u64>| match value {
            None => vec![0],
            Some(value) => [&[1][..], &value.to_be_bytes()[..]].concat(),
        };
        let text = |value: Option<&str>| match value {
            None => vec![0],
            Some(value) => [&[1][..], value.as_bytes()].concat(),
        };
        part(BOUND_TO);
        part(id.as_bytes());
        part(&self.pane.to_be_bytes());
        part(&text(self.held_in.as_deref()));
        part(&text(self.profile.as_deref()));
        part(&self.since_ms.to_be_bytes());
        part(&number(self.until_ms));
        part(&number(self.lifted_ms));
        part(&number(self.baseline_ms));
        part(&[u8::from(self.resolved)]);
        message
    }

    fn seal_under(&self, id: &str, key: &[u8]) -> String {
        hex(&hmac_sha256(key, &self.message(id))[..])
    }

    /// Whether the seal of the entry is the one this key makes over what
    /// the entry says.
    pub(super) fn sealed_under(&self, id: &str, key: &[u8]) -> bool {
        self.seal.as_deref().is_some_and(|seal| {
            let right = self.seal_under(id, key);
            seal.as_bytes().ct_eq(right.as_bytes()).into()
        })
    }
}

/// An entry that is not resolved, as a run keeps it in mind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Open {
    pub id: String,
    pub pane: u64,
    pub profile: Option<String>,
    pub baseline_ms: Option<u64>,
}

/// Writes an entry, with its seal where there is a key. `false` if the
/// store did not take it.
pub(super) fn put(store: &Store, id: &str, mut entry: PaneEntry, key: Option<&[u8]>) -> bool {
    entry.seal = key.map(|key| entry.seal_under(id, key));
    store.put(KIND, id, &entry).is_ok()
}

/// Reads an entry that is there and not deleted.
pub(super) fn get(store: &Store, id: &str) -> Option<PaneEntry> {
    store.get::<PaneEntry>(KIND, id).ok()??.value
}

/// Every entry that is not deleted, the one isolated last first.
fn live(store: &Store) -> Vec<Entry<PaneEntry>> {
    let mut live: Vec<Entry<PaneEntry>> = match store.list::<PaneEntry>(KIND) {
        Ok(listing) => listing
            .entries
            .into_iter()
            .filter(|entry| entry.deleted.is_none() && entry.value.is_some())
            .collect(),
        Err(_) => Vec::new(),
    };
    live.sort_by_key(|entry| {
        std::cmp::Reverse(entry.value.as_ref().map_or(0, |value| value.since_ms))
    });
    live
}

/// The entries that are not resolved.
pub(super) fn open(store: &Store) -> Vec<Open> {
    live(store)
        .into_iter()
        .filter_map(|entry| {
            let value = entry.value?;
            (!value.resolved).then_some(Open {
                id: entry.id,
                pane: value.pane,
                profile: value.profile,
                baseline_ms: value.baseline_ms,
            })
        })
        .collect()
}

/// The entries as the user reads them: at most [`MAX_SHOWN`], the newest
/// first, and whether there are more. `key`: the key of the fingerprints,
/// where the vault is open; without it no seal can be checked, and none is
/// said to hold.
pub(super) fn shown(store: &Store, key: Option<&[u8]>) -> (Vec<IsolatedPaneRecord>, bool) {
    let live = live(store);
    let more = live.len() > MAX_SHOWN;
    let records = live
        .into_iter()
        .take(MAX_SHOWN)
        .filter_map(|entry| {
            let value = entry.value?;
            let sealed = key.is_some_and(|key| value.sealed_under(&entry.id, key));
            Some(IsolatedPaneRecord {
                id: entry.id,
                pane: PaneId(value.pane),
                held_in: value.held_in,
                profile: value.profile,
                since_ms: value.since_ms,
                until_ms: value.until_ms,
                lifted_ms: value.lifted_ms,
                sealed,
            })
        })
        .collect();
    (records, more)
}

/// Holds the entries to [`MAX_PANE_RECORDS`]: the oldest that have ended
/// and are resolved get a deletion mark. One that is not resolved never
/// goes.
pub(super) fn prune(store: &Store) {
    let live = live(store);
    let mut over = live.len().saturating_sub(MAX_PANE_RECORDS);
    // The oldest stand last.
    for entry in live.iter().rev() {
        if over == 0 {
            break;
        }
        let done = entry
            .value
            .as_ref()
            .is_some_and(|value| value.resolved && value.until_ms.is_some());
        if done && store.delete(KIND, &entry.id).is_ok() {
            over -= 1;
        }
    }
}
