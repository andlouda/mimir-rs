//! The clock of the record of the agents and of its marks: it never goes
//! back (`docs/SPEC.md`, "Isolation: was über ein Terminal hinaus gilt",
//! finding I3 of the audit of the isolation).
//!
//! What a client may read of the record of a pane is decided by comparing
//! the time of an entry with the time its isolation was lifted
//! (`crate::record::RecordStore::read_for_client`). With the wall clock
//! alone a clock that is set back between the two (a correction by hand, a
//! bad step of NTP) puts the mark before the entries of the isolated time,
//! and a client reads them. So every time that goes into the record or
//! into a mark passes through here: the later of the wall clock and the
//! latest time given so far. While the wall clock is behind, the times
//! stand still, and an entry is then never later than a mark written after
//! it: it stays closed.
//!
//! The clock is the process's. Across runs the mark itself is held up to
//! the newest entry of its pane (`RecordStore::seal_plainly`).

use std::sync::atomic::{AtomicU64, Ordering};

/// The latest time given so far, in milliseconds since the Unix epoch.
static LATEST: AtomicU64 = AtomicU64::new(0);

/// `time_ms`, or the latest time given so far if that is later.
pub(crate) fn not_before(time_ms: u64) -> u64 {
    step(&LATEST, time_ms)
}

/// The time of now for an entry or a mark.
pub(crate) fn now_ms() -> u64 {
    not_before(crate::hook_server::now_ms())
}

fn step(latest: &AtomicU64, time_ms: u64) -> u64 {
    latest.fetch_max(time_ms, Ordering::SeqCst).max(time_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fails if `step` hands the wall clock on as it is (`time_ms` instead
    /// of the larger of the two).
    #[test]
    fn the_clock_stands_still_while_the_wall_clock_is_behind() {
        let latest = AtomicU64::new(0);
        assert_eq!(step(&latest, 1_000), 1_000);
        // Set back by an hour: the times stand still.
        assert_eq!(step(&latest, 400), 1_000);
        assert_eq!(step(&latest, 999), 1_000);
        // And go on once the wall clock has caught up.
        assert_eq!(step(&latest, 1_001), 1_001);
    }
}
