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
//! ([`ClientNos::doubt`]). Nothing vouches for the note either, so its number
//! only takes: one below what this run has seen is a loss, and one no run
//! could have reached is no note of Mimir's.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use mimir_proto::control::Level;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{digest_of, lock, HeldNote, Ids, Store, StoreError};
use super::{BESIDE_KIND, HELD_KIND, MARK_ABOUT};
use crate::line_file;
use crate::patience::Deadline;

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

/// The highest number a note is believed. No run gets there by writing, and
/// what is added to it cannot run over.
const HIGHEST_WRITE: u64 = 1 << 62;

/// What the file and its note say together.
struct OnDisk {
    /// The number the note gives; 0 where it gives none.
    write: u64,
    now: Now,
}

enum Now {
    Is(ClientNos),
    /// There has to be a file, and what is there is not it.
    Lost,
    /// The files cannot be opened right now: nothing is written on that word.
    Unread,
}

/// What this run wrote last, and which write that was.
struct Wrote {
    write: u64,
    nos: ClientNos,
}

/// The file with it, and what this run knows of it.
pub(crate) struct ClientsBeside {
    store: Mutex<Option<Arc<Store>>>,
    /// It holds, whatever becomes of the file, until another window writes.
    memory: Mutex<Option<Wrote>>,
    /// The highest number a note had when this run looked.
    seen: AtomicU64,
    /// When this last waited for the lock of the windows for nothing.
    gave_up: Mutex<Option<Instant>>,
}

impl ClientsBeside {
    pub(crate) fn new() -> Self {
        Self {
            store: Mutex::default(),
            memory: Mutex::default(),
            seen: AtomicU64::new(0),
            gave_up: Mutex::default(),
        }
    }

    pub(crate) fn use_store(&self, store: &Arc<Store>) {
        *lock(&self.store) = Some(Arc::clone(store));
    }

    fn store(&self) -> Option<Arc<Store>> {
        lock(&self.store).clone()
    }

    /// The turn of all windows at the file. Never taken twice by one thread.
    /// One that does not get it in time goes on without (`false`): a "no" is
    /// never dropped for a program that stands still. Nothing may be called a
    /// loss for good then.
    fn alone<T>(&self, step: impl FnOnce(bool) -> T) -> T {
        let directory = self
            .store()
            .and_then(|store| File::open(store.directory()).ok());
        let deadline = Deadline::after(crate::audit::RECORD_PATIENCE);
        let mut gave_up = *lock(&self.gave_up);
        let alone = directory
            .as_ref()
            .and_then(|directory| line_file::alone(directory, deadline, &mut gave_up).ok());
        *lock(&self.gave_up) = gave_up;
        let done = step(alone.is_some());
        drop(alone);
        done
    }

    fn on_disk(&self) -> OnDisk {
        let is = |write, now| OnDisk { write, now };
        let Some(store) = self.store() else {
            return is(0, Now::Is(ClientNos::default()));
        };
        let content = match store.get::<Value>(BESIDE_KIND, CLIENTS.0) {
            Ok(entry) => Some(entry.and_then(|entry| entry.value)),
            Err(StoreError::Damaged { .. }) => None,
            Err(_) => return is(0, Now::Unread),
        };
        let note = match store.get::<HeldNote>(HELD_KIND, CLIENTS.1) {
            Ok(entry) => entry.and_then(|entry| entry.value),
            Err(StoreError::Damaged { .. }) => return is(0, Now::Lost),
            Err(_) => return is(0, Now::Unread),
        };
        let Some(note) = note else {
            // Without a note there has to be no file.
            return match content {
                Some(None) => is(0, Now::Is(ClientNos::default())),
                _ => is(0, Now::Lost),
            };
        };
        let read = note.entry.split_once(' ').and_then(|(write, digest)| {
            let write = write.parse::<u64>().ok()?;
            (write < HIGHEST_WRITE).then_some((write, digest))
        });
        let Some((write, noted)) = read else {
            return is(0, Now::Lost);
        };
        let Some(content) = content else {
            return is(write, Now::Lost);
        };
        let bytes = content.as_ref().map(|value| value.to_string().into_bytes());
        if digest_of(bytes.as_deref()) != noted {
            return is(write, Now::Lost);
        }
        let nos = content.map_or(Ok(ClientNos::default()), serde_json::from_value);
        is(write, nos.map_or(Now::Lost, Now::Is))
    }

    /// What holds, with the files as they are read just now: what this run
    /// wrote is the last word until a later write is seen, and a file older
    /// than one that was seen is a loss.
    fn look(&self) -> Now {
        let disk = self.on_disk();
        let seen = self
            .seen
            .fetch_max(disk.write, Ordering::SeqCst)
            .max(disk.write);
        match lock(&self.memory).as_ref() {
            Some(wrote) if wrote.write >= seen => Now::Is(wrote.nos.clone()),
            _ if disk.write < seen && !matches!(disk.now, Now::Unread) => Now::Lost,
            _ => disk.now,
        }
    }

    /// What holds now. A loss is written down where it is found, so that no
    /// older pair put back afterwards takes it away again.
    pub(crate) fn now(&self) -> ClientNos {
        match self.look() {
            Now::Is(nos) => nos,
            Now::Unread => in_doubt(),
            // Perhaps in the middle of a write of another window.
            Now::Lost => self.alone(|alone| match self.look() {
                Now::Is(nos) => nos,
                Now::Unread => in_doubt(),
                Now::Lost => {
                    // Without the turn it can be half a write of another
                    // window's: strict now, and written down by nobody.
                    if alone {
                        let _ = self.write(in_doubt());
                    }
                    in_doubt()
                }
            }),
        }
    }

    /// Changes it. What is taken holds for this run also where it could not
    /// be written (`false`).
    pub(crate) fn say(&self, change: impl FnOnce(&mut ClientNos)) -> bool {
        self.alone(|_| {
            let mut nos = match self.look() {
                Now::Is(nos) => nos,
                Now::Lost | Now::Unread => in_doubt(),
            };
            change(&mut nos);
            self.write(nos)
        })
    }

    /// Nothing is taken beside the entries any more. The note stays, so that
    /// no older file is ever the latest.
    pub(crate) fn clear(&self) -> bool {
        self.alone(|_| self.write(ClientNos::default()))
    }

    /// Writes this with a number above every one before; the note first, so
    /// that a run that breaks off between the two leaves a loss and never the
    /// state before a "no". Called with the turn.
    fn write(&self, nos: ClientNos) -> bool {
        let content = (!nos.is_empty()).then(|| serde_json::to_value(&nos));
        let write = {
            let mut memory = lock(&self.memory);
            let last = memory.as_ref().map_or(0, |wrote| wrote.write);
            let disk = self.on_disk();
            let seen = self.seen.load(Ordering::SeqCst).max(disk.write);
            // The number that was there is lost, and another window may have
            // seen or written it: its memory must not outrank this "no".
            let begins = if disk.write == 0 && matches!(disk.now, Now::Lost) {
                crate::store::system_clock().min(HIGHEST_WRITE / 2)
            } else {
                0
            };
            let write = last.max(seen).max(begins) + 1;
            *memory = Some(Wrote { write, nos });
            write
        };
        let Some(store) = self.store() else {
            // Without a place there is nothing to take away.
            return content.is_none();
        };
        let Ok(content) = content.transpose() else {
            return false;
        };
        // In the form the store gives it back in, whose digest is noted.
        let bytes = content.as_ref().map(|value| value.to_string().into_bytes());
        let note = HeldNote {
            kind: MARK_ABOUT.to_owned(),
            entry: format!("{write} {}", digest_of(bytes.as_deref())),
        };
        if store.put(HELD_KIND, CLIENTS.1, &note).is_err() {
            return false;
        }
        match content {
            Some(content) => store.put(BESIDE_KIND, CLIENTS.0, &content).is_ok(),
            None => store.delete(BESIDE_KIND, CLIENTS.0).is_ok(),
        }
    }
}

/// Something was lost: what stood there is not known.
fn in_doubt() -> ClientNos {
    ClientNos {
        doubt: true,
        ..ClientNos::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    /// Fails if a window that saw a removal believes an older pair, or no
    /// files at all, or if a number somebody planted lets one write win for
    /// good.
    #[test]
    fn what_a_window_has_seen_is_not_taken_back_by_changing_file_and_note() {
        let directory = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(directory.path()).unwrap());
        let writer = start(&store);
        assert!(writer.say(|nos| {
            nos.highest.insert("b".to_owned(), Level::Read);
        }));
        let pair = || {
            (
                store.get::<Value>(BESIDE_KIND, CLIENTS.0).unwrap().unwrap(),
                store
                    .get::<HeldNote>(HELD_KIND, CLIENTS.1)
                    .unwrap()
                    .unwrap(),
            )
        };
        let (file, note) = pair();
        assert!(writer.say(|nos| {
            nos.removed.insert(ID.to_owned());
        }));

        // The older pair, put back: it fits, and it is not believed.
        let reader = start(&store);
        assert!(reader.now().removed.contains(ID));
        store
            .put(BESIDE_KIND, CLIENTS.0, &file.value.unwrap())
            .unwrap();
        store
            .put(HELD_KIND, CLIENTS.1, &note.value.unwrap())
            .unwrap();
        assert!(reader.now().doubt);
        // It is written down: a run that never saw it knows it too.
        assert!(start(&store).now().doubt);
        assert!(writer.now().doubt);

        // Both gone.
        let reader = start(&store);
        assert!(reader.now().doubt);
        store.delete(BESIDE_KIND, CLIENTS.0).unwrap();
        store.delete(HELD_KIND, CLIENTS.1).unwrap();
        assert!(reader.now().doubt);

        // A number that no run reaches is no note, and nothing runs over.
        assert!(start(&store).clear());
        for number in [u64::MAX, HIGHEST_WRITE] {
            let planted = HeldNote {
                kind: MARK_ABOUT.to_owned(),
                entry: format!("{number} -"),
            };
            store.put(HELD_KIND, CLIENTS.1, &planted).unwrap();
            let late = start(&store);
            assert!(late.now().doubt);
            assert!(late.say(|nos| {
                nos.removed.insert(ID.to_owned());
            }));
            assert!(start(&store).now().removed.contains(ID));
        }
    }

    /// The note is damaged, and before the window that wrote it looks, another
    /// one that starts now removes a client. Fails if the first one takes its
    /// own older memory, with the higher number, for all there is.
    #[test]
    fn a_removal_after_a_loss_is_not_outranked_by_an_older_memory() {
        let directory = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(directory.path()).unwrap());
        let older = start(&store);
        for level in [Level::Write, Level::Navigate, Level::Read] {
            assert!(older.say(|nos| {
                nos.highest.insert("b".to_owned(), level);
            }));
        }
        let nonsense = HeldNote {
            kind: MARK_ABOUT.to_owned(),
            entry: "nonsense".to_owned(),
        };
        store.put(HELD_KIND, CLIENTS.1, &nonsense).unwrap();
        assert!(start(&store).say(|nos| {
            nos.removed.insert(ID.to_owned());
        }));
        assert!(older.now().removed.contains(ID));
    }

    /// Another program holds the turn, and the files are half written. Fails
    /// if the loss is written down over them.
    #[test]
    fn without_the_turn_no_loss_is_written_down() {
        let directory = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(directory.path()).unwrap());
        assert!(start(&store).say(|nos| {
            nos.removed.insert(ID.to_owned());
        }));
        let note = store.get::<HeldNote>(HELD_KIND, CLIENTS.1).unwrap();
        let note = note.unwrap().value.unwrap();
        let half = HeldNote {
            kind: MARK_ABOUT.to_owned(),
            entry: format!("2 {}", "0".repeat(64)),
        };
        store.put(HELD_KIND, CLIENTS.1, &half).unwrap();
        let held = File::open(store.directory()).unwrap();
        held.lock().unwrap();
        let reader = start(&store);
        assert!(reader.now().doubt, "until it is known");
        held.unlock().unwrap();
        store.put(HELD_KIND, CLIENTS.1, &note).unwrap();
        let next = start(&store).now();
        assert!(!next.doubt && next.removed.contains(ID));
    }
}
