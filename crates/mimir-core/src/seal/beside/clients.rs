//! What the user took from the clients of the control interface while the
//! vault was locked (`docs/SPEC.md`, "Schlüssel je KI-Client"; finding M3 of
//! the review of 27 December 2026).
//!
//! A client counts by its seal, and the seal cannot be changed while the
//! vault is locked: the old file put back would fit it at the next opening.
//! So a removal and a lower level are said here as well, in a file with a
//! note, as the register of restrictions beside the vault is kept ([`super`]).
//! It only takes, so it needs no seal. The next opening settles the seals
//! and empties it (`crate::access`, `clients`).
//!
//! Where the file is not what its note says, nobody can tell who was
//! removed: nobody connects until the user has looked at the list
//! ([`ClientNos::doubt`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use mimir_proto::control::Level;
use serde::{Deserialize, Serialize};

use super::{lock, Ids, Plain, SealVault as _, Store};

/// The ids of the entry and of its note, as those of the other two.
const CLIENTS: Ids = (
    "11a1750be51de07e11a1750be51de090",
    "11a1750be51de07e11a1750be51de091",
);

/// What was taken from clients, by their ids.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ClientNos {
    /// These were removed.
    pub(crate) removed: BTreeSet<String>,
    /// These have at most this level.
    pub(crate) highest: BTreeMap<String, Level>,
    /// It was lost once: what else stood there is not known.
    pub(crate) doubt: bool,
}

impl ClientNos {
    pub(crate) fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// The level a client has of the one its entry says.
    pub(crate) fn at_most(&self, client: &str, highest: Level) -> Level {
        self.highest
            .get(client)
            .map_or(highest, |lower| highest.min(*lower))
    }
}

/// The file with it, and what this run knows of it.
pub(crate) struct ClientsBeside(Plain);

impl ClientsBeside {
    pub(crate) fn new() -> Self {
        Self(Plain::new(CLIENTS))
    }

    pub(crate) fn use_store(&self, store: &Arc<Store>) {
        *lock(&self.0.store) = Some(Arc::clone(store));
    }

    /// What holds now.
    pub(crate) fn now(&self) -> ClientNos {
        let lost = || ClientNos {
            doubt: true,
            ..ClientNos::default()
        };
        match self.0.now() {
            Ok(None) => ClientNos::default(),
            Ok(Some(content)) => serde_json::from_slice(&content).unwrap_or_else(|_| lost()),
            Err(()) => lost(),
        }
    }

    /// Changes it. What is taken holds for this run also where it could not
    /// be written (`false`).
    pub(crate) fn say(&self, change: impl FnOnce(&mut ClientNos)) -> bool {
        self.0.alone(|| {
            let mut nos = self.now();
            change(&mut nos);
            serde_json::to_vec(&nos).is_ok_and(|content| self.0.put("", &content).is_ok())
        })
    }

    /// Nothing is taken beside the entries any more. The note stays, so that
    /// no older file is ever the latest.
    pub(crate) fn clear(&self) -> bool {
        self.0.alone(|| self.0.write(None)).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::seal::{BESIDE_KIND, HELD_KIND};

    const ID: &str = "aa11aa11aa11aa11aa11aa11aa11aa11";

    fn start(store: &Arc<Store>) -> ClientsBeside {
        let beside = ClientsBeside::new();
        beside.use_store(store);
        beside
    }

    /// Fails if a file that is gone, older, changed or without its note reads
    /// as "nothing was taken".
    #[test]
    fn a_file_that_is_not_what_its_note_says_leaves_everything_in_doubt() {
        let directory = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(directory.path()).unwrap());
        assert!(start(&store).now().is_empty());
        let remove = |nos: &mut ClientNos| {
            nos.removed.insert(ID.to_owned());
        };
        assert!(start(&store).say(remove));
        let first = store.get::<Value>(BESIDE_KIND, CLIENTS.0).unwrap().unwrap();
        assert_eq!(start(&store).now().removed.len(), 1);
        assert!(!start(&store).now().doubt);
        assert!(start(&store).say(|nos| {
            nos.highest.insert("b".to_owned(), Level::Read);
        }));

        // The older one, put back.
        store
            .put(BESIDE_KIND, CLIENTS.0, &first.value.unwrap())
            .unwrap();
        assert!(start(&store).now().doubt);
        store.delete(BESIDE_KIND, CLIENTS.0).unwrap();
        assert!(start(&store).now().doubt);
        // A "no" is taken all the same, and the doubt stays.
        assert!(start(&store).say(remove));
        let now = start(&store).now();
        assert!(now.doubt && now.removed.contains(ID));
        // The note gone, the file there.
        store.delete(HELD_KIND, CLIENTS.1).unwrap();
        assert!(start(&store).now().doubt);

        assert!(start(&store).clear());
        assert!(start(&store).now().is_empty());
    }
}
