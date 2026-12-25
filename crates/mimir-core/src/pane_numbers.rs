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
//! The number is kept before it is given: the numbers of a run are reserved
//! in blocks of [`BLOCK`], and the entry holds the end of the last block.
//! Opening a pane then needs no disk (finding S4: until 23 December 2026
//! every new pane made the core wait for one, and every other pane with
//! it); the next block is reserved on a thread of its own while half of
//! this one is left. A run that ends in order gives back what it did not
//! use, so that the next one goes on where this one stopped. One that
//! crashed leaves a gap of at most two blocks, and no number is given
//! twice.
//!
//! Two Mimir on this device take their blocks one after the other, with a
//! lock on the data directory, so that no number names a pane in both.
//!
//! Where it is not known what was given before, or a write fails, the core
//! does not guess low (secure and stable first): it gives the milliseconds
//! since 1970 instead, a number no run can have reached by counting, and
//! goes on from there. The pane still opens. That is the case for an entry
//! that cannot be read (a damaged file of the kind, a deleted entry of this
//! device, one that holds more than [`CREDIBLE`], a store that cannot be
//! opened or listed) and for a write that
//! fails. A core without a data directory (tests) counts from 1 and keeps
//! nothing, as before.

use std::fs::{File, TryLockError};
use std::io;
#[cfg(test)]
use std::path::Path;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::data_place::DataPlace;
use crate::store::{Store, StoreError};

/// The kind of the entry in the store.
pub const KIND: &str = "pane_number";
/// How many numbers are reserved at once.
pub const BLOCK: u64 = 32;
/// The highest number an entry is believed to hold. Neither counting nor the
/// clock (some 2^41 milliseconds now) ever comes near it, so a higher one was
/// not written by Mimir. Counting on from the end of the range gave every
/// pane the same number, and the rights and the isolation of one pane were
/// the next one's (finding R23 of the seventh review).
pub const CREDIBLE: u64 = 1 << 52;
/// How long a reservation waits for the one of another Mimir.
const LOCK_WAIT: Duration = Duration::from_millis(500);

/// What the entry holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Highest {
    /// The highest number this device has given a pane or, while a run goes
    /// on, reserved for one.
    pub highest: u64,
}

/// Numbers that are this run's to give, both ends included.
#[derive(Debug, Clone, Copy)]
struct Block {
    first: u64,
    last: u64,
}

/// Where the next number comes from, and where the highest is kept.
pub struct PaneNumbers {
    /// `None` without a data directory, or where the store cannot be
    /// opened.
    keeper: Option<Arc<Mutex<Keeper>>>,
    /// The number the next pane gets, if it is not above `last`.
    next: u64,
    /// The end of the block in use.
    last: u64,
    /// The next block was asked for and has not been taken into use.
    asked: bool,
}

/// The entry on the disk, and the block reserved ahead.
struct Keeper {
    store: Arc<Store>,
    directory: PathBuf,
    ahead: Option<Block>,
    /// The run is over: nothing is reserved any more.
    over: bool,
}

/// The number an entry holds, if it is one Mimir can have written.
fn credible(value: Option<&Highest>) -> Option<u64> {
    value
        .map(|value| value.highest)
        .filter(|highest| *highest <= CREDIBLE)
}

impl PaneNumbers {
    /// The numbers of a run, with the data directory of the core if it has
    /// one.
    #[cfg(test)]
    pub fn open(data: Option<&Path>) -> Self {
        Self::open_at(data, now_ms())
    }

    /// The same at a given moment, in milliseconds since the Unix epoch.
    #[cfg(test)]
    pub fn open_at(data: Option<&Path>, now: u64) -> Self {
        Self::of_at(&DataPlace::of_embedded(data), now)
    }

    /// The numbers of a run, by the place of its entries
    /// (`crate::data_place`).
    pub fn of(place: &DataPlace) -> Self {
        Self::of_at(place, now_ms())
    }

    /// The same at a given moment, in milliseconds since the Unix epoch.
    pub fn of_at(place: &DataPlace, now: u64) -> Self {
        let store = match place {
            // Nothing was ever kept: counted from 1, as in tests.
            DataPlace::NoPlace(_) => {
                return Self {
                    keeper: None,
                    next: 1,
                    last: u64::MAX,
                    asked: false,
                };
            }
            // What was given before is not known: never guessed low.
            DataPlace::Unusable(_) => {
                return Self {
                    keeper: None,
                    next: now.max(1),
                    last: u64::MAX,
                    asked: false,
                };
            }
            DataPlace::Open(store) => Arc::clone(store),
        };
        let mut keeper = Keeper {
            directory: store.directory().to_owned(),
            store,
            ahead: None,
            over: false,
        };
        // Nothing reserved: the first pane tries again.
        let block = keeper.reserve(1, now).unwrap_or(Block {
            first: now.max(1),
            last: now.max(1) - 1,
        });
        Self {
            keeper: Some(Arc::new(Mutex::new(keeper))),
            next: block.first,
            last: block.last,
            asked: false,
        }
    }

    /// The number for a new pane. It is kept before it is given; where
    /// that fails, the pane gets a number from the clock instead.
    pub fn give(&mut self) -> u64 {
        self.give_at(now_ms())
    }

    /// The same at a given moment, in milliseconds since the Unix epoch.
    pub fn give_at(&mut self, now: u64) -> u64 {
        if self.next > self.last {
            self.take_next_block(now);
        }
        let number = self.next;
        self.next = number.saturating_add(1);
        if !self.asked && self.last.saturating_sub(number) < BLOCK / 2 {
            self.ask_for_next_block();
        }
        number
    }

    /// Goes on with the block reserved ahead. Only where that is not done
    /// yet, or failed, the disk is waited for here.
    fn take_next_block(&mut self, now: u64) {
        let Some(keeper) = &self.keeper else {
            return;
        };
        let mut keeper = lock(keeper);
        self.asked = false;
        let block = keeper
            .ahead
            .take()
            .map(Ok)
            .unwrap_or_else(|| keeper.reserve(self.next, now))
            .unwrap_or_else(|_| {
                // Not known to be kept: the next run could start below it.
                // The clock is above anything counted. One number only, so
                // that the next pane tries again.
                let number = self.next.max(now);
                Block {
                    first: number,
                    last: number,
                }
            });
        self.next = block.first;
        self.last = block.last;
    }

    /// Has the next block reserved, away from whoever opens panes.
    fn ask_for_next_block(&mut self) {
        let Some(keeper) = &self.keeper else {
            return;
        };
        let keeper = Arc::clone(keeper);
        let at_least = self.last.saturating_add(1);
        let started = std::thread::Builder::new()
            .name("pane-numbers".to_owned())
            .spawn(move || {
                let mut keeper = lock(&keeper);
                if !keeper.over && keeper.ahead.is_none() {
                    // A failure is met when the block is needed.
                    keeper.ahead = keeper.reserve(at_least, now_ms()).ok();
                }
            });
        self.asked = started.is_ok();
    }
}

impl Drop for PaneNumbers {
    /// Gives back what was reserved and not given.
    fn drop(&mut self) {
        let Some(keeper) = &self.keeper else {
            return;
        };
        let mut keeper = lock(keeper);
        keeper.over = true;
        let (reserved, given) = match keeper.ahead.take() {
            // Another Mimir may have a block between the two of this run:
            // then only the second one can be given back.
            Some(ahead) if ahead.first == self.last.saturating_add(1) => {
                (ahead.last, self.next.saturating_sub(1))
            }
            Some(ahead) => (ahead.last, ahead.first.saturating_sub(1)),
            None => (self.last, self.next.saturating_sub(1)),
        };
        if given < reserved {
            // What cannot be given back is a gap, no more.
            let _ = keeper.give_back(reserved, given);
        }
    }
}

impl Keeper {
    /// Reserves the next block for this run: above everything the entry of
    /// this device holds now, and not below `at_least`.
    fn reserve(&mut self, at_least: u64, now: u64) -> Result<Block, StoreError> {
        let _turn = self.turn()?;
        let (id, free) = self.look(now)?;
        let first = free.max(at_least);
        let last = first.saturating_add(BLOCK - 1);
        let id = match id {
            Some(id) => id,
            None => Store::new_id()?,
        };
        self.store.put(KIND, &id, &Highest { highest: last })?;
        Ok(Block { first, last })
    }

    /// Puts the entry back from `reserved` to `given`, unless somebody has
    /// reserved more since.
    fn give_back(&mut self, reserved: u64, given: u64) -> Result<(), StoreError> {
        let _turn = self.turn()?;
        let listing = self.store.list::<Highest>(KIND)?;
        let ours = listing.live().find(|entry| {
            entry.device == self.store.device()
                && entry.value.is_some_and(|value| value.highest == reserved)
        });
        let highest = listing
            .live()
            .filter(|entry| entry.device == self.store.device())
            .filter_map(|entry| credible(entry.value.as_ref()))
            .max();
        if let (Some(ours), true) = (ours, highest == Some(reserved)) {
            self.store
                .put(KIND, &ours.id, &Highest { highest: given })?;
        }
        Ok(())
    }

    /// The id of the entry of this device, if it has one, and the first
    /// number above everything given before.
    fn look(&self, now: u64) -> Result<(Option<String>, u64), StoreError> {
        let listing = self.store.list::<Highest>(KIND)?;
        let own: Vec<_> = listing
            .entries
            .iter()
            .filter(|entry| entry.device == self.store.device())
            .collect();
        // The entry of this device with the highest number.
        let best = own
            .iter()
            .filter_map(|entry| Some((credible(entry.value.as_ref())?, entry.id.clone())))
            .max();
        let highest = best.as_ref().map_or(0, |(highest, _)| *highest);
        let unknown = !listing.damaged.is_empty()
            || own
                .iter()
                .any(|entry| credible(entry.value.as_ref()).is_none());
        // One that is not believed is written over where there is no other,
        // so that the run after this one counts on again.
        let id = best.map(|(_, id)| id).or_else(|| {
            let live = own.iter().find(|entry| entry.value.is_some())?;
            Some(live.id.clone())
        });
        let free = highest.saturating_add(1);
        let free = if unknown { free.max(now) } else { free };
        Ok((id, free))
    }

    /// The turn of this Mimir at the entry: a lock on the data directory,
    /// until the answer is dropped.
    fn turn(&self) -> Result<File, StoreError> {
        let failed = |source| StoreError::Io {
            path: self.directory.clone(),
            source,
        };
        let directory = File::open(&self.directory).map_err(failed)?;
        let until = Instant::now() + LOCK_WAIT;
        loop {
            match directory.try_lock() {
                Ok(()) => return Ok(directory),
                Err(TryLockError::Error(error)) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(TryLockError::Error(error)) => return Err(failed(error)),
                Err(TryLockError::WouldBlock) if Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(TryLockError::WouldBlock) => {
                    return Err(failed(io::ErrorKind::WouldBlock.into()));
                }
            }
        }
    }
}

fn lock(keeper: &Mutex<Keeper>) -> MutexGuard<'_, Keeper> {
    keeper.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Milliseconds since the Unix epoch; 0 before it.
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the entry of this device says, and when it was written.
    fn kept(data: &Path) -> (u64, u64) {
        let store = Store::open(data).unwrap();
        let listing = store.list::<Highest>(KIND).unwrap();
        assert!(listing.damaged.is_empty());
        assert_eq!(listing.entries.len(), 1, "one entry of this device");
        let entry = &listing.entries[0];
        (entry.value.unwrap().highest, entry.modified)
    }

    /// Finding S4: every new pane wrote the entry and waited for the disk.
    #[test]
    fn a_new_pane_waits_for_no_disk_and_its_number_is_kept_all_the_same() {
        let data = tempfile::tempdir().unwrap();
        let mut numbers = PaneNumbers::open(Some(data.path()));
        let before = kept(data.path());
        // Whoever would write now has to wait for this.
        let busy = File::open(data.path()).unwrap();
        busy.lock().unwrap();

        let given: Vec<u64> = (0..10).map(|_| numbers.give_at(1_000_000)).collect();

        assert_eq!(given, (1..=10).collect::<Vec<u64>>());
        assert_eq!(kept(data.path()), before, "nothing was written for them");
        assert!(before.0 >= 10, "and all of them are kept already");
    }

    #[test]
    fn after_a_crash_no_number_is_given_twice_and_after_an_end_none_is_left_out() {
        let data = tempfile::tempdir().unwrap();
        let mut crashed = PaneNumbers::open(Some(data.path()));
        // Past the first block, so that one was reserved ahead.
        let given: Vec<u64> = (0..BLOCK + 3).map(|_| crashed.give()).collect();
        let highest = given.iter().copied().max().unwrap();
        // A crash ends the thread that reserves ahead too. Here it lives on
        // and could take a block in the middle of the runs below.
        lock(crashed.keeper.as_ref().unwrap()).over = true;
        std::mem::forget(crashed);

        let mut next = PaneNumbers::open(Some(data.path()));
        let first = next.give();
        assert!(first > highest, "{first} after {highest}");
        assert!(first <= highest + 2 * BLOCK, "a gap of two blocks at most");
        drop(next);

        assert_eq!(kept(data.path()).0, first);
        assert_eq!(PaneNumbers::open(Some(data.path())).give(), first + 1);
    }

    /// Finding R23 of the seventh review: with an entry at the end of the
    /// range every pane of the run got the same number. Fails if `look`
    /// believes any number.
    #[test]
    fn a_number_mimir_cannot_have_written_never_gives_two_panes_one_number() {
        for forged in [u64::MAX, u64::MAX - 3, CREDIBLE + 1] {
            let data = tempfile::tempdir().unwrap();
            let store = Store::open(data.path()).unwrap();
            let id = Store::new_id().unwrap();
            let entry = Highest { highest: forged };
            store.put(KIND, &id, &entry).unwrap();

            let now = 1_790_000_000_000;
            let mut numbers = PaneNumbers::open_at(Some(data.path()), now);
            let given: Vec<u64> = (0..2 * BLOCK).map(|_| numbers.give_at(now)).collect();
            assert_eq!(given[0], now, "as for an entry that cannot be read");
            assert!(given.windows(2).all(|two| two[0] < two[1]), "{given:?}");
            drop(numbers);

            // Written over: the next run counts on.
            let last = given.last().copied().unwrap();
            assert_eq!(kept(data.path()).0, last);
            let next = PaneNumbers::open_at(Some(data.path()), now + 1).give_at(now + 1);
            assert_eq!(next, last + 1);
        }
    }

    #[test]
    fn two_runs_at_the_same_time_never_give_the_same_number() {
        let data = tempfile::tempdir().unwrap();
        let mut one = PaneNumbers::open(Some(data.path()));
        let mut two = PaneNumbers::open(Some(data.path()));
        let mut given = Vec::new();
        for _ in 0..3 * BLOCK {
            given.push(one.give());
            given.push(two.give());
        }
        let count = given.len();
        let highest = given.iter().copied().max().unwrap();
        given.sort_unstable();
        given.dedup();
        assert_eq!(given.len(), count, "a number was given twice");

        // The one that ends first gives nothing of the other's back.
        drop(one);
        let after = two.give();
        drop(two);
        let next = PaneNumbers::open(Some(data.path())).give();
        assert!(next > highest && next > after, "{next} after {highest}");
    }
}
