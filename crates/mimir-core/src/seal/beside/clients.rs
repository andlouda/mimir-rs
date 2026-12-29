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
//! ([`ClientNos::doubt`]). Nothing vouches for the note either, so what it says
//! only takes: a number below what this run has seen is a loss, one no run
//! could have reached is no note of Mimir's, and a higher one lifts nothing
//! this run knows of. **The stricter of memory and disk holds** until this run
//! has settled it with the open vault ([`InTurn::clear_settled`];
//! finding N1 of the review of 27 December 2026).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use mimir_proto::control::Level;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::note::digest_of;
use super::turn::{of_all_windows, Waits};
use super::{lock, HeldNote, Ids, Store, StoreError};
use super::{BESIDE_KIND, HELD_KIND, MARK_ABOUT};
use crate::limits::writes::{count_begins, write_after, write_read};

/// The ids of the entry and of its note, as those of the other two.
pub(super) const CLIENTS: Ids = (
    "11a1750be51de07e11a1750be51de090",
    "11a1750be51de07e11a1750be51de091",
);

/// What the files are about that say a "no" without the turn of all windows,
/// one for each client and word ([`ClientsBeside::say_alone`]).
pub(super) const LOWERED_ABOUT: &str = "client_lowered";
/// The word of such a file for a client that was removed; for a lower level it
/// is the number.
const REMOVED: &str = "removed";

/// What the user took from one client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClientNo {
    Removed,
    /// It has at most this level.
    AtMost(Level),
}

impl ClientNo {
    /// What a file of its own says.
    fn said_of(self, client: &str) -> String {
        match self {
            Self::Removed => format!("{client} {REMOVED}"),
            Self::AtMost(highest) => format!("{client} {}", highest.number()),
        }
    }

    /// The id of that file: whoever says the same writes the same file, and
    /// nobody writes over what another one said.
    fn place_of(self, client: &str) -> String {
        let said = format!("{LOWERED_ABOUT} {}", self.said_of(client));
        let mut place = digest_of(Some(said.as_bytes()));
        place.truncate(CLIENTS.0.len());
        place
    }
}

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

    /// What either of the two takes.
    fn joined(mut self, other: &Self) -> Self {
        self.removed.extend(other.removed.iter().cloned());
        for (client, level) in &other.highest {
            let kept = self.highest.entry(client.clone()).or_insert(*level);
            *kept = (*kept).min(*level);
        }
        self.doubt |= other.doubt;
        self
    }

    /// The level a client has of the one its entry says.
    pub(crate) fn at_most(&self, client: &str, highest: Level) -> Level {
        self.highest
            .get(client)
            .map_or(highest, |lower| highest.min(*lower))
    }
}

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

/// What this run knows, from its own writes and from what it read.
#[derive(Default)]
struct Known {
    /// All that was taken, until this run settled it: no file lifts it.
    nos: ClientNos,
    /// The number of its last write; 0 for a run that wrote nothing.
    write: u64,
    /// The highest number it has read; `None` before the first look.
    read: Option<u64>,
    /// How often a look found a write of another window. A yes from before it
    /// gives nothing (`crate::access`, `Seen`).
    overtaken: u64,
}

/// The turn of all windows at the clients: their entries, their seals and
/// this list are looked at and changed in it, so that a yes of one window
/// never writes over a "no" of another (block K1b).
pub(crate) struct InTurn<'a> {
    beside: &'a ClientsBeside,
    alone: bool,
}

impl InTurn<'_> {
    /// What holds now.
    pub(crate) fn now(&self) -> ClientNos {
        self.beside.now_with(self.alone)
    }

    /// How often another window wrote since this run looked first.
    pub(crate) fn overtaken(&self) -> u64 {
        let _ = self.now();
        lock(&self.beside.known).overtaken
    }

    /// Changes it. What is taken holds for this run also where it could not
    /// be written (`false`), and is in the next list this run writes.
    ///
    /// Only alone: the list is written as a whole, so without the turn it could
    /// go over a word another window writes at the same moment, or that one
    /// over this. Nor over files that cannot be opened right now, for nobody
    /// knows what they say, and that is no loss.
    fn say(&self, change: impl FnOnce(&mut ClientNos)) -> bool {
        let looked = if self.alone {
            self.beside.look()
        } else {
            Now::Unread
        };
        let mut nos = match looked {
            Now::Is(nos) => nos,
            Now::Lost => self.beside.in_doubt(),
            Now::Unread => {
                change(&mut lock(&self.beside.known).nos);
                return false;
            }
        };
        change(&mut nos);
        self.beside.write(nos)
    }

    /// The one way to keep a "no" beside the vault: in the list, or where that
    /// is not to be written in a file of its own, which no other write goes
    /// over. `false` if neither took it: then only this run knows it.
    pub(crate) fn keep(&self, client: &str, no: ClientNo) -> bool {
        let listed = self.say(|nos| match no {
            ClientNo::Removed => {
                nos.removed.insert(client.to_owned());
                nos.highest.remove(client);
            }
            ClientNo::AtMost(highest) => {
                let highest = nos.at_most(client, highest);
                nos.highest.insert(client.to_owned(), highest);
            }
        });
        listed || self.beside.say_alone(client, no)
    }

    /// Something was taken where the entry and the seal say it themselves: the
    /// number goes on, and the other windows hear of it. Not without the turn:
    /// there is nothing to add to the list, and the mark of the "no" says it
    /// ([`super::later_no`]).
    pub(crate) fn took(&self) {
        if self.alone {
            let _ = self.say(|_| {});
        }
    }

    /// The list with everything that was said in files of their own. `None` if
    /// those cannot be read.
    pub(crate) fn with_those_alone(&self, listed: &ClientNos) -> Option<ClientNos> {
        let Some(store) = self.beside.store() else {
            return Some(listed.clone());
        };
        let mut said = ClientNos::default();
        for entry in store.list::<HeldNote>(HELD_KIND).ok()?.live() {
            let Some(note) = entry.value.as_ref() else {
                continue;
            };
            let words = note.entry.split_once(' ');
            let Some((client, number)) = words.filter(|_| note.kind == LOWERED_ABOUT) else {
                continue;
            };
            if number == REMOVED {
                said.removed.insert(client.to_owned());
                continue;
            }
            // One that names no level is none Mimir wrote: the lowest.
            let level = Level::ALL
                .into_iter()
                .find(|level| level.number().to_string() == number)
                .unwrap_or(Level::Read);
            let kept = said.highest.entry(client.to_owned()).or_insert(level);
            *kept = (*kept).min(level);
        }
        Some(listed.clone().joined(&said))
    }

    /// What a file of its own said of this client is in its entry and under its
    /// seal, or the user raised it: the removal, or `highest` and every level
    /// above it. A lower one another window said meanwhile stays, for that one
    /// does not wait for the turn. Only alone.
    pub(crate) fn forget_alone(&self, client: &str, said: ClientNo) -> bool {
        let Some(store) = self.beside.store().filter(|_| self.alone) else {
            return false;
        };
        let forget = |no: ClientNo| store.delete(HELD_KIND, &no.place_of(client)).is_ok();
        match said {
            ClientNo::Removed => forget(said),
            ClientNo::AtMost(highest) => Level::ALL
                .into_iter()
                .filter(|level| *level >= highest)
                .all(|level| forget(ClientNo::AtMost(level))),
        }
    }

    /// What was `settled` with the open vault is not taken beside the entries
    /// any more. Nothing if another window said a word since: the next look
    /// settles that. The note stays, so that no older file is ever the latest.
    pub(crate) fn clear_settled(&self, settled: &ClientNos) -> bool {
        self.give_back(|nos| {
            let same = nos == settled;
            same.then(ClientNos::default)
        })
    }

    /// The user gave this client a higher level than the one that was `kept`,
    /// and its entry has the seal over it: what is kept here goes.
    pub(crate) fn lift(&self, client: &str, kept: Level) -> bool {
        self.give_back(|nos| {
            let mut left = nos.clone();
            left.highest.remove(client);
            Some(left)
        }) && self.forget_alone(client, ClientNo::AtMost(kept))
    }

    /// Whether every other window waits: without that nothing is given, for
    /// another one may be writing down a "no" (finding L1 of the review of 28
    /// December 2026).
    pub(crate) fn is_alone(&self) -> bool {
        self.alone
    }

    /// The one way to make less of what was taken: only alone, only over a
    /// list that reads, and only where it could be written. Else all of it
    /// goes on, for this run as well.
    fn give_back(&self, left: impl FnOnce(&ClientNos) -> Option<ClientNos>) -> bool {
        if !self.alone {
            return false;
        }
        let Now::Is(before) = self.beside.look() else {
            return false;
        };
        let Some(left) = left(&before) else {
            return false;
        };
        if self.beside.write(left) {
            return true;
        }
        let mut known = lock(&self.beside.known);
        known.nos = std::mem::take(&mut known.nos).joined(&before);
        false
    }
}

/// The file with it, and what this run knows of it.
pub(crate) struct ClientsBeside {
    store: Mutex<Option<Arc<Store>>>,
    known: Mutex<Known>,
    /// The highest number a note had when this run looked.
    seen: AtomicU64,
    /// When this last waited for the lock of the windows for nothing.
    gave_up: Mutex<Option<Instant>>,
}

impl ClientsBeside {
    pub(crate) fn new() -> Self {
        Self {
            store: Mutex::default(),
            known: Mutex::default(),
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

    /// Says a "no" in a file of its own: the list is written as a whole, and
    /// another window that writes it at the same moment would write over this
    /// (M3 of the review of `2e04a65b..a121c498`, L8 of that of `9f0e38b7`). It
    /// holds until entry and seal follow, or the user raises the client.
    /// `false` if it could not be written.
    fn say_alone(&self, client: &str, no: ClientNo) -> bool {
        let note = HeldNote {
            kind: LOWERED_ABOUT.to_owned(),
            entry: no.said_of(client),
        };
        self.store()
            .is_some_and(|store| store.put(HELD_KIND, &no.place_of(client), &note).is_ok())
    }

    /// Whether a file of its own says this. One that is there and does not read
    /// counts.
    fn is_said_alone(&self, client: &str, no: ClientNo) -> bool {
        self.store().is_some_and(|store| {
            match store.get::<HeldNote>(HELD_KIND, &no.place_of(client)) {
                Ok(entry) => entry.is_some_and(|entry| entry.value.is_some()),
                Err(_) => true,
            }
        })
    }

    /// The level a client has of the one its entry says, by the list and by what
    /// was said beside it.
    pub(crate) fn at_most(&self, nos: &ClientNos, client: &str, highest: Level) -> Level {
        let highest = nos.at_most(client, highest);
        Level::ALL
            .into_iter()
            .filter(|level| *level < highest)
            .find(|level| self.is_said_alone(client, ClientNo::AtMost(*level)))
            .unwrap_or(highest)
    }

    /// Whether the user removed this client, by the list and by what was said
    /// beside it.
    pub(crate) fn is_removed(&self, nos: &ClientNos, client: &str) -> bool {
        nos.removed.contains(client) || self.is_said_alone(client, ClientNo::Removed)
    }

    /// The turn of all windows at the file ([`of_all_windows`]). One that does
    /// not get it in time goes on without (`false`): a "no" is never dropped
    /// for a program that stands still. Nothing may be called a loss for good
    /// then, and nothing may be given ([`InTurn::is_alone`]).
    pub(crate) fn turn<T>(&self, step: impl FnOnce(&InTurn<'_>) -> T) -> T {
        let store = self.store();
        of_all_windows(store.as_ref(), &self.gave_up, Waits::Whole, |alone| {
            step(&InTurn {
                beside: self,
                // Without a place there is nothing that could be given.
                alone: store.is_some() && alone.is_some(),
            })
        })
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
        let read = note
            .entry
            .split_once(' ')
            .and_then(|(write, digest)| Some((write_read(write)?, digest)));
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
    /// knows and what stands there, the stricter of both. A file older than
    /// one that was seen is a loss, unless this run wrote after it and knows
    /// better.
    fn look(&self) -> Now {
        let disk = self.on_disk();
        let seen = self
            .seen
            .fetch_max(disk.write, Ordering::SeqCst)
            .max(disk.write);
        let mut known = lock(&self.known);
        let is_last = known.write > 0 && known.write >= seen;
        if !matches!(disk.now, Now::Unread) {
            let last = known.read.map(|read| read.max(known.write));
            if last.is_some_and(|last| disk.write > last) {
                known.overtaken += 1;
            }
            known.read = Some(last.unwrap_or(0).max(disk.write));
        }
        match disk.now {
            Now::Is(nos) if is_last || disk.write >= seen => {
                known.nos = nos.joined(&known.nos);
                Now::Is(known.nos.clone())
            }
            _ if is_last => Now::Is(known.nos.clone()),
            Now::Unread => Now::Unread,
            Now::Is(_) | Now::Lost => Now::Lost,
        }
    }

    /// Everything this run knows of, with the doubt what else there was.
    fn in_doubt(&self) -> ClientNos {
        ClientNos {
            doubt: true,
            ..lock(&self.known).nos.clone()
        }
    }

    /// What holds now. A loss is written down where it is found, so that no
    /// older pair put back afterwards takes it away again.
    pub(crate) fn now(&self) -> ClientNos {
        match self.look() {
            Now::Is(nos) => nos,
            Now::Unread => self.in_doubt(),
            // Perhaps in the middle of a write of another window.
            Now::Lost => self.turn(|turn| turn.now()),
        }
    }

    fn now_with(&self, alone: bool) -> ClientNos {
        match self.look() {
            Now::Is(nos) => nos,
            Now::Unread => self.in_doubt(),
            Now::Lost => {
                // Without the turn it can be half a write of another
                // window's: strict now, and written down by nobody.
                if alone {
                    let _ = self.write(self.in_doubt());
                }
                self.in_doubt()
            }
        }
    }

    /// Looks, and says how often another window wrote.
    pub(crate) fn overtaken(&self) -> u64 {
        let _ = self.now();
        lock(&self.known).overtaken
    }

    /// [`InTurn::say`], in a turn of its own.
    #[cfg(test)]
    fn say(&self, change: impl FnOnce(&mut ClientNos)) -> bool {
        self.turn(|turn| turn.say(change))
    }

    /// [`InTurn::clear_settled`], in a turn of its own.
    #[cfg(test)]
    fn clear_settled(&self, settled: &ClientNos) -> bool {
        self.turn(|turn| turn.clear_settled(settled))
    }

    /// Writes this with a number above every one before; the note first, so
    /// that a run that breaks off between the two leaves a loss and never the
    /// state before a "no". Called with the turn.
    fn write(&self, nos: ClientNos) -> bool {
        let content = (!nos.is_empty()).then(|| serde_json::to_value(&nos));
        let write = {
            let disk = self.on_disk();
            let mut known = lock(&self.known);
            let seen = self.seen.load(Ordering::SeqCst).max(disk.write);
            // The number that was there is lost, and another window may have
            // seen or written it: this one must not come below it.
            let begins = if disk.write == 0 && matches!(disk.now, Now::Lost) {
                count_begins()
            } else {
                0
            };
            // Where somebody forged the last number there is, the count begins
            // anew; a window that saw the high one finds a loss.
            let write = write_after(known.write.max(seen).max(begins)).unwrap_or(1);
            if write < seen {
                self.seen.store(write, Ordering::SeqCst);
            }
            known.nos = nos;
            known.write = write;
            // Only what another window writes after it overtakes it; the
            // count may have begun anew below what was read before.
            known.read = Some(write);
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

#[cfg(test)]
mod two_windows_tests;

#[cfg(test)]
mod tests {
    use std::fs::File;

    use super::*;

    pub(super) const ID: &str = "aa11aa11aa11aa11aa11aa11aa11aa11";

    pub(super) fn start(store: &Arc<Store>) -> ClientsBeside {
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

        assert!({
            let run = start(&store);
            let now = run.now();
            run.clear_settled(&now)
        });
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
        assert!({
            let run = start(&store);
            let now = run.now();
            run.clear_settled(&now)
        });
        for number in [u64::MAX, (1 << 62) + 1] {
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

    /// Finding N1: the list goes, and a note with the next number says that
    /// nothing was taken; it fits. Fails if a run that knows better believes
    /// it, whether it wrote the list or only read it, or if the list is
    /// forgotten before it is settled.
    #[test]
    fn a_forged_pair_with_a_higher_number_lifts_nothing() {
        let directory = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(directory.path()).unwrap());
        let writer = start(&store);
        assert!(writer.say(|nos| {
            nos.removed.insert(ID.to_owned());
            nos.highest.insert("b".to_owned(), Level::Read);
        }));
        let reader = start(&store);
        let taken = reader.now();
        assert!(taken.removed.contains(ID) && !taken.doubt);

        let forged = HeldNote {
            kind: MARK_ABOUT.to_owned(),
            entry: "7 -".to_owned(),
        };
        store.put(HELD_KIND, CLIENTS.1, &forged).unwrap();
        store.delete(BESIDE_KIND, CLIENTS.0).unwrap();
        for run in [&writer, &reader] {
            assert_eq!(run.now(), taken);
        }
        // The next "no" writes all of it down again.
        assert!(reader.say(|nos| {
            nos.highest.insert("c".to_owned(), Level::Read);
        }));
        let next = start(&store).now();
        assert!(next.removed.contains(ID) && next.highest.len() == 2);

        // Only what was settled goes, and nothing that came meanwhile.
        assert!(!reader.clear_settled(&taken));
        assert!(reader.clear_settled(&next));
        assert!(reader.now().is_empty() && start(&store).now().is_empty());
    }
}
