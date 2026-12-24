//! Which pane runs isolated, written down, and what follows from it for a
//! pane that enters a session later (`docs/SPEC.md`, "Isolation: was über
//! ein Terminal hinaus gilt", finding I1 of the audit of the isolation).
//!
//! The mark "closed to clients" lived in the terminal of a pane
//! (`mimir_term::Terminal::close_to_clients`) and died with it: a pane
//! that came back into its session after a dropped connection, after a
//! detach, after a restart, got a new terminal, tmux filled it with its
//! whole history, and a client read what the pane had shown while it was
//! isolated. The mark belongs to the **session**. This module keeps it
//! there, and is the one place that says how a pane begins that enters a
//! session:
//!
//! - **An entry for every pane that runs isolated** (kind [`KIND`], one
//!   entry for each time): the pane as Mimir numbers it, the session it is
//!   held in, the profile of its host, since when, until when, and by whom
//!   it was lifted ([`IsolatedPane`]). **Nothing out of the pane**: no
//!   title, no directory, no program, no line, no key. The names of the
//!   fields are those of the record in the vault (`sessions/isolated-panes`,
//!   `PaneRecord` of the earlier sessions): this entry is its plain copy
//!   for a run without an open vault, and the record in the vault is the
//!   sealed witness ([`Sealed`]).
//! - **A session a pane ran isolated in is marked for as long as it
//!   exists.** A pane that enters it begins with everything up to that
//!   moment closed to clients ([`ClosedSessions::begins_closed`]). Lifting
//!   an isolation writes when and by whom; it never takes a mark away, and
//!   nothing else does.
//! - **A failure closes.** Entries that cannot be listed, one entry of the
//!   kind that does not read, a vault that is locked or missing, a record
//!   in it that does not open: every pane that enters a session begins
//!   closed. Only a Mimir without a vault goes by the plain entries alone,
//!   the limit every entry without a seal has.
//! - **Whether the isolation still stood** is said by the newest entry of
//!   a session: without an end, a pane that enters it begins isolated as
//!   well ([`ClosedSessions::begins_isolated`]), on this machine too.
//!
//! What this run was told counts at once, from memory, whether or not the
//! disk took it; the disk is for the next pane of another run.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::open_sessions::is_sound_key;
use crate::secrets::{SecretId, Vault, VaultState};
use crate::store::Store;
use crate::vault_seen::VaultSeen;

/// The kind of the entries in the store.
pub const KIND: &str = "isolated_pane";
/// The name of the record of the panes that ran isolated in the vault, as
/// the earlier sessions keep it (`isolated_panes::RECORDS_NAME`).
const RECORDS_NAME: &str = "sessions/isolated-panes";
/// The version of that record this module reads. Another is not read: it
/// counts as one that does not open.
const RECORDS_VERSION: u32 = 1;
/// By whom an isolation was lifted: only the user does.
const BY_USER: &str = "user";

/// One pane that ran isolated, as it is written. Exactly these fields: see
/// the top of this file for what has no place here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IsolatedPane {
    /// The number of the pane.
    pub pane: u64,
    /// The session the pane is held in, by the name Mimir gave it; `None`
    /// for a pane without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_in: Option<String>,
    /// The id of the profile of its host; `None` for this machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Since when it was isolated, in milliseconds since the Unix epoch.
    pub since_ms: u64,
    /// When the user lifted the isolation; `None` while it stands, and for
    /// a pane that went while it stood.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_ms: Option<u64>,
    /// By whom it was lifted: `user`. `None` while it stands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}

impl IsolatedPane {
    /// Whether the entry can be one of Mimir's: a session and a profile as
    /// Mimir names them, an end only with who ended it.
    fn is_sound(&self) -> bool {
        let named = match (&self.profile, &self.held_in) {
            (profile, Some(session)) => is_sound_key(profile.as_deref(), session),
            (Some(profile), None) => is_sound_key(Some(profile.as_str()), "none"),
            (None, None) => true,
        };
        let ended = match (&self.until_ms, &self.by) {
            (None, None) => true,
            (Some(_), Some(by)) => by == BY_USER,
            _ => false,
        };
        named && ended
    }

    /// The session of the entry, if its pane was held in one.
    fn key(&self) -> Option<Key> {
        Some((self.profile.clone(), self.held_in.clone()?))
    }
}

/// A session: the id of the profile of its host (`None` for this machine)
/// and its name.
type Key = (Option<String>, String);

/// What the vault says of the sessions panes ran isolated in.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Sealed {
    /// No vault is set up and none was seen: the plain entries decide.
    NoVault,
    /// There is a vault, and what it keeps cannot be read now: it is
    /// locked or missing, or its record does not open. Every session
    /// counts as marked.
    Unknown,
    /// The sessions the record in the vault names.
    Known(BTreeSet<Key>),
}

/// The record in the vault, as far as it is read here: the session and the
/// profile of each pane. Every other field is passed over.
#[derive(Deserialize)]
struct KeptRecords {
    version: u32,
    #[serde(default)]
    panes: Vec<KeptPane>,
}

#[derive(Deserialize)]
struct KeptPane {
    #[serde(default)]
    held_in: Option<String>,
    #[serde(default)]
    profile: Option<String>,
}

/// The sessions a record of the vault names; `None` for what is no record
/// of the version this module reads.
fn sessions_of_record(bytes: &[u8]) -> Option<BTreeSet<Key>> {
    let kept: KeptRecords = serde_json::from_slice(bytes).ok()?;
    if kept.version != RECORDS_VERSION {
        return None;
    }
    Some(
        kept.panes
            .into_iter()
            .filter_map(|pane| Some((pane.profile, pane.held_in?)))
            .collect(),
    )
}

/// What the entries on the disk say, read as a whole.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct OnDisk {
    /// The sessions a pane ran isolated in.
    ran: BTreeSet<Key>,
    /// Of those, the ones whose newest entry has no end.
    standing: BTreeSet<Key>,
}

/// An isolation that stands in this run.
#[derive(Debug, Clone)]
struct Period {
    /// The id of its entry; `None` where the system gave none: then
    /// nothing of it is written.
    id: Option<String>,
    entry: IsolatedPane,
}

#[derive(Debug)]
struct Known {
    /// What the disk said when it was last read; `None` where it could not
    /// be read as a whole: every session counts as marked then.
    disk: Option<OnDisk>,
    sealed: Sealed,
    /// The sessions a pane ran isolated in, in this run.
    ran_here: BTreeSet<Key>,
    /// Of those, the ones whose isolation was not lifted since.
    standing_here: BTreeSet<Key>,
    /// The sessions whose isolation the user lifted in this run, after
    /// what the disk said.
    lifted_here: BTreeSet<Key>,
    /// The panes that are isolated right now.
    now: HashMap<u64, Period>,
}

/// What is to be written for a change: the id of the entry and the entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ToWrite {
    id: String,
    entry: IsolatedPane,
}

/// The sessions panes ran isolated in. Cheap to clone; every clone is the
/// same.
#[derive(Clone)]
pub(crate) struct ClosedSessions {
    store: Option<Arc<Store>>,
    /// Whether the core has a place for data at all. Without one (tests,
    /// embedders) nothing is kept and nothing is unknown.
    has_place: bool,
    vault: Option<Arc<Vault>>,
    vault_seen: VaultSeen,
    known: Arc<Mutex<Known>>,
}

impl ClosedSessions {
    /// Opens the entries below the data directory of the core and reads
    /// them once. `vault` is the vault of the run, `vault_seen` its latch.
    pub(crate) fn open(
        data: Option<&Path>,
        vault: Option<Arc<Vault>>,
        vault_seen: VaultSeen,
    ) -> Self {
        let store = data
            .and_then(|directory| Store::open(directory).ok())
            .map(Arc::new);
        let sessions = Self {
            store,
            has_place: data.is_some(),
            vault,
            vault_seen,
            known: Arc::new(Mutex::new(Known {
                disk: None,
                sealed: Sealed::Unknown,
                ran_here: BTreeSet::new(),
                standing_here: BTreeSet::new(),
                lifted_here: BTreeSet::new(),
                now: HashMap::new(),
            })),
        };
        sessions.refresh();
        sessions
    }

    fn known(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reads the entries and the record of the vault again. Reads the
    /// disk: not for the core's own task, but for the start.
    pub(crate) fn refresh(&self) {
        let disk = self.read_disk();
        let sealed = self.read_sealed();
        let mut known = self.known();
        // What the disk says now includes what this run lifted before.
        if disk.is_some() {
            known.lifted_here.clear();
        }
        known.disk = disk;
        known.sealed = sealed;
    }

    /// The entries as a whole; `None` where they cannot be listed, where
    /// one file of the kind does not read as an entry, or where one reads
    /// and cannot be Mimir's.
    fn read_disk(&self) -> Option<OnDisk> {
        let Some(store) = &self.store else {
            // No place for data: nothing was ever kept. A place that does
            // not open is another matter.
            return (!self.has_place).then(OnDisk::default);
        };
        let listing = store.list::<IsolatedPane>(KIND).ok()?;
        if !listing.damaged.is_empty() {
            return None;
        }
        // For each session its newest entry: whether the isolation stands.
        let mut newest: BTreeMap<Key, (u64, bool)> = BTreeMap::new();
        for entry in listing.live() {
            let value = entry.value.as_ref().filter(|value| value.is_sound())?;
            let Some(key) = value.key() else {
                continue;
            };
            let stands = value.until_ms.is_none();
            let latest = newest.entry(key).or_insert((value.since_ms, stands));
            // On a tie the one that stands wins: the reading that keeps
            // more back.
            if value.since_ms > latest.0 || (value.since_ms == latest.0 && stands) {
                *latest = (value.since_ms, stands);
            }
        }
        let standing = newest
            .iter()
            .filter(|(_, (_, stands))| *stands)
            .map(|(key, _)| key.clone())
            .collect();
        Some(OnDisk {
            ran: newest.into_keys().collect(),
            standing,
        })
    }

    /// What the vault says, read now.
    fn read_sealed(&self) -> Sealed {
        let Some(vault) = &self.vault else {
            return Sealed::NoVault;
        };
        let state = vault.state();
        if !self.vault_seen.counts(state) {
            return Sealed::NoVault;
        }
        if state != VaultState::Unlocked {
            return Sealed::Unknown;
        }
        let Some(id) = SecretId::new(RECORDS_NAME) else {
            return Sealed::Unknown;
        };
        match vault.get_quietly(&id) {
            // No pane ran isolated yet while the vault was open.
            Ok(None) => Sealed::Known(BTreeSet::new()),
            Ok(Some(record)) => {
                sessions_of_record(record.expose()).map_or(Sealed::Unknown, Sealed::Known)
            }
            Err(_) => Sealed::Unknown,
        }
    }

    /// Whether a pane that enters this session begins with everything up
    /// to that moment closed to clients. From memory: never waits.
    pub(crate) fn begins_closed(&self, profile: Option<&str>, session: &str) -> bool {
        let key = (profile.map(str::to_owned), session.to_owned());
        let known = self.known();
        if known.ran_here.contains(&key) {
            return true;
        }
        let on_disk = known
            .disk
            .as_ref()
            .is_none_or(|disk| disk.ran.contains(&key));
        let in_vault = match &known.sealed {
            Sealed::NoVault => false,
            Sealed::Unknown => true,
            Sealed::Known(sessions) => sessions.contains(&key),
        };
        on_disk || in_vault
    }

    /// Whether a pane that enters this session begins isolated: the
    /// isolation of the pane that showed it last was never lifted, or
    /// nobody can say. From memory: never waits.
    pub(crate) fn begins_isolated(&self, profile: Option<&str>, session: &str) -> bool {
        let key = (profile.map(str::to_owned), session.to_owned());
        let known = self.known();
        if known.standing_here.contains(&key) {
            return true;
        }
        match &known.disk {
            None => true,
            Some(disk) => disk.standing.contains(&key) && !known.lifted_here.contains(&key),
        }
    }

    /// Notes that a pane is isolated (`isolated`) or that the user lifted
    /// its isolation, at `now_ms`. `held_in` and `profile` name the session
    /// the pane is held in. Counts from this moment on; what is to be
    /// written for it comes back, for [`ClosedSessions::write`] away from
    /// the core. `None` where nothing changed or nothing can be written.
    pub(crate) fn note(
        &self,
        pane: u64,
        held_in: Option<String>,
        profile: Option<String>,
        isolated: bool,
        now_ms: u64,
    ) -> Option<ToWrite> {
        let mut known = self.known();
        if !isolated {
            let mut period = known.now.remove(&pane)?;
            period.entry.until_ms = Some(now_ms);
            period.entry.by = Some(BY_USER.to_owned());
            if let Some(key) = period.entry.key() {
                known.standing_here.remove(&key);
                known.lifted_here.insert(key);
            }
            let id = period.id?;
            return Some(ToWrite {
                id,
                entry: period.entry,
            });
        }
        let key = held_in.clone().map(|session| (profile.clone(), session));
        if let Some(key) = &key {
            known.ran_here.insert(key.clone());
            known.standing_here.insert(key.clone());
            known.lifted_here.remove(key);
        }
        if let Some(period) = known.now.get_mut(&pane) {
            // Told twice: only a session it has entered since is new.
            if period.entry.held_in == held_in && period.entry.profile == profile {
                return None;
            }
            period.entry.held_in = held_in;
            period.entry.profile = profile;
            let id = period.id.clone()?;
            return Some(ToWrite {
                id,
                entry: period.entry.clone(),
            });
        }
        let entry = IsolatedPane {
            pane,
            held_in,
            profile,
            since_ms: now_ms,
            until_ms: None,
            by: None,
        };
        let id = Store::new_id().ok();
        known.now.insert(
            pane,
            Period {
                id: id.clone(),
                entry: entry.clone(),
            },
        );
        Some(ToWrite { id: id?, entry })
    }

    /// A pane is gone. An isolation that stood stays written as standing:
    /// its session, if it goes on, is entered isolated.
    pub(crate) fn gone(&self, pane: u64) {
        self.known().now.remove(&pane);
    }

    /// The panes that are isolated right now, in the order of their
    /// numbers.
    pub(crate) fn isolated_now(&self) -> Vec<u64> {
        let mut panes: Vec<u64> = self.known().now.keys().copied().collect();
        panes.sort_unstable();
        panes
    }

    /// Writes an entry. `false` where it was not written: the mark then
    /// holds for this run alone, and whoever asked is told. Blocking.
    pub(crate) fn write(&self, change: &ToWrite) -> bool {
        match &self.store {
            Some(store) => store.put(KIND, &change.id, &change.entry).is_ok(),
            // Nothing is kept without a place for data, and nothing is
            // owed; a place that does not open owes the entry.
            None => !self.has_place,
        }
    }
}

#[cfg(test)]
#[path = "closed_sessions_tests.rs"]
mod tests;
