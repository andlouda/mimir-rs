//! What stood in the store when entries began to need the user's word
//! without a vault, taken over once (`docs/SPEC.md`, "Ohne Tresor";
//! finding C6 of the review of 24 December 2026, decided by the owner's
//! lead the same day).
//!
//! Since finding R3 of the seventh review an entry that gives a right
//! counts without a vault only with a note of exactly its content
//! ([`known`]). At the first start after that change no entry had a note:
//! every rule, the developer mode, every SSH profile, every remembered
//! session, switch and set would have waited for a yes each. A long list
//! confirmed in one sitting trains "yes", and the note is no stronger than
//! the files it speaks of.
//!
//! So what exists at that start is taken over once: each entry gets its
//! note, and a marker in the state directory ([`TAKEN_OVER_FILE`]) lists
//! what was taken over, for the page "AI" to show. From then on the rule of
//! the notes holds for every change as it is written.
//!
//! # Once
//!
//! "The first start" has two witnesses, in two directories: no marker
//! stands in the state directory, and the store holds no note and no trace
//! of one (not even a deleted one). With either of them there, nothing is
//! taken over: whoever removes the marker alone to have a planted entry
//! taken over gets nothing. So that the second witness is there also where
//! nothing was taken over or every note has gone since, the take-over
//! leaves one note that is about no entry and is never deleted
//! ([`known::keep_first_start`]; finding D10 of the review of 24 December
//! 2026). The marker is written before the notes: if the run ends in
//! between, the entries wait for the user's yes, which is the strict side.
//!
//! # Said, and dated
//!
//! The marker keeps when it was written, and the page "AI" shows the list
//! with that day ([`Seals::taken_over`]). The core writes an entry into the
//! log when it takes over (`rights_taken_over`). A second take-over cannot
//! be told from the first by the entries themselves; the day and the log
//! are what the user has to notice one by.
//!
//! # What this is worth
//!
//! As much as the notes: without a vault these entries are protected by the
//! permissions of the files and nothing else. Whoever may write both
//! directories can make a start look like the first one.
//!
//! # When a vault is set up
//!
//! Nothing is sealed by the set-up. A note beside an entry is two plain
//! files, and the moment a vault is made is the one moment the user sees
//! what it will vouch for from then on (finding D2 of the review of 24
//! December 2026: sealing what counted by a note, unseen, let a planted
//! entry with its own note into the vault). Every entry that gives a right
//! is listed on the page "AI" to be confirmed, as after every set-up
//! before; those that counted by a note of this device at that moment are
//! marked so ([`Seals::noted`]; a note written later marks nothing, or
//! Mimir would vouch in the user's name for an entry planted beside a vault
//! that has been there for months: finding E5 of the third review of 24
//! December 2026), and the page offers one action for all of them
//! (`crate::access::Gate::confirm_noted`), which shows each and logs each.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::known::{self, Known};
use super::{lock, HeldEntries, Inner, Reading, Seals, GRANTING_KINDS};
use crate::secrets::VaultState;
use crate::store::Store;

/// The name of the marker in the state directory.
pub const TAKEN_OVER_FILE: &str = "rights-taken-over";
const VERSION: u32 = 1;
/// More than this is no marker Mimir wrote.
const MAX_BYTES: u64 = 4 << 20;

/// What the marker holds. No secret: kinds, ids and digests.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Marker {
    v: u32,
    /// Milliseconds since the Unix epoch.
    at: u64,
    entries: Vec<Known>,
}

/// When a marker was written and what it lists; nothing for one that does
/// not read. That it stands there is what counts.
fn listed(marker: &Path) -> (Option<u64>, Vec<Known>) {
    // Asked of the open file, never of the name first (`crate::plain_file`).
    crate::plain_file::read(marker, MAX_BYTES, false)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Marker>(&bytes).ok())
        .filter(|marker| marker.v == VERSION)
        .map_or((None, Vec::new()), |marker| {
            (Some(marker.at), marker.entries)
        })
}

impl Reading {
    /// A reading without a vault under which no entry that gives a right
    /// counts: for listing every such entry with the words of the list of
    /// entries to confirm (`crate::access::Gate::taken_over`). Never for a
    /// check.
    pub fn nothing_granted() -> Self {
        Reading::Held(Arc::new(HeldEntries {
            run: Some(BTreeMap::new()),
            ..HeldEntries::default()
        }))
    }
}

impl Seals {
    /// Takes over what the store holds at the first start since entries
    /// need the user's word without a vault, and reads what an earlier
    /// start took over. Called once at the start of the core, after
    /// [`Seals::load_held`]. How many entries were taken over now.
    ///
    /// Nothing where a vault is or was here, where the marker stands, or
    /// where the store knows of a note already (see the description of this
    /// module). An entry that waits by a note of its own (a copy from
    /// another instance, an import) waits on.
    pub fn take_over_once(&self, store: &Arc<Store>, marker: &Path) -> usize {
        let Some(inner) = self.inner.as_ref() else {
            return 0;
        };
        let state = inner.vault.state();
        let mut held = lock(&inner.held);
        // Anything under the name says that it was done.
        if fs::symlink_metadata(marker).is_ok() {
            let mut after = HeldEntries::clone(&held);
            (after.taken_over_at, after.taken_over) = listed(marker);
            *held = Arc::new(after);
            return 0;
        }
        let never_a_vault = held.noted
            && held.run.is_none()
            && state == VaultState::NotSetUp
            && !inner.seen.counts(state);
        let no_note_ever = store
            .list::<Value>(known::KNOWN_KIND)
            .is_ok_and(|listing| listing.entries.is_empty() && listing.damaged.is_empty());
        if !never_a_vault || !no_note_ever {
            return 0;
        }
        let mut taken = Vec::new();
        for kind in GRANTING_KINDS {
            // All of it or none: a kind that cannot be listed leaves every
            // entry waiting for the user.
            let Ok(listing) = store.list::<Value>(kind) else {
                return 0;
            };
            // A client of the control interface is only ever let in by the
            // user's own click: there were none before notes began, so one
            // that is here already is nobody's word (`docs/SPEC.md`,
            // "Schlüssel je KI-Client").
            if *kind == crate::client_keys::CLIENT_KIND {
                continue;
            }
            for entry in listing.live() {
                let Some(value) = entry.value.as_ref() else {
                    continue;
                };
                if !held.has(kind, &entry.id) {
                    taken.push((known::note(kind, &entry.id, value), value.clone()));
                }
            }
        }
        let at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| {
                u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
            });
        let entries: Vec<Known> = taken.iter().map(|(note, _)| note.clone()).collect();
        let text = serde_json::to_vec(&Marker {
            v: VERSION,
            at,
            entries: entries.clone(),
        });
        // The marker first: without it nothing is taken over.
        let marked = text.is_ok_and(|text| crate::whole_file::write(marker, &text).is_ok());
        if !marked {
            return 0;
        }
        // The second witness that this was done, whatever becomes of the
        // notes of the entries.
        if !known::keep_first_start(store) {
            return 0;
        }
        let mut done = 0;
        for (note, value) in &taken {
            // One whose note cannot be written waits for the user.
            if known::keep(store, &note.kind, &note.entry, Some(value)) {
                done += 1;
            }
        }
        let mut after = HeldEntries::clone(&held);
        after.taken_over = entries;
        after.taken_over_at = Some(at);
        *held = Arc::new(after);
        done
    }

    /// When entries were taken over (milliseconds since the Unix epoch, as
    /// the marker says; a file anybody of the user's can write), and kind
    /// and id of each that still says what it said then, for the page
    /// "AI". One the user changed or removed since is the user's own and
    /// not among them.
    pub fn taken_over(&self, store: &Store) -> (Option<u64>, Vec<(String, String)>) {
        let Some(inner) = self.inner.as_ref() else {
            return (None, Vec::new());
        };
        let held = lock(&inner.held).clone();
        let still = held
            .taken_over
            .iter()
            .filter(|item| {
                matches!(
                    store.get::<Value>(&item.kind, &item.entry),
                    Ok(Some(entry)) if entry.deleted.is_none()
                        && entry.value.as_ref().is_some_and(|value| {
                            known::note(&item.kind, &item.entry, value) == **item
                        })
                )
            })
            .map(|item| (item.kind.clone(), item.entry.clone()))
            .collect();
        (held.taken_over_at, still)
    }

    /// The vault was set up just now, in this run: remembers which entries
    /// counted by a note until this moment. Only where this run was one
    /// without a vault, and none ended here: the first key made in a vault
    /// that was there at the start is no set-up the user made now.
    pub(super) fn note_set_up(&self, inner: &Inner) {
        let held = lock(&inner.held).clone();
        let without = inner.without_vault.load(Ordering::Relaxed);
        if !without || !held.noted || held.run.is_some() {
            return;
        }
        let Some(store) = held.store.as_ref() else {
            return;
        };
        let counted = GRANTING_KINDS
            .iter()
            // One that cannot be listed: its entries wait for a yes each.
            .filter_map(|kind| Some((*kind, store.list::<Value>(kind).ok()?)))
            .flat_map(|(kind, listing)| {
                let noted: Vec<Known> = listing
                    .live()
                    .filter_map(|entry| {
                        let value = entry.value.as_ref()?;
                        held.counts(kind, &entry.id, value)
                            .then(|| known::note(kind, &entry.id, value))
                    })
                    .collect();
                noted
            })
            .collect();
        *lock(&inner.at_set_up) = counted;
    }

    /// Whether exactly this content of an entry counted by a note of this
    /// device when the vault was set up in this run: the user wrote or
    /// confirmed it while there was no vault, or it was taken over then.
    /// Asked with a vault, where such a note decides nothing: it only marks,
    /// among the entries that wait for a seal, those the one action "seal
    /// these" is offered for. The page shows every entry it marks.
    ///
    /// Never answered from the notes as they are now: they are plain files,
    /// and one written after the set-up would have Mimir say of a planted
    /// entry that the user wrote it (finding E5 of the third review of 24
    /// December 2026).
    pub fn noted(&self, kind: &str, id: &str, content: &Value) -> bool {
        self.inner.as_ref().is_some_and(|inner| {
            let at_set_up = lock(&inner.at_set_up);
            !at_set_up.is_empty() && at_set_up.contains(&known::note(kind, id, content))
        })
    }

    /// The entry got its seal: its note of the time without a vault goes.
    pub fn forget_note(&self, store: &Store, kind: &str, id: &str) {
        if let Some(inner) = self.inner.as_ref() {
            lock(&inner.at_set_up).retain(|noted| noted.kind != kind || noted.entry != id);
        }
        if self.inner.is_some() && GRANTING_KINDS.contains(&kind) {
            let _ = known::keep(store, kind, id, None);
        }
    }
}
