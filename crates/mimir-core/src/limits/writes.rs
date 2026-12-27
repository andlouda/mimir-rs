//! The numbers of the writes of a register, and how far one that was read is
//! believed.
//!
//! Every number that is read is held against a bound before anything is added
//! to it: one more would be an overflow else, and the click that adds it would
//! break off before it is kept (finding M3 of the review of
//! `9ffe440b..b6881973`).

use std::time::{SystemTime, UNIX_EPOCH};

/// No count of writes gets here, so one above it is none Mimir wrote.
pub(super) const MOST_WRITES: u64 = 1 << 62;
/// Up to here a number nothing vouches for decides where a new register
/// begins to count, and one beside the vault goes on. Far above every time in
/// milliseconds, and far enough below [`MOST_WRITES`] that whoever forges it
/// uses nothing up.
pub(crate) const MOST_BELIEVED: u64 = 1 << 52;

/// A number of a write as a note gives it.
pub(crate) fn write_read(text: &str) -> Option<u64> {
    text.parse().ok().filter(|write| *write <= MOST_WRITES)
}

/// The number of the write after this one; `None` if there is none left.
pub(crate) fn write_after(write: u64) -> Option<u64> {
    write.checked_add(1).filter(|next| *next <= MOST_WRITES)
}

/// Where a count begins that nobody can say the last number of: the time in
/// milliseconds, which is above every count that began before, unless the clock
/// was put back. 0 where it says nothing that can be believed.
pub(crate) fn count_begins() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|since| u64::try_from(since.as_millis()).ok())
        .filter(|now| *now <= MOST_BELIEVED)
        .unwrap_or(0)
}
