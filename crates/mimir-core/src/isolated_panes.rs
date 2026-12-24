//! The record of the panes that ran isolated, and how the sessions of
//! their agents are recognised later (`docs/SPEC.md`, "Vermerk: lief
//! isoliert").
//!
//! A session file stays when its isolated pane goes. So that a client of
//! the control interface can be told the earlier sessions of a machine one
//! by one, and resume one, without reaching what was said in isolation,
//! the core writes down which pane ran isolated, and keeps for each of
//! them the **fingerprints** of the sessions its agents wrote into.
//!
//! - **Nothing out of a pane is kept.** A record holds the pane as Mimir
//!   names it, its machine, its times and fingerprints ([`PaneRecord`]): no
//!   id of a session, no name of a project directory, no directory, nothing
//!   that was typed.
//! - **A fingerprint** is HMAC-SHA-256 under a key of its own
//!   ([`KEY_NAME`], 32 random bytes made on first need while the vault is
//!   open) over a message in a fixed form with a length before every part
//!   ([`message`]): the machine, the name of the project directory, the id
//!   of the session. Without the key nothing can be told from one and none
//!   can be made.
//! - **Kept in the vault** ([`RECORDS_NAME`]), like the marks of the record
//!   of the agents (`crate::record::ISOLATION_MARKS`): encrypted and
//!   authenticated, so no hand changes a record, and one of Mimir's own
//!   secrets (`crate::secrets::OWN_SECRETS`), so that one deleted is
//!   damaged and never "none yet". Reading and writing them is never a use
//!   of the vault.
//! - **Nothing is guessed.** Without the key (the vault is locked or not
//!   set up, or the key or the records do not read) nothing is known
//!   ([`Unknown`]): whoever asks for a client then tells it nothing.
//!   What could not be written is held in memory for this run and written
//!   at the next occasion ([`IsolatedRecords::note`]).
//! - **Only the user lifts a mark** ([`IsolatedRecords::lift`]); the record
//!   keeps when and by whom, and never which session it was.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::secrets::{hex, hmac_sha256, random, Secret, SecretError, SecretId, Vault, VaultState};

/// The name of the records in the vault.
pub const RECORDS_NAME: &str = "sessions/isolated-panes";
/// The name of the key of the fingerprints in the vault.
pub const KEY_NAME: &str = "sessions/isolated-key";
/// The version of the records as they are written. Another is not read.
const VERSION: u32 = 1;
/// What every fingerprint is bound to, first in its message.
const BOUND_TO: &[u8] = b"mimir isolated session 1";
/// The most panes that are kept one by one. Beyond, the oldest record that
/// has ended goes, and its fingerprints stay ([`Kept::older`]).
pub const MAX_RECORDS: usize = 4096;
/// The most fingerprints the records keep in all. Beyond, nothing more is
/// taken, and the vault says so by failing to keep it: a session not kept
/// stays among the ones that could not be written, and clients are told
/// nothing ([`Unknown`]).
pub const MAX_FINGERPRINTS: usize = 200_000;
/// By whom a mark was lifted: only the user does.
const BY_USER: &str = "user";

/// The vault as the records use it. [`Vault`] is the one of a run; tests
/// have their own.
pub trait RecordsVault: Send + Sync {
    /// Whether the key of the vault is in memory.
    fn is_open(&self) -> bool;
    /// A secret of the vault, `None` if it keeps none of that name. Never
    /// counts as a use of the vault.
    fn get(&self, id: &SecretId) -> Result<Option<Secret>, SecretError>;
    /// Keeps a secret in the vault, in the place of the one there. Never
    /// counts as a use of the vault.
    fn put(&self, id: &SecretId, secret: &Secret) -> Result<(), SecretError>;
}

impl RecordsVault for Vault {
    fn is_open(&self) -> bool {
        self.state() == VaultState::Unlocked
    }

    fn get(&self, id: &SecretId) -> Result<Option<Secret>, SecretError> {
        self.get_quietly(id)
    }

    fn put(&self, id: &SecretId, secret: &Secret) -> Result<(), SecretError> {
        self.put_quietly(id, secret)
    }
}

/// One pane that ran isolated. Exactly these fields: see the top of this
/// file for what has no place here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaneRecord {
    /// The id of the record: 32 characters of 0-9 and a-f, random.
    pub id: String,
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
    /// When the isolation ended: lifted, or the pane went. `None` while
    /// it stands, and for a pane that went while Mimir did not run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_ms: Option<u64>,
    /// When the record was changed last.
    pub changed_ms: u64,
    /// The device that changed it last.
    pub device: String,
    /// The fingerprints of the sessions its agents wrote into, in hex.
    pub fingerprints: Vec<String>,
    /// The marks the user lifted: when, and by whom. Never which.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lifted: Vec<Lifted>,
}

/// A mark that was lifted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lifted {
    pub at_ms: u64,
    pub by: String,
}

/// What the vault keeps under [`RECORDS_NAME`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Kept {
    version: u32,
    panes: Vec<PaneRecord>,
    /// The fingerprints of records that went because there were more than
    /// [`MAX_RECORDS`]: kept from clients as before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    older: Vec<String>,
}

impl Kept {
    fn count(&self) -> usize {
        let of_panes: usize = self.panes.iter().map(|pane| pane.fingerprints.len()).sum();
        of_panes + self.older.len()
    }

    /// Holds the records to [`MAX_RECORDS`]: the oldest that have ended go,
    /// their fingerprints stay.
    fn bound(&mut self) {
        while self.panes.len() > MAX_RECORDS {
            let oldest = self
                .panes
                .iter()
                .enumerate()
                .filter(|(_, pane)| pane.until_ms.is_some())
                .min_by_key(|(_, pane)| pane.changed_ms)
                .map(|(at, _)| at);
            let Some(at) = oldest else {
                break;
            };
            let gone = self.panes.remove(at);
            self.older.extend(gone.fingerprints);
        }
    }
}

/// A pane that is isolated right now, as the core tells it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IsolatedNow {
    pub pane: u64,
    pub held_in: Option<String>,
    pub profile: Option<String>,
    pub since_ms: u64,
    /// The session its agent writes into, where the core knows it: the
    /// name of the project directory and the id of the session.
    pub session: Option<(String, String)>,
}

/// Why nothing can be said of which sessions ran isolated: the vault is
/// locked or not there, its key or the records do not read, or something
/// of this run could not be written yet. Never a reason to tell a client
/// more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unknown;

/// What is known of the sessions that ran isolated, read once.
pub struct Known {
    key: Secret,
    fingerprints: BTreeSet<String>,
}

impl Known {
    /// Whether this session ran in an isolated pane, by its fingerprint.
    pub fn marks(&self, profile: Option<&str>, project: &str, session: &str) -> bool {
        let print = fingerprint(self.key.expose(), profile, project, session);
        self.fingerprints.contains(&print)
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
    hex(&print[..])
}

/// What of this run is not in the vault yet.
#[derive(Default)]
struct Pending {
    /// The panes as they were told last, each with its session if known.
    now: Vec<IsolatedNow>,
    /// Isolations that ended: pane, since when, when it ended.
    ended: Vec<(u64, u64, u64)>,
    /// What was written already, so that nothing is written twice: pane,
    /// since when, and the session (in memory only).
    written: BTreeSet<(u64, u64, Option<(String, String)>)>,
    /// Something above is not written.
    owed: bool,
}

/// The records of a run.
pub struct IsolatedRecords {
    vault: Option<Arc<dyn RecordsVault>>,
    /// The device that writes, as the store names it.
    device: String,
    pending: Mutex<Pending>,
}

impl IsolatedRecords {
    /// `vault` is the vault of the run, if it has a place for one; without
    /// one nothing is ever known ([`Unknown`]).
    pub fn new(vault: Option<Arc<dyn RecordsVault>>, device: String) -> Self {
        Self {
            vault,
            device,
            pending: Mutex::new(Pending::default()),
        }
    }

    fn pending(&self) -> MutexGuard<'_, Pending> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes in the panes that are isolated right now, each with the
    /// session of its agent where the core knows it, and writes into the
    /// vault what is not there yet. Where the vault does not take it, it
    /// stays owed and is tried again with the next call. Blocking.
    pub fn note(&self, now: Vec<IsolatedNow>) {
        let mut pending = self.pending();
        let new = now
            .iter()
            .any(|pane| !pending.written.contains(&(pane.pane, pane.since_ms, pane.session.clone())));
        pending.now = now;
        if new {
            pending.owed = true;
        }
        self.write(&mut pending);
    }

    /// Notes that the isolation of a pane ended: lifted, or the pane went.
    /// Blocking.
    pub fn ended(&self, pane: u64, since_ms: u64, at_ms: u64) {
        let mut pending = self.pending();
        pending.now.retain(|now| now.pane != pane);
        pending.ended.push((pane, since_ms, at_ms));
        pending.owed = true;
        self.write(&mut pending);
    }

    /// What is known of the sessions that ran isolated, with everything of
    /// this run written first. Blocking.
    pub fn known(&self) -> Result<Known, Unknown> {
        let mut pending = self.pending();
        self.write(&mut pending);
        if pending.owed {
            return Err(Unknown);
        }
        let (key, kept) = self.read(false)?;
        let mut fingerprints: BTreeSet<String> = kept.older.into_iter().collect();
        for pane in kept.panes {
            fingerprints.extend(pane.fingerprints);
        }
        Ok(Known { key, fingerprints })
    }

    /// The records as they are kept, for the user's own look. Blocking.
    pub fn records(&self) -> Result<Vec<PaneRecord>, Unknown> {
        Ok(self.read(false)?.1.panes)
    }

    /// Lifts the mark of one session, on the user's word: its fingerprint
    /// goes from every record that has it, and each of them notes when and
    /// by whom. `Ok(false)` if no record had it. Blocking.
    pub fn lift(
        &self,
        profile: Option<&str>,
        project: &str,
        session: &str,
        at_ms: u64,
    ) -> Result<bool, Unknown> {
        let mut pending = self.pending();
        self.write(&mut pending);
        if pending.owed {
            return Err(Unknown);
        }
        let (key, mut kept) = self.read(false)?;
        let print = fingerprint(key.expose(), profile, project, session);
        let mut lifted = false;
        for pane in &mut kept.panes {
            let before = pane.fingerprints.len();
            pane.fingerprints.retain(|kept| *kept != print);
            if pane.fingerprints.len() != before {
                pane.lifted.push(Lifted {
                    at_ms,
                    by: BY_USER.to_owned(),
                });
                pane.changed_ms = at_ms;
                pane.device = self.device.clone();
                lifted = true;
            }
        }
        let before = kept.older.len();
        kept.older.retain(|kept| *kept != print);
        lifted |= kept.older.len() != before;
        if lifted {
            self.keep(&kept)?;
            // What this run wrote of it may be written again: a pane that
            // shows the session once more marks it once more.
            pending
                .written
                .retain(|(_, _, written)| written.as_ref().is_none_or(|(p, s)| p != project || s != session));
        }
        Ok(lifted)
    }

    /// Writes what is owed, if the vault takes it.
    fn write(&self, pending: &mut Pending) {
        if !pending.owed {
            return;
        }
        let Ok((key, mut kept)) = self.read(true) else {
            return;
        };
        let now_ms = crate::hook_server::now_ms();
        for pane in &pending.now {
            let record = self.record_of(&mut kept, pane, now_ms);
            let Some((project, session)) = &pane.session else {
                continue;
            };
            let print = fingerprint(key.expose(), pane.profile.as_deref(), project, session);
            if !record.fingerprints.contains(&print) {
                record.fingerprints.push(print);
                record.changed_ms = now_ms;
            }
        }
        for (pane, since_ms, at_ms) in &pending.ended {
            let found = kept
                .panes
                .iter_mut()
                .find(|record| record.pane == *pane && record.since_ms == *since_ms);
            if let Some(record) = found.filter(|record| record.until_ms.is_none()) {
                record.until_ms = Some(*at_ms);
                record.changed_ms = *at_ms;
            }
        }
        kept.bound();
        if kept.count() > MAX_FINGERPRINTS || self.keep(&kept).is_err() {
            return;
        }
        for pane in &pending.now {
            let written = (pane.pane, pane.since_ms, pane.session.clone());
            pending.written.insert(written);
        }
        pending.ended.clear();
        pending.owed = false;
    }

    /// The record of a pane that is isolated now, made if there is none.
    fn record_of<'a>(
        &self,
        kept: &'a mut Kept,
        pane: &IsolatedNow,
        now_ms: u64,
    ) -> &'a mut PaneRecord {
        let same = |record: &PaneRecord| {
            record.pane == pane.pane
                && record.profile == pane.profile
                && record.since_ms == pane.since_ms
        };
        let at = match kept.panes.iter().position(same) {
            Some(at) => at,
            None => {
                // An id from the system; without one, one that still names
                // the record and no other.
                let id = random::<16>()
                    .map(|bytes| hex(&bytes))
                    .unwrap_or_else(|_| format!("{:016x}{:016x}", pane.pane, pane.since_ms));
                kept.panes.push(PaneRecord {
                    id,
                    pane: pane.pane,
                    held_in: pane.held_in.clone(),
                    profile: pane.profile.clone(),
                    since_ms: pane.since_ms,
                    until_ms: None,
                    changed_ms: now_ms,
                    device: self.device.clone(),
                    fingerprints: Vec::new(),
                    lifted: Vec::new(),
                });
                kept.panes.len() - 1
            }
        };
        &mut kept.panes[at]
    }

    /// The key and the records out of the vault. With `make`, a key and
    /// records that were never made are made; without it, a vault that has
    /// neither knows of no session (an empty set under a key made now).
    /// Anything that does not read is [`Unknown`], and nothing is written
    /// over it.
    fn read(&self, make: bool) -> Result<(Secret, Kept), Unknown> {
        let vault = self.vault.as_ref().filter(|vault| vault.is_open()).ok_or(Unknown)?;
        let key_id = SecretId::new(KEY_NAME).ok_or(Unknown)?;
        let records_id = SecretId::new(RECORDS_NAME).ok_or(Unknown)?;
        let key = vault.get(&key_id).map_err(|_| Unknown)?;
        let records = vault.get(&records_id).map_err(|_| Unknown)?;
        let kept = match &records {
            Some(records) => {
                let kept: Kept = serde_json::from_slice(records.expose()).map_err(|_| Unknown)?;
                if kept.version != VERSION {
                    return Err(Unknown);
                }
                kept
            }
            None => Kept {
                version: VERSION,
                ..Kept::default()
            },
        };
        let key = match key {
            Some(key) if key.expose().len() == 32 => key,
            // A key of another length is no key of Mimir's.
            Some(_) => return Err(Unknown),
            // Records without their key: the key is gone, and what the
            // records say cannot be checked any more.
            None if records.is_some() && kept.count() > 0 => return Err(Unknown),
            None => {
                let made = Secret::new(random::<32>().map_err(|_| Unknown)?.to_vec());
                if make {
                    vault.put(&key_id, &made).map_err(|_| Unknown)?;
                }
                made
            }
        };
        Ok((key, kept))
    }

    fn keep(&self, kept: &Kept) -> Result<(), Unknown> {
        let vault = self.vault.as_ref().filter(|vault| vault.is_open()).ok_or(Unknown)?;
        let records_id = SecretId::new(RECORDS_NAME).ok_or(Unknown)?;
        let bytes = serde_json::to_vec(kept).map_err(|_| Unknown)?;
        vault.put(&records_id, &Secret::new(bytes)).map_err(|_| Unknown)
    }
}

#[cfg(test)]
#[path = "isolated_panes_tests.rs"]
mod tests;
