//! What a pane may add to the record in an hour, how much of a pane the
//! record keeps, and what the limits did (finding M5 of the audit of the
//! hooks on hosts, "The recorded party can wash its own record").
//!
//! The record of a pane is written by the party it is about: an agent on a
//! host (or any process of the user there) sends the lines. Before this
//! module a pane kept two files, and the older one went whenever the newer
//! one was full: a sender replaced the whole kept record of its pane in
//! seconds, and with it what it would rather not have on record. So:
//!
//! - **A budget of bytes per pane and hour** ([`Budget`]). A line beyond
//!   it is counted and not stored. What is kept of an hour never depends
//!   on how much was sent in it.
//! - **Room is made by bytes, never by a count of files** ([`to_drop`]): a
//!   pane keeps [`PANE_FILES`] files' worth of bytes, and the oldest file
//!   goes only when the older files hold more than that less one file.
//! - **The two numbers are tied together** (the assertion below, and
//!   [`hour_bytes`] and [`pane_bytes`], which make both from the size of a
//!   file): whatever is pushed out of a pane has more than
//!   `(PANE_FILES - 2) * HOUR_SHARE` budgets of an hour written after it,
//!   and so is older than a day. A flood cannot push out an entry of the
//!   last day, at any rate and with any limits of a store.
//! - **Nothing goes untold** ([`DropLog`]): what is pushed out by a size
//!   (never by the age limit, which is a day at least) is written into the
//!   log of hooks before it goes, with the pane and the number of entries
//!   and nothing else. What cannot be written there does not go: the line
//!   that needed the room is counted instead.
//!
//! Everything here is plain arithmetic with the time passed in: no clock,
//! no file, no lock.

use std::collections::{BTreeMap, HashMap};

/// An hour and a day of the clock of the entries, in milliseconds.
pub const HOUR_MS: u64 = 60 * 60 * 1000;
pub const DAY_MS: u64 = 24 * HOUR_MS;

/// The budget of a pane for one hour is this part of a file.
pub const HOUR_SHARE: u64 = 4;
/// How many files' worth of bytes the record keeps of one pane (plain:
/// on disk; sealed: of one run, whose files alone can be told apart
/// without the key).
pub const PANE_FILES: u64 = 10;

/// The most bytes on disk one pane adds to the record in one hour of the
/// clock: 512 KiB. An agent at work writes a few KiB a minute (an entry of
/// a tool call is some 250 bytes plain and 441 sealed, a prompt or an
/// answer at most 16 KiB): 512 KiB are about 1200 sealed tool calls an
/// hour, twenty a minute for the whole hour, which is above what an agent
/// with subagents does and a quarter of one file.
pub const PANE_HOUR_BYTES: u64 = super::MAX_FILE_BYTES / HOUR_SHARE;
/// The most bytes the record keeps of one pane: 20 MiB.
pub const PANE_BYTES: u64 = super::MAX_FILE_BYTES * PANE_FILES;

/// The most panes whose hour, and whose notes, are held in memory.
pub const MAX_PANES: usize = 4096;

/// The word in the log of hooks (`crate::audit::HOOK_EVENTS`) for entries
/// that were pushed out of the record by a size: the pane where it can be
/// told, how many, and nothing of what they said.
pub const DROPPED_WORD: &str = "record_dropped";

/// What Mimir's own entries of a pane (the verdicts of its checking hook)
/// may add in an hour beside the budget of the pane, as a part of that
/// budget: a quarter, 128 KiB. They have a budget of their own (review
/// finding AS-9): a flood of lines from the host spends the hour of the
/// pane, and must not keep what Mimir itself judged in that hour out of
/// the record.
pub const OWN_SHARE: u64 = 4;

/// The budget of an hour for Mimir's own entries of one pane.
pub fn own_hour_bytes(file_bytes: u64) -> u64 {
    hour_bytes(file_bytes) / OWN_SHARE
}

/// A minute of the clock of the entries, in milliseconds.
pub const MINUTE_MS: u64 = 60 * 1000;

/// What a pane has left of a budget that fills again.
#[derive(Debug, Clone, Copy)]
struct Left {
    bytes: u64,
    /// The minute, counted from the epoch, up to which it was filled.
    minute: u64,
}

/// A budget per pane that fills again by the minute, for Mimir's own
/// entries (review finding AS2-5): each minute brings a sixtieth of the
/// hour's bytes back, up to the hour's bytes. A window per hour could be
/// spent at its start (a few hundred quick calls that Mimir judges), and
/// the verdict on what came after in that hour was then not stored. With
/// this, keeping Mimir's verdicts out needs calls that are judged all the
/// time, and a minute later there is room again. A clock that was set
/// back fills nothing.
#[derive(Debug, Default)]
pub struct Refilling {
    panes: HashMap<u64, Left>,
}

impl Refilling {
    /// Whether `bytes` more of this pane fit now, with `hour_bytes` to
    /// spend in an hour, and takes them if so.
    pub fn take(&mut self, pane: u64, bytes: u64, now_ms: u64, hour_bytes: u64) -> bool {
        let minute = now_ms / MINUTE_MS;
        if !self.panes.contains_key(&pane) && self.panes.len() >= MAX_PANES {
            // Whoever was filled up an hour ago is full again anyway.
            self.panes
                .retain(|_, left| left.minute.saturating_add(60) > minute);
            if self.panes.len() >= MAX_PANES {
                return false;
            }
        }
        let left = self.panes.entry(pane).or_insert(Left {
            bytes: hour_bytes,
            minute,
        });
        if minute > left.minute {
            let back = (minute - left.minute).saturating_mul(hour_bytes / 60);
            left.bytes = left.bytes.saturating_add(back).min(hour_bytes);
            left.minute = minute;
        }
        if bytes > left.bytes {
            return false;
        }
        left.bytes -= bytes;
        true
    }
}

// What is pushed out has more than `(PANE_FILES - 2)` files written after
// it (see `to_drop`), which are `(PANE_FILES - 2) * HOUR_SHARE` budgets of
// an hour. More than N budgets need N + 1 hours of the clock, the first
// and the last of them begun N hours apart, and the entry that goes stood
// before the first of them was full: N - 1 hours at least. A day and one
// hour to spare.
const _: () = assert!((PANE_FILES - 2) * HOUR_SHARE >= 24 + 2);

/// The budget of an hour of a store whose files take `file_bytes`.
pub fn hour_bytes(file_bytes: u64) -> u64 {
    file_bytes / HOUR_SHARE
}

/// What such a store keeps of one pane.
pub fn pane_bytes(file_bytes: u64) -> u64 {
    file_bytes.saturating_mul(PANE_FILES)
}

/// What the older files of a pane may hold when a new file is begun: one
/// file less than the pane keeps, so that the new one has its room.
pub fn kept_at_rotation(file_bytes: u64) -> u64 {
    pane_bytes(file_bytes).saturating_sub(file_bytes)
}

/// How many of the oldest files of a pane go when a new one is begun, so
/// that the others hold at most `keep` bytes. `sizes` are the files that
/// are there, the oldest first. Never more than needed: what stays holds
/// more than `keep` less the last file that went.
pub fn to_drop(sizes: &[u64], keep: u64) -> usize {
    // Summed wider than a size, so that no sum is cut short.
    let mut total: u128 = sizes.iter().map(|size| u128::from(*size)).sum();
    let mut go = 0;
    while total > u128::from(keep) && go < sizes.len() {
        total -= u128::from(sizes[go]);
        go += 1;
    }
    go
}

/// What a pane spent of an hour.
#[derive(Debug, Clone, Copy)]
struct Spent {
    /// The hour, counted from the epoch.
    hour: u64,
    bytes: u64,
}

/// The bytes each pane added in its current hour of the clock. In memory,
/// for one run.
#[derive(Debug, Default)]
pub struct Budget {
    panes: HashMap<u64, Spent>,
}

impl Budget {
    /// Whether `bytes` more of this pane fit into the hour of `now_ms`
    /// with a budget of `hour_bytes`, and takes them if so. A line that
    /// does not fit takes nothing. A clock that was set back opens no new
    /// hour: the pane stays in the latest hour it wrote in.
    pub fn take(&mut self, pane: u64, bytes: u64, now_ms: u64, hour_bytes: u64) -> bool {
        let hour = now_ms / HOUR_MS;
        if !self.panes.contains_key(&pane) && self.panes.len() >= MAX_PANES {
            // Hours long past say nothing any more.
            self.panes.retain(|_, spent| spent.hour >= hour);
            if self.panes.len() >= MAX_PANES {
                // No room to count this pane: then nothing of it is taken.
                return false;
            }
        }
        let spent = self.panes.entry(pane).or_insert(Spent { hour, bytes: 0 });
        if spent.hour < hour {
            *spent = Spent { hour, bytes: 0 };
        }
        if bytes > hour_bytes.saturating_sub(spent.bytes) {
            return false;
        }
        spent.bytes += bytes;
        true
    }
}

/// What the limits did to the record of one pane since the start of the
/// run. Times are milliseconds since the Unix epoch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PaneNote {
    /// Lines that were counted and not stored: beyond the budget of their
    /// hour, or because room for them could not be made.
    pub over_budget: u64,
    /// When the last of them came.
    pub over_budget_at: Option<u64>,
    /// Entries that were pushed out by a size (of the pane, or of the
    /// whole record), not by their age.
    pub pushed_out: u64,
    /// When the last of them went.
    pub pushed_out_at: Option<u64>,
    /// Entries that could not be written: the disk was full, another program
    /// held the record, or something else failed.
    pub unwritten: u64,
    /// When the last of them came.
    pub unwritten_at: Option<u64>,
}

impl PaneNote {
    /// What this counts beyond an earlier state of the same note.
    pub(super) fn beyond(&self, before: &PaneNote) -> PaneNote {
        PaneNote {
            over_budget: self.over_budget.saturating_sub(before.over_budget),
            pushed_out: self.pushed_out.saturating_sub(before.pushed_out),
            unwritten: self.unwritten.saturating_sub(before.unwritten),
            ..*self
        }
    }
}

/// Several notes as one: the counts added, the times the latest.
pub fn sum_of(notes: impl IntoIterator<Item = PaneNote>) -> PaneNote {
    let mut all = PaneNote::default();
    for note in notes {
        all.over_budget = all.over_budget.saturating_add(note.over_budget);
        all.over_budget_at = all.over_budget_at.max(note.over_budget_at);
        all.pushed_out = all.pushed_out.saturating_add(note.pushed_out);
        all.pushed_out_at = all.pushed_out_at.max(note.pushed_out_at);
        all.unwritten = all.unwritten.saturating_add(note.unwritten);
        all.unwritten_at = all.unwritten_at.max(note.unwritten_at);
    }
    all
}

/// The note of one pane, as [`Notes::list`] gives it. `pane` is `None` for
/// what cannot be told of a pane: a sealed file of an earlier run goes
/// without its key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limited {
    pub pane: Option<u64>,
    pub note: PaneNote,
}

/// The notes of every pane, in memory, for one run. The log of hooks holds
/// what was pushed out for good.
#[derive(Debug, Default)]
pub struct Notes {
    panes: BTreeMap<Option<u64>, PaneNote>,
}

impl Notes {
    /// The note of a pane; beyond [`MAX_PANES`] the one of no pane, so
    /// that nothing is counted nowhere.
    fn of(&mut self, pane: Option<u64>) -> &mut PaneNote {
        let known = self.panes.contains_key(&pane) || self.panes.len() < MAX_PANES;
        self.panes.entry(pane.filter(|_| known)).or_default()
    }

    /// A line of this pane was counted and not stored. True if it is the
    /// first of this pane in this hour of the clock: then the notes are
    /// written beside the record ([`super::kept_notes`]), once an hour per
    /// pane and not once a line.
    pub fn counted(&mut self, pane: u64, now_ms: u64) -> bool {
        self.counted_more(pane, 1, now_ms)
    }

    /// The same for several lines at once.
    pub fn counted_more(&mut self, pane: u64, lines: u64, now_ms: u64) -> bool {
        let note = self.of(Some(pane));
        let first = note
            .over_budget_at
            .is_none_or(|last| last / HOUR_MS != now_ms / HOUR_MS);
        note.over_budget = note.over_budget.saturating_add(lines);
        note.over_budget_at = Some(now_ms);
        first
    }

    /// An entry of this pane could not be written. True as for
    /// [`Notes::counted`].
    pub fn unwritten(&mut self, pane: u64, now_ms: u64) -> bool {
        let note = self.of(Some(pane));
        let first = note
            .unwritten_at
            .is_none_or(|last| last / HOUR_MS != now_ms / HOUR_MS);
        note.unwritten = note.unwritten.saturating_add(1);
        note.unwritten_at = Some(now_ms);
        first
    }

    /// `lines` lines of panes nobody can tell any more were not stored.
    pub fn lost(&mut self, lines: u64, now_ms: u64) {
        if lines > 0 {
            let note = self.of(None);
            note.over_budget = note.over_budget.saturating_add(lines);
            note.over_budget_at = Some(now_ms);
        }
    }

    /// Everything these notes hold as one: what the limits did to all
    /// panes together.
    pub fn sum(&self) -> PaneNote {
        sum_of(self.panes.values().copied())
    }

    /// `entries` entries of this pane were pushed out by a size.
    pub fn pushed_out(&mut self, pane: Option<u64>, entries: u64, now_ms: u64) {
        let note = self.of(pane);
        note.pushed_out = note.pushed_out.saturating_add(entries);
        note.pushed_out_at = Some(now_ms);
    }

    /// Every note there is, the one of no pane first, then by pane.
    pub fn list(&self) -> Vec<Limited> {
        self.panes
            .iter()
            .map(|(pane, note)| Limited {
                pane: *pane,
                note: *note,
            })
            .collect()
    }
}

/// Where the store says that entries are about to be pushed out by a size,
/// before they go. The one of a run writes [`DROPPED_WORD`] into the log of
/// hooks ([`super::AuditDrops`]).
pub trait DropLog: Send + Sync {
    /// Writes down that `entries` entries of `pane` go now. `false` if it
    /// could not be written: then they stay.
    fn dropped(&self, pane: Option<u64>, entries: u64, now_ms: u64) -> bool;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The start of an hour of the clock.
    const NOON: u64 = 500_000 * HOUR_MS;
    const BUDGET: u64 = 1000;

    // Fails without the line `if bytes > hour_bytes.saturating_sub(spent.bytes)`
    // (and its `return false`) in `Budget::take`.
    #[test]
    fn a_flood_within_an_hour_takes_the_budget_and_not_a_byte_more() {
        let mut budget = Budget::default();
        let mut taken = 0;
        let mut refused = 0;
        for at in 0..500 {
            if budget.take(7, 64, NOON + at, BUDGET) {
                taken += 64;
            } else {
                refused += 1;
            }
        }
        assert_eq!(taken, 960);
        assert_eq!(refused, 500 - 15);
        // The last moment of the hour is the same hour.
        assert!(!budget.take(7, 64, NOON + HOUR_MS - 1, BUDGET));
        // A line that still fits is taken after one that did not.
        assert!(budget.take(7, 40, NOON + 600, BUDGET));
        assert!(!budget.take(7, 1, NOON + 601, BUDGET));
    }

    // Review finding AS2-5. Fails if Mimir's own entries had a window per
    // hour again (`Budget` in the place of `Refilling` for
    // `Turn::own_budget`): spent at the start of the hour, nothing of the
    // rest of that hour was stored.
    #[test]
    fn the_budget_of_mimirs_own_entries_fills_again_by_the_minute() {
        let mut own = Refilling::default();
        // 600 an hour: ten come back each minute.
        assert!(own.take(7, 600, NOON, 600));
        assert!(!own.take(7, 1, NOON + 1, 600));
        // A minute later there is room for ten bytes, not for eleven.
        assert!(!own.take(7, 11, NOON + MINUTE_MS, 600));
        assert!(own.take(7, 10, NOON + MINUTE_MS, 600));
        // Never more than the hour's bytes, however long nothing came.
        assert!(!own.take(7, 601, NOON + 10 * HOUR_MS, 600));
        assert!(own.take(7, 600, NOON + 10 * HOUR_MS, 600));
        // A clock set back fills nothing, and another pane has its own.
        assert!(!own.take(7, 1, NOON, 600));
        assert!(own.take(8, 600, NOON, 600));
    }

    // Fails if `Budget` kept one sum for all panes (the key `pane` of
    // `self.panes.entry(pane)` in `Budget::take`).
    #[test]
    fn the_budget_of_one_pane_does_not_touch_another() {
        let mut budget = Budget::default();
        assert!(budget.take(1, BUDGET, NOON, BUDGET));
        assert!(!budget.take(1, 1, NOON + 1, BUDGET));
        assert!(budget.take(2, BUDGET, NOON + 2, BUDGET));
        assert!(!budget.take(2, 1, NOON + 3, BUDGET));
    }

    // Fails without `if spent.hour < hour { *spent = ... }` (no new hour),
    // and with `!=` in the place of `<` there (a clock set back would open
    // one).
    #[test]
    fn a_new_hour_has_a_new_budget_and_a_clock_set_back_has_none() {
        let mut budget = Budget::default();
        assert!(budget.take(1, BUDGET, NOON, BUDGET));
        assert!(!budget.take(1, 1, NOON + HOUR_MS - 1, BUDGET));
        assert!(budget.take(1, BUDGET, NOON + HOUR_MS, BUDGET));
        // Back by a day: still the hour that was written in last.
        assert!(!budget.take(1, 1, NOON - DAY_MS, BUDGET));
        // And a line larger than a whole budget is never taken.
        assert!(!budget.take(3, BUDGET + 1, NOON, BUDGET));
    }

    // Fails without the `return false` for a pane there is no room to
    // count in `Budget::take`.
    #[test]
    fn a_pane_that_cannot_be_counted_is_not_taken() {
        let mut budget = Budget::default();
        for pane in 0..MAX_PANES as u64 {
            assert!(budget.take(pane, 1, NOON, BUDGET));
        }
        assert!(!budget.take(u64::MAX, 1, NOON, BUDGET));
        // An hour later the old hours make room.
        assert!(budget.take(u64::MAX, 1, NOON + HOUR_MS, BUDGET));
    }

    // Fails with `>=` in the place of `>` in `to_drop` (more goes than is
    // needed), and without the loop (nothing goes).
    #[test]
    fn room_is_made_from_the_oldest_and_never_more_than_needed() {
        assert_eq!(to_drop(&[], 0), 0);
        assert_eq!(to_drop(&[10, 10, 10], 30), 0);
        assert_eq!(to_drop(&[10, 10, 10], 29), 1);
        assert_eq!(to_drop(&[10, 10, 10], 10), 2);
        assert_eq!(to_drop(&[10, 10, 10], 0), 3);
        // Many small files of quiet days are kept: bytes count, not files.
        assert_eq!(to_drop(&[1; 40], 40), 0);
        assert_eq!(to_drop(&[u64::MAX, u64::MAX, 5], 5), 2);
    }

    // Fails if `PANE_FILES` or `HOUR_SHARE` are changed so that a flood at
    // the full budget pushes out an entry of the last day: the numbers of
    // the default store, written out.
    #[test]
    fn what_is_pushed_out_of_a_pane_is_older_than_a_day() {
        let file = crate::record::MAX_FILE_BYTES;
        assert_eq!(PANE_HOUR_BYTES, 512 * 1024);
        assert_eq!(PANE_BYTES, 20 << 20);
        assert_eq!(hour_bytes(file), PANE_HOUR_BYTES);
        assert_eq!(pane_bytes(file), PANE_BYTES);
        // After the oldest file went, more than this is left behind it.
        let left = kept_at_rotation(file) - file;
        // At the full budget of every hour that takes this many hours.
        let hours = left / hour_bytes(file);
        assert!(hours > 24, "{hours}");
        // And the same for any size of a file.
        for file in [1024, 4096, 1 << 20, 1 << 30] {
            let left = kept_at_rotation(file) - file;
            assert!(left / hour_bytes(file) > 24, "{file}");
        }
    }

    // Fails without `note.pushed_out_at = Some(now_ms)` or the sums in
    // `Notes`, and if a pane beyond the bound were dropped instead of
    // counted under no pane (`pane.filter(|_| known)` in `Notes::of`).
    #[test]
    fn the_notes_say_how_many_and_when_and_lose_nothing() {
        let mut notes = Notes::default();
        notes.counted(4, NOON);
        notes.counted(4, NOON + 5);
        notes.pushed_out(Some(4), 30, NOON + 9);
        notes.pushed_out(None, 2, NOON + 10);
        notes.pushed_out(Some(4), 12, NOON + 11);
        let list = notes.list();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].pane, None);
        assert_eq!(list[0].note.pushed_out, 2);
        assert_eq!(
            list[1],
            Limited {
                pane: Some(4),
                note: PaneNote {
                    over_budget: 2,
                    over_budget_at: Some(NOON + 5),
                    pushed_out: 42,
                    pushed_out_at: Some(NOON + 11),
                    ..PaneNote::default()
                },
            }
        );

        let mut full = Notes::default();
        for pane in 0..MAX_PANES as u64 {
            full.counted(pane, NOON);
        }
        full.counted(u64::MAX, NOON + 1);
        full.pushed_out(Some(u64::MAX - 1), 3, NOON + 2);
        let list = full.list();
        // What came after the bound was reached stands under no pane.
        assert_eq!(list.len(), MAX_PANES + 1);
        assert_eq!(
            list[0],
            Limited {
                pane: None,
                note: PaneNote {
                    over_budget: 1,
                    over_budget_at: Some(NOON + 1),
                    pushed_out: 3,
                    pushed_out_at: Some(NOON + 2),
                    ..PaneNote::default()
                },
            }
        );
        assert!(list
            .iter()
            .all(|limited| limited.pane < Some(MAX_PANES as u64)));
    }
}
