//! A "no" that is said without the turn of all windows (`docs/SPEC.md`, "Das
//! Register neben dem Tresor").
//!
//! The register beside the vault is written as a whole. A window that has the
//! turn reads it, and writes it a moment later; what another one wrote there
//! without the turn meanwhile was gone (the review of `w-gv4b`, B-2). So such a
//! word is never written there: it gets a file of its own beside it, with a new
//! random name, in the same form, and says only what the word is about. Nobody
//! ever writes over it. The list of clients does the same
//! ([`super::clients::ClientNo`]).
//!
//! - **Every reading takes these files in** ([`Beside::with`]), and the stricter
//!   holds. They are read before the pair, for whoever takes one into the pair
//!   writes that first and removes the file afterwards.
//! - **Who has the turn folds in those it read**, and no others: their names go
//!   along with what was read ([`Said::apart`]), and exactly those are removed
//!   once the pair is written. One that comes later stays.
//! - **One that does not read** could be about anything: the strictest, said
//!   once, as with every loss.
//!
//! There is no note that one has to be there. This run remembers those it wrote
//! itself until somebody has written the pair since; who takes one away with no
//! Mimir running that wrote it is not seen, as with the pair and its note.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::sync::atomic::Ordering;

use serde_json::Value;

use super::{is_sound, lock, Beside, Now, OnDisk, Said, BESIDE_KIND, DRAFT, KEPT};
use crate::audit::is_profile_id;
use crate::limits::register::{beside_as_written, beside_read, NotKept, Word};
use crate::limits::{Limits, Take};
use crate::store::{Store, StoreError};

/// A file of this run's own.
#[derive(Debug, Clone)]
struct Mine {
    id: String,
    limits: Limits,
    /// The highest number of the pair this run knew then. Once a later one is
    /// there and the file is not, somebody took it in.
    write: u64,
}

/// What this run knows of these files.
#[derive(Default)]
pub(super) struct OfThisRun {
    mine: Vec<Mine>,
    /// Those that were taken in and would not go: they say nothing more here.
    taken_in: BTreeSet<String>,
}

/// The files as they were read, before the pair.
#[derive(Default)]
pub(super) struct Files {
    mine: Vec<Mine>,
    /// `None` for one that does not read.
    said: BTreeMap<String, Option<Limits>>,
    /// Something cannot be opened right now.
    unread: bool,
}

/// These limits as an entry holds them; `None` if they do not fit into one.
pub(super) fn as_entry(limits: &Limits) -> Option<Value> {
    let bytes = beside_as_written(limits)?;
    serde_json::from_slice(&bytes).ok()
}

/// Whether this is the id of an entry with a note of its own.
fn has_a_note(id: &str) -> bool {
    [KEPT.0, DRAFT.0, super::clients::CLIENTS.0].contains(&id)
}

impl Beside {
    /// The draft of an end has none: no "no" of the user's goes there.
    pub(super) fn files_apart(&self) -> Files {
        let mut files = Files::default();
        let Some(store) = self.store().filter(|_| self.ids == KEPT) else {
            return files;
        };
        // First: one that is written meanwhile is in neither of the two.
        files.mine = lock(&self.of_this_run).mine.clone();
        let Ok(listing) = store.list::<Value>(BESIDE_KIND) else {
            files.unread = true;
            return files;
        };
        for entry in listing.live().filter(|entry| !has_a_note(&entry.id)) {
            if let Some(value) = &entry.value {
                let limits = beside_read(value.to_string().as_bytes()).filter(is_sound);
                files.said.insert(entry.id.clone(), limits);
            }
        }
        for damaged in &listing.damaged {
            let id = damaged.file.file_stem().and_then(OsStr::to_str);
            // A name that is no id is none Mimir gave.
            let Some(id) = id.filter(|id| is_profile_id(id) && !has_a_note(id)) else {
                continue;
            };
            match store.get::<Value>(BESIDE_KIND, id) {
                Err(StoreError::Damaged { .. }) => {
                    files.said.insert(id.to_owned(), None);
                }
                Ok(None) => {}
                Ok(Some(_)) | Err(_) => files.unread = true,
            }
        }
        files
    }

    /// What they say together, and whether something cannot be opened. `write`:
    /// the highest number of the pair, read after them.
    pub(super) fn apart_of(&self, files: Files, write: u64) -> (Said, bool) {
        let mut said = files.said;
        let mut known = lock(&self.of_this_run);
        said.retain(|id, _| !known.taken_in.contains(id));
        let mut apart = Said::default();
        for mine in files.mine {
            // This run knows what it wrote there, whatever it says by now.
            let is_there = said.remove(&mine.id).is_some();
            if !is_there && !files.unread && write > mine.write {
                known.mine.retain(|kept| kept.id != mine.id);
                continue;
            }
            apart.as_well(&mine.limits);
            apart.apart.insert(mine.id);
        }
        for (id, limits) in said {
            apart.unsaid |= limits.is_none();
            apart.as_well(&limits.unwrap_or_else(Limits::after_a_loss));
            apart.apart.insert(id);
        }
        (apart, files.unread)
    }

    /// What the pair and memory say (`now`), with what these files say.
    pub(super) fn with_those_apart(&self, now: Now, disk: &OnDisk) -> Now {
        match now {
            // Where the pair cannot be opened either, what this run knows holds.
            Now::Is(_) if disk.apart_unread && disk.now != Now::Unread => Now::Unread,
            Now::Is(mut said) => {
                if let Some(limits) = &disk.apart.limits {
                    said.as_well(limits);
                }
                said.unsaid |= disk.apart.unsaid;
                said.apart.clone_from(&disk.apart.apart);
                Now::Is(said)
            }
            now => now,
        }
    }

    /// Whether this file is one of this run's own.
    pub(super) fn is_mine(&self, id: &str) -> bool {
        let known = lock(&self.of_this_run);
        known.mine.iter().any(|mine| mine.id == id)
    }

    /// [`Beside::say`] without the turn: what restricts goes into a file of its
    /// own, whatever the pair says and also if that says it already, for a yes
    /// that has the turn may be lifting it right now. Nothing lifts.
    pub(super) fn say_apart(&self, words: &[Word]) -> Result<(), NotKept> {
        let lifts = |word: &Word| matches!(word, Word::Give(_));
        if words.iter().all(lifts) {
            return Err(NotKept::Overtaken);
        }
        let mut both = match self.with(&self.on_disk()) {
            Now::Is(said) => said.limits.unwrap_or_default(),
            // Perhaps half a write of another window: nothing is known of it.
            Now::Lost | Now::Unread => Limits::default(),
        };
        let mut limits = Limits::default();
        let mut answer = Ok(());
        for word in words {
            if let Word::Take(take) = word {
                let taken = limits.take_apart(take, &both);
                answer = answer.and(taken.map_err(NotKept::Refused));
            }
        }
        let limits = limits.kept_beside();
        if limits.says_something() {
            // Without room for it every reading would be the strictest: then it
            // holds in this run, and is said again with the turn.
            let fits = both.take(&Take::AsWell(Box::new(limits.clone()))).is_ok();
            if !fits || !self.write_apart(limits) {
                return Err(NotKept::Vault);
            }
        }
        if words.iter().any(lifts) {
            return Err(NotKept::Overtaken);
        }
        answer
    }

    fn write_apart(&self, limits: Limits) -> bool {
        let (Some(store), Ok(id), Some(value)) =
            (self.store(), Store::new_id(), as_entry(&limits))
        else {
            return false;
        };
        // Known before it is there, or a look of another thread takes it for a
        // word of another window.
        lock(&self.of_this_run).mine.push(Mine {
            id: id.clone(),
            limits,
            write: self.seen.load(Ordering::SeqCst),
        });
        let written = store.put(BESIDE_KIND, &id, &value).is_ok();
        if !written {
            let mut known = lock(&self.of_this_run);
            known.mine.retain(|mine| mine.id != id);
        }
        // Heard, as this run's own.
        let _ = self.on_disk();
        written
    }

    /// The pair says what these files said: they go. `false` if one stays; it
    /// says nothing more in this run.
    pub(super) fn are_taken_in(&self, ids: &BTreeSet<String>) -> bool {
        let store = self.store();
        let mut all = true;
        for id in ids {
            let is_gone = store.as_ref().is_none_or(|store| {
                // The mark of a deletion takes the place of what is no file.
                let gone = store.withdraw(BESIDE_KIND, id);
                gone.or_else(|_| store.delete_unread(BESIDE_KIND, id))
                    .is_ok()
            });
            let mut known = lock(&self.of_this_run);
            known.mine.retain(|mine| mine.id != *id);
            if !is_gone {
                known.taken_in.insert(id.clone());
                all = false;
            }
        }
        all
    }
}

#[cfg(test)]
mod tests;
