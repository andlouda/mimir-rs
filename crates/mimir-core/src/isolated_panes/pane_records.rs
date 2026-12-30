//! The entries of the panes that ran isolated, as they are written and as
//! they are read (`docs/SPEC.md`, "Isolation: was über ein Terminal hinaus
//! gilt"; owner's rule: "es muss schon dokumentiert werden welche PANE
//! isoliert laeuft ohne daten von der pane zu speichern").
//!
//! One entry of the kind [`KIND`] for every time a pane ran isolated
//! ([`PaneEntry`]). **Nothing out of the pane**: no title, no directory, no
//! program, no line, no key. The store gives every entry its id, the time
//! of its last change, the device that changed it and, where it was
//! removed, the note of that.
//!
//! This file is the one shape of the entry and the one way to read it:
//! [`read`] gives [`Entries`], and the one rule of when an isolation has
//! an end is here ([`counted_ends`]). [`super::IsolatedPanes`] is the one
//! writer; what marks a session is asked of the memory of the run
//! (`super::known`), what is told of the entries of `super::read_side`.
//!
//! - **Read with tolerance.** A field that is added later does not make an
//!   older Mimir refuse the entry. An entry that does not read as a whole
//!   still counts for the session it names, if it names one
//!   ([`Entries::half_read`]); one that names none could concern any
//!   session ([`Entries::unjudged`]). Neither is passed over, and neither
//!   closes more than it could concern without the user being told.
//! - **Plain files.** No seal is over them on this branch (the seals of
//!   the store hold 300 entries in all, `crate::seal::MAX_SEALS`; these
//!   entries are more; a seal over the list of the marks is a branch of
//!   its own). **Beside a vault they can only make things stricter**
//!   ([`super::vouched`]). Without one, an entry that somebody puts there
//!   closes more, with the one exception the specification names (a planted
//!   lifting, across a restart), and one that somebody removes or rewrites
//!   between two runs takes its mark with it: the stated limit. During a run
//!   the disk can take nothing (`super::known`).
//! - **Beside the entries** lie the files of the runs themselves
//!   (`super::all_runs`); none ends in `.json`, so none is read as an entry.

use std::collections::BTreeMap;

use mimir_proto::IsolatedHow;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::by_made::ByMade;
use crate::open_sessions::is_sound_key;
use crate::store::{Store, StoreError};

/// The kind of the entries in the store.
pub const KIND: &str = "isolated_pane";
/// The most entries that are kept. Beyond, those go that mark no session
/// any more, the ones that ended longest ago first ([`Entries::to_prune`]),
/// and one entry says up to when that reaches ([`Horizon`]). Every reading
/// reads every file of the kind, which is why there is a bound at all;
/// 20 000 entries are about 6 MB.
pub const MAX_ENTRIES: usize = 20_000;
/// The id of the one entry that says since when the entries are whole
/// ([`Horizon`]).
pub const HORIZON_ID: &str = "00000000000000000000000000000000";
/// How far ahead of the clock a time in a file may lie. One beyond that is
/// no time this machine gave, or its clock was set back by more than anybody
/// can judge by: the file counts as one that does not read. Without a bound a
/// single file holds the clock of the entries up for good, and no isolation
/// after it ever ends (finding L1 of the review of 28 December 2026).
pub const AHEAD_MS: u64 = 24 * 60 * 60 * 1000;

/// The one entry of the kind that is no pane's: of the time up to
/// `known_since_ms` the entries are not all that was (the record began
/// then, or entries that had ended by then were let go). Of a time after
/// it they are. Without this, an empty folder would read as "no pane ever
/// ran isolated", also where the panes ran before Mimir kept this record
/// or where somebody emptied it, and letting entries go would either be
/// silent or make everything unknown for good (finding (b) of the third
/// review). Told with the entries
/// (`super::read_side::Records::known_since_ms`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Horizon {
    /// In milliseconds since the Unix epoch.
    pub known_since_ms: u64,
    /// The notes of removed entries up to this time are accounted for:
    /// Mimir let those entries go itself, or began the record anew after
    /// them. A later note is of an entry somebody else removed.
    #[serde(default)]
    pub accounted_ms: u64,
    /// How many entries there are beside this one: one that goes missing
    /// without a note, or is put there by somebody else, is noticed by it.
    /// Plain like the entries: it finds a loss, not whoever wants to hide
    /// one.
    #[serde(default)]
    pub entries: u64,
    /// Before this time a run of Mimir was lost: it ended without a word or
    /// owed something, so a pane may have run isolated that no entry names
    /// (`super::known::Known::is_unproven`). Later than every time an entry
    /// named then. Kept through every later beginning, never set back; `None`
    /// where no run was lost, and in one an older Mimir wrote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lost_before_ms: Option<u64>,
}

/// How an isolation ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ended {
    /// The user lifted it.
    Lifted,
    /// The pane went while it stood: closed, detached, or Mimir ended.
    Gone,
}

/// One time a pane ran isolated. See the top of this file for what has no
/// place here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneEntry {
    /// The number of the pane.
    pub pane: u64,
    /// The session the pane was held in, by the name Mimir gave it; `None`
    /// for a pane without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_in: Option<String>,
    /// The id of the profile of its host; `None` for this machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// When tmux says that session was made, in seconds by the clock of
    /// its machine: with [`PaneEntry::session_id`] what tells it from
    /// every other session, whatever it is called ([`Made`]). `None` where
    /// tmux did not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_made: Option<u64>,
    /// The number in the id tmux gave that session (`$3` is 3): a server
    /// never gives one twice, and a session keeps it when it is renamed.
    /// `None` where tmux did not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<u64>,
    /// Since when it was isolated, in milliseconds since the Unix epoch.
    pub since_ms: u64,
    /// When the isolation ended, however it did; `None` while it stands,
    /// and for one that stood when Mimir ended without a word.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_ms: Option<u64>,
    /// How it ended; `None` while it stands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<Ended>,
    /// When the user lifted it: set exactly with [`Ended::Lifted`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lifted_ms: Option<u64>,
    /// How the isolation came. Never [`IsolatedHow::Provisional`]: such a
    /// one is not written.
    #[serde(default)]
    pub how: IsolatedHow,
    /// When Mimir learned that the session is over (it ended the session
    /// itself, or found another one under its name): from then on the
    /// entry marks no session, and only says what was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_over_ms: Option<u64>,
}

/// A session: the id of the profile of its host (`None` for this machine)
/// and its name.
pub type SessionKey = (Option<String>, String);

/// What tells a session of a tmux server from every other one, whatever
/// it is called (finding IK3-1 of the third review: the mark belonged to
/// the name, and `tmux rename-session` moved a live session out from under
/// it). Numbers tmux printed, nothing a program in a pane chooses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Made {
    /// When tmux says the session was made, in seconds by the clock of
    /// its machine.
    pub at: u64,
    /// The number in tmux's id of the session, where tmux said it.
    pub id: Option<u64>,
}

impl Made {
    /// Whether the two could be one session: made in the same second,
    /// and with the same id where both have one. Where an id is missing
    /// the second alone decides: two sessions made in the same second are
    /// then not told apart, which closes more, never less.
    pub fn could_be(self, other: Made) -> bool {
        self.at == other.at
            && match (self.id, other.id) {
                (Some(one), Some(another)) => one == another,
                _ => true,
            }
    }
}

impl PaneEntry {
    /// The session of the entry, if its pane was held in one.
    pub fn session(&self) -> Option<SessionKey> {
        Some((self.profile.clone(), self.held_in.clone()?))
    }

    /// Whether the isolation stood when the pane was seen last: it has no
    /// end, or its end is that the pane went.
    pub fn stood(&self) -> bool {
        self.until_ms.is_none() || self.ended == Some(Ended::Gone)
    }

    /// What tells the session of the entry from every other, if tmux
    /// said when it was made.
    pub fn made(&self) -> Option<Made> {
        Some(Made {
            at: self.session_made?,
            id: self.session_id,
        })
    }

    /// Whether the entry still marks its session.
    pub fn marks(&self) -> bool {
        self.held_in.is_some() && self.session_over_ms.is_none()
    }

    /// Whether the names in the entry can be Mimir's.
    fn is_sound(&self) -> bool {
        match (&self.profile, &self.held_in) {
            (profile, Some(session)) => is_sound_key(profile.as_deref(), session),
            (Some(profile), None) => is_sound_key(Some(profile.as_str()), "none"),
            (None, None) => true,
        }
    }

    /// Whether it names a time after `latest`.
    fn names_a_time_after(&self, latest: u64) -> bool {
        Entries::over_at(self) > latest
    }
}

/// An entry as the store keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    /// The id of the entry: 32 characters of 0-9 and a-f, random.
    pub id: String,
    /// When it was changed last, in milliseconds since the Unix epoch.
    pub modified: u64,
    /// The device that changed it last.
    pub device: String,
    pub entry: PaneEntry,
}

/// One time span in which a machine had an isolated pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Interval {
    pub since_ms: u64,
    /// `None` while the isolation stands, and for one that never got an
    /// end.
    pub until_ms: Option<u64>,
}

/// The entries of the kind, read once.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Entries {
    /// The entries that read, in the order of their ids.
    pub kept: Vec<Kept>,
    /// The sessions named by entries that do not read as a whole: each
    /// counts as one a pane ran isolated in, and as one whose isolation
    /// stood.
    pub half_read: Vec<SessionKey>,
    /// How many files of the kind are no entry Mimir can place at all:
    /// each could concern any session.
    pub unjudged: u32,
    /// The latest note of an entry that was removed; `None` where there is
    /// no note.
    pub removed_ms: Option<u64>,
    /// Since when the entries are whole, as the entry of that says
    /// ([`Horizon`]); `None` where there is none.
    pub known_since_ms: Option<u64>,
    /// Up to when the notes of removed entries are accounted for
    /// ([`Horizon::accounted_ms`]).
    pub accounted_ms: u64,
    /// How many entries there have to be ([`Horizon::entries`]).
    pub entries: u64,
    /// Before which time a run was lost ([`Horizon::lost_before_ms`]).
    pub lost_before_ms: Option<u64>,
    /// The entry that says since when lies ahead of the clock
    /// ([`AHEAD_MS`]), or the file that says when the record began last does,
    /// or does not read. It is in `unjudged`, and nobody begins the record
    /// anew over it: the clock may have been set back, and that time would
    /// go back with it.
    pub ahead: bool,
}

/// What a session is called in an entry: its name, if the name is of
/// Mimir's own making (`pane-<number>` on this machine,
/// `mimir-<8 hex>-<12 hex>` on a host); else a digest of the name. A host
/// can offer a session whose name ends in words of its choosing, and
/// nothing a host chose is written into an entry (finding IK2-11 of the
/// second review). The same for every reader and the writer: a session is
/// looked up under what this gives.
pub fn held_as(name: &str) -> String {
    let hex = |part: &str, length: usize| {
        part.len() == length
            && part
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    };
    let on_host = name
        .strip_prefix("mimir-")
        .and_then(|rest| rest.split_once('-'))
        .is_some_and(|(owner, random)| hex(owner, 8) && hex(random, 12));
    if on_host || mimir_proto::pane_session_number(name).is_some() {
        return name.to_owned();
    }
    use sha2::{Digest, Sha256};
    let digest: String = Sha256::digest(name.as_bytes())
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("sha256-{digest}")
}

/// One time span in which a pane was isolated, as far as its own entry
/// says: a part of the one rule of when an isolation has an end
/// ([`counted_ends`], which is what to ask).
///
/// A lift ends it. A pane that went while it was isolated ended it only
/// if it was a pane of this machine itself, held in no session (its program
/// ended with it), or once Mimir learned that its session is over; held in a
/// session that runs on, it is isolated still, and the agent in it goes on
/// writing. Of a pane that was reached through a profile nobody knows that
/// its program ended, and a profile can lead back to this machine, whose
/// sessions are judged by these entries (finding N6 of the review of 27
/// December 2026).
pub fn interval_of(entry: &PaneEntry) -> Interval {
    let ended_with_it = entry.held_in.is_none() && entry.profile.is_none();
    let end = match entry.ended {
        Some(Ended::Lifted) => entry.until_ms,
        Some(Ended::Gone) if ended_with_it => entry.until_ms,
        _ => entry.session_over_ms,
    };
    Interval {
        since_ms: entry.since_ms,
        until_ms: end,
    }
}

/// **The one rule of when an isolation has an end**, for "was a pane of
/// this machine isolated then" (decision (a) after the third review: this
/// rule and no second one beside it). For each of these entries, in their
/// order, until when its isolation counts; `None` while it does.
///
/// - What the entry itself says ([`interval_of`]): a lift; a pane of this
///   machine without a session that went; a session Mimir learned is over.
/// - A pane that went while it was isolated, in a session that runs on:
///   the isolation goes on until a later pane took the session up, which
///   is where an entry of the same session **begins after this one
///   ended**. That entry says how it went on. (The times of the entries
///   never repeat and never go back, `known.rs`; an entry that began
///   before this one ended is no later one, whatever its place in a
///   list.) The same session is one of the same name that could be the
///   same one ([`Made::could_be`]): a new session under the name of one that
///   was left isolated ends nothing of it (finding N5 of the review of 27
///   December 2026).
/// - Otherwise it has no end: "only a lift ends it" alone would leave
///   every pane that was closed while isolated standing for good.
///
/// An end from a file that lies before the beginning counts as the
/// beginning: an entry is never the later one of itself.
pub fn counted_ends(kept: &[Kept]) -> Vec<Option<u64>> {
    let mut entries: Vec<&PaneEntry> = kept.iter().map(|one| &one.entry).collect();
    entries.sort_by_key(|entry| entry.since_ms);
    // When the entries of each session begin, the earliest first.
    let mut begins: BTreeMap<SessionKey, ByMade<Vec<u64>>> = BTreeMap::new();
    for entry in entries {
        if let Some(session) = entry.session() {
            let its = begins.entry(session).or_default();
            its.add(entry.made(), |times| times.push(entry.since_ms));
        }
    }
    kept.iter()
        .map(|one| {
            let entry = &one.entry;
            interval_of(entry).until_ms.or_else(|| {
                let went = entry.until_ms?.max(entry.since_ms);
                begins
                    .get(&entry.session()?)?
                    .could_be(entry.made())
                    .filter_map(|times| times.get(times.partition_point(|time| *time <= went)))
                    .min()
                    .copied()
            })
        })
        .collect()
}

/// The [`Horizon`] a value of the kind is, if it is that and no entry of
/// a pane.
fn horizon_in(value: &Value) -> Option<Horizon> {
    if value.get("pane").is_some() {
        return None;
    }
    serde_json::from_value::<Horizon>(value.clone()).ok()
}

/// The latest time a file may name now ([`AHEAD_MS`]).
fn latest_time() -> u64 {
    crate::record_clock::now_ms().saturating_add(AHEAD_MS)
}

fn is_ahead(horizon: &Horizon, latest: u64) -> bool {
    horizon.known_since_ms > latest
        || horizon.accounted_ms > latest
        || horizon.lost_before_ms.is_some_and(|lost| lost > latest)
}

/// The entry that says since when the entries are whole, as the disk has it
/// now; `None` where there is none that counts. For whoever changes it, in
/// the turn of all runs (`super::all_runs`).
pub(super) fn horizon_of(store: &Store) -> Option<Horizon> {
    horizon_there(store).filter(|horizon| !is_ahead(horizon, latest_time()))
}

/// The same with one that does not count because it lies ahead of the clock.
pub(super) fn horizon_there(store: &Store) -> Option<Horizon> {
    let found = store.get::<Value>(KIND, HORIZON_ID).ok()??;
    horizon_in(&found.value?)
}

/// Reads the entries of a store. An error only where the kind cannot be
/// listed at all.
pub fn read(store: &Store) -> Result<Entries, StoreError> {
    let listing = store.list::<Value>(KIND)?;
    let latest = latest_time();
    // An entry that went left its note. One from ahead of the clock would
    // explain every later one, and counts as a file that does not read.
    let (notes, notes_ahead): (Vec<u64>, Vec<u64>) = listing
        .entries
        .iter()
        .filter_map(|found| found.deleted)
        .partition(|time| *time <= latest);
    let unread = listing.damaged.len().saturating_add(notes_ahead.len());
    let mut entries = Entries {
        unjudged: u32::try_from(unread).unwrap_or(u32::MAX),
        removed_ms: notes.into_iter().max(),
        ..Entries::default()
    };
    for found in listing.live() {
        let Some(value) = &found.value else {
            continue;
        };
        if let Some(horizon) = horizon_in(value) {
            if is_ahead(&horizon, latest) {
                entries.ahead = true;
                entries.unjudged = entries.unjudged.saturating_add(1);
                continue;
            }
            let since = entries.known_since_ms.unwrap_or(0);
            entries.known_since_ms = Some(since.max(horizon.known_since_ms));
            entries.accounted_ms = entries.accounted_ms.max(horizon.accounted_ms);
            entries.entries = horizon.entries;
            entries.lost_before_ms = entries.lost_before_ms.max(horizon.lost_before_ms);
            continue;
        }
        match serde_json::from_value::<PaneEntry>(value.clone()) {
            Ok(entry) if entry.is_sound() && !entry.names_a_time_after(latest) => {
                entries.kept.push(Kept {
                    id: found.id.clone(),
                    modified: found.modified,
                    device: found.device.clone(),
                    entry,
                });
            }
            // It does not read, its names are none of Mimir's, or it names a
            // time ahead of the clock: what it names is still closed, if it
            // names a session at all.
            _ => match named_in(value) {
                Some(session) => entries.half_read.push(session),
                None => entries.unjudged = entries.unjudged.saturating_add(1),
            },
        }
    }
    // When the record began last does not read, or lies ahead of the clock:
    // the same as for the entry that says so.
    let began = super::all_runs::began_of(store);
    if !began.is_ok_and(|began| began.is_none_or(|began| began <= latest)) {
        entries.ahead = true;
        entries.unjudged = entries.unjudged.saturating_add(1);
    }
    Ok(entries)
}

/// The session a value names that does not read as an entry.
fn named_in(value: &Value) -> Option<SessionKey> {
    let held_in = value.get("held_in")?.as_str()?.to_owned();
    let profile = match value.get("profile") {
        None | Some(Value::Null) => None,
        Some(profile) => Some(profile.as_str()?.to_owned()),
    };
    is_sound_key(profile.as_deref(), &held_in).then_some((profile, held_in))
}

impl Entries {
    /// How many files of entries there are, whether or not they read.
    pub fn files(&self) -> u64 {
        let read = self.kept.len() + self.half_read.len();
        u64::try_from(read)
            .unwrap_or(u64::MAX)
            .saturating_add(u64::from(self.unjudged))
    }

    /// Whether the entries are all that was since
    /// [`Entries::known_since_ms`]: that time is said, there are as many as
    /// Mimir wrote, and none was removed that Mimir did not let go itself.
    /// That every entry reads is not asked here.
    pub fn is_whole(&self) -> bool {
        self.known_since_ms.is_some()
            && self.files() == self.entries
            && self
                .removed_ms
                .is_none_or(|removed| removed <= self.accounted_ms)
    }

    /// The times panes of one profile were isolated ([`counted_ends`]),
    /// oldest first: `profile` is its id, `None` for panes without one.
    /// Entries whose session is over count as well: this is what was.
    /// Which profiles are one machine is not said here.
    pub fn intervals(&self, profile: Option<&str>) -> Vec<Interval> {
        let mut intervals: Vec<Interval> = self
            .kept
            .iter()
            .zip(counted_ends(&self.kept))
            .filter(|(kept, _)| kept.entry.profile.as_deref() == profile)
            .map(|(kept, until_ms)| Interval {
                since_ms: kept.entry.since_ms,
                until_ms,
            })
            .collect();
        intervals.sort_by_key(|interval| interval.since_ms);
        intervals
    }

    /// The latest time an entry names: when one that has ended and marks
    /// nothing was over for good.
    fn over_at(entry: &PaneEntry) -> u64 {
        let times = [entry.until_ms, entry.lifted_ms, entry.session_over_ms];
        times
            .into_iter()
            .flatten()
            .fold(entry.since_ms, |latest, time| latest.max(time))
    }

    /// The latest time any entry names; 0 where there is none.
    pub(super) fn latest_ms(&self) -> u64 {
        let times = self.kept.iter().map(|kept| Self::over_at(&kept.entry));
        times.max().unwrap_or(0)
    }

    /// The entries that go when there are more than `most`, each with its
    /// id and when it was over: those that have ended and mark no session
    /// (their pane had none, or the session is over), the ones that were
    /// over longest ago first. Never one that marks a session, never one
    /// that stands.
    pub fn to_prune(&self, most: usize) -> Vec<(String, u64)> {
        let over = self.kept.len().saturating_sub(most);
        let mut done: Vec<(String, u64)> = self
            .kept
            .iter()
            .filter(|kept| kept.entry.until_ms.is_some() && !kept.entry.marks())
            .map(|kept| (kept.id.clone(), Self::over_at(&kept.entry)))
            .collect();
        done.sort_by(|one, other| (one.1, &one.0).cmp(&(other.1, &other.0)));
        done.truncate(over);
        done
    }

    /// The same entries with those of `here` in the place of the ones
    /// with their ids, and added where there is none: what this run wrote
    /// counts whether or not the disk took it.
    pub(super) fn with(mut self, here: &BTreeMap<String, PaneEntry>) -> Self {
        // Each is looked up once: there can be as many here as on the disk.
        let mut new: BTreeMap<&str, &PaneEntry> = here
            .iter()
            .map(|(id, entry)| (id.as_str(), entry))
            .collect();
        for kept in &mut self.kept {
            if let Some(entry) = new.remove(kept.id.as_str()) {
                kept.entry = entry.clone();
            }
        }
        self.kept.extend(new.into_iter().map(|(id, entry)| Kept {
            id: id.to_owned(),
            modified: entry.until_ms.unwrap_or(entry.since_ms),
            device: String::new(),
            entry: entry.clone(),
        }));
        self
    }
}
