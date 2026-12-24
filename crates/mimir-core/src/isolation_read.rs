//! What the earlier sessions need to know of the panes that ran isolated,
//! read through one seam (`docs/SPEC.md`, "Isolierte Panes: was
//! festgehalten wird").
//!
//! **This module writes nothing and defines no kind of entry.** The record
//! that a pane runs or ran isolated is kept by the branch
//! `w-isolation-keep` (its `isolated_panes::pane_records`), which lands
//! before this one. Until both are in, the two functions here are stubs
//! that answer [`Unknown`]: every session then resumes isolated, and the
//! page of sessions says that the records cannot be read.
//!
//! # The one place to connect
//!
//! [`isolation_intervals`] and [`entries`], and nothing else: their bodies
//! are to call the read functions of `w-isolation-keep`'s
//! `isolated_panes::pane_records` (it offers: all entries; "ran isolated"
//! for a profile and a held session; the intervals of a machine). Its
//! entry has the fields `pane`, `held_in`, `profile`, `since_ms`,
//! `until_ms`, `ended` (`"lifted"` or `"gone"`), `lifted_ms`, `how`. For
//! [`entries`] they fill `mimir_proto::IsolatedPaneRecord` like this:
//!
//! | here | from there |
//! | --- | --- |
//! | `id` | the id of the entry in the store |
//! | `pane`, `held_in`, `profile`, `since_ms`, `until_ms` | the same |
//! | `by` | `how`: isolated by the user -> `IsolatedBy::User`, began isolated -> `IsolatedBy::Began` |
//! | `ended` | `"lifted"` -> `IsolationEnd::Lifted`, `"gone"` -> `IsolationEnd::PaneGone`, none -> `None` |
//!
//! `lifted_ms` has no field of its own here: where `ended` is `lifted` it
//! is `until_ms`. If the two can differ there, the protocol type needs a
//! field `lifted_ms: Option<u64>`.
//!
//! What the read has to keep to, because [`resume_isolated`] rests on it:
//!
//! - **A failure closes.** No data directory, a store that does not open,
//!   a kind that cannot be listed, one file of the kind that is no entry:
//!   [`Unknown`], never an empty list.
//! - **The intervals of a machine are all of them**, the ones of panes of
//!   this run included (also where the disk did not take the entry), and
//!   one whose end nobody knows has no `until_ms`.
//! - **If entries are ever taken out** (a bound, a deletion mark), what
//!   lay before the oldest one left is not known any more: the read then
//!   has to answer [`Unknown`], or step 4 of the rule has to go.

use std::path::Path;

use mimir_proto::IsolatedPaneRecord;

/// How far apart two times have to be to count as one after the other:
/// file times are coarse on some file systems.
pub const MARGIN_MS: u64 = 2_000;
/// The most entries one answer to the window shows.
pub const MAX_SHOWN: usize = 500;

/// The time an isolation of a pane ran, by the clock of this machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Interval {
    pub since_ms: u64,
    /// `None`: it runs, or nobody knows that it ended.
    pub until_ms: Option<u64>,
}

/// The records of the isolated panes cannot be read. Never a reason to
/// take a session for one that did not run isolated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unknown;

/// The intervals in which panes of one machine ran isolated. `machine` is
/// the id of the profile of the machine, `None` for this one; `data` is
/// the data directory of the run, where its store lies.
///
/// A stub until `w-isolation-keep` is in: see the top of this file. Reads
/// the disk once connected: not to be called on the runtime.
pub fn isolation_intervals(
    data: Option<&Path>,
    machine: Option<&str>,
) -> Result<Vec<Interval>, Unknown> {
    let _ = (data, machine);
    Err(Unknown)
}

/// The records as the user reads them on the page of sessions, the one
/// isolated last first. Whoever answers with them shows at most
/// [`MAX_SHOWN`] and says that there are more.
///
/// A stub until `w-isolation-keep` is in: see the top of this file. Reads
/// the disk once connected: not to be called on the runtime.
pub fn entries(data: Option<&Path>) -> Result<Vec<IsolatedPaneRecord>, Unknown> {
    let _ = data;
    Err(Unknown)
}

/// What Mimir knows of the times of a session file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileTimes {
    /// When the file was changed last, by the clock of its machine.
    pub modified_ms: u64,
    /// The earliest time a line of the file names, and only where the
    /// whole file was read: then the session did not begin before it.
    /// `None` where the start of the file was not read or no line names a
    /// time that reads.
    pub began_ms: Option<u64>,
}

/// Whether resuming a session opens its pane isolated (`docs/SPEC.md`,
/// "Fortsetzen, isoliert"): a recorded isolation of a pane on its machine
/// touches the lifetime of its file as far as Mimir can tell, or that
/// cannot be decided. `intervals` are those of the machine of the session
/// ([`isolation_intervals`]); `on_host` says that this machine is the host
/// of a profile.
///
/// It errs towards isolated; the user lifts the isolation of the new pane
/// with the ordinary confirmation. The steps are those of the
/// specification, in their order.
pub fn resume_isolated(
    intervals: &Result<Vec<Interval>, Unknown>,
    on_host: bool,
    file: FileTimes,
) -> bool {
    // 1. The records cannot be read: nothing is known.
    let Ok(intervals) = intervals else {
        return true;
    };
    // 2. No pane of that machine ever ran isolated.
    if intervals.is_empty() {
        return false;
    }
    // 3. A host's files carry the host's clock, the records this
    // machine's: no comparison holds.
    if on_host {
        return true;
    }
    let earliest_since = intervals.iter().map(|interval| interval.since_ms).min();
    // `None` as soon as one still runs, or its end is not known.
    let latest_until = intervals
        .iter()
        .try_fold(0, |latest: u64, interval| Some(latest.max(interval.until_ms?)));
    // 4. Last changed before the first isolation began.
    if earliest_since.is_some_and(|since| file.modified_ms.saturating_add(MARGIN_MS) < since) {
        return false;
    }
    // 5. Begun after the last isolation ended, where the whole file was
    // read and every isolation has an end.
    if let (Some(latest), Some(began)) = (latest_until, file.began_ms) {
        if began > latest.saturating_add(MARGIN_MS) {
            return false;
        }
    }
    // 6. It cannot be decided.
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 86_400_000;

    fn ran(since_ms: u64, until_ms: Option<u64>) -> Interval {
        Interval { since_ms, until_ms }
    }

    fn changed(modified_ms: u64) -> FileTimes {
        FileTimes {
            modified_ms,
            began_ms: None,
        }
    }

    fn whole(began_ms: u64, modified_ms: u64) -> FileTimes {
        FileTimes {
            modified_ms,
            began_ms: Some(began_ms),
        }
    }

    // Fails if `isolation_intervals` or `entries` answers anything but
    // `Unknown` while it is a stub (an empty list would say "no pane ever
    // ran isolated"), or if step 1 of `resume_isolated` reads `Unknown` as
    // "none".
    #[test]
    fn while_the_records_cannot_be_read_everything_resumes_isolated() {
        assert_eq!(isolation_intervals(None, None), Err(Unknown));
        assert_eq!(isolation_intervals(Some(Path::new("/nowhere")), Some("p")), Err(Unknown));
        assert_eq!(entries(None), Err(Unknown));
        assert_eq!(entries(Some(Path::new("/nowhere"))), Err(Unknown));

        for file in [changed(0), changed(u64::MAX), whole(5 * DAY, 6 * DAY)] {
            assert!(resume_isolated(&Err(Unknown), false, file), "{file:?}");
            assert!(resume_isolated(&Err(Unknown), true, file), "{file:?}");
        }
    }

    // Fails if step 2 of `resume_isolated` is dropped (a machine without
    // any record would resume everything isolated), or if step 3 is: a
    // host's file times would be compared with this machine's clock.
    #[test]
    fn no_record_resumes_plainly_and_a_host_with_one_resumes_everything_isolated() {
        let none = Ok(Vec::new());
        assert!(!resume_isolated(&none, false, changed(3 * DAY)));
        assert!(!resume_isolated(&none, true, changed(3 * DAY)));

        // Long over, and the file is from another year by its own clock:
        // on a host that says nothing.
        let over = Ok(vec![ran(10 * DAY, Some(11 * DAY))]);
        assert!(resume_isolated(&over, true, changed(DAY)));
        assert!(resume_isolated(&over, true, whole(500 * DAY, 501 * DAY)));
    }

    // Fails if step 4 compares with anything but the earliest beginning
    // (`.min()` replaced by `.max()`), or drops the margin.
    #[test]
    fn a_file_last_changed_before_the_first_isolation_began_resumes_plainly() {
        let two = Ok(vec![ran(20 * DAY, Some(21 * DAY)), ran(10 * DAY, None)]);
        assert!(!resume_isolated(&two, false, changed(9 * DAY)));
        // Between the two beginnings: the earlier isolation may have
        // touched it.
        assert!(resume_isolated(&two, false, changed(15 * DAY)));
        // Within the margin of the first beginning: not clearly before.
        assert!(resume_isolated(&two, false, changed(10 * DAY - MARGIN_MS)));
        assert!(!resume_isolated(&two, false, changed(10 * DAY - MARGIN_MS - 1)));
    }

    // Fails if step 5 takes a file whose start was not read (`began_ms`
    // ignored and `modified_ms` used), compares with anything but the
    // latest end, or counts an isolation without an end as over.
    #[test]
    fn a_file_begun_after_the_last_isolation_ended_resumes_plainly_if_all_of_it_was_read() {
        let over = Ok(vec![ran(10 * DAY, Some(11 * DAY)), ran(20 * DAY, Some(21 * DAY))]);
        assert!(!resume_isolated(&over, false, whole(22 * DAY, 23 * DAY)));
        // It began between the two, or inside the last one.
        assert!(resume_isolated(&over, false, whole(15 * DAY, 23 * DAY)));
        assert!(resume_isolated(&over, false, whole(21 * DAY, 23 * DAY)));
        assert!(resume_isolated(&over, false, whole(21 * DAY + MARGIN_MS, 23 * DAY)));
        assert!(!resume_isolated(&over, false, whole(21 * DAY + MARGIN_MS + 1, 23 * DAY)));
        // The same file, its start not read: a long session.
        assert!(resume_isolated(&over, false, changed(23 * DAY)));

        // One isolation still runs, or its end is not known: nothing
        // begins "after the last one".
        let runs = Ok(vec![ran(10 * DAY, Some(11 * DAY)), ran(20 * DAY, None)]);
        assert!(resume_isolated(&runs, false, whole(22 * DAY, 23 * DAY)));
        assert!(resume_isolated(&runs, false, whole(500 * DAY, 501 * DAY)));
        // What was last changed before any of them is still plainly so.
        assert!(!resume_isolated(&runs, false, whole(DAY, 2 * DAY)));
    }

    // Fails if the rule ever answers "plainly" for times at the edges of
    // what a number holds.
    #[test]
    fn times_at_the_edges_do_not_overflow_into_plainly() {
        let late = Ok(vec![ran(u64::MAX - 1, Some(u64::MAX))]);
        assert!(resume_isolated(&late, false, changed(u64::MAX)));
        assert!(resume_isolated(&late, false, whole(u64::MAX, u64::MAX)));
    }
}
