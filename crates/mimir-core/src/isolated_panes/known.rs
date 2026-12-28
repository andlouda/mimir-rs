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
//!
//! # Whether the isolation of a session stood (finding IK3-2)
//!
//! It used to be said by the entry with the newest `since_ms`. Two things
//! broke that. A clock set back between two runs (this machine has no
//! battery for its clock) put a new entry before an old one, and a session
//! left isolated came back open because an older lifting was "the newest".
//! And an entry put on the disk with a later time and the end "lifted"
//! switched the carry-over off, also against what the run itself had
//! noted. Now ([`Known::stood`]):
//!
//! - **What this run noted last of the session decides**, by the order in
//!   which it noted, not by any clock, and whatever the disk says.
//! - Where this run noted nothing, an entry from the disk that stood is
//!   overruled only by one that was lifted and **began after it had
//!   ended**.
//! - So that "after" holds across runs, **no time of an entry is ever
//!   given twice or earlier than a time already in an entry**
//!   ([`Known::tick`]): the times of this kind of entry are the wall clock
//!   or, while that is behind, one millisecond after the last one.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::by_made::ByMade;
use super::pane_records::{Entries, Horizon, Made, PaneEntry, SessionKey};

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
    /// In which turn this run wrote each of its entries last.
    written: BTreeMap<String, u64>,
    /// How many times this run wrote an entry.
    turns: u64,
    /// The latest time in any entry this run has read or written.
    latest_ms: u64,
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
    /// The ids of the entries that are in the count of [`Known::horizon`],
    /// whether or not they are on the disk yet (`super::writing`).
    pub(super) counted: BTreeSet<String>,
    /// The ids of the entries whose last write failed: what the disk says
    /// of them is missing or old.
    pub(super) owed: BTreeSet<String>,
    /// The entry that says since when the record is whole, as it is to
    /// stand once every entry is written; `None` where the record was not
    /// whole when this run had begun.
    pub(super) horizon: Option<Horizon>,
    /// That entry was taken off the disk, because something is owed.
    pub(super) withdrawn: bool,
    /// Since when the record was whole as this run found it at its start;
    /// `None` where it was not. Nothing on the disk changes it later.
    pub(super) speaks_since: Option<u64>,
    /// This start began the record anew, and the window was not told yet.
    pub(super) begun_anew: bool,
}

impl Known {
    pub(super) fn new() -> Self {
        Self {
            disk: None,
            here: BTreeMap::new(),
            marks: BTreeMap::new(),
            half: BTreeSet::new(),
            written: BTreeMap::new(),
            turns: 0,
            latest_ms: 0,
            now: HashMap::new(),
            said_unread: None,
            carried: HashSet::new(),
            entered: HashSet::new(),
            counted: BTreeSet::new(),
            owed: BTreeSet::new(),
            horizon: None,
            withdrawn: false,
            speaks_since: None,
            begun_anew: false,
        }
    }

    /// Takes over how the record stood when this run had read it first.
    pub(super) fn whole_at_the_start(&mut self) {
        let Some(disk) = &self.disk else {
            return;
        };
        self.counted = disk.kept.iter().map(|kept| kept.id.clone()).collect();
        // A count that does not fit is never carried on: a later entry could
        // make it fit by chance.
        self.horizon = disk.horizon().filter(|_| disk.is_whole());
        let reads = disk.unjudged == 0 && disk.half_read.is_empty();
        self.speaks_since = disk.known_since_ms.filter(|_| reads && disk.is_whole());
    }

    /// A time for an entry: the wall clock as the caller read it, or, if
    /// that is not later than every time this run has read in an entry or
    /// given, one millisecond after the latest of those. Never the same
    /// twice, never back.
    pub(super) fn tick(&mut self, now_ms: u64) -> u64 {
        let time = now_ms.max(self.latest_ms.saturating_add(1));
        self.latest_ms = time;
        time
    }

    /// Holds the clock of the entries up to the times these entries name.
    pub(super) fn heed(&mut self, entries: &Entries) {
        for kept in &entries.kept {
            let entry = &kept.entry;
            let times = [
                Some(entry.since_ms),
                entry.until_ms,
                entry.lifted_ms,
                entry.session_over_ms,
            ];
            for time in times.into_iter().flatten() {
                self.latest_ms = self.latest_ms.max(time);
            }
        }
    }

    /// Takes a reading of the disk: it adds to the marks and never takes
    /// from them.
    pub(super) fn read(&mut self, disk: Option<Entries>) {
        if let Some(entries) = &disk {
            self.heed(entries);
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
        self.turns += 1;
        self.written.insert(period.id.clone(), self.turns);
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

    /// What a reading of the disk is told with ([`Entries::with`]): what
    /// marked a session when this run first read it, in the place of what
    /// the disk says of it now, and what this run wrote over both. A copy, so
    /// that nobody waits for the lock while the entries are put together
    /// (finding N10 of the review of 27 December 2026).
    pub(super) fn over_the_disk(&self) -> BTreeMap<String, PaneEntry> {
        let mut over = self.marks.clone();
        over.extend(self.here.iter().map(|(id, one)| (id.clone(), one.clone())));
        over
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
            .contains(&(profile.map(str::to_owned), held_in.to_owned()))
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

    /// What this run noted last of a session, if it noted anything.
    fn noted_here(&self, profile: Option<&str>, held_in: &str) -> Option<&PaneEntry> {
        self.of(profile, held_in)
            .into_iter()
            .filter_map(|(id, entry)| Some((*self.written.get(id)?, entry)))
            .max_by_key(|(turn, _)| *turn)
            .map(|(_, entry)| entry)
    }

    /// Whether a pane that enters this session begins isolated: its
    /// isolation stood ([`Known::stood`]), or entries that do not read
    /// could say so and this run noted nothing of the session itself.
    pub(super) fn left_isolated(&self, profile: Option<&str>, held_in: &str) -> bool {
        self.stood(profile, held_in)
            || (self.could_concern_any() && self.noted_here(profile, held_in).is_none())
    }

    /// Whether the isolation of this session stood when a pane showed it
    /// last, as far as the entries that read say it. See the top of this
    /// file for the rule.
    pub(super) fn stood(&self, profile: Option<&str>, held_in: &str) -> bool {
        let mut word = Word::default();
        for (id, entry) in self.of(profile, held_in) {
            word.take(self.written.get(id).copied(), entry);
        }
        self.half_reads(profile, held_in) || word.stands()
    }

    /// The entries that mark a session of this profile, each with whether
    /// the isolation of its session stands: of its name ([`Known::stood`]), or
    /// of the session itself, by the entries that could be of it. A name can
    /// be another session's by now: one that was left isolated and renamed
    /// must not count as lifted because the user lifted the isolation of a
    /// new session under its old name (finding N5 of the review of 27
    /// December 2026).
    ///
    /// The task of the core asks this, so each entry is looked at once for
    /// all of them and not once for each (finding N10).
    pub(super) fn standing(&self, profile: Option<&str>) -> Vec<(&PaneEntry, bool)> {
        let of_it = move || {
            self.marks
                .iter()
                .filter(move |(_, entry)| entry.profile.as_deref() == profile)
                .filter_map(|(id, entry)| Some((id, entry.held_in.as_deref()?, entry)))
        };
        let mut words: BTreeMap<&str, ByMade<Word>> = BTreeMap::new();
        for (id, held_in, entry) in of_it() {
            let turn = self.written.get(id).copied();
            let its = words.entry(held_in).or_default();
            its.add(entry.made(), |word| word.take(turn, entry));
        }
        let half: BTreeSet<&str> = self
            .half
            .iter()
            .filter(|(of, _)| of.as_deref() == profile)
            .map(|(_, held_in)| held_in.as_str())
            .collect();
        let says = |held_in: &str, made: Option<Made>| {
            let mut word = Word::default();
            let its = words.get(held_in).into_iter();
            for part in its.flat_map(|its| its.could_be(made)) {
                word.join(part);
            }
            word.stands()
        };
        of_it()
            .map(|(_, held_in, entry)| {
                // Without a time: what every entry of the name says.
                let stood =
                    half.contains(held_in) || says(held_in, None) || says(held_in, entry.made());
                (entry, stood)
            })
            .collect()
    }
}

/// What entries, of one session, say of its isolation: what this run noted
/// last; or, from the disk alone, that one stood, unless a lifting began
/// after it had ended.
#[derive(Debug, Default)]
struct Word {
    /// The turn in which this run noted one of them last, and whether that
    /// one stood.
    noted: Option<(u64, bool)>,
    /// When the last lifted one began.
    lifted_since: Option<u64>,
    /// When the last one that stood ended; the end of time for one without
    /// an end, which has none to begin after.
    stood_until: Option<u64>,
}

impl Word {
    /// One more entry, and in which turn this run noted it, if it did.
    fn take(&mut self, turn: Option<u64>, entry: &PaneEntry) {
        let stood = entry.stood();
        let one = if stood {
            let until = entry.until_ms.unwrap_or(u64::MAX).max(entry.since_ms);
            Word {
                stood_until: Some(until),
                ..Word::default()
            }
        } else {
            Word {
                lifted_since: Some(entry.since_ms),
                ..Word::default()
            }
        };
        self.join(&Word {
            noted: turn.map(|turn| (turn, stood)),
            ..one
        });
    }

    /// What two sets of entries say together.
    fn join(&mut self, other: &Word) {
        self.noted = self.noted.max(other.noted);
        self.lifted_since = self.lifted_since.max(other.lifted_since);
        self.stood_until = self.stood_until.max(other.stood_until);
    }

    fn stands(&self) -> bool {
        match (self.noted, self.stood_until) {
            (Some((_, stood)), _) => stood,
            (None, Some(until)) => self.lifted_since.is_none_or(|since| since <= until),
            (None, None) => false,
        }
    }
}
