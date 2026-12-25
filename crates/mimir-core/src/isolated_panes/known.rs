//! What the running core knows of the sessions a pane ran isolated in
//! (`docs/SPEC.md`, "Isolation: was über ein Terminal hinaus gilt"; finding
//! IK3-4 of the third review).
//!
//! The marks used to be asked of the last reading of the disk, and every
//! reading replaced the one before: an entry of an earlier run that
//! somebody removed or rewrote while Mimir ran stopped marking its session
//! at the next reading, in the middle of the run, unnoticed. Now the
//! entries that mark a session are **kept in memory, and the disk can only
//! add to them**:
//!
//! - an entry that marks a session is taken in the first time a reading
//!   shows it, as it stood then;
//! - what this run writes replaces the entry of the same id;
//! - a later reading never changes and never removes one that is known;
//! - an entry leaves the marks in one way: this run retires it
//!   ([`Known::retired`]).
//!
//! The same for the sessions named by entries that do not read as a whole.
//! So what is on the disk can take a mark away only between two runs (the
//! stated limit of plain files), never from under a running one.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::pane_records::{Entries, PaneEntry, SessionKey};

/// An isolation that stands in this run.
#[derive(Debug, Clone)]
pub(super) struct Period {
    /// The id of its entry.
    pub(super) id: String,
    pub(super) entry: PaneEntry,
    /// Whether it is one to write down: not one that only stands until the
    /// window knows whose pane it is.
    pub(super) real: bool,
}

pub(super) struct Known {
    /// What the disk said when it was last read; `None` where the entries
    /// could not be listed. For what is told of the entries, never for
    /// what marks a session.
    pub(super) disk: Option<Entries>,
    /// The entries this run wrote or changed, by their ids.
    pub(super) here: BTreeMap<String, PaneEntry>,
    /// The entries that mark a session, by their ids. See the top of this
    /// file for how one gets in and out.
    marks: BTreeMap<String, PaneEntry>,
    /// The sessions named by entries that did not read as a whole, at any
    /// reading of this run.
    half: BTreeSet<SessionKey>,
    /// The panes that are isolated right now.
    pub(super) now: HashMap<u64, Period>,
    /// What the window was told last of entries that do not read.
    pub(super) said_unread: Option<u32>,
    /// The panes the core itself began isolated, because the isolation of
    /// their session stood: never "only until the pane is placed".
    pub(super) carried: HashSet<u64>,
    /// The panes that began closed: they entered a session of before this
    /// run, or one nobody can say that of.
    pub(super) entered: HashSet<u64>,
}

impl Known {
    pub(super) fn new() -> Self {
        Self {
            disk: None,
            here: BTreeMap::new(),
            marks: BTreeMap::new(),
            half: BTreeSet::new(),
            now: HashMap::new(),
            said_unread: None,
            carried: HashSet::new(),
            entered: HashSet::new(),
        }
    }

    /// Takes a reading of the disk: it adds to the marks and never takes
    /// from them.
    pub(super) fn read(&mut self, disk: Option<Entries>) {
        if let Some(entries) = &disk {
            for kept in &entries.kept {
                // What this run wrote, retired or knows already is not the
                // disk's to change.
                let known = self.here.contains_key(&kept.id) || self.marks.contains_key(&kept.id);
                if kept.entry.marks() && !known {
                    self.marks.insert(kept.id.clone(), kept.entry.clone());
                }
            }
            self.half.extend(entries.half_read.iter().cloned());
        }
        self.disk = disk;
    }

    /// Takes the entry of a period into what this run wrote, and names it
    /// for the disk.
    pub(super) fn keep(&mut self, period: Period) -> Vec<String> {
        if period.entry.marks() {
            self.marks.insert(period.id.clone(), period.entry.clone());
        } else {
            self.marks.remove(&period.id);
        }
        self.here.insert(period.id.clone(), period.entry);
        vec![period.id]
    }

    /// This run retires an entry: it marks nothing from now on, and stays
    /// as what was.
    pub(super) fn retired(&mut self, id: String, entry: PaneEntry) {
        self.marks.remove(&id);
        self.here.insert(id, entry);
    }

    /// The entries that mark a session, each with its id.
    pub(super) fn marking(&self) -> impl Iterator<Item = (&String, &PaneEntry)> {
        self.marks.iter()
    }

    /// The entries that mark this session, oldest first.
    pub(super) fn of(&self, profile: Option<&str>, held_in: &str) -> Vec<(&String, &PaneEntry)> {
        let mut found: Vec<(&String, &PaneEntry)> = self
            .marks
            .iter()
            .filter(|(_, entry)| entry.profile.as_deref() == profile)
            .filter(|(_, entry)| entry.held_in.as_deref() == Some(held_in))
            .collect();
        // On a tie the one that stood comes last: the reading that keeps
        // more back.
        found.sort_by_key(|(_, entry)| (entry.since_ms, entry.stood()));
        found
    }

    fn half_reads(&self, profile: Option<&str>, held_in: &str) -> bool {
        self.half
            .iter()
            .any(|(of, name)| of.as_deref() == profile && name == held_in)
    }

    /// Whether a pane ran isolated in this session, as far as this run
    /// ever knew.
    pub(super) fn ran_isolated(&self, profile: Option<&str>, held_in: &str) -> bool {
        !self.of(profile, held_in).is_empty() || self.half_reads(profile, held_in)
    }

    /// Whether entries are there that could concern any session: they
    /// cannot be listed, or one of them names no session Mimir can place.
    pub(super) fn could_concern_any(&self) -> bool {
        self.disk.as_ref().is_none_or(|disk| disk.unjudged > 0)
    }

    /// Whether the isolation of this session stood when a pane showed it
    /// last: a pane that enters it begins isolated.
    pub(super) fn stood(&self, profile: Option<&str>, held_in: &str) -> bool {
        self.half_reads(profile, held_in)
            || self
                .of(profile, held_in)
                .last()
                .is_some_and(|(_, entry)| entry.stood())
    }
}
