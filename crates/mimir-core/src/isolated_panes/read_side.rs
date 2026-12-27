//! What is told of the panes that ran isolated: the one read side of the
//! entries (`docs/SPEC.md`, "Isolation: was über ein Terminal hinaus
//! gilt", "Was davon gelesen wird"; decisions (a) to (c) after the third
//! review).
//!
//! One function, [`entries_of`], on the handle the core holds
//! (`super::IsolatedPanes`). It feeds `crate::isolation_read`, which the
//! page of the sessions (`Request::IsolatedPaneRecords`) and the rule for
//! "resumes isolated" read.
//!
//! What it gives, and what the request has to carry on:
//!
//! - **All entries or none**, with the reason where it is none
//!   ([`Unknown`], four reasons): never the part that read.
//! - For each entry **until when its isolation counts**
//!   ([`Record::counts_until_ms`]): the one rule of when an isolation has
//!   an end, `pane_records::counted_ends`. Nobody works that out a second
//!   time from `until_ms` and `ended`.
//! - **Since when the entries are whole** ([`Records::known_since_ms`]):
//!   the record began then, or entries that had ended by then were let go.
//!   A session
//!   whose time reaches back to it or before is not known, and is to be
//!   resumed isolated; a later one is judged by the entries.
//! - What the entry says beside that: when Mimir learned that the session
//!   is over (`session_over_ms`), and how the isolation came (`how`, with
//!   `place_unusable`).
//!
//! Nothing of this is for a client of the control interface: the request
//! that carries it is the window's alone, and nothing out of a pane is in
//! it.

use super::pane_records::{counted_ends, Entries, Kept};
use super::IsolatedPanes;

/// The entries of the panes that ran isolated are not known as a whole,
/// and why: never a reason to take a pane for one that did not run
/// isolated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unknown {
    /// The core has no place for data in this run.
    NoPlace,
    /// It has one, and it cannot be used.
    PlaceUnusable,
    /// Entries do not read, or cannot be listed.
    Unread,
    /// Nothing says since when the entries are whole, or an entry was
    /// removed that Mimir did not let go itself. The next start begins the
    /// record anew.
    LetGo,
}

/// One entry as it is told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    /// The entry with its id in the store.
    pub kept: Kept,
    /// Until when its isolation counts for "a pane was isolated then";
    /// `None` while it does. Not always the entry's own `until_ms`: see
    /// `pane_records::counted_ends`.
    pub counts_until_ms: Option<u64>,
}

/// Every entry, as it is told.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Records {
    /// The newest first.
    pub records: Vec<Record>,
    /// Of the time up to this one the entries are not all that was
    /// (`pane_records::Horizon`). Always there where [`entries_of`] answers.
    pub known_since_ms: Option<u64>,
}

impl Records {
    /// The entries as they are told, each with the end that counts.
    pub(super) fn of(entries: Entries) -> Self {
        let ends = counted_ends(&entries.kept);
        let mut records: Vec<Record> = entries
            .kept
            .into_iter()
            .zip(ends)
            .map(|(kept, counts_until_ms)| Record {
                kept,
                counts_until_ms,
            })
            .collect();
        records.sort_by(|one, other| {
            let key = |record: &Record| (record.kept.entry.since_ms, record.kept.entry.pane);
            key(other).cmp(&key(one))
        });
        Self {
            records,
            known_since_ms: entries.known_since_ms,
        }
    }
}

/// Every entry of the panes that ran isolated, or that they are not known
/// as a whole. The one function a reader needs; see the top of this file.
/// Reads the disk: not to be called on the runtime.
pub(crate) fn entries_of(panes: &IsolatedPanes) -> Result<Records, Unknown> {
    panes.records()
}

#[cfg(test)]
#[path = "read_side_tests.rs"]
mod tests;
