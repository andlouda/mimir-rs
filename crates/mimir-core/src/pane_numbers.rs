//! The numbers of panes: never given twice on this device, also not after
//! a restart (`docs/SPEC.md`, "Panes", Nummer).
//!
//! An AI client keeps the numbers `list_panes` gave it. Were the numbers to
//! start at 1 in every run, a client that still held "pane 7" from before
//! a restart would reach whatever pane of the new run got 7. So the core
//! keeps the highest number it has given as one entry of the store and
//! starts each run above it; a number from before names no pane, and the
//! gate refuses it like any number of no pane.
//!
//! The entry (kind [`KIND`]) holds the number and nothing else:
//!
//! ```text
//! {"highest": 12}
//! ```
//!
//! It is state of this device, not something to share: the numbers name
//! the panes of this device's window. Only an entry this device wrote
//! counts; one a later sync brings from another device is left as it is.
//!
//! The number is written before it is given, every time: a pane is opened
//! seldom, and the file is small. Where it is not known what was given
//! before, or a write fails, the core does not guess low (secure and stable
//! first): it gives the milliseconds since 1970 instead, a number no run
//! can have reached by counting, and goes on from there. The pane still
//! opens. That is the case for an entry that cannot be read (a damaged
//! file of the kind, a deleted entry of this device, a store that cannot
//! be opened or listed) and for a write that fails. A core without a data
//! directory (tests) counts from 1 and keeps nothing, as before.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::store::{Store, StoreError};

/// The kind of the entry in the store.
pub const KIND: &str = "pane_number";

/// What the entry holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Highest {
    /// The highest number this device has given a pane.
    pub highest: u64,
}

/// Where the next number comes from, and where the highest is kept.
pub struct PaneNumbers {
    /// `None` without a data directory, or where the store cannot be
    /// opened.
    store: Option<Store>,
    /// The id of this device's entry, once it is known or made.
    id: Option<String>,
    /// The number the next pane gets.
    next: u64,
}

impl PaneNumbers {
    /// The numbers of a run, with the data directory of the core if it has
    /// one.
    pub fn open(data: Option<&Path>) -> Self {
        Self::open_at(data, now_ms())
    }

    /// The same at a given moment, in milliseconds since the Unix epoch.
    pub fn open_at(data: Option<&Path>, now: u64) -> Self {
        let Some(data) = data else {
            return Self {
                store: None,
                id: None,
                next: 1,
            };
        };
        let Ok(store) = Store::open(data) else {
            return Self {
                store: None,
                id: None,
                next: now.max(1),
            };
        };
        let (id, next) = match store.list::<Highest>(KIND) {
            Ok(listing) => {
                let own: Vec<_> = listing
                    .entries
                    .iter()
                    .filter(|entry| entry.device == store.device())
                    .collect();
                // The entry of this device with the highest number.
                let best = own
                    .iter()
                    .filter_map(|entry| Some((entry.value?.highest, entry.id.clone())))
                    .max();
                let highest = best.as_ref().map_or(0, |(highest, _)| *highest);
                let unknown =
                    !listing.damaged.is_empty() || own.iter().any(|entry| entry.value.is_none());
                let next = highest.saturating_add(1);
                let next = if unknown { next.max(now) } else { next };
                (best.map(|(_, id)| id), next)
            }
            Err(_) => (None, now.max(1)),
        };
        Self {
            store: Some(store),
            id,
            next,
        }
    }

    /// The number for a new pane. It is kept before it is given; where
    /// that fails, the pane gets a number from the clock instead.
    pub fn give(&mut self) -> u64 {
        self.give_at(now_ms())
    }

    /// The same at a given moment, in milliseconds since the Unix epoch.
    pub fn give_at(&mut self, now: u64) -> u64 {
        let mut number = self.next;
        if self.store.is_some() && self.keep(number).is_err() {
            // Not known to be kept: the next run could start below it.
            // The clock is above anything counted; it is tried once more
            // to be kept, and goes out either way.
            number = number.max(now);
            let _ = self.write(number);
        }
        self.next = number.saturating_add(1);
        number
    }

    /// Keeps `number` as the highest, unless the entry holds a higher one
    /// already (another window of this device). An entry that cannot be
    /// read is an error: it may have held more.
    fn keep(&mut self, number: u64) -> Result<(), StoreError> {
        let kept = match (&self.store, &self.id) {
            (Some(store), Some(id)) => store
                .get::<Highest>(KIND, id)?
                .and_then(|entry| entry.value)
                .map_or(0, |value| value.highest),
            _ => 0,
        };
        self.write(number.max(kept))
    }

    /// Writes the entry of this device, made with a new id the first time.
    fn write(&mut self, highest: u64) -> Result<(), StoreError> {
        let Some(store) = &self.store else {
            return Ok(());
        };
        let id = match &self.id {
            Some(id) => id.clone(),
            None => {
                let id = Store::new_id()?;
                self.id = Some(id.clone());
                id
            }
        };
        store.put(KIND, &id, &Highest { highest })?;
        Ok(())
    }
}

/// Milliseconds since the Unix epoch; 0 before it.
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}
