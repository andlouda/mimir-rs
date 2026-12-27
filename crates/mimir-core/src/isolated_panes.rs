//! Which pane runs isolated, written down, and what follows from it for a
//! pane that enters a session later (`docs/SPEC.md`, "Isolation: was über
//! ein Terminal hinaus gilt", finding I1 of the audit of the isolation and
//! IK-1 to IK-4 and IK-7 of the review).
//!
//! The mark "closed to clients" lived in the terminal of a pane
//! (`mimir_term::Terminal::close_to_clients`) and died with it: a pane
//! that came back into its session after a dropped connection, after a
//! detach, after a restart, got a new terminal, tmux filled it with its
//! whole history, and a client read what the pane had shown while it was
//! isolated. The mark belongs to the **session**.
//!
//! - **One shape, one writer, one read side.** The entry is
//!   [`pane_records::PaneEntry`]; [`IsolatedPanes`] is the only thing that
//!   writes one; whoever wants to know what was (the page of the
//!   sessions, the resuming of an earlier session) asks
//!   [`read_side::entries_of`].
//! - **A session a pane ran isolated in is marked** until Mimir learns
//!   that the session is over: it ended the session itself, and tmux
//!   itself said so ([`IsolatedPanes::retire`]). The mark is the
//!   session's, not its name's: an entry says when tmux made the session
//!   and under which id ([`pane_records::Made`]), and a session tmux lists
//!   under another name with both is that session. A pane
//!   that enters a marked session begins with everything up to that
//!   moment closed to clients ([`IsolatedPanes::begins_closed`]), and
//!   nobody is asked whether the session is there: a question that can
//!   fail must not be what opens. Lifting an isolation never takes a mark
//!   away.
//! - **Whether the isolation still stood** is said by what this run noted
//!   last of the session, and where it noted nothing, by the entries: one
//!   without an end, or ended because the pane went, that no later
//!   lifting overruled. Then a pane that enters the session begins
//!   isolated as well ([`IsolatedPanes::begins_isolated`], `known`).
//! - **Not every isolation is one to write down.** A pane isolated only
//!   until the window knows whose it is ([`IsolatedHow::Provisional`]) is
//!   kept in memory, for the look at who runs inside an isolated pane, and
//!   is neither an entry nor a mark.
//! - **What does not read closes and isolates what it could concern, and
//!   is told.** An entry that names its session concerns that session; one
//!   that cannot be placed, or entries that cannot be listed, concern every
//!   session that is entered, and the window says so with the place of the
//!   entries ([`IsolatedPanes::unread_to_say`]). A session that is new, by
//!   tmux's own word, is nobody's past and begins as ever. The user lifts,
//!   as for every pane.
//! - **The record can only make a pane isolated.** Nothing in it lifts an
//!   isolation the user set or a seal keeps (`crate::seal`): it is asked
//!   beside them, never in their place. And it says since when it is whole
//!   ([`pane_records::Horizon`]), so that a folder that is empty or was
//!   emptied never reads as "no pane ran isolated".
//! - **A place that cannot be used** keeps nothing: what this run is told
//!   holds in memory, and the window is told that it ends with the run.
//!
//! What this run was told counts at once, from memory, whether or not the
//! disk took it. And what marked a session when this run read it marks it
//! until this run retires it, whatever the disk says later (`known`).

#[cfg(test)]
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use mimir_proto::{ClosedWhy, IsolatedHow};

use crate::data_place::DataPlace;
use crate::seal::{SealState, Seals};
use crate::store::Store;

mod known;
pub mod pane_records;
pub mod read_side;

use known::{Known, Period};
use pane_records::{Ended, Entries, Horizon, Made, PaneEntry, HORIZON_ID, KIND, MAX_ENTRIES};
pub use read_side::{Records, Unknown};

/// Where the entries are kept.
#[derive(Clone)]
pub enum Place {
    /// The core has no place for data (tests, embedders): nothing is kept,
    /// and nothing is unknown.
    NoPlace,
    /// The store of the run.
    Open(Arc<Store>),
    /// There is a place, and it cannot be used: nothing is kept, and
    /// nothing of before can be read.
    Unusable,
}

impl Place {
    /// The place of a run, as it was said once at its start. No store is
    /// opened here: the core has one.
    pub(crate) fn of_run(place: &DataPlace) -> Self {
        match place {
            DataPlace::NoPlace(_) => Place::NoPlace,
            DataPlace::Open(store) => Place::Open(Arc::clone(store)),
            DataPlace::Unusable(_) => Place::Unusable,
        }
    }

    /// A place of its own below a directory, for tests.
    #[cfg(test)]
    fn of_directory(data: Option<&Path>) -> Self {
        match data.map(Store::open) {
            None => Place::NoPlace,
            Some(Ok(store)) => Place::Open(Arc::new(store)),
            Some(Err(_)) => Place::Unusable,
        }
    }
}

/// A session a pane ran isolated in, as one entry marks it
/// ([`IsolatedPanes::marked`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Marked {
    /// The name it is held under in the entry (`pane_records::held_as`).
    pub(crate) held_in: String,
    /// What tells it from every other session, if tmux said so when the
    /// pane was isolated.
    pub(crate) made: Option<Made>,
    /// Whether the isolation of that name stood when a pane showed it
    /// last.
    pub(crate) stood: bool,
}

/// The panes that ran isolated. Cheap to clone; every clone is the same.
#[derive(Clone)]
pub(crate) struct IsolatedPanes {
    place: Place,
    known: Arc<Mutex<Known>>,
    /// Held while an entry is taken from memory and put on the disk: of two
    /// writes of one entry the later state is the one that stays there.
    writing: Arc<Mutex<()>>,
    /// Whether there is a vault, so that what carries no seal opens nothing.
    seals: Seals,
}

/// Whether an entry without a seal may say that something did not run
/// isolated: only where there is no vault and none was seen. Every state is
/// named, so that a new one is decided here.
pub(crate) fn vouched(state: SealState) -> bool {
    match state {
        SealState::NoVault => true,
        SealState::AfterVault
        | SealState::Locked
        | SealState::Gone
        | SealState::Unreadable
        | SealState::Open { .. } => false,
    }
}

impl IsolatedPanes {
    /// Reads the entries of the place, and lets the oldest go where there
    /// are too many. Reads the disk: for the start of the core.
    pub(crate) fn of(place: Place) -> Self {
        Self::keeping(place, MAX_ENTRIES)
    }

    /// The same with another bound on how many entries are kept: the
    /// bound itself is too many files for a test.
    fn keeping(place: Place, most: usize) -> Self {
        let panes = Self {
            place,
            known: Arc::new(Mutex::new(Known::new())),
            writing: Arc::default(),
            seals: Seals::none(),
        };
        // Before anything is taken into the memory of the run: an entry
        // an earlier run left without an end gets one, and the oldest go.
        panes.end_what_stood();
        panes.begin_the_record();
        panes.prune(most);
        panes.refresh();
        panes.known().whole_at_the_start();
        panes
    }

    /// With the seals of the run. Until then the record counts as one of a
    /// run without a vault.
    pub(crate) fn beside(self, seals: Seals) -> Self {
        Self { seals, ..self }
    }

    /// Whether the record may say that something did not run isolated:
    /// while there is a vault, what carries no seal says no such thing, and
    /// the record carries none yet. May look at the disk.
    pub(crate) fn vouched(&self) -> bool {
        vouched(self.seals.state())
    }

    /// Whether this run keeps a record at all: a core without a place for
    /// its data (tests, embedders) kept none before, so none can be missing.
    pub(crate) fn keeps(&self) -> bool {
        !matches!(self.place, Place::NoPlace)
    }

    /// Since when the record says of a session of before this run that none
    /// of its panes ran isolated; `None` where it cannot say that: it was
    /// not whole when this run began, or nobody vouches for it. May look at
    /// the disk.
    pub(crate) fn speaks_since(&self) -> Option<u64> {
        let since = self.known().speaks_since;
        since.filter(|_| self.vouched())
    }

    /// Whether this start found a record that was not whole, and began it
    /// anew: entries were removed or changed outside Mimir. Said once.
    pub(crate) fn begun_anew_to_say(&self) -> bool {
        self.known().begun_anew
    }

    /// The window took that word.
    pub(crate) fn said_begun_anew(&self) {
        self.known().begun_anew = false;
    }

    fn known(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the disk says now; `None` where the entries cannot be listed.
    fn on_disk(&self) -> Option<Entries> {
        match &self.place {
            Place::NoPlace => Some(Entries::default()),
            Place::Open(store) => pane_records::read(store).ok(),
            Place::Unusable => None,
        }
    }

    /// Reads the entries again: what marks a session is added to, never
    /// taken from (`known`). Reads the disk: not for the core's own task.
    pub(crate) fn refresh(&self) {
        let disk = self.on_disk();
        self.known().read(disk);
    }

    /// An entry of an earlier run without an end: that run ended without a
    /// word (a crash, a kill). Its pane is gone, so the entry gets the end
    /// "the pane went", at the time of this start. The isolation of its
    /// session stood, and counts as standing on. Without this an entry of
    /// a pane without a session would say "still isolated" for good.
    fn end_what_stood(&self) {
        let Place::Open(store) = &self.place else {
            return;
        };
        let Some(entries) = self.on_disk() else {
            return;
        };
        if entries
            .kept
            .iter()
            .all(|kept| kept.entry.until_ms.is_some())
        {
            return;
        }
        // Not earlier than any time an entry names: also where the clock
        // of this machine was set back since.
        let now_ms = {
            let mut known = self.known();
            known.heed(&entries);
            known.tick(crate::record_clock::now_ms())
        };
        for kept in entries.kept {
            if kept.entry.until_ms.is_some() {
                continue;
            }
            let mut entry = kept.entry;
            entry.until_ms = Some(now_ms.max(entry.since_ms));
            entry.ended = Some(Ended::Gone);
            let _ = store.put(KIND, &kept.id, &entry);
        }
    }

    /// Writes down since when the entries are whole ([`Horizon`]), where
    /// nothing says it: at the first start that keeps entries, after all of
    /// them were removed, and where one went that Mimir did not let go
    /// itself. What was before this start is not known then, and counts as
    /// isolated; what begins after it is judged. An empty folder is never
    /// taken for "no pane ever ran isolated".
    fn begin_the_record(&self) {
        let Place::Open(store) = &self.place else {
            return;
        };
        let Some(entries) = self.on_disk() else {
            return;
        };
        if entries.is_whole() {
            return;
        }
        // An empty folder may be that of the first start; anything else is
        // a record that is not as Mimir left it.
        self.known().begun_anew =
            entries.known_since_ms.is_some() || entries.removed_ms.is_some() || entries.files() > 0;
        let now_ms = crate::record_clock::now_ms();
        let mut horizon = Horizon {
            known_since_ms: now_ms.max(entries.known_since_ms.unwrap_or(0)),
            accounted_ms: now_ms.max(entries.removed_ms.unwrap_or(0)),
            entries: 0,
        };
        // If it cannot be written, the entries stay "not known". Counted
        // once it is there: the file it replaces may have been a damaged one.
        if store.put(KIND, HORIZON_ID, &horizon).is_err() {
            return;
        }
        horizon.entries = self.on_disk().map_or(0, |entries| entries.files());
        if horizon.entries > 0 {
            let _ = store.put(KIND, HORIZON_ID, &horizon);
        }
    }

    /// Every entry as it is told (`read_side`), or that they are not known:
    /// the place cannot be used or is none, the entries cannot be listed,
    /// one of them does not read, or nothing says since when they are whole
    /// (they were removed, or one was that Mimir did not let go itself).
    /// Never a part of them. What this run was told is among them
    /// whether or not the disk took it, and so is what marked a session
    /// when this run read it. Judged and built from one look at what is
    /// known (finding IK3-7: a second look could give a part). Reads the
    /// disk: blocking.
    pub(crate) fn records(&self) -> Result<Records, Unknown> {
        // Not between an entry that is written and its place in the count.
        let _turn = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        self.refresh();
        let known = self.known();
        let disk = match (&self.place, &known.disk) {
            (Place::NoPlace, _) => return Err(Unknown::NoPlace),
            (Place::Unusable, _) => return Err(Unknown::PlaceUnusable),
            (Place::Open(_), None) => return Err(Unknown::Unread),
            (Place::Open(_), Some(disk)) => disk,
        };
        if disk.unjudged > 0 || !disk.half_read.is_empty() {
            return Err(Unknown::Unread);
        }
        if !disk.is_whole() {
            return Err(Unknown::LetGo);
        }
        Ok(Records::of(known.told(disk.clone())))
    }

    /// Whether the place of the entries cannot be used in this run.
    pub(crate) fn place_unusable(&self) -> bool {
        matches!(self.place, Place::Unusable)
    }

    /// Lets entries go that have ended and mark no session, where there
    /// are more than `most` ([`MAX_ENTRIES`]), the ones that were over
    /// longest ago first, and the notes of entries that went long ago.
    /// Before any goes, the one entry that says up to when entries were
    /// let go is written ([`Horizon`]); if it cannot be, none goes.
    fn prune(&self, most: usize) {
        let Place::Open(store) = &self.place else {
            return;
        };
        let Some(entries) = self.on_disk() else {
            return;
        };
        let going = entries.to_prune(most);
        let Some(latest) = going.iter().map(|(_, over_at)| *over_at).max() else {
            return;
        };
        let mut horizon = Horizon {
            known_since_ms: latest.max(entries.known_since_ms.unwrap_or(0)),
            accounted_ms: entries.accounted_ms,
            entries: entries.entries,
        };
        if store.put(KIND, HORIZON_ID, &horizon).is_err() {
            return;
        }
        for (id, _) in &going {
            let _ = store.delete(KIND, id);
        }
        // The notes these left are Mimir's own doing. If this is not
        // written, the next start begins the record anew: nothing is taken
        // for whole that is not.
        if let Some(left) = self.on_disk() {
            horizon.accounted_ms = horizon.accounted_ms.max(left.removed_ms.unwrap_or(0));
            horizon.entries = left.files();
            let _ = store.put(KIND, HORIZON_ID, &horizon);
        }
        let _ = store.purge_marks(KIND, crate::store::MARK_AGE_MS);
    }

    /// The entries as they are told: what the disk said last, with what
    /// marked a session when this run read it and what this run wrote in
    /// its place. Entries that cannot be listed could concern any
    /// session. What marks a session is not asked of these (`known`). For
    /// tests: the program asks [`IsolatedPanes::records`].
    #[cfg(test)]
    pub(crate) fn entries(&self) -> Entries {
        let known = self.known();
        let disk = known.disk.clone().unwrap_or_else(|| Entries {
            unjudged: 1,
            ..Entries::default()
        });
        known.told(disk)
    }

    /// Whether a pane that enters this session begins with everything up
    /// to that moment closed to clients, and why. From memory: never
    /// waits, and asks nobody whether the session is there.
    pub(crate) fn begins_closed(&self, profile: Option<&str>, session: &str) -> Option<ClosedWhy> {
        let session = &pane_records::held_as(session);
        let known = self.known();
        if known.ran_isolated(profile, session) {
            Some(ClosedWhy::Entered)
        } else if known.could_concern_any() {
            Some(ClosedWhy::Unjudged)
        } else {
            None
        }
    }

    /// Whether a pane that enters this session begins isolated: the
    /// isolation of the pane that showed it last was never lifted, or
    /// nobody can say that because entries do not read. What does not read
    /// never opens anything; only the user lifts, and what they lifted in
    /// this run is known without the disk. From memory: never waits.
    pub(crate) fn begins_isolated(&self, profile: Option<&str>, session: &str) -> bool {
        self.known()
            .left_isolated(profile, &pane_records::held_as(session))
    }

    /// The sessions of one profile (`None`: this machine) that a pane ran
    /// isolated in, one for each entry that marks: under which name, what
    /// tells the session from every other, and whether the isolation of
    /// that name stood. From memory.
    pub(crate) fn marked(&self, profile: Option<&str>) -> Vec<Marked> {
        let known = self.known();
        known
            .marking()
            .filter(|(_, entry)| entry.profile.as_deref() == profile)
            .filter_map(|(_, entry)| {
                let held_in = entry.held_in.clone()?;
                let stood = known.stood(profile, &held_in);
                Some(Marked {
                    held_in,
                    made: entry.made(),
                    stood,
                })
            })
            .collect()
    }

    /// Whether tmux is asked for its sessions before a pane enters this
    /// session: the isolation of the name stood, or nobody can say that it
    /// did not (does the pane begin isolated as well?), or a session of this profile is marked with
    /// what tells it from every other (is the session under this name one
    /// of those, renamed?). From memory.
    pub(crate) fn asks_first(&self, profile: Option<&str>, session: &str) -> bool {
        let known = self.known();
        known.left_isolated(profile, &pane_records::held_as(session))
            || known
                .marking()
                .any(|(_, entry)| entry.profile.as_deref() == profile && entry.made().is_some())
    }

    /// What the window is to be told of entries that do not read, if it
    /// was not told the same already: how many files (0 where the place
    /// itself cannot be used or listed). It counts as told only once
    /// [`IsolatedPanes::said_unread`] says that the window took the word
    /// (finding IK3-10: it was marked as said before the word was sent,
    /// and a full queue lost it for good).
    pub(crate) fn unread_to_say(&self) -> Option<u32> {
        let mut known = self.known();
        let unread = match (&self.place, &known.disk) {
            (Place::Unusable, _) | (_, None) => Some(0),
            (_, Some(disk)) => {
                let files = disk
                    .unjudged
                    .saturating_add(u32::try_from(disk.half_read.len()).unwrap_or(u32::MAX));
                (files > 0).then_some(files)
            }
        };
        if unread.is_none() {
            // Nothing is unread any more: the next time is news again.
            known.said_unread = None;
        }
        if unread == known.said_unread {
            return None;
        }
        unread
    }

    /// The window took the word of [`IsolatedPanes::unread_to_say`].
    pub(crate) fn said_unread(&self, files: u32) {
        self.known().said_unread = Some(files);
    }

    /// Notes that a pane is isolated (`isolated`, with how that came) or
    /// that the user lifted its isolation, at `now_ms`. `held_in` and
    /// `profile` name the session the pane is held in. Counts from this
    /// moment on. The ids of the entries to write for it come back, for
    /// [`IsolatedPanes::write`] away from the core.
    pub(crate) fn note(
        &self,
        pane: u64,
        held_in: Option<String>,
        profile: Option<String>,
        isolated: Option<IsolatedHow>,
        now_ms: u64,
    ) -> Vec<String> {
        let mut known = self.known();
        // The time of the entry: never one that was given before, never
        // earlier than one an entry names (`Known::tick`).
        let now_ms = known.tick(now_ms);
        // Nothing a host chose is written: a name that is not of Mimir's
        // own making goes in as its digest.
        let held_in = held_in.map(|name| pane_records::held_as(&name));
        let Some(how) = isolated else {
            // The user lifted it: from now on it is a pane like any other.
            known.carried.remove(&pane);
            let Some(mut period) = known.now.remove(&pane) else {
                return Vec::new();
            };
            if !period.real {
                return Vec::new();
            }
            period.entry.until_ms = Some(now_ms);
            period.entry.ended = Some(Ended::Lifted);
            period.entry.lifted_ms = Some(now_ms);
            return known.keep(period);
        };
        // What the core began isolated itself is carried over from the
        // pane before, whatever the window knew when it said so.
        let how = match how {
            IsolatedHow::Provisional if known.carried.contains(&pane) => IsolatedHow::Carried,
            other => other,
        };
        let real = how != IsolatedHow::Provisional;
        if let Some(period) = known.now.get_mut(&pane) {
            // Told again: new is only that it is one to write down after
            // all, or a session it has entered since.
            let placed = real && !period.real;
            let moved = period.entry.held_in != held_in || period.entry.profile != profile;
            if !placed && !moved {
                return Vec::new();
            }
            if placed {
                period.real = true;
                period.entry.how = how;
            }
            if moved {
                // Another session: when the one before was made says
                // nothing of this one.
                period.entry.session_made = None;
                period.entry.session_id = None;
            }
            period.entry.held_in = held_in;
            period.entry.profile = profile;
            let period = period.clone();
            return if period.real {
                known.keep(period)
            } else {
                Vec::new()
            };
        }
        // An id from the system; without one, one that still names the
        // entry and no other.
        let id = Store::new_id().unwrap_or_else(|_| format!("{pane:016x}{now_ms:016x}"));
        let period = Period {
            id,
            entry: PaneEntry {
                pane,
                held_in,
                profile,
                session_made: None,
                session_id: None,
                since_ms: now_ms,
                until_ms: None,
                ended: None,
                lifted_ms: None,
                how,
                session_over_ms: None,
            },
            real,
        };
        known.now.insert(pane, period.clone());
        if real {
            known.keep(period)
        } else {
            Vec::new()
        }
    }

    /// A time of the clock of the entries, for "before this moment": never
    /// one that was given before, and every entry noted afterwards begins
    /// later (`Known::tick`).
    pub(crate) fn tick(&self) -> u64 {
        self.known().tick(crate::record_clock::now_ms())
    }

    /// Whether an isolated pane is one to write down, is held in a session,
    /// and nobody has said yet when that session was made: tmux is asked.
    pub(crate) fn asks_made(&self, pane: u64) -> bool {
        let known = self.known();
        known.now.get(&pane).is_some_and(|period| {
            period.real && period.entry.held_in.is_some() && period.entry.session_made.is_none()
        })
    }

    /// tmux said when the session of an isolated pane was made, and under
    /// which id it keeps it.
    pub(crate) fn set_made(&self, pane: u64, made: Made) -> Vec<String> {
        let mut known = self.known();
        let Some(period) = known.now.get_mut(&pane).filter(|period| period.real) else {
            return Vec::new();
        };
        period.entry.session_made = Some(made.at);
        period.entry.session_id = made.id;
        let period = period.clone();
        known.keep(period)
    }

    /// The core begins this pane isolated itself: the isolation of its
    /// session stood.
    pub(crate) fn carried(&self, pane: u64) {
        self.known().carried.insert(pane);
    }

    /// The core begins this pane closed: it enters a session of before.
    pub(crate) fn entered(&self, pane: u64) {
        self.known().entered.insert(pane);
    }

    /// Whether the isolation of a pane may be lifted in this run. In a run
    /// whose place for the entries cannot be used nothing of before can be
    /// read and nothing can be written: there only a pane that is new in
    /// this run can be freed; one that came back from before stays
    /// isolated until the place is in order (the rule of a run with an
    /// unusable data directory, held here and not in the window alone).
    pub(crate) fn may_lift(&self, pane: u64) -> bool {
        !(self.place_unusable() && self.known().entered.contains(&pane))
    }

    /// A pane is gone: closed, detached. An isolation that stood ends by
    /// that, and its session, if it goes on, is entered isolated.
    pub(crate) fn gone(&self, pane: u64, now_ms: u64) -> Vec<String> {
        let mut known = self.known();
        let now_ms = known.tick(now_ms);
        known.carried.remove(&pane);
        known.entered.remove(&pane);
        let Some(mut period) = known.now.remove(&pane) else {
            return Vec::new();
        };
        if !period.real {
            return Vec::new();
        }
        period.entry.until_ms = Some(now_ms);
        period.entry.ended = Some(Ended::Gone);
        known.keep(period)
    }

    /// Mimir ended a session, and tmux itself said that it is over
    /// (`core/closed.rs`, `Ended`). The entries of its name mark nothing
    /// from now on, and stay as what was: all but those whose session tmux
    /// still shows under another name. `alive` is what tells each session
    /// tmux still lists from every other; an entry that could be one of
    /// them stays a mark (finding IK3-1: a renamed session must not lose
    /// its mark because its old name was ended). An entry that does not
    /// say when its session was made goes with the name.
    ///
    /// The times are when the end was asked ([`IsolatedPanes::tick`]) and
    /// now. An entry that began after the end was asked, and the entry of
    /// an isolation that stands right now, are of a pane that came to the
    /// name since, and stay (finding IK3-6: the retiring runs a moment
    /// after the end, and took whatever the name had by then).
    pub(crate) fn retire(
        &self,
        profile: Option<&str>,
        session: &str,
        (asked_ms, now_ms): (u64, u64),
        alive: &[Made],
    ) -> Vec<String> {
        let session = &pane_records::held_as(session);
        let mut known = self.known();
        let now_ms = known.tick(now_ms);
        let stands: Vec<&String> = known.now.values().map(|period| &period.id).collect();
        let its: Vec<(String, PaneEntry)> = known
            .of(profile, session)
            .into_iter()
            .filter(|(id, entry)| entry.since_ms < asked_ms && !stands.contains(id))
            .filter(|(_, entry)| {
                !entry
                    .made()
                    .is_some_and(|made| alive.iter().any(|one| made.could_be(*one)))
            })
            .map(|(id, entry)| (id.clone(), entry.clone()))
            .collect();
        let mut changed = Vec::new();
        for (id, mut entry) in its {
            entry.session_over_ms = Some(now_ms);
            if entry.until_ms.is_none() {
                entry.until_ms = Some(now_ms);
                entry.ended = Some(Ended::Gone);
            }
            known.retired(id.clone(), entry);
            changed.push(id);
        }
        changed
    }

    /// The panes that are isolated right now, in the order of their
    /// numbers: also those that are not written down, and those the core
    /// began isolated and the window has not said a word about yet.
    pub(crate) fn isolated_now(&self) -> Vec<u64> {
        let known = self.known();
        let mut panes: Vec<u64> = known.now.keys().chain(&known.carried).copied().collect();
        panes.sort_unstable();
        panes.dedup();
        panes
    }

    /// Writes the entries with these ids as they are now. `false` where
    /// one was not written although the place can be used: whoever asked
    /// is told. A place that cannot be used takes nothing, and that is
    /// said once for the whole run, not for every pane
    /// ([`IsolatedPanes::unread_to_say`]). Blocking.
    pub(crate) fn write(&self, ids: &[String]) -> bool {
        let Place::Open(store) = &self.place else {
            return true;
        };
        let _turn = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let mut written = true;
        let mut new = 0;
        for id in ids {
            let entry = self.known().here.get(id).cloned();
            if let Some(entry) = entry {
                let put = store.put(KIND, id, &entry).is_ok();
                written &= put;
                new += u64::from(put && self.known().on_disk.insert(id.clone()));
            }
        }
        // The count of the entries behind them: a file that goes missing is
        // noticed by it. Cut off in between, it says less than there is, and
        // the next start begins the record anew.
        let horizon = self.known().horizon.filter(|_| new > 0);
        if let Some(mut horizon) = horizon {
            horizon.entries += new;
            written &= store.put(KIND, HORIZON_ID, &horizon).is_ok();
            self.known().horizon = Some(horizon);
        }
        written
    }
}

#[cfg(test)]
#[path = "isolated_panes_tests.rs"]
mod tests;
