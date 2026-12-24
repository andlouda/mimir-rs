//! The record of the panes that ran isolated, and how the sessions of
//! that time are recognised later (`docs/SPEC.md`, "Vermerk: lief
//! isoliert").
//!
//! A session file stays when its isolated pane goes. So that a client of
//! the control interface can be told the earlier sessions of a machine one
//! by one without reaching what was said in isolation, two things are
//! kept, in two places:
//!
//! - **That a pane runs or ran isolated**: one entry of the store per pane
//!   ([`pane_records`]), for the user to read, also with a locked vault.
//!   Nothing from the pane is in it.
//! - **By what its sessions are recognised**: fingerprints, in the vault
//!   and nowhere else, in pieces of a fixed size ([`marks`]). A
//!   fingerprint is the first 16 bytes of HMAC-SHA-256 under a key of its
//!   own over a message in a fixed form with a length before every part
//!   ([`message`]): the machine, the name of the project directory, the id
//!   of the session. Without the key nothing can be told from one and none
//!   can be made.
//!
//! - **Nothing is guessed.** Where the marks cannot be read, are full, or
//!   something is still owed to them, nothing is known ([`Unknown`], with
//!   why): whoever asks for a client then tells it nothing.
//! - **Nothing is lost while the vault is locked** (finding R3-H1). What
//!   is to be marked is collected for this run ([`IsolatedRecords::owe`]):
//!   merged, never replaced, written as soon as the vault takes it, and
//!   struck only once it is written. Beyond the run the entry of the pane
//!   carries it, without data of the pane: it stays unresolved, and an
//!   unresolved entry that no pane of the run stands for keeps the
//!   sessions of its machine from clients until the core has marked what
//!   changed there ([`IsolatedRecords::resolve`]).
//! - **Only the user lifts a mark** ([`IsolatedRecords::lift`]).

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use mimir_proto::{IsolatedPaneRecord, MarksUnknown};

use crate::secrets::{hex, hmac_sha256, Layout, Secret, SecretError, SecretId, Vault, VaultState};
use crate::store::Store;

pub mod marks;
pub mod pane_records;

pub use marks::{HEAD_NAME, KEY_NAME};
pub use pane_records::{Open, PaneEntry, KIND};

use marks::Mark;

/// What every fingerprint is bound to, first in its message.
const BOUND_TO: &[u8] = b"mimir isolated session 2";
/// How many bytes of the HMAC a fingerprint keeps. With at most
/// [`marks::MAX_MARKS`] marks another session meets one of them with a
/// chance below 2 to the power of -112, and a hit would only hide more.
const FINGERPRINT_BYTES: usize = 16;
/// The most sessions that wait to be marked in one run. Beyond, the run
/// says "owed" for good: nothing is dropped without a word.
pub const MAX_OWED: usize = 20_000;

/// The vault as the marks use it. [`Vault`] is the one of a run; tests of
/// the pieces have their own.
pub trait RecordsVault: Send + Sync {
    /// Why the marks cannot be asked of this vault right now: it is not
    /// set up, it is locked, or it is not of the format whose sealed index
    /// tells an entry that was deleted from one that was never there
    /// (finding R3-M3). `None`: it can be asked.
    fn why_not(&self) -> Option<MarksUnknown>;
    /// A secret of the vault, `None` if it keeps none of that name. Never
    /// counts as a use of the vault.
    fn get(&self, id: &SecretId) -> Result<Option<Secret>, SecretError>;
    /// Keeps a secret in the vault, in the place of the one there. Never
    /// counts as a use of the vault.
    fn put(&self, id: &SecretId, secret: &Secret) -> Result<(), SecretError>;
}

impl RecordsVault for Vault {
    fn why_not(&self) -> Option<MarksUnknown> {
        match self.state() {
            VaultState::NotSetUp => Some(MarksUnknown::NoVault),
            VaultState::Locked => Some(MarksUnknown::VaultLocked),
            VaultState::Unlocked => match self.layout() {
                Ok(Layout::Current) => None,
                // Format 1 or 2: a head of the marks that was deleted
                // would read as "none yet".
                Ok(Layout::Old) => Some(MarksUnknown::NotTakenOver),
                Ok(Layout::NotSetUp) => Some(MarksUnknown::NoVault),
                Err(_) => Some(MarksUnknown::Damaged),
            },
        }
    }

    fn get(&self, id: &SecretId) -> Result<Option<Secret>, SecretError> {
        self.get_quietly(id)
    }

    fn put(&self, id: &SecretId, secret: &Secret) -> Result<(), SecretError> {
        self.put_quietly(id, secret)
    }
}

/// Why nothing can be said of which sessions ran isolated. Never a reason
/// to tell a client more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unknown(pub MarksUnknown);

/// A session, named by its machine (`None`: this one, else the id of a
/// profile), the name of its project directory and its id. Held in memory
/// only: nothing of it is ever written but its fingerprint.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SessionRef {
    pub profile: Option<String>,
    pub project: String,
    pub session: String,
}

/// What is known of the sessions that ran isolated, read once.
pub struct Known {
    key: Secret,
    fingerprints: BTreeSet<String>,
    /// The machines with an entry that is not resolved and that no pane
    /// of this run stands for.
    open_on: Vec<Option<String>>,
}

impl Known {
    /// Whether this session ran in an isolated pane, by its fingerprint.
    pub fn marks(&self, profile: Option<&str>, project: &str, session: &str) -> bool {
        let print = fingerprint(self.key.expose(), profile, project, session);
        self.fingerprints.contains(&print)
    }

    /// Whether something of an earlier isolation on this machine is not in
    /// the marks yet: then nothing of the machine is a client's to know.
    pub fn owed_on(&self, profile: Option<&str>) -> bool {
        self.open_on.iter().any(|open| open.as_deref() == profile)
    }
}

/// The message a fingerprint is made over: [`BOUND_TO`], then every part
/// with its length before it, the machine marked as this one (0) or a
/// profile (1) so that no profile can be called like this machine.
fn message(profile: Option<&str>, project: &str, session: &str) -> Vec<u8> {
    let mut message = Vec::new();
    let mut part = |bytes: &[u8]| {
        message.extend_from_slice(&(bytes.len() as u64).to_be_bytes());
        message.extend_from_slice(bytes);
    };
    part(BOUND_TO);
    match profile {
        None => part(&[0]),
        Some(profile) => {
            part(&[1]);
            part(profile.as_bytes());
        }
    }
    part(project.as_bytes());
    part(session.as_bytes());
    message
}

/// The fingerprint of a session under a key, in hex.
fn fingerprint(key: &[u8], profile: Option<&str>, project: &str, session: &str) -> String {
    let print = hmac_sha256(key, &message(profile, project, session));
    hex(&print[..FINGERPRINT_BYTES])
}

/// What a run keeps in mind.
#[derive(Default)]
struct Inner {
    /// The sessions that are to be marked and are not in the vault yet,
    /// each with the id of the entry of its pane (empty where none was
    /// written).
    owed: BTreeSet<(SessionRef, String)>,
    /// More was owed than [`MAX_OWED`]: for the rest of the run nothing is
    /// known.
    overflowed: bool,
    /// The entries that are not resolved and that no pane of this run
    /// stands for; `None` until they were read from the store, once. One
    /// that was seen stays here until this run resolves it, whatever
    /// becomes of its file.
    open: Option<Vec<Open>>,
    /// The ids of the entries of the panes this run watches.
    watched: BTreeSet<String>,
}

/// The records of a run.
pub struct IsolatedRecords {
    vault: Option<Arc<dyn RecordsVault>>,
    store: Option<Arc<Store>>,
    seen: marks::Seen,
    inner: Mutex<Inner>,
}

impl IsolatedRecords {
    /// `vault` is the vault of the run, if it has a place for one; without
    /// one nothing is ever known. `store` is where the entries of the
    /// panes go; without one none is written.
    pub fn new(vault: Option<Arc<dyn RecordsVault>>, store: Option<Arc<Store>>) -> Self {
        Self {
            vault,
            store,
            seen: marks::Seen::default(),
            inner: Mutex::new(Inner::default()),
        }
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn vault(&self) -> Result<&dyn RecordsVault, MarksUnknown> {
        self.vault.as_deref().ok_or(MarksUnknown::NoVault)
    }

    /// Whether the vault can be asked for the marks right now. Reads
    /// nothing.
    pub fn can_mark(&self) -> bool {
        self.vault().is_ok_and(|vault| vault.why_not().is_none())
    }

    /// The key of the fingerprints, where the vault gives it now.
    fn key(&self) -> Option<Secret> {
        let read = marks::read(self.vault().ok()?, &self.seen, true).ok()?;
        Some(read.key)
    }

    /// Writes the entry of a pane that is isolated from now on, and gives
    /// its id. `None` without a store, or if the store did not take it:
    /// then the pane is watched without an entry. Blocking.
    pub fn began(
        &self,
        pane: u64,
        held_in: Option<String>,
        profile: Option<String>,
        since_ms: u64,
    ) -> Option<String> {
        let store = self.store.as_ref()?;
        let id = Store::new_id().ok()?;
        let entry = PaneEntry {
            pane,
            held_in,
            profile,
            since_ms,
            until_ms: None,
            lifted_ms: None,
            baseline_ms: None,
            resolved: false,
            seal: None,
        };
        let key = self.key();
        if !pane_records::put(store, &id, entry, key.as_ref().map(Secret::expose)) {
            return None;
        }
        self.inner().watched.insert(id.clone());
        pane_records::prune(store);
        Some(id)
    }

    /// Changes the entry of a pane and writes it with its seal, where
    /// there is a key. Blocking.
    fn change(&self, id: &str, change: impl FnOnce(&mut PaneEntry)) -> Option<PaneEntry> {
        let store = self.store.as_ref()?;
        let mut entry = pane_records::get(store, id)?;
        change(&mut entry);
        let key = self.key();
        let key = key.as_ref().map(Secret::expose);
        pane_records::put(store, id, entry.clone(), key).then_some(entry)
    }

    /// Notes up to which time of its machine everything that changed
    /// during the isolation of a pane is in the marks. Blocking.
    pub fn advance(&self, id: &str, baseline_ms: u64) {
        self.change(id, |entry| entry.baseline_ms = Some(baseline_ms));
    }

    /// Notes that the isolation of a pane ended: lifted, or the pane went.
    /// `resolved`: everything of it is in the marks. Where it is not, the
    /// entry stays open and keeps the sessions of its machine from
    /// clients until [`IsolatedRecords::resolve`]. Blocking.
    pub fn ended(
        &self,
        id: &str,
        pane: u64,
        profile: Option<String>,
        until_ms: u64,
        resolved: bool,
    ) {
        let written = self.change(id, |entry| {
            entry.until_ms = Some(until_ms);
            entry.resolved = resolved;
        });
        let mut inner = self.inner();
        inner.watched.remove(id);
        if !resolved {
            // Also where the entry could not be written: this run knows.
            let open = Open {
                id: id.to_owned(),
                pane,
                profile,
                baseline_ms: written.and_then(|entry| entry.baseline_ms),
            };
            self.open_of(&mut inner).push(open);
        }
    }

    /// The open entries of earlier isolations, read from the store the
    /// first time and kept from then on.
    fn open_of<'a>(&self, inner: &'a mut Inner) -> &'a mut Vec<Open> {
        let watched = inner.watched.clone();
        inner.open.get_or_insert_with(|| {
            let store = self.store.as_deref();
            let mut open = store.map(pane_records::open).unwrap_or_default();
            open.retain(|entry| !watched.contains(&entry.id));
            open
        })
    }

    /// The entries that are not resolved and that no pane of this run
    /// stands for. Blocking the first time.
    pub fn open_entries(&self) -> Vec<Open> {
        let mut inner = self.inner();
        self.open_of(&mut inner).clone()
    }

    /// Takes in sessions that are to be marked, each with the id of the
    /// entry of its pane, and writes into the vault what it takes. What it
    /// does not take stays owed and is tried again with the next call:
    /// nothing that was taken in here is dropped before it is written.
    /// Blocking.
    pub fn owe(&self, sessions: Vec<(SessionRef, String)>) -> Result<(), Unknown> {
        {
            let mut inner = self.inner();
            for session in sessions {
                if inner.owed.len() >= MAX_OWED && !inner.owed.contains(&session) {
                    inner.overflowed = true;
                    continue;
                }
                inner.owed.insert(session);
            }
        }
        self.settle()
    }

    /// Writes what is owed, if the vault takes it, and strikes exactly
    /// what was written. The vault is asked without the run's own lock
    /// held, so that nobody waits behind a slow vault (finding R3-L10).
    /// Blocking.
    pub fn settle(&self) -> Result<(), Unknown> {
        let (owed, overflowed) = {
            let inner = self.inner();
            (inner.owed.clone(), inner.overflowed)
        };
        if !owed.is_empty() {
            let vault = self.vault().map_err(Unknown)?;
            let mut read = marks::read(vault, &self.seen, true).map_err(Unknown)?;
            let key = read.key.expose().to_vec();
            let marks: BTreeSet<Mark> = owed
                .iter()
                .map(|(session, record)| Mark {
                    f: fingerprint(
                        &key,
                        session.profile.as_deref(),
                        &session.project,
                        &session.session,
                    ),
                    r: record.clone(),
                })
                .collect();
            marks::add(vault, &self.seen, &mut read, &marks).map_err(Unknown)?;
            let mut inner = self.inner();
            inner.owed.retain(|session| !owed.contains(session));
        }
        if overflowed || !self.inner().owed.is_empty() {
            return Err(Unknown(MarksUnknown::Owed));
        }
        Ok(())
    }

    /// What is known of the sessions that ran isolated, with everything of
    /// this run written first. Never `Ok` while something is owed.
    /// Blocking.
    pub fn known(&self) -> Result<Known, Unknown> {
        self.settle()?;
        let vault = self.vault().map_err(Unknown)?;
        let read = marks::read(vault, &self.seen, false).map_err(Unknown)?;
        let open_on = self
            .open_entries()
            .into_iter()
            .map(|open| open.profile)
            .collect();
        Ok(Known {
            fingerprints: read.fingerprints(),
            key: read.key,
            open_on,
        })
    }

    /// Resolves an open entry of an earlier isolation: marks these
    /// sessions of its machine and, once they are written, says in the
    /// entry that everything of it is in the marks. `false` if the vault
    /// did not take them: the entry stays open. Blocking.
    pub fn resolve(&self, id: &str, sessions: Vec<SessionRef>) -> bool {
        let owed = sessions
            .into_iter()
            .map(|session| (session, id.to_owned()))
            .collect();
        if self.owe(owed).is_err() {
            return false;
        }
        self.change(id, |entry| entry.resolved = true);
        let mut inner = self.inner();
        self.open_of(&mut inner).retain(|open| open.id != id);
        true
    }

    /// The entries of the panes as the user reads them, and whether there
    /// are more. Also with a locked vault; no seal is said to hold then.
    /// Blocking.
    pub fn shown(&self) -> (Vec<IsolatedPaneRecord>, bool) {
        let Some(store) = self.store.as_ref() else {
            return (Vec::new(), false);
        };
        // Without making a key: looking makes nothing.
        let key = self
            .vault()
            .ok()
            .and_then(|vault| marks::read(vault, &self.seen, false).ok())
            .map(|read| read.key);
        pane_records::shown(store, key.as_ref().map(Secret::expose))
    }

    /// Whether this session carries a mark, in the vault or owed to it.
    /// Blocking.
    pub fn has_mark(
        &self,
        profile: Option<&str>,
        project: &str,
        session: &str,
    ) -> Result<bool, Unknown> {
        let named = |owed: &SessionRef| {
            owed.profile.as_deref() == profile && owed.project == project && owed.session == session
        };
        if self.inner().owed.iter().any(|(owed, _)| named(owed)) {
            return Ok(true);
        }
        let vault = self.vault().map_err(Unknown)?;
        let read = marks::read(vault, &self.seen, false).map_err(Unknown)?;
        let print = fingerprint(read.key.expose(), profile, project, session);
        Ok(read.fingerprints().contains(&print))
    }

    /// Lifts the mark of one session, on the user's word: its fingerprint
    /// goes from the marks, and the entries of the panes it came from note
    /// when. `Ok(false)` if it had none. A session that is still owed a
    /// mark of this run loses that too. Blocking.
    pub fn lift(
        &self,
        profile: Option<&str>,
        project: &str,
        session: &str,
        at_ms: u64,
    ) -> Result<bool, Unknown> {
        let vault = self.vault().map_err(Unknown)?;
        let mut read = marks::read(vault, &self.seen, false).map_err(Unknown)?;
        let print = fingerprint(read.key.expose(), profile, project, session);
        let from = marks::remove(vault, &self.seen, &mut read, &print).map_err(Unknown)?;
        let named = |owed: &SessionRef| {
            owed.profile.as_deref() == profile && owed.project == project && owed.session == session
        };
        let was_owed = {
            let mut inner = self.inner();
            let before = inner.owed.len();
            inner.owed.retain(|(owed, _)| !named(owed));
            inner.owed.len() != before
        };
        let Some(from) = from else {
            return Ok(was_owed);
        };
        for id in from {
            self.change(&id, |entry| entry.lifted_ms = Some(at_ms));
        }
        Ok(true)
    }
}

#[cfg(test)]
#[path = "isolated_panes_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "isolated_panes/vault_tests.rs"]
mod vault_tests;
