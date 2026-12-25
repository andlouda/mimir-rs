//! What is told of the panes that ran isolated: the one read side of the
//! entries (`docs/SPEC.md`, "Isolation: was über ein Terminal hinaus
//! gilt", "Was davon gelesen wird"; decisions (a) to (c) after the third
//! review).
//!
//! One function, [`entries_of`], on the handle the core holds
//! (`super::IsolatedPanes`). There is **no request of this branch** for
//! it: the request the window asks is `Request::IsolatedPaneRecords` of
//! the earlier sessions (branch `w-resume-5`), whose seam
//! `isolation_read::IsolationRecords` this function feeds. Who connects
//! the two finds the lines for it in the notes of the patch.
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
//!   entries that had ended at or before that time were let go. A session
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
    /// Entries went, and nothing says up to when: the note of an entry
    /// that was removed is there, and the entry that says since when the
    /// entries are whole is not.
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
    /// Entries that had ended at or before this time were let go; `None`
    /// where none ever was.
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
///
/// Nothing on this branch calls it outside its tests: its caller is the
/// seam of the earlier sessions, which is connected when both branches
/// are in (the notes of the patch say how).
#[allow(dead_code)]
pub(crate) fn entries_of(panes: &IsolatedPanes) -> Result<Records, Unknown> {
    panes.records()
}

#[cfg(test)]
#[path = "read_side_tests.rs"]
mod tests;
