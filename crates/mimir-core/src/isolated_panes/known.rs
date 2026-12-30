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
//!   ended**, and that lay there when this run read the disk first
//!   ([`Known::may_loosen`]): one that appears during the run ends nothing.
//! - So that "after" holds across runs, **no time of an entry is ever
//!   given twice or earlier than a time already in an entry**
//!   ([`Known::tick`]): the times of this kind of entry are the wall clock
//!   or, while that is behind, one millisecond after the last one.
//! - **Beside a vault a lifting from the disk ends nothing**
//!   ([`Known::vouched`]): the entries carry no seal, and what carries none
//!   only makes things stricter (finding M1 of the review of 28 December
//!   2026).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use mimir_proto::{IsolatedHow, RecordIncomplete};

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
    /// The ids of the entries that marked a session at the first reading of
    /// this run; `None` before it. Only these and its own may loosen anything
    /// ([`Known::may_loosen`]).
    read_first: Option<BTreeSet<String>>,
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
    /// their session stood or because nothing proves that it did not, each
    /// with the word for that: never "only until the pane is placed".
    pub(super) carried: HashMap<u64, IsolatedHow>,
    /// The panes that began closed: they entered a session of before this
    /// run, or one nobody can say that of.
    pub(super) entered: HashSet<u64>,
    /// The sessions this run made on hosts, by their names.
    pub(super) made_on_hosts: HashSet<String>,
    /// Whether the entries may say that something did not run isolated
    /// (`super::vouched`), as it was when somebody looked last: the task of
    /// the core asks, and that look can read the disk.
    pub(super) vouched: bool,
    /// The ids of the entries that have a file, as far as this run knows.
    there: BTreeSet<String>,
    /// The ids of the entries that are in the count the disk has
    /// ([`Horizon::entries`]), whoever put them into it and whether or not
    /// they have a file yet (`super::writing`).
    counted: BTreeSet<String>,
    /// Which beginning of the record that count is of.
    count_of: Option<u64>,
    /// The ids of the entries that changed since they were written last.
    pub(super) unwritten: BTreeSet<String>,
    /// The ids of the entries whose last write failed: what the disk says
    /// of them is missing or old.
    pub(super) owed: BTreeSet<String>,
    /// The entry that says since when the record is whole, as this run took
    /// it off the disk, because something is owed.
    pub(super) withdrawn: Option<Horizon>,
    /// This run could not look at what the runs before it left, so nothing
    /// says that the record is whole.
    pub(super) unsure: bool,
    /// This start or an earlier one found a run that ended without a word or
    /// owed something, and began the record anew over it: before this time a
    /// pane may have run isolated that nobody knows of
    /// ([`Known::is_unproven`]). In the record ([`Horizon::lost_before_ms`]),
    /// so that it holds for every run after it; never back.
    pub(super) lost_before: Option<u64>,
    /// This start found that itself, and says why ([`Known::begun_anew`]).
    pub(super) lost_now: bool,
    /// Since when the record was whole as this run found it at its start;
    /// `None` where it was not. Nothing on the disk changes it later.
    pub(super) speaks_since: Option<u64>,
    /// This start began the record anew, why, and the window was not told
    /// yet.
    pub(super) begun_anew: Option<RecordIncomplete>,
}

impl Known {
    pub(super) fn new() -> Self {
        Self {
            disk: None,
            here: BTreeMap::new(),
            marks: BTreeMap::new(),
            read_first: None,
            half: BTreeSet::new(),
            written: BTreeMap::new(),
            turns: 0,
            latest_ms: 0,
            now: HashMap::new(),
            said_unread: None,
            carried: HashMap::new(),
            entered: HashSet::new(),
            made_on_hosts: HashSet::new(),
            // What nobody has looked at yet is not vouched for.
            vouched: false,
            there: BTreeSet::new(),
            counted: BTreeSet::new(),
            count_of: None,
            unwritten: BTreeSet::new(),
            owed: BTreeSet::new(),
            withdrawn: None,
            unsure: false,
            lost_before: None,
            lost_now: false,
            speaks_since: None,
            begun_anew: None,
        }
    }

    /// Takes over how the record stood when this run had read it first.
    pub(super) fn whole_at_the_start(&mut self) {
        let Some(disk) = &self.disk else {
            return;
        };
        self.count_of = disk.known_since_ms;
        let reads = disk.unjudged == 0 && disk.half_read.is_empty() && !self.unsure;
        self.speaks_since = disk.known_since_ms.filter(|_| reads && disk.is_whole());
    }

    /// The disk has this count. One of another beginning than the one this
    /// run knew was made anew from the files that were there, so it has every
    /// entry with a file: whoever counts looks here first, and nobody writes
    /// one without the turn of all runs.
    pub(super) fn sees(&mut self, horizon: &Horizon) {
        if self.count_of != Some(horizon.known_since_ms) {
            self.count_of = Some(horizon.known_since_ms);
            self.counted = self.there.clone();
        }
    }

    /// Which entries of this run are missing in the count: those with a
    /// file, and those that are to get one now.
    pub(super) fn uncounted(&self, ids: &[String]) -> BTreeSet<String> {
        let to_write = ids.iter().chain(&self.owed).chain(&self.there);
        to_write
            .filter(|id| self.here.contains_key(*id) && !self.counted.contains(*id))
            .cloned()
            .collect()
    }

    /// These are in the count of the disk now.
    pub(super) fn are_counted(&mut self, ids: BTreeSet<String>) {
        self.counted.extend(ids);
    }

    /// The entry as it is to be written now.
    pub(super) fn to_write(&mut self, id: &str) -> Option<PaneEntry> {
        self.unwritten.remove(id);
        self.here.get(id).cloned()
    }

    /// What became of that.
    pub(super) fn was_written(&mut self, id: &str, written: bool) {
        if written {
            self.owed.remove(id);
            self.there.insert(id.to_owned());
        } else {
            self.owed.insert(id.to_owned());
        }
    }

    /// Whether the next run would miss something this one noted, or the
    /// word that the record is whole.
    pub(super) fn owes_the_disk(&self) -> bool {
        !self.unwritten.is_empty() || !self.owed.is_empty() || self.withdrawn.is_some()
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
        // Whatever is noted from now on is of the time after a lost run,
        // also where the clock was set back since ([`Known::is_unproven`]).
        if let Some(lost) = entries.lost_before_ms {
            self.latest_ms = self.latest_ms.max(lost.saturating_sub(1));
        }
    }

    /// Takes a reading of the disk: it adds to the marks and never takes
    /// from them.
    pub(super) fn read(&mut self, disk: Option<Entries>) {
        if self.read_first.is_none() {
            // Nothing, where the disk could not be read then. Only those that
            // are kept as marks: the others could still be rewritten.
            let kept = disk.iter().flat_map(|entries| &entries.kept);
            let marking = kept.filter(|kept| kept.entry.marks());
            self.read_first = Some(marking.map(|kept| kept.id.clone()).collect());
        }
        if let Some(entries) = &disk {
            self.heed(entries);
            for kept in &entries.kept {
                // One this run did not write is in the count, or is to be
                // missed there: whoever put it there answers for that. Its
                // own is in it only once it was counted, also if this reading
                // comes between its file and the word that it is written.
                let is_new = self.there.insert(kept.id.clone());
                if is_new && !self.here.contains_key(&kept.id) {
                    self.counted.insert(kept.id.clone());
                }
                // What this run wrote, retired or knows already is not the
                // disk's to change.
                let known = self.here.contains_key(&kept.id) || self.marks.contains_key(&kept.id);
                if known {
                    continue;
                }
                if kept.entry.marks() {
                    self.marks.insert(kept.id.clone(), kept.entry.clone());
                }
            }
            // Also what another run found out since this one began.
            self.lost_before = self.lost_before.max(entries.lost_before_ms);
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
        self.unwritten.insert(period.id.clone());
        self.here.insert(period.id.clone(), period.entry);
        vec![period.id]
    }

    /// This run retires an entry: it marks nothing from now on, and stays
    /// as what was.
    pub(super) fn retired(&mut self, id: String, entry: PaneEntry) {
        self.marks.remove(&id);
        self.unwritten.insert(id.clone());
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

    /// Whether an entry that does not read as a whole names this session.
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

    /// Whether this run itself noted last how it stands with a session of
    /// this profile: one with this time and id, or, where the entry says
    /// neither, one of this name. Exactly the same time and id, not only ones
    /// that could be: this is asked for what opens.
    pub(super) fn spoke_of(
        &self,
        profile: Option<&str>,
        held_in: &str,
        made: Option<Made>,
    ) -> bool {
        self.marks
            .iter()
            .filter(|(id, entry)| {
                self.written.contains_key(*id) && entry.profile.as_deref() == profile
            })
            .any(|(_, entry)| match entry.made() {
                Some(its) => made == Some(its),
                None => entry.held_in.as_deref() == Some(held_in),
            })
    }

    /// What tells the sessions of a profile from every other of which this run
    /// itself noted how it stands with them.
    pub(super) fn noted_sessions<'a>(
        &'a self,
        profile: Option<&'a str>,
    ) -> impl Iterator<Item = Made> + 'a {
        self.marks
            .iter()
            .filter(move |(id, entry)| {
                self.written.contains_key(*id) && entry.profile.as_deref() == profile
            })
            .filter_map(|(_, entry)| entry.made())
    }

    /// **The one rule of when what the record says or lacks of a session of
    /// before is no word at all**, so that it counts as isolated unless this
    /// run knows it itself:
    ///
    /// - nobody vouches for the record (`super::vouched`); or
    /// - the session is of the time of a run nobody knows everything of, this
    ///   start's find or an earlier one's ([`Known::lost_before`]), and no
    ///   entry that began since says how it stands with that same session.
    ///
    /// Such an entry is one this run noted, or one of a run between the lost
    /// one and this one, which lay there when this run read the disk first
    /// ([`Known::may_loosen`]): no time of an entry is given twice or earlier
    /// than that time ([`Known::heed`]). What it says counts then, as for any
    /// session. One that appears on the disk later is anybody's.
    pub(super) fn is_unproven(&self, vouched: bool, asked: Asked<'_>) -> bool {
        if !vouched {
            return true;
        }
        let Some(lost) = self.lost_before else {
            return false;
        };
        let is_since =
            |id: &String, entry: &PaneEntry| entry.since_ms >= lost && self.may_loosen(id);
        match asked {
            // Nobody can say that it came later.
            Asked::Here(None) => true,
            Asked::Here(Some(made)) => {
                let mut here = self
                    .marks
                    .iter()
                    .filter(|(_, entry)| entry.profile.is_none());
                made.at.saturating_mul(1000) < lost
                    && !here.any(|(id, entry)| entry.made() == Some(made) && is_since(id, entry))
            }
            Asked::OnHost(profile, held_in) => !self
                .of(Some(profile), held_in)
                .into_iter()
                .any(|(id, entry)| is_since(id, entry)),
        }
    }

    /// Whether what an entry says may make anything less strict in this run:
    /// this run wrote it, or it lay on the disk, as it is kept here, when this
    /// run read it first. An entry that appears there later only adds.
    fn may_loosen(&self, id: &str) -> bool {
        let lay_there = |first: &BTreeSet<String>| first.contains(id);
        self.written.contains_key(id) || self.read_first.as_ref().is_some_and(lay_there)
    }

    /// Whether a session of this machine that this run does not know itself may
    /// have been left isolated although no entry says so: the record proves
    /// nothing of it, or entries that do not read could be of it.
    pub(super) fn is_doubted_here(
        &self,
        vouched: bool,
        held_in: &str,
        made: Option<Made>,
    ) -> bool {
        self.is_unproven(vouched, Asked::Here(made))
            || self.half_reads(None, held_in)
            || self.unread_could_say_so(None, held_in)
    }

    /// Whether that can be so of any session at all.
    pub(super) fn doubts_some_here(&self, vouched: bool) -> bool {
        !vouched
            || self.lost_before.is_some()
            || self.could_concern_any()
            || self.half.iter().any(|(profile, _)| profile.is_none())
    }

    /// Whether everything the record has reads, and no entry in it, in this
    /// run or on the disk, names a session of this machine at all: not one
    /// that stood, and not one that is said to be lifted or over either. Then
    /// there is only doubt about sessions nobody has heard of.
    pub(super) fn names_no_session_here(&self) -> bool {
        let Some(disk) = &self.disk else {
            return false;
        };
        let names = |entry: &PaneEntry| entry.profile.is_none() && entry.held_in.is_some();
        let mut of_the_run = self.marks.values().chain(self.here.values());
        disk.unjudged == 0
            && disk.half_read.is_empty()
            && self.half.is_empty()
            && !disk.kept.iter().any(|kept| names(&kept.entry))
            && !of_the_run.any(names)
    }

    /// Whether the entries themselves say of this session that its isolation
    /// stood when a pane showed it last: by its name, or by what tells it from
    /// every other. Not what follows where they prove nothing.
    pub(super) fn says_it_stood(
        &self,
        profile: Option<&str>,
        held_in: &str,
        made: Option<Made>,
    ) -> bool {
        self.standing_by(profile, true)
            .into_iter()
            .filter(|(_, stood)| *stood)
            .any(|(entry, _)| {
                let same = |its: Made| made.is_some_and(|made| its.could_be(made));
                entry.held_in.as_deref() == Some(held_in) || entry.made().is_some_and(same)
            })
    }

    /// What this run noted last of a session, if it noted anything.
    pub(super) fn noted_here(&self, profile: Option<&str>, held_in: &str) -> Option<&PaneEntry> {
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
        self.stood(profile, held_in) || self.unread_could_say_so(profile, held_in)
    }

    /// The same as the entries have it, whether or not they may say that it
    /// was lifted ([`Known::vouched`]): for before it is known whether the
    /// session is there at all.
    pub(super) fn said_isolated(&self, profile: Option<&str>, held_in: &str) -> bool {
        self.stood_by(profile, held_in, true) || self.unread_could_say_so(profile, held_in)
    }

    fn unread_could_say_so(&self, profile: Option<&str>, held_in: &str) -> bool {
        self.could_concern_any() && self.noted_here(profile, held_in).is_none()
    }

    /// Whether the isolation of this session stood when a pane showed it
    /// last, as far as the entries that read say it. See the top of this
    /// file for the rule.
    pub(super) fn stood(&self, profile: Option<&str>, held_in: &str) -> bool {
        self.stood_by(profile, held_in, self.vouched)
    }

    fn stood_by(&self, profile: Option<&str>, held_in: &str, vouched: bool) -> bool {
        let mut word = Word::default();
        for (id, entry) in self.of(profile, held_in) {
            word.take(self.written.get(id).copied(), entry, self.may_loosen(id));
        }
        self.half_reads(profile, held_in) || word.stands(vouched)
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
        self.standing_by(profile, self.vouched)
    }

    /// The same for a record that somebody vouches for or not.
    pub(super) fn standing_by(
        &self,
        profile: Option<&str>,
        vouched: bool,
    ) -> Vec<(&PaneEntry, bool)> {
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
            let may_loosen = self.may_loosen(id);
            its.add(entry.made(), |word| word.take(turn, entry, may_loosen));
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
            word.stands(vouched)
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

/// Which session [`Known::is_unproven`] is asked of.
#[derive(Debug, Clone, Copy)]
pub(super) enum Asked<'a> {
    /// One of this machine: what tells it from every other, where tmux said.
    Here(Option<Made>),
    /// One of the host of a profile, by the name it is held under. Its time is
    /// by the clock of the host, so nothing is made of it.
    OnHost(&'a str, &'a str),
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
    /// One more entry, in which turn this run noted it, if it did, and
    /// whether it may loosen anything ([`Known::may_loosen`]): a lifting that
    /// may not says that a pane ran isolated there, and ends nothing.
    fn take(&mut self, turn: Option<u64>, entry: &PaneEntry, may_loosen: bool) {
        let stood = entry.stood();
        let one = if stood {
            let until = entry.until_ms.unwrap_or(u64::MAX).max(entry.since_ms);
            Word {
                stood_until: Some(until),
                ..Word::default()
            }
        } else {
            // One that began before everything ends nothing.
            let since = if may_loosen { entry.since_ms } else { 0 };
            Word {
                lifted_since: Some(since),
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

    /// `vouched`: whether a lifting may be believed that only the disk says.
    /// Where it may not, any entry says that a pane ran isolated there, and
    /// none that this is over.
    fn stands(&self, vouched: bool) -> bool {
        match (self.noted, self.stood_until) {
            (Some((_, stood)), _) => stood,
            (None, until) if !vouched => until.is_some() || self.lifted_since.is_some(),
            (None, Some(until)) => self.lifted_since.is_none_or(|since| since <= until),
            (None, None) => false,
        }
    }
}
