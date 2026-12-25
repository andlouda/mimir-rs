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
//! [`read`] gives [`Entries`], and every question about them is a method
//! there (all of them, "ran isolated" for a session, the times a machine
//! had an isolated pane). [`super::IsolatedPanes`] is the one writer.
//!
//! - **Read with tolerance.** A field that is added later does not make an
//!   older Mimir refuse the entry. An entry that does not read as a whole
//!   still counts for the session it names, if it names one
//!   ([`Entries::half_read`]); one that names none could concern any
//!   session ([`Entries::unjudged`]). Neither is passed over, and neither
//!   closes more than it could concern without the user being told.
//! - **Plain files, and one seal over the list of the marks.** The seals
//!   of the store hold 300 entries in all (`crate::seal::MAX_SEALS`);
//!   these entries are more. An entry that somebody puts there only
//!   closes more. One that somebody removes is missed by the seal over
//!   the list of the marked sessions (`super::vouch`), with a vault;
//!   without one it takes its mark with it, the stated limit.

use std::collections::BTreeMap;

use mimir_proto::IsolatedHow;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::open_sessions::is_sound_key;
use crate::store::{Store, StoreError};

/// The kind of the entries in the store.
pub const KIND: &str = "isolated_pane";
/// The most entries that are kept. Beyond, the oldest go that mark no
/// session any more ([`Entries::to_prune`]).
pub const MAX_ENTRIES: usize = 2000;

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
    /// Entries were let go (there were more than [`MAX_ENTRIES`]): the
    /// ones that are left are not everything that was.
    pub pruned: bool,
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

/// One time span in which a pane was isolated, as it counts for "was a
/// pane of this machine isolated then": the one rule of when an isolation
/// has an end.
///
/// A lift ends it. A pane that went while it was isolated ended it only
/// if the pane was held in no session (its program ended with it), or
/// once Mimir learned that its session is over; held in a session that
/// runs on, it is isolated still, and the agent in it goes on writing.
pub fn interval_of(entry: &PaneEntry) -> Interval {
    let end = match entry.ended {
        Some(Ended::Lifted) => entry.until_ms,
        Some(Ended::Gone) if entry.held_in.is_none() => entry.until_ms,
        _ => entry.session_over_ms,
    };
    Interval {
        since_ms: entry.since_ms,
        until_ms: end,
    }
}

/// Reads the entries of a store. An error only where the kind cannot be
/// listed at all.
pub fn read(store: &Store) -> Result<Entries, StoreError> {
    let listing = store.list::<Value>(KIND)?;
    let mut entries = Entries {
        unjudged: u32::try_from(listing.damaged.len()).unwrap_or(u32::MAX),
        // An entry that went left its note: what was is not whole.
        pruned: listing.entries.iter().any(|found| found.deleted.is_some()),
        ..Entries::default()
    };
    for found in listing.live() {
        let Some(value) = &found.value else {
            continue;
        };
        match serde_json::from_value::<PaneEntry>(value.clone()) {
            Ok(entry) if entry.is_sound() => entries.kept.push(Kept {
                id: found.id.clone(),
                modified: found.modified,
                device: found.device.clone(),
                entry,
            }),
            // It does not read, or its names are none of Mimir's: what it
            // names is still closed, if it names a session at all.
            _ => match named_in(value) {
                Some(session) => entries.half_read.push(session),
                None => entries.unjudged = entries.unjudged.saturating_add(1),
            },
        }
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
    /// The entries that still mark this session, oldest first.
    fn of(&self, profile: Option<&str>, held_in: &str) -> Vec<&Kept> {
        let mut found: Vec<&Kept> = self
            .kept
            .iter()
            .filter(|kept| kept.entry.marks())
            .filter(|kept| kept.entry.profile.as_deref() == profile)
            .filter(|kept| kept.entry.held_in.as_deref() == Some(held_in))
            .collect();
        // On a tie the one that stood comes last: the reading that keeps
        // more back.
        found.sort_by_key(|kept| (kept.entry.since_ms, kept.entry.stood()));
        found
    }

    fn half_reads(&self, profile: Option<&str>, held_in: &str) -> bool {
        self.half_read
            .iter()
            .any(|(of, name)| of.as_deref() == profile && name == held_in)
    }

    /// Whether a pane ran isolated in this session, as far as the entries
    /// that read say. For the page; who decides what a client may read
    /// asks [`Entries::closes`].
    pub fn ran_isolated(&self, profile: Option<&str>, held_in: &str) -> bool {
        !self.of(profile, held_in).is_empty() || self.half_reads(profile, held_in)
    }

    /// Whether a pane that enters this session begins closed to clients: a
    /// pane ran isolated in it, or an entry that cannot be placed could be
    /// its own.
    pub fn closes(&self, profile: Option<&str>, held_in: &str) -> bool {
        self.unjudged > 0 || self.ran_isolated(profile, held_in)
    }

    /// The newest entry that marks this session.
    pub fn newest(&self, profile: Option<&str>, held_in: &str) -> Option<&Kept> {
        self.of(profile, held_in).last().copied()
    }

    /// Whether the isolation of this session stood when a pane showed it
    /// last: a pane that enters it begins isolated.
    pub fn stood(&self, profile: Option<&str>, held_in: &str) -> bool {
        self.half_reads(profile, held_in)
            || self
                .newest(profile, held_in)
                .is_some_and(|kept| kept.entry.stood())
    }

    /// The times panes of one profile were isolated ([`interval_of`]),
    /// oldest first: `profile` is its id, `None` for panes without one.
    /// Entries whose session is over count as well: this is what was.
    /// Which profiles are one machine is not said here
    /// (`Request::IsolatedPanes`).
    pub fn intervals(&self, profile: Option<&str>) -> Vec<Interval> {
        let mut intervals: Vec<Interval> = self
            .kept
            .iter()
            .filter(|kept| kept.entry.profile.as_deref() == profile)
            .map(|kept| interval_of(&kept.entry))
            .collect();
        intervals.sort_by_key(|interval| interval.since_ms);
        intervals
    }

    /// The ids of the entries that go when there are more than `most`: the
    /// oldest that have ended and mark no session (their pane had none, or
    /// the session is over). Never one that marks a session, never one
    /// that stands.
    pub fn to_prune(&self, most: usize) -> Vec<String> {
        let over = self.kept.len().saturating_sub(most);
        let mut done: Vec<&Kept> = self
            .kept
            .iter()
            .filter(|kept| kept.entry.until_ms.is_some() && !kept.entry.marks())
            .collect();
        done.sort_by_key(|kept| kept.entry.since_ms);
        done.into_iter()
            .take(over)
            .map(|kept| kept.id.clone())
            .collect()
    }

    /// The same entries with those of `here` in the place of the ones
    /// with their ids, and added where there is none: what this run wrote
    /// counts whether or not the disk took it.
    pub(super) fn with(mut self, here: &BTreeMap<String, PaneEntry>) -> Self {
        for (id, entry) in here {
            match self.kept.iter_mut().find(|kept| kept.id == *id) {
                Some(kept) => kept.entry = entry.clone(),
                None => self.kept.push(Kept {
                    id: id.clone(),
                    modified: entry.until_ms.unwrap_or(entry.since_ms),
                    device: String::new(),
                    entry: entry.clone(),
                }),
            }
        }
        self
    }
}
