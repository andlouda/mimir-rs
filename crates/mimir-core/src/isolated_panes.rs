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
//! - **One shape, one writer.** The entry is [`pane_records::PaneEntry`];
//!   [`IsolatedPanes`] is the only thing that writes one. Whoever reads
//!   them (the core for a pane that enters a session, the page of the
//!   sessions) reads [`pane_records::Entries`].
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
//! - **What does not read closes what it could concern, and is told.** An
//!   entry that names its session closes that session; one that cannot be
//!   placed, or entries that cannot be listed, close every session that is
//!   entered, and the window says so with the place of the entries
//!   ([`IsolatedPanes::unread_to_say`]). Nothing is isolated on that
//!   account.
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

use crate::store::Store;

mod known;
pub mod pane_records;

use known::{Known, Period};
use pane_records::{Ended, Entries, Made, PaneEntry, KIND, MAX_ENTRIES};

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
    /// The place of a core: `has_place` says whether it was given a data
    /// directory at all, `store` is the store it opened there, if that
    /// could be opened. No store is opened here: the core has one.
    pub(crate) fn of(has_place: bool, store: Option<Arc<Store>>) -> Self {
        match (has_place, store) {
            (false, _) => Place::NoPlace,
            (true, Some(store)) => Place::Open(store),
            (true, None) => Place::Unusable,
        }
    }

    /// A place of its own below a directory, for tests.
    #[cfg(test)]
    fn of_directory(data: Option<&Path>) -> Self {
        let store = data.and_then(|directory| Store::open(directory).ok());
        Self::of(data.is_some(), store.map(Arc::new))
    }
}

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
    /// Entries were let go since: the ones left are not all that was.
    LetGo,
}

/// Every entry of the panes that ran isolated, with its id in the store,
/// or that they are not known as a whole ([`IsolatedPanes::records`]).
/// The one function the reader of the earlier sessions needs: it has the
/// shape of `isolation_read::IsolationRecords::entries`. Reads the disk:
/// not to be called on the runtime.
pub(crate) fn entries_of(panes: &IsolatedPanes) -> Result<Vec<pane_records::Kept>, Unknown> {
    panes.records()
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
}

impl IsolatedPanes {
    /// Reads the entries of the place, and lets the oldest go where there
    /// are too many. Reads the disk: for the start of the core.
    pub(crate) fn of(place: Place) -> Self {
        let panes = Self {
            place,
            known: Arc::new(Mutex::new(Known::new())),
        };
        // Before anything is taken into the memory of the run: an entry
        // an earlier run left without an end gets one, and the oldest go.
        panes.end_what_stood();
        panes.prune();
        panes.refresh();
        panes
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

    /// Every entry, with its id in the store, or that they are not known:
    /// the place cannot be used or is none, the entries cannot be listed,
    /// one of them does not read, or entries were let go since. Never a
    /// part of them. What this run was told is among them whether or not
    /// the disk took it. Reads the disk: blocking.
    pub(crate) fn records(&self) -> Result<Vec<pane_records::Kept>, Unknown> {
        self.refresh();
        {
            let known = self.known();
            match (&self.place, &known.disk) {
                (Place::NoPlace, _) => return Err(Unknown::NoPlace),
                (Place::Unusable, _) => return Err(Unknown::PlaceUnusable),
                (Place::Open(_), None) => return Err(Unknown::Unread),
                (Place::Open(_), Some(disk)) => {
                    if disk.unjudged > 0 || !disk.half_read.is_empty() {
                        return Err(Unknown::Unread);
                    }
                    if disk.pruned {
                        return Err(Unknown::LetGo);
                    }
                }
            }
        }
        Ok(self.entries().kept)
    }

    /// Whether the place of the entries cannot be used in this run.
    pub(crate) fn place_unusable(&self) -> bool {
        matches!(self.place, Place::Unusable)
    }

    /// Lets the oldest entries go that have ended and mark no session,
    /// where there are more than [`MAX_ENTRIES`], and the notes of entries
    /// that went long ago.
    fn prune(&self) {
        let Place::Open(store) = &self.place else {
            return;
        };
        let Some(entries) = self.on_disk() else {
            return;
        };
        let going = entries.to_prune(MAX_ENTRIES);
        if going.is_empty() {
            return;
        }
        for id in &going {
            let _ = store.delete(KIND, id);
        }
        let _ = store.purge_marks(KIND, crate::store::MARK_AGE_MS);
    }

    /// The entries as they are told: what the disk said last, with what
    /// this run wrote in its place. Entries that cannot be listed could
    /// concern any session. What marks a session is not asked of these
    /// (`known`).
    pub(crate) fn entries(&self) -> Entries {
        let known = self.known();
        let disk = known.disk.clone().unwrap_or_else(|| Entries {
            unjudged: 1,
            ..Entries::default()
        });
        disk.with(&known.here)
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
    /// isolation of the pane that showed it last was never lifted. From
    /// memory: never waits.
    pub(crate) fn begins_isolated(&self, profile: Option<&str>, session: &str) -> bool {
        self.known().stood(profile, &pane_records::held_as(session))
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
    /// session: the isolation of the name stood (does the pane begin
    /// isolated as well?), or a session of this profile is marked with
    /// what tells it from every other (is the session under this name one
    /// of those, renamed?). From memory.
    pub(crate) fn asks_first(&self, profile: Option<&str>, session: &str) -> bool {
        let known = self.known();
        known.stood(profile, &pane_records::held_as(session))
            || known
                .marking()
                .any(|(_, entry)| entry.profile.as_deref() == profile && entry.made().is_some())
    }

    /// What the window is to be told of entries that do not read, if it
    /// was not told the same already: how many files (0 where the place
    /// itself cannot be used or listed).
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
        if unread == known.said_unread {
            return None;
        }
        known.said_unread = unread;
        unread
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
    pub(crate) fn retire(
        &self,
        profile: Option<&str>,
        session: &str,
        now_ms: u64,
        alive: &[Made],
    ) -> Vec<String> {
        let session = &pane_records::held_as(session);
        let mut known = self.known();
        let now_ms = known.tick(now_ms);
        let its: Vec<(String, PaneEntry)> = known
            .of(profile, session)
            .into_iter()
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
    /// numbers: also those that are not written down.
    pub(crate) fn isolated_now(&self) -> Vec<u64> {
        let mut panes: Vec<u64> = self.known().now.keys().copied().collect();
        panes.sort_unstable();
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
        let mut written = true;
        for id in ids {
            let entry = self.known().here.get(id).cloned();
            if let Some(entry) = entry {
                written &= store.put(KIND, id, &entry).is_ok();
            }
        }
        written
    }
}

#[cfg(test)]
#[path = "isolated_panes_tests.rs"]
mod tests;
