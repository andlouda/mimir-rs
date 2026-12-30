//! Seals over the entries of the store that grant rights or hide something
//! (`docs/SPEC.md`, "Siegel über Einträge, die Rechte geben oder etwas
//! verbergen"; owner's decision D0).
//!
//! The entries of the store are files of the user's: any process of the
//! user can write one. An entry of a kind that grants rights (a rule, the
//! developer mode, the switch of a pane, what a profile is for, where it
//! leads, how it logs in and what it lets the host do) or hides something
//! (the isolated mark of a
//! remembered session) therefore counts only with a seal while there is a
//! vault, and only Mimir's window seals, for what the user does there,
//! while the vault is open.
//!
//! - **A seal** is HMAC-SHA-256 ([`crate::secrets::hmac_sha256`], tested
//!   against RFC 4231) under the seal key over a message in a fixed form
//!   with a length before every part ([`message`]): what the seal is (a
//!   fixed word with its version), the kind of the entry, its id, and the
//!   part of its content that grants or hides ([`sealed_content`]) in a
//!   canonical encoding ([`canonical`]). An entry copied under another id
//!   or kind does not fit, nor does any other content.
//! - **The key** is 32 random bytes, kept as a secret of the vault
//!   ([`KEY_NAME`]) and made on first need while the vault is open. As a
//!   secret it outlives a new key of the vault.
//! - **Against putting an older version back** the vault also keeps the
//!   index of the seals ([`INDEX_NAME`]): for every sealed entry the seal
//!   of its current content and nothing else. An older content of the same
//!   entry has another seal, which the index no longer holds. In a vault
//!   of format 3 the index cannot be put back either (the vault refuses a
//!   secret whose file is older than its own sealed index says); in format
//!   2 it can, and [`SealState::Open`] says so ([`SealVault::rollback_checked`]).
//! - **Read once per opening.** The gate checks seals on every call of every
//!   client. So the key and the index are read once after the vault opens,
//!   kept in memory, and wiped at every lock ([`crate::secrets::HeldCopy`]);
//!   a copy kept just as a lock came is wiped as well (`keep_while_open`).
//!   Reading or writing them is never a use of the vault: the window writes
//!   the index for what a client set off as well, and that must not keep
//!   the vault open (finding M8 of the third review).
//! - **Nothing is guessed.** A key or an index that does not read is never
//!   written over: then nothing counts as sealed ([`SealState::Unreadable`]).
//!   One that is gone, although the vault lists it, does not read either
//!   (`crate::secrets::OWN_SECRETS`): it is never taken for "never made",
//!   and no new key or empty index takes its place (`read_or_make`). Only
//!   the user makes them anew, in the window, with a fresh proof of the
//!   vault ([`Seals::start_anew`]), and that seals no rights entry.
//! - **Without a vault** nothing can be sealed: entries count as stored, as
//!   before seals ([`SealState::NoVault`]). The page "AI" says so. "No
//!   vault" is believed only while none was seen in this run, by the seals
//!   or by the record at the start ([`crate::vault_seen::VaultSeen`]); a
//!   vault gone after that is [`SealState::Gone`].
//! - **Locked is restrictive** ([`SealState::Locked`]): nothing counts as
//!   sealed. Nothing is written for that reading: the stored entries stay as
//!   they are, so that opening the vault gives back exactly what was kept.
//!
//! - **Checked and used from one read.** What grants is only ever read
//!   through [`Reading::entry`] or [`Reading::entries`]: each entry is read
//!   from the disk once, its seal is checked over exactly that value, and
//!   whatever is used of it is parsed from the same value ([`Verified`]). A
//!   file changed between a check and a use cannot slip in, because there
//!   is no second read. Sealing works the same way round: the window seals
//!   the value it has just written ([`Seals::seal_written`],
//!   [`Seals::after_write`]) or the value the user saw on the page "AI"
//!   (`crate::access::Gate::confirm`), never what is on the disk a moment
//!   later.
//!
//! There is no tool of the control interface that seals, confirms or
//! removes a seal, and there must never be one: a client could grant itself
//! rights with it.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use crate::secrets::{HeldCopy, Layout, Secret, SecretId, Vault, VaultState};
use crate::store::{Store, StoreError};
use crate::vault_seen::VaultSeen;

pub(crate) mod beside;
pub use beside::BESIDE_KIND;
pub use limits::{HowKept, LIMITS_LOST};
mod known;
pub(crate) mod limits;
mod taken_over;
mod void;

pub use known::KNOWN_KIND;
pub use taken_over::TAKEN_OVER_FILE;

/// The name of the key of the seals in the vault.
pub const KEY_NAME: &str = "mimir-seal-key";
/// The name of the index of the seals in the vault.
pub const INDEX_NAME: &str = "mimir-seal-index";
/// The name, in the vault, of what the index keeps that only makes Mimir
/// stricter (the user's patterns, the sessions kept isolated), beside it:
/// [`Seals::start_anew`] reads it where this run never read an index that
/// fits (finding N5 of the fourth review). It grants nothing.
pub const STRICT_NAME: &str = "mimir-seal-strict";
/// The kind of the entries of the remembered sessions (written by the
/// window, `mimir_ui::session_list`).
pub const SESSION_KIND: &str = "open_session";
/// The kind of the entries of the SSH profiles (`crate::profiles`).
pub const PROFILE_KIND: &str = "ssh_profile";
/// Whether the sealed part of a profile says that its hooks are to check:
/// if they do not report then, that is worth showing, as it is what a
/// planted "off" looks like (finding P12 of the fifth review).
pub(crate) fn checks_without_reporting(content: &Value) -> bool {
    content.get("hooks_check") == Some(&Value::Bool(true))
}

/// The kind of the user's own dangerous patterns (`crate::access`), whose
/// seals keep their words so that a removal can be told from the user's.
pub const PATTERN_KIND: &str = "danger_pattern";
/// The kind of the seal over Mimir's own file of known hosts
/// (`crate::host_keys`): there is no entry of it in the store, the seal
/// keeps the digest of the file as Mimir last wrote it or the user last
/// confirmed it (finding P8 of the fifth review).
pub const KNOWN_HOSTS_KIND: &str = "known_hosts_file";
/// The kind of the entries that hold the highest level of a pane
/// (`crate::access`), whose seals keep them so that a level removed or
/// raised outside the window holds on.
pub const LEVEL_KIND: &str = "pane_level";
/// What every seal is bound to, first in its message.
const BOUND_TO: &[u8] = b"mimir entry seal 1";

/// The fields of a remembered session its seal is made over: what it is
/// and whether it is isolated. The one list [`sealed_content`] reads; every
/// other field of the entry is in [`SESSION_NOT_SEALED`], with why (a test
/// holds every field of the entry to one of the two lists).
pub const SESSION_SEALED: &[&str] = &["isolated", "profile", "session"];
/// The fields of a remembered session outside its seal, each with why it
/// grants and hides nothing.
pub const SESSION_NOT_SEALED: &[(&str, &str)] = &[(
    "directory",
    "where the shell of a session on this machine works: it is reached as \
     its pane is, and the path grants nothing",
)];
/// The fields of an SSH profile its seal is made over (`docs/SPEC.md`,
/// "Siegel über Einträge, die Rechte geben oder etwas verbergen"; the third
/// review of 22 December 2026, M10): what it is for, where it leads, how
/// it logs in and with which key and secret, what it lets the host do (the
/// clipboard, a local file carried as the shell's settings), and what its
/// hooks check and record. The one list [`sealed_content`] reads; every
/// other field is in [`PROFILE_NOT_SEALED`], with why. Since 23 December
/// 2026 (finding P12 of the fifth review) also the name, by which the user
/// tells one host from another before connecting, and whether the hooks of
/// the host report: a planted "off" takes Mimir away from the hook that
/// checks there. A seal over the fields of before still counts for them
/// ([`PROFILE_SEALED_EARLIER`], [`Cover`]).
pub const PROFILE_SEALED: &[&str] = &[
    "agent_host",
    "agents",
    "approval_sets",
    "auth",
    "bar_set",
    "clipboard_write",
    "hooks",
    "hooks_check",
    "hooks_mode",
    "hooks_record",
    "host",
    "jump",
    "key_path",
    "login",
    "name",
    "other_keys",
    "port",
    "purpose",
    "secret_source",
    "shell",
    "shell_settings",
    "user",
];
/// Those of [`PROFILE_SEALED`] that came after profiles had been sealed, and
/// that say nothing where they are left out. The seal is made over such a
/// field only where the entry sets it: a profile without one keeps the seal
/// it has, and one it is put into, taken out of or changed in has none. The
/// seals of the forms of before never cover a profile that sets one
/// ([`Opened::cover`]).
const PROFILE_SEALED_WHERE_SET: &[&str] = &["approval_sets", "bar_set", "hooks_mode"];
/// The fields of an SSH profile outside its seal, each with why it grants
/// nothing: the window changes them on its own (an offer declined) without
/// the profile losing its seal.
pub const PROFILE_NOT_SEALED: &[(&str, &str)] = &[
    ("id", "the id is part of the message of every seal already"),
    (
        "tmux",
        "whether the sessions are kept in tmux on the host: where they live, \
         not who reaches them. The user sees which it is in the pane, and \
         the next pane is as the switch says",
    ),
    (
        "layout_on_host",
        "whether the names of the panes are kept on the host: a wish nothing \
         acts on yet. Whoever builds it seals it first, as it tells the \
         host what the panes are called",
    ),
    (
        "hooks_declined",
        "whether the pane offers the hooks again: an offer, no right",
    ),
];
/// The fields a profile's seal was made over until 22 December 2026. A
/// seal of that form never holds now; it only lets the page "AI" say that
/// the profile waits for a confirmation because the seal covers more
/// since, and not because somebody changed it ([`Opened::holds_older`]).
const PROFILE_SEALED_BEFORE: &[&str] = &["agents", "host", "jump", "port", "purpose", "user"];

/// The fields a profile's seal was made over from 22 December 2026 until
/// the name and `hooks` came to them the day after. Such a seal goes on
/// counting for what it covers ([`Cover::Earlier`]); what it does not cover
/// is read restrictively where a use needs it (`crate::profiles`), until
/// the user saves the sealed part of the profile or confirms it.
const PROFILE_SEALED_EARLIER: &[&str] = &[
    "agent_host",
    "agents",
    "auth",
    "clipboard_write",
    "hooks_check",
    "hooks_record",
    "host",
    "jump",
    "key_path",
    "login",
    "other_keys",
    "port",
    "purpose",
    "secret_source",
    "shell",
    "shell_settings",
    "user",
];

/// How much of what a seal covers today the seal of an entry was made over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cover {
    /// All of it.
    Whole,
    /// A profile sealed before its name and the switch of its hooks were
    /// part of the seal: everything but those two.
    Earlier,
}

/// The fields of an entry of this kind its seal is made over; `None`: the
/// whole value.
fn sealed_fields(kind: &str) -> Option<&'static [&'static str]> {
    match kind {
        SESSION_KIND => Some(SESSION_SEALED),
        PROFILE_KIND => Some(PROFILE_SEALED),
        _ => None,
    }
}

/// Whether the seals of this kind keep the content they were made over:
/// the user's patterns, so that a removal outside the window can be told
/// and undone, the remembered sessions, so that a session whose entry is
/// gone or says something else is still known by its name and stays
/// isolated where its seal says so (the third review, M6), and the
/// settings, of which only the time without use of the vault is sealed,
/// so that a sealed choice whose entry is gone or changed is still known
/// and the strictest of what is known holds (`crate::vault_lock`; finding
/// N9 of the fourth review), and the digest of Mimir's file of known
/// hosts, which is kept nowhere else, as are those of the files with the
/// user's shell settings (`crate::own_shell`). The levels of panes as well
/// (`crate::access::PANE_LEVEL_KIND`): a lower level only takes rights
/// away, so one that was removed or raised outside the window holds on. And
/// which sets of approvals the user chose for a pane: a choice can be less
/// than what the profile of its host says, so one that was removed outside
/// the window keeps every set of the pane off (`crate::access`). And the bar
/// lists of hosts, which only take away (`crate::bar_sets`).
fn keeps_content(kind: &str) -> bool {
    [
        PATTERN_KIND,
        SESSION_KIND,
        LEVEL_KIND,
        crate::vault_lock::SETTING_KIND,
        KNOWN_HOSTS_KIND,
        crate::own_shell::KIND,
        crate::sets::PANE_SETS_KIND,
        crate::bar_sets::BAR_KIND,
        // The entry of an SSH key of Mimir's: with the vault locked it is
        // the key only while it is what its seal kept (`crate::key_vouch`).
        crate::ssh_keys::KIND,
        // The level of the record for this machine: a choice nobody sealed
        // neither switches the record off nor adds the prompts
        // (`crate::record_level`).
        crate::record::LEVEL_KIND,
    ]
    .contains(&kind)
}

/// Whether the content is written beside the seal of this kind: for every
/// kind of [`keeps_content`], and for the SSH profiles, there only so that
/// the page "AI" can say which field of a profile differs from what was
/// sealed (finding P16 of the fifth review). Nothing is decided by the
/// content kept for a profile, and the index drops it where it would grow
/// too large ([`INDEX_ROOM`]).
fn stores_content(kind: &str) -> bool {
    keeps_content(kind) || kind == PROFILE_KIND
}

/// The most bytes of an index that also keeps what was sealed of the
/// profiles; a larger one is written without that. The vault takes 64 KiB
/// a secret.
const INDEX_ROOM: usize = 60 << 10;
/// The version of the index as it is written. Another is not read.
const INDEX_VERSION: u32 = 1;
const KEY_LENGTH: usize = 32;
/// The most seals one index holds. The vault takes 64 KiB a secret; one
/// seal takes about 180 bytes.
pub const MAX_SEALS: usize = 300;

/// What can be said of the seals right now, for the gate and the page
/// "AI".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SealState {
    /// There is no vault: nothing can be sealed, and every entry counts as
    /// it is stored, as before seals. The page "AI" says that rights
    /// entries are not protected against changes from outside.
    #[default]
    NoVault,
    /// There is no vault any more, or what waits for the user's word since
    /// one ended cannot be read: an entry that gives a right counts only
    /// for this run, once the user wrote or confirmed it in it. Every start
    /// asks again (finding P9 of the fifth review).
    AfterVault,
    /// The vault is locked: no seal can be checked, and nothing counts as
    /// sealed until it is opened.
    Locked,
    /// The vault was there in this run and is gone: as locked, until the
    /// user ended the vault in the window. At a start, what only a vault
    /// leaves behind beside the record counts as a vault seen.
    Gone,
    /// The vault is open, and its key or index of the seals does not read
    /// or is gone although the vault lists it: nothing counts as sealed,
    /// and which of the user's patterns hold cannot be said, so every
    /// command asks.
    Unreadable,
    /// The vault is open and the seals are checked. `rollback_checked`:
    /// the vault is of format 3, which refuses an older index put back.
    Open { rollback_checked: bool },
}

impl SealState {
    /// Whether rights entries count only with a seal that cannot be checked
    /// now: the restrictive reading holds, and the window does not change
    /// rights entries (it says the change needs the open vault).
    pub fn waits_for_vault(self) -> bool {
        matches!(self, Self::Locked | Self::Gone | Self::Unreadable)
    }

    /// Whether there is no vault, so that no entry carries a seal.
    pub fn unsealed(self) -> bool {
        matches!(self, Self::NoVault | Self::AfterVault)
    }
}

/// The key of the seals. It is wiped when it is dropped, and printing it
/// shows nothing of it.
pub struct SealKey(Zeroizing<[u8; KEY_LENGTH]>);

impl fmt::Debug for SealKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("SealKey(..)")
    }
}

crate::secrets::never_implements!(SealKey: Clone, fmt::Display, serde::Serialize);

/// The vault could not give or keep a value: it is locked, gone, or what
/// it holds under the name does not read. What went wrong is not told
/// further; every such case grants nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VaultUnreadable;

/// Why a look into the vault told nothing ([`SealVault::look`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoLook {
    /// Another program holds the vault: the next look may tell.
    Busy,
    /// As [`VaultUnreadable`].
    Unreadable,
}

/// Makes a value of the one there was; `None` leaves it as it is.
pub type Changing<'a> = dyn FnMut(Option<&[u8]>) -> Option<Zeroizing<Vec<u8>>> + 'a;

/// Where the key and the index of the seals are kept: the vault, or in
/// tests a place in memory. Each read or write is of one whole value.
pub trait SealVault: Send + Sync {
    /// Whether there is a vault, and whether it is open. May look at the
    /// disk.
    fn state(&self) -> VaultState;
    /// Whether the vault is open, from memory alone.
    fn is_open(&self) -> bool;
    /// Whether the vault refuses a secret put back from an older copy
    /// (format 3).
    fn rollback_checked(&self) -> bool;
    /// The value of this name; `Ok(None)` if there is none, `Err` if there
    /// is one that does not read, or the vault is locked.
    fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, VaultUnreadable>;
    /// The same, for whoever must not take a vault another program holds
    /// just now for one that does not read ([`crate::log_ends`]).
    fn look(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, NoLook> {
        self.get(name).map_err(|_| NoLook::Unreadable)
    }
    /// Keeps the value under this name, in the place of what was there.
    fn put(&self, name: &str, value: &[u8]) -> Result<(), VaultUnreadable>;
    /// Hands `change` the value of this name as it is now and keeps what it
    /// makes of it, in one turn: nobody writes in between, no other window
    /// either. `Ok(false)` if it made nothing. Where [`SealVault::get`] is an
    /// error, so is this, and `change` is not asked. It must not ask this
    /// place for anything.
    fn change(&self, name: &str, change: &mut Changing<'_>) -> Result<bool, VaultUnreadable>;
    /// Something that changes whenever any window writes the value of this
    /// name, or takes it away; also while the vault is locked. `None` where
    /// there is no such value, or it cannot be told. Quick: for a look before
    /// every decision.
    fn stamp(&self, _name: &str) -> Option<String> {
        None
    }
    /// Calls `listener` at every lock from now on.
    fn tell_on_lock(&self, listener: Weak<dyn HeldCopy>);
    /// Whether something outside the vault says that the key and the index
    /// of the seals were made for it once (`crate::vault_marker::SEALS_FILE`).
    /// Then "neither is there" is not "never made" (`read_kept`).
    fn seals_witnessed(&self) -> bool {
        false
    }
    /// Leaves that witness: the key and the index were read or made.
    fn witness_seals(&self) {}
}

/// The vault of the run as the place of the seals.
pub struct VaultSeals {
    vault: Arc<Vault>,
    /// Where the witness that seals were made is kept: the places of the
    /// vault's markers. None for a run without such places (tests).
    witness: Vec<std::path::PathBuf>,
}

impl VaultSeals {
    pub fn new(vault: Arc<Vault>) -> Self {
        Self {
            vault,
            witness: Vec::new(),
        }
    }

    /// The same, with the places of the witness that seals were made.
    pub fn with_witness(vault: Arc<Vault>, witness: Vec<std::path::PathBuf>) -> Self {
        Self { vault, witness }
    }
}

impl SealVault for VaultSeals {
    fn state(&self) -> VaultState {
        self.vault.state()
    }

    fn is_open(&self) -> bool {
        self.vault.is_open()
    }

    fn rollback_checked(&self) -> bool {
        matches!(self.vault.layout(), Ok(Layout::Current))
    }

    fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, VaultUnreadable> {
        self.look(name).map_err(|_| VaultUnreadable)
    }

    fn look(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, NoLook> {
        let id = SecretId::new(name).ok_or(NoLook::Unreadable)?;
        // Reading and writing the seals is never a use of the vault: the
        // window writes the index for what a client set off as well (a
        // pane opened, a session remembered), and that must not keep the
        // vault open (finding M8 of the third review).
        match self.vault.get_quietly(&id) {
            Ok(Some(secret)) => Ok(Some(Zeroizing::new(secret.expose().to_vec()))),
            Ok(None) => Ok(None),
            Err(crate::secrets::SecretError::Busy) => Err(NoLook::Busy),
            Err(_) => Err(NoLook::Unreadable),
        }
    }

    fn put(&self, name: &str, value: &[u8]) -> Result<(), VaultUnreadable> {
        let id = SecretId::new(name).ok_or(VaultUnreadable)?;
        self.vault
            .put_quietly(&id, &Secret::new(value.to_vec()))
            .map_err(|_| VaultUnreadable)
    }

    fn change(&self, name: &str, change: &mut Changing<'_>) -> Result<bool, VaultUnreadable> {
        let id = SecretId::new(name).ok_or(VaultUnreadable)?;
        self.vault
            .change_quietly(&id, &mut |before| {
                change(before.map(Secret::expose)).map(|after| Secret::new(after.to_vec()))
            })
            .map_err(|_| VaultUnreadable)
    }

    fn stamp(&self, name: &str) -> Option<String> {
        self.vault.stamp(&SecretId::new(name)?)
    }

    fn tell_on_lock(&self, listener: Weak<dyn HeldCopy>) {
        self.vault.tell_on_lock(listener);
    }

    fn seals_witnessed(&self) -> bool {
        crate::vault_marker::seals_made_in(&self.witness)
    }

    fn witness_seals(&self) {
        crate::vault_marker::note_seals_made(&self.witness);
    }
}

/// A place for the seals in memory, for tests: a vault that is not set up,
/// locked or open as the test says, with nothing in it at first. It counts
/// its writes, so that a test can show that nothing was written. Like the
/// vault it knows which names it ever kept: in format 3 one of them that is
/// taken away ([`MemorySeals::take_away`]) does not read, as the vault
/// refuses one of its own secrets whose file is gone.
///
/// It is the vault as one window has it. Another window over the same files
/// ([`MemorySeals::another_window`]) opens and locks for itself.
pub struct MemorySeals {
    files: Arc<MemoryFiles>,
    /// Which vault this window has open, as [`MemoryFiles::vault`] numbers
    /// them.
    open: Mutex<Option<usize>>,
    listeners: Mutex<Vec<Weak<dyn HeldCopy>>>,
    /// Every write of this window is refused, as by a full disk.
    refuse_writes: AtomicBool,
    /// What is done once a value is written under a name.
    after_put: Mutex<Option<(String, AfterPut)>>,
    /// What is done once a value was read, or its stamp.
    after_look: Mutex<Option<(String, AfterPut)>>,
}

/// What the windows of [`MemorySeals`] share: the files of the vault.
#[derive(Default)]
struct MemoryFiles {
    /// The number of the vault that is set up; every new one has another.
    vault: Mutex<Option<usize>>,
    /// The vault that was moved away ([`MemorySeals::move_away`]).
    away: Mutex<Option<usize>>,
    /// Every change of a value has a number of its own ([`SealVault::stamp`]).
    changes: AtomicUsize,
    stamps: Mutex<BTreeMap<String, usize>>,
    not_rollback_checked: AtomicBool,
    values: Mutex<BTreeMap<String, Vec<u8>>>,
    /// Every name a value was ever kept under: what the sealed index of a
    /// vault of format 3 lists.
    listed: Mutex<BTreeSet<String>>,
    writes: AtomicUsize,
    /// One write or change at a time, as with the vault.
    turn: Mutex<()>,
}

type AfterPut = Box<dyn FnOnce() + Send>;

/// Does what waits for this name, once and with nothing locked.
fn do_waiting(place: &Mutex<Option<(String, AfterPut)>>, name: &str) {
    let step = {
        let mut waiting = lock(place);
        let now = waiting.as_ref().is_some_and(|(of, _)| of == name);
        now.then(|| waiting.take()).flatten()
    };
    if let Some((_, step)) = step {
        step();
    }
}

impl MemorySeals {
    fn over(files: Arc<MemoryFiles>) -> Arc<Self> {
        Arc::new(Self {
            files,
            open: Mutex::default(),
            listeners: Mutex::default(),
            refuse_writes: AtomicBool::new(false),
            after_put: Mutex::default(),
            after_look: Mutex::default(),
        })
    }

    /// An open vault of format 3 with nothing in it.
    pub fn open() -> Arc<Self> {
        let place = Self::not_set_up();
        place.unlock();
        place
    }

    /// A vault that is there and locked.
    pub fn locked() -> Arc<Self> {
        let place = Self::open();
        place.lock();
        place
    }

    /// No vault yet.
    pub fn not_set_up() -> Arc<Self> {
        Self::over(Arc::default())
    }

    /// The same vault in another window, which has not opened it.
    pub fn another_window(&self) -> Arc<Self> {
        Self::over(self.files.clone())
    }

    /// Locks it in this window, and tells whoever listens, as [`Vault::lock`]
    /// does.
    pub fn lock(&self) {
        *lock(&self.open) = None;
        let listeners: Vec<Arc<dyn HeldCopy>> = lock(&self.listeners)
            .iter()
            .filter_map(Weak::upgrade)
            .collect();
        for listener in listeners {
            listener.end();
        }
    }

    /// Opens it in this window (or sets it up open).
    pub fn unlock(&self) {
        let vault = *lock(&self.files.vault).get_or_insert_with(|| self.files.number());
        *lock(&self.open) = Some(vault);
    }

    /// Takes it away, as if its files were deleted. Another window finds
    /// that out by itself.
    pub fn remove(&self) {
        self.lock();
        *lock(&self.files.vault) = None;
        lock(&self.files.values).clear();
        lock(&self.files.listed).clear();
    }

    /// Its files are gone for every window, as if somebody moved them away or
    /// a disk is missing, until [`MemorySeals::move_back`].
    pub fn move_away(&self) {
        self.lock();
        if let Some(vault) = lock(&self.files.vault).take() {
            *lock(&self.files.away) = Some(vault);
        }
    }

    /// They are there again, as they were.
    pub fn move_back(&self) {
        if let Some(vault) = lock(&self.files.away).take() {
            *lock(&self.files.vault) = Some(vault);
        }
    }

    /// Takes the value under a name away, as whoever can write the files
    /// of the vault deletes its file (or leaves a note of a deletion
    /// beside it): the vault still lists it.
    pub fn take_away(&self, name: &str) {
        lock(&self.files.values).remove(name);
    }

    /// A vault of format 2: an older index can be put back.
    pub fn set_rollback_checked(&self, checked: bool) {
        self.files
            .not_rollback_checked
            .store(!checked, Ordering::SeqCst);
    }

    /// Refuses every write from now on (or no longer), as a vault on a
    /// full disk does, while reading goes on.
    pub fn set_refuse_writes(&self, refuse: bool) {
        self.refuse_writes.store(refuse, Ordering::SeqCst);
    }

    /// Does `step` once, right after the next value was written under this
    /// name and the turn at this place is free again, on the thread that
    /// wrote: the gap between two writes, without threads or sleeps.
    pub fn after_put(&self, name: &str, step: impl FnOnce() + Send + 'static) {
        *lock(&self.after_put) = Some((name.to_owned(), Box::new(step)));
    }

    /// The same right after this window next asked for the value under this
    /// name or for its stamp: the gap between two looks.
    pub fn after_look(&self, name: &str, step: impl FnOnce() + Send + 'static) {
        *lock(&self.after_look) = Some((name.to_owned(), Box::new(step)));
    }

    /// The write itself, for a caller that has the turn.
    fn write(&self, name: &str, value: &[u8]) -> Result<(), VaultUnreadable> {
        if !self.is_open() || self.refuse_writes.load(Ordering::SeqCst) {
            return Err(VaultUnreadable);
        }
        self.files.writes.fetch_add(1, Ordering::SeqCst);
        self.put_raw(name, value);
        Ok(())
    }

    /// How many values were written into it so far.
    pub fn writes(&self) -> usize {
        self.files.writes.load(Ordering::SeqCst)
    }

    /// What is kept under a name, as somebody with the key of the vault
    /// could read it: for tests that copy an index and put it back.
    pub fn get_raw(&self, name: &str) -> Option<Vec<u8>> {
        lock(&self.files.values).get(name).cloned()
    }

    /// Puts a value in, as somebody with the key of the vault could (or a
    /// vault of format 2 lets anybody put an older copy back).
    pub fn put_raw(&self, name: &str, value: &[u8]) {
        lock(&self.files.values).insert(name.to_owned(), value.to_vec());
        lock(&self.files.stamps).insert(name.to_owned(), self.files.number());
        lock(&self.files.listed).insert(name.to_owned());
    }

    /// The file of a value with what tells it from another one
    /// ([`SealVault::stamp`]), as whoever moves the directory of the entries
    /// away has it.
    pub fn file_of(&self, name: &str) -> Option<(Vec<u8>, usize)> {
        let stamp = lock(&self.files.stamps).get(name).copied()?;
        Some((self.get_raw(name)?, stamp))
    }

    /// The very same file is there again, in the place of the one that is.
    pub fn put_file_back(&self, name: &str, (value, stamp): (Vec<u8>, usize)) {
        lock(&self.files.values).insert(name.to_owned(), value);
        lock(&self.files.stamps).insert(name.to_owned(), stamp);
    }

    fn read(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, VaultUnreadable> {
        crate::turns::taking("the turn of the vault");
        if !self.is_open() {
            return Err(VaultUnreadable);
        }
        match self.get_raw(name) {
            Some(value) => Ok(Some(Zeroizing::new(value))),
            // Listed and gone: what the vault of format 3 says of one of
            // Mimir's own secrets (`crate::secrets::OWN_SECRETS`). Format 2
            // cannot tell it from one never kept.
            None if self.rollback_checked() && lock(&self.files.listed).contains(name) => {
                Err(VaultUnreadable)
            }
            None => Ok(None),
        }
    }
}

impl MemoryFiles {
    fn number(&self) -> usize {
        self.changes.fetch_add(1, Ordering::SeqCst) + 1
    }
}

impl SealVault for MemorySeals {
    fn state(&self) -> VaultState {
        let vault = *lock(&self.files.vault);
        match (vault, *lock(&self.open)) {
            (None, _) => VaultState::NotSetUp,
            (Some(vault), Some(open)) if vault == open => VaultState::Unlocked,
            (Some(_), _) => VaultState::Locked,
        }
    }

    fn is_open(&self) -> bool {
        self.state() == VaultState::Unlocked
    }

    fn rollback_checked(&self) -> bool {
        !self.files.not_rollback_checked.load(Ordering::SeqCst)
    }

    fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, VaultUnreadable> {
        let read = self.read(name);
        do_waiting(&self.after_look, name);
        read
    }

    fn put(&self, name: &str, value: &[u8]) -> Result<(), VaultUnreadable> {
        crate::turns::taking("the turn of the vault");
        {
            let _turn = lock(&self.files.turn);
            self.write(name, value)?;
        }
        do_waiting(&self.after_put, name);
        Ok(())
    }

    fn change(&self, name: &str, change: &mut Changing<'_>) -> Result<bool, VaultUnreadable> {
        {
            let _turn = lock(&self.files.turn);
            let before = self.read(name)?;
            let after = {
                let _changing = crate::turns::changing();
                change(before.as_ref().map(|value| value.as_slice()))
            };
            let Some(after) = after else {
                return Ok(false);
            };
            self.write(name, &after)?;
        }
        do_waiting(&self.after_put, name);
        Ok(true)
    }

    fn stamp(&self, name: &str) -> Option<String> {
        let there =
            lock(&self.files.vault).is_some() && lock(&self.files.values).contains_key(name);
        let stamp = there.then(|| lock(&self.files.stamps).get(name).map(usize::to_string));
        do_waiting(&self.after_look, name);
        stamp.flatten()
    }

    fn tell_on_lock(&self, listener: Weak<dyn HeldCopy>) {
        lock(&self.listeners).push(listener);
    }
}

/// One seal in the index.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SealRecord {
    kind: String,
    id: String,
    /// The HMAC, as 64 lowercase hex characters.
    mac: String,
    /// Whether a content that grants may follow this one with a seal of
    /// its own when the window writes it ([`Seals::after_write`]): the
    /// user's word stands behind it. `false` for a seal made over content
    /// that grants nothing and came after a content without a valid seal.
    #[serde(default = "yes")]
    lineage: bool,
    /// For the kinds of [`keeps_content`]: the content the seal was made
    /// over, so that a removal or a change outside the window can be told,
    /// and undone. For a profile it is only shown ([`stores_content`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kept: Option<Value>,
}

fn yes() -> bool {
    true
}

/// The index as it is written into the vault.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct IndexOnDisk {
    version: u32,
    seals: Vec<SealRecord>,
}

/// The index, by kind and id.
#[derive(Debug, Clone, Default, PartialEq)]
struct Index {
    seals: BTreeMap<(String, String), SealRecord>,
}

impl Index {
    fn read(bytes: &[u8]) -> Option<Self> {
        let on_disk: IndexOnDisk = serde_json::from_slice(bytes).ok()?;
        if on_disk.version != INDEX_VERSION || on_disk.seals.len() > MAX_SEALS {
            return None;
        }
        let mut seals = BTreeMap::new();
        for record in on_disk.seals {
            decode_mac(&record.mac)?;
            let place = (record.kind.clone(), record.id.clone());
            // Each entry once, or the index is not one Mimir wrote.
            if seals.insert(place, record).is_some() {
                return None;
            }
        }
        Some(Self { seals })
    }

    /// The same seals without the content that is kept to be shown only
    /// ([`stores_content`]).
    fn without_shown_content(&self) -> Self {
        let mut index = self.clone();
        for record in index.seals.values_mut() {
            if !keeps_content(&record.kind) {
                record.kept = None;
            }
        }
        index
    }

    fn write(&self) -> Option<Zeroizing<Vec<u8>>> {
        let on_disk = IndexOnDisk {
            version: INDEX_VERSION,
            seals: self.seals.values().cloned().collect(),
        };
        serde_json::to_vec(&on_disk).ok().map(Zeroizing::new)
    }
}

/// The key and the index of the seals while the vault is open: what every
/// check reads, without the vault.
#[derive(Clone)]
pub struct Opened {
    key: Arc<SealKey>,
    index: Index,
}

impl fmt::Debug for Opened {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Opened")
            .field("seals", &self.index.seals.len())
            .finish_non_exhaustive()
    }
}

impl Opened {
    /// Whether this content of the entry `id` of `kind` carries the seal
    /// the index holds for it.
    pub fn holds(&self, kind: &str, id: &str, content: &Value) -> bool {
        self.cover(kind, id, content).is_some()
    }

    /// How much of this content the seal the index holds for the entry
    /// covers; `None` if it does not fit, or there is none. Compared in
    /// constant time.
    pub fn cover(&self, kind: &str, id: &str, content: &Value) -> Option<Cover> {
        if self.fits(kind, id, &sealed_content(kind, content)) {
            Some(Cover::Whole)
        } else if kind == PROFILE_KIND
            && !sets_a_later_field(content)
            && self.fits(kind, id, &picked(PROFILE_SEALED_EARLIER, content))
        {
            Some(Cover::Earlier)
        } else {
            None
        }
    }

    /// Whether the seal the index holds for the entry was made over exactly
    /// this.
    fn fits(&self, kind: &str, id: &str, sealed: &Value) -> bool {
        let Some(record) = self.index.seals.get(&(kind.to_owned(), id.to_owned())) else {
            return false;
        };
        let Some(kept) = decode_mac(&record.mac) else {
            return false;
        };
        let made = mac(&self.key, kind, id, sealed);
        bool::from(made.as_slice().ct_eq(kept.as_slice()))
    }

    /// Whether this content of the entry `id` of `kind` carries a seal of
    /// the form of before 22 December 2026, over fewer fields
    /// ([`PROFILE_SEALED_BEFORE`]). Such a seal grants nothing: it only
    /// tells the page "AI" why a profile waits for a confirmation.
    pub fn holds_older(&self, kind: &str, id: &str, content: &Value) -> bool {
        kind == PROFILE_KIND
            && !sets_a_later_field(content)
            && self.fits(kind, id, &picked(PROFILE_SEALED_BEFORE, content))
    }

    /// Whether the index holds a seal for this entry at all.
    pub fn has_seal(&self, kind: &str, id: &str) -> bool {
        self.index
            .seals
            .contains_key(&(kind.to_owned(), id.to_owned()))
    }

    /// The ids the index holds a seal for, of one kind.
    pub fn sealed_ids(&self, kind: &str) -> Vec<String> {
        self.index
            .seals
            .keys()
            .filter(|(known, _)| known == kind)
            .map(|(_, id)| id.clone())
            .collect()
    }

    /// Whether the seal of this entry may be followed by a seal over a
    /// content that grants (see [`SealRecord::lineage`]).
    fn lineage(&self, kind: &str, id: &str) -> bool {
        self.index
            .seals
            .get(&(kind.to_owned(), id.to_owned()))
            .is_some_and(|record| record.lineage)
    }

    /// The content kept with each seal of one kind whose seal fits it: the
    /// words of the user's patterns, the name and isolation of a remembered
    /// session. A record whose seal does not fit its content is left out
    /// here and named by [`Opened::broken`].
    pub fn kept(&self, kind: &str) -> Vec<(String, Value)> {
        self.index
            .seals
            .iter()
            .filter(|((known, _), _)| known == kind)
            .filter_map(|((_, id), record)| {
                let kept = record.kept.clone()?;
                self.holds(kind, id, &kept).then(|| (id.clone(), kept))
            })
            .collect()
    }

    /// The content kept with the seal of one entry, if there is one and the
    /// seal fits it: what the user sealed, whatever the entry says now.
    pub fn kept_of(&self, kind: &str, id: &str) -> Option<Value> {
        let record = self.index.seals.get(&(kind.to_owned(), id.to_owned()))?;
        let kept = record.kept.clone()?;
        self.holds(kind, id, &kept).then_some(kept)
    }

    /// Whether the seal of this entry was made for another session than the
    /// one `said` names: somebody changed whose choice or level the entry
    /// is. What the seal keeps goes on holding for the session it was made
    /// for, so such a seal is never dropped or replaced for the other one
    /// (finding H1 of the review of 25 December 2026). `false` for every
    /// kind that is not about a session, and where no seal keeps anything.
    pub fn seals_other_session(&self, kind: &str, id: &str, said: &Value) -> bool {
        [crate::sets::PANE_SETS_KIND, LEVEL_KIND].contains(&kind)
            && self
                .kept_of(kind, id)
                .is_some_and(|kept| !same_session(kind, &kept, said))
    }

    /// Whether a record of this kind keeps no content, or one its seal
    /// does not fit: the index was written by somebody else.
    pub fn broken(&self, kind: &str) -> bool {
        self.index
            .seals
            .iter()
            .filter(|((known, _), _)| known == kind)
            .any(|((_, id), record)| match &record.kept {
                Some(kept) => !self.holds(kind, id, kept),
                None => true,
            })
    }
}

/// Whether two entries of this kind name the same session, by everything
/// the kind knows a session by: the profile of its host (left out or `null`:
/// this machine), its name, and for a choice of sets when it was made. A part
/// that is left out here is one by which a changed entry could speak for the
/// seal of another session (finding H1 of the review of 25 December 2026, and
/// H1.1 of the review of its fix: the time was left out).
pub(crate) fn same_session(kind: &str, one: &Value, other: &Value) -> bool {
    let profile = |value: &Value| value.get("profile").filter(|id| !id.is_null()).cloned();
    profile(one) == profile(other)
        && one.get("session") == other.get("session")
        && (kind != crate::sets::PANE_SETS_KIND || one.get("created") == other.get("created"))
}

/// How the seals read right now: what a check decides on.
#[derive(Debug, Clone)]
pub enum Reading {
    /// No vault: entries count as stored.
    Unsealed,
    /// No vault, and entries wait for the user's confirmation: those with a
    /// note of their own ([`Seals::hold`]; finding N6 of the fourth review),
    /// and, once a vault ended here or the notes do not read, every one
    /// that gives a right until the user's word in this run
    /// ([`HeldEntries`]; finding P9 of the fifth review). Where there never
    /// was a vault, every one the user did not write or confirm in the
    /// window ([`known`]).
    Held(Arc<HeldEntries>),
    /// The restrictive reading: nothing counts as sealed, for this reason.
    Withheld(SealState),
    /// The vault is open: what carries its seal counts.
    Open(Arc<Opened>),
}

impl Reading {
    /// Whether this value would count as the entry `id` of `kind`.
    pub(crate) fn vouches_for(&self, kind: &str, id: &str, value: &Value) -> bool {
        self.cover(kind, id, value).is_some()
    }

    /// Whether this value of the entry `id` of `kind` counts under this
    /// reading: without a vault always, while the seals cannot be checked
    /// never, with the vault open only if it carries its seal.
    /// With how much of it the seal vouches for.
    fn cover(&self, kind: &str, id: &str, value: &Value) -> Option<Cover> {
        match self {
            Reading::Unsealed => Some(Cover::Whole),
            Reading::Held(held) => held.counts(kind, id, value).then_some(Cover::Whole),
            Reading::Withheld(_) => None,
            Reading::Open(opened) => opened.cover(kind, id, value),
        }
    }

    /// The live entry `id` of `kind`, read from the disk once, with whether
    /// it counts ([`Verified`]). `Ok(None)` if there is no live entry of
    /// this id (never there, or deleted); `Err` as the store says (also for
    /// an id that is no id).
    pub fn entry(
        &self,
        store: &Store,
        kind: &str,
        id: &str,
    ) -> Result<Option<Verified>, StoreError> {
        let Some(entry) = store.get::<Value>(kind, id)? else {
            return Ok(None);
        };
        let Some(value) = entry.value else {
            return Ok(None);
        };
        let cover = self.cover(kind, &entry.id, &value);
        Ok(Some(Verified {
            kind: kind.to_owned(),
            id: entry.id,
            modified: entry.modified,
            device: entry.device,
            value,
            cover,
        }))
    }

    /// Every live entry of `kind`, each read from the disk once, with
    /// whether it counts ([`Verified`]). Files that are no entries are left
    /// out, and so are deleted entries.
    pub fn entries(&self, store: &Store, kind: &str) -> Result<Vec<Verified>, StoreError> {
        let listing = store.list::<Value>(kind)?;
        Ok(listing
            .entries
            .into_iter()
            .filter_map(|entry| {
                let value = entry.value?;
                let cover = self.cover(kind, &entry.id, &value);
                Some(Verified {
                    kind: kind.to_owned(),
                    id: entry.id,
                    modified: entry.modified,
                    device: entry.device,
                    value,
                    cover,
                })
            })
            .collect())
    }
}

/// One entry of the store as it was read once, and whether it counts under
/// the reading of the seals it was read with: its seal was checked over
/// exactly the value in it, and everything used of the entry is parsed from
/// that value. Only [`Reading::entry`] and [`Reading::entries`] make one, so
/// that a check and a use can never read the disk twice (finding M1 of the
/// third review of 22 December 2026).
///
/// The value leaves it by two doors, and which one a reader took stands in
/// its code (finding P13 of the fifth review): [`Verified::counted`] gives
/// it only where it counts, for a use; [`Verified::shown_only`] always, to
/// show it to the user, compare it, or read it restrictively.
#[derive(Debug, Clone, PartialEq)]
pub struct Verified {
    kind: String,
    id: String,
    modified: u64,
    device: String,
    value: Value,
    cover: Option<Cover>,
}

impl Verified {
    /// The kind of the entry.
    pub fn kind(&self) -> &str {
        &self.kind
    }

    /// The id of the entry.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// When it was last changed, as its entry says.
    pub fn modified(&self) -> u64 {
        self.modified
    }

    /// The device that changed it last, as its entry says.
    pub fn device(&self) -> &str {
        &self.device
    }

    /// Whether it counts: no vault, or its seal fits what was read.
    pub fn counts(&self) -> bool {
        self.cover.is_some()
    }

    /// Whether its seal covers only the fields of before
    /// ([`Cover::Earlier`]).
    pub fn covered_in_part(&self) -> bool {
        self.cover == Some(Cover::Earlier)
    }

    /// The value for a use: `None` where it does not count.
    pub fn counted(&self) -> Option<&Value> {
        self.counts().then_some(&self.value)
    }

    /// The value for a use as a `T`: `None` where it does not count or is
    /// none.
    pub fn counted_as<T: DeserializeOwned>(&self) -> Option<T> {
        serde_json::from_value(self.counted()?.clone()).ok()
    }

    /// The value whether it counts or not, for what grants nothing by it:
    /// to show it to the user, to compare it, to read it restrictively.
    /// Data from a file anybody of the user's could have written. Never for
    /// a right: that is [`Verified::counted`].
    pub fn shown_only(&self) -> &Value {
        &self.value
    }

    /// [`Verified::shown_only`] as a `T`; `None` if it is none.
    pub fn shown_as<T: DeserializeOwned>(&self) -> Option<T> {
        serde_json::from_value(self.value.clone()).ok()
    }
}

/// Something the window wrote while the vault was locked, to be done to the
/// index as soon as it is open in this run.
enum Pending {
    /// Seal this content of the entry, if the store still holds it then
    /// and the rule of [`Seals::after_write`] allows it under the index
    /// as it reads at the opening.
    Seal {
        store: Arc<Store>,
        kind: String,
        id: String,
        /// What the seal is made over now ([`sealed_content`]).
        content: Value,
        /// The sealed part of what the entry held before the write.
        before: Option<Value>,
        grants: bool,
        user_edit: bool,
    },
    /// Drop the seal of the entry.
    Drop {
        kind: String,
        id: String,
        /// What the entry said, where it could not be told whether its seal
        /// says the same ([`Seals::dropped_as`]).
        said: Option<Value>,
    },
}

/// What the rule of the window's writes does with the seal of an entry
/// ([`decide`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Decision {
    /// Seal the content written now, with this lineage.
    Seal { lineage: bool },
    /// Drop the seal of the entry: what grants is not sealed on the way.
    Drop,
    /// Leave the seal as it is: one of the form of before
    /// ([`Opened::holds_older`]), which never holds now and only tells the
    /// page "AI" why the entry waits, or that of a bar list, which only
    /// takes.
    Keep,
}

/// The one rule of the window's writes (`docs/SPEC.md`), for a write while
/// the vault is open and for one that waited for its opening alike: what
/// grants is sealed only if the entry is new, or the content before
/// carried its seal and either the user chose the change now or that seal
/// was the user's word ([`may_follow`]; finding M3 of the third review).
/// What grants nothing is sealed always.
fn decide(
    opened: &Opened,
    kind: &str,
    id: &str,
    before: Option<&Value>,
    grants: bool,
    user_edit: bool,
) -> Decision {
    let lineage = may_follow(opened, kind, id, before, user_edit);
    if !grants || lineage {
        return Decision::Seal { lineage };
    }
    // The seal of a bar list holds beside an entry that says something else,
    // and only takes: dropping it for a write over that entry would give.
    let holds_beside = kind == crate::bar_sets::BAR_KIND && opened.has_seal(kind, id);
    if holds_beside || before.is_some_and(|before| opened.holds_older(kind, id, before)) {
        Decision::Keep
    } else {
        Decision::Drop
    }
}

/// The seals of a run. Cheap to clone; every clone is the same seals.
/// Without a place ([`Seals::none`]) there is no vault: entries count as
/// stored.
#[derive(Clone, Default)]
pub struct Seals {
    inner: Option<Arc<Inner>>,
}

struct Inner {
    vault: Arc<dyn SealVault>,
    /// The key and the index while the vault is open, read once after it
    /// opened; `None` while it is locked, wiped at every lock.
    cache: Mutex<Option<Arc<Opened>>>,
    /// What told the index from every other one right before the copy was read
    /// ([`SealVault::stamp`]; [`Seals::look_again`]).
    cached_at: Mutex<Option<String>>,
    /// One read or change of the index at a time: two at once would lose
    /// one.
    turn: Mutex<()>,
    /// The vault was there in this run (or the record saw what only a
    /// vault leaves behind at the start): if it is gone now, that is not
    /// taken for "no vault" ([`SealState::Gone`]). Shared with the record
    /// of the run ([`VaultSeen`]).
    seen: VaultSeen,
    /// What was kept with the seals of each kind that keeps its content
    /// ([`keeps_content`]) at the last read in this run: the user's
    /// patterns hold while the vault is locked, and a session isolated by
    /// its seal stays so. `None` until the index was read once.
    remembered: Mutex<Option<Remembered>>,
    /// What the window wrote while the vault was locked, for the next
    /// opening in this run. In memory only.
    pending: Mutex<Vec<Pending>>,
    /// The seals of a yes that is none, which the vault did not let go
    /// ([`void`]).
    void: Mutex<void::Void>,
    /// The entries that wait for the user's confirmation since a missing
    /// vault was said to be gone. They count for nothing without a vault;
    /// with a new one its seals decide.
    held: Mutex<Arc<HeldEntries>>,
    /// This run was one without a vault.
    without_vault: AtomicBool,
    /// The entries that counted by a note of this device at the moment the
    /// vault was set up in this run, with the digest of what each said
    /// ([`Seals::noted`]). In memory only: after a restart each entry waits
    /// for a yes of its own.
    at_set_up: Mutex<Vec<known::Known>>,
    /// What the user restricted, as the vault keeps it.
    limits: limits::Held,
    /// The log heard that the seals or the register do not read, and they
    /// still do not.
    unreadable_said: AtomicBool,
}

/// The rights entries that wait for the user's confirmation without a vault
/// ([`Reading::Held`]).
///
/// Two things make an entry wait:
///
/// - **A note in the store** ([`HELD_KIND`]), for an entry copied from
///   another instance of Mimir and for one that counted for nothing when a
///   vault ended, so that a restart does not release it.
/// - **A vault that ended** ([`HeldEntries::run`]). Notes are files of the
///   user's like the entries they speak of: whoever plants an entry can
///   remove its note. So once a vault ended here, no entry that gives a
///   right counts at a start; each counts for the run in which the user
///   wrote or confirmed it, with the content it had then, which is kept in
///   memory alone. The same holds where the notes do not read: what waits
///   is not known then, so everything does (finding P9 of the fifth
///   review).
///
/// Who never had a vault: every entry that gives a right and that the user
/// neither wrote nor confirmed in the window as it stands ([`known`];
/// finding R3, part c, of the seventh review).
#[derive(Debug, Default, Clone)]
pub struct HeldEntries {
    /// Kind and id of each, and the id of its note.
    notes: BTreeMap<(String, String), String>,
    store: Option<Arc<Store>>,
    /// Set once a vault ended: what the user said yes to in this run, by
    /// kind and id, with the part a seal would be made over.
    run: Option<BTreeMap<(String, String), Value>>,
    /// No vault ever was here: what the user wrote or confirmed is noted in
    /// the store and holds over a restart ([`known`]).
    noted: bool,
    /// What was taken over at the first start with notes, as its marker
    /// lists it, and when ([`taken_over`]).
    taken_over: Vec<known::Known>,
    taken_over_at: Option<u64>,
}

impl HeldEntries {
    /// Whether nothing waits, whatever is stored.
    fn is_empty(&self) -> bool {
        self.notes.is_empty() && self.run.is_none() && !self.noted
    }

    /// Whether this entry waits by a note of its own.
    pub fn has(&self, kind: &str, id: &str) -> bool {
        self.notes.contains_key(&(kind.to_owned(), id.to_owned()))
    }

    /// Whether this value of the entry counts without a vault.
    fn counts(&self, kind: &str, id: &str, value: &Value) -> bool {
        match &self.run {
            Some(said) if GRANTING_KINDS.contains(&kind) => {
                said.get(&(kind.to_owned(), id.to_owned())) == Some(&sealed_content(kind, value))
            }
            _ if self.has(kind, id) => false,
            _ if self.noted && GRANTING_KINDS.contains(&kind) => self
                .store
                .as_ref()
                .is_some_and(|store| known::is_known(store, kind, id, value)),
            _ => true,
        }
    }
}

/// The kind of the notes of [`HeldEntries`], one entry each.
pub const HELD_KIND: &str = "awaits_confirmation";

/// The one note that is about no entry: a vault ended here
/// ([`HeldEntries::run`]). Its second witness lies beside the markers of the
/// vault (`crate::vault_marker::VaultMarkers::leave_ended`).
const ENDED_NOTE: (&str, &str) = ("vault", "ended");

/// What of the stored entries counted, and what did not, right before a
/// vault ends ([`Seals::before_end`]).
#[derive(Debug, Default)]
pub struct BeforeEnd {
    /// Kind and id of the entries that counted for nothing.
    waiting: Vec<(String, String)>,
    /// Kind, id and sealed part of those that counted.
    counting: Vec<(String, String, Value)>,
}

/// The value of a note: which entry waits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct HeldNote {
    kind: String,
    entry: String,
}

/// The kinds whose entries give a right as they are stored. The user's
/// patterns and the levels of panes are not among them: they only make the
/// gate stricter, and hold with or without a seal.
pub(crate) const GRANTING_KINDS: &[&str] = &[
    crate::access::RULE_KIND,
    crate::access::DEVELOPER_KIND,
    PROFILE_KIND,
    SESSION_KIND,
    crate::access::SWITCH_KIND,
    crate::sets::SET_KIND,
    crate::sets::PANE_SETS_KIND,
    crate::bar_sets::LOCAL_MODE_KIND,
    crate::presets::PRESET_KIND,
    crate::client_keys::CLIENT_KIND,
];

impl HeldCopy for Inner {
    /// A lock wipes the key and the index from memory. Quick, and without
    /// a call of the vault.
    fn end(&self) {
        *lock(&self.cache) = None;
        self.limits.stale();
    }
}

impl fmt::Debug for Seals {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Seals")
            .field("vault", &self.inner.is_some())
            .finish()
    }
}

impl Seals {
    /// Seals kept in this place, with a latch of their own.
    pub fn new(vault: Arc<dyn SealVault>) -> Self {
        Self::with_seen(vault, VaultSeen::new())
    }

    /// Seals kept in this place that ask `seen` whether a vault was seen
    /// in this run: the core gives the one latch of the run to the record
    /// and to the seals, so that a vault the record saw at the start is
    /// not taken for "no vault" here either.
    pub fn with_seen(vault: Arc<dyn SealVault>, seen: VaultSeen) -> Self {
        let inner = Arc::new(Inner {
            limits: limits::Held::new(vault.clone()),
            vault,
            cache: Mutex::new(None),
            cached_at: Mutex::new(None),
            turn: Mutex::new(()),
            seen,
            remembered: Mutex::new(None),
            pending: Mutex::new(Vec::new()),
            void: Mutex::default(),
            held: Mutex::default(),
            without_vault: AtomicBool::new(false),
            at_set_up: Mutex::default(),
            unreadable_said: AtomicBool::new(false),
        });
        let listener: Arc<dyn HeldCopy> = inner.clone();
        inner.vault.tell_on_lock(Arc::downgrade(&listener));
        Self { inner: Some(inner) }
    }

    /// Seals of the vault of the run.
    pub fn of_vault(vault: Arc<Vault>) -> Self {
        Self::new(Arc::new(VaultSeals::new(vault)))
    }

    /// Seals of the vault of the run, with the latch of the run.
    pub fn of_vault_seen(vault: Arc<Vault>, seen: VaultSeen) -> Self {
        Self::with_seen(Arc::new(VaultSeals::new(vault)), seen)
    }

    /// The same, with the places of the witness that seals were made for
    /// this vault (those of its markers): what the program uses.
    pub fn of_vault_witnessed(
        vault: Arc<Vault>,
        seen: VaultSeen,
        witness: Vec<std::path::PathBuf>,
    ) -> Self {
        Self::with_seen(Arc::new(VaultSeals::with_witness(vault, witness)), seen)
    }

    /// No vault in this run at all: entries count as stored.
    pub fn none() -> Self {
        Self::default()
    }

    /// What can be said of the seals right now.
    pub fn state(&self) -> SealState {
        match self.reading() {
            Reading::Unsealed => SealState::NoVault,
            Reading::Held(held) if held.run.is_none() => SealState::NoVault,
            Reading::Held(_) => SealState::AfterVault,
            Reading::Withheld(state) => state,
            // What the user restricted was kept and does not read: said the
            // same way, and made anew the same way ([`Seals::start_anew`]).
            // No right is given until then.
            Reading::Open(_) if self.limits() == limits::InForce::Unreadable => {
                SealState::Unreadable
            }
            Reading::Open(_) => SealState::Open {
                rollback_checked: self
                    .inner
                    .as_ref()
                    .is_some_and(|inner| inner.vault.rollback_checked()),
            },
        }
    }

    /// How the seals read right now. While the vault is open the key and
    /// the index are read once and kept until the next lock; reading them
    /// is no use of the vault.
    pub fn reading(&self) -> Reading {
        let Some(inner) = self.inner.as_ref() else {
            return Reading::Unsealed;
        };
        let state = inner.vault.state();
        // The one latch decides whether "not set up" is believed.
        let counts = inner.seen.counts(state);
        match state {
            VaultState::NotSetUp => {
                inner.end();
                if counts {
                    Reading::Withheld(SealState::Gone)
                } else {
                    inner.without_vault.store(true, Ordering::Relaxed);
                    let held = lock(&inner.held).clone();
                    if held.is_empty() {
                        Reading::Unsealed
                    } else {
                        Reading::Held(held)
                    }
                }
            }
            VaultState::Locked => {
                inner.end();
                Reading::Withheld(SealState::Locked)
            }
            VaultState::Unlocked => match self.opened(inner) {
                Some(opened) => Reading::Open(opened),
                None => Reading::Withheld(SealState::Unreadable),
            },
        }
    }

    /// The same from the vault, whatever is in memory: for what is written on
    /// the word of the seals.
    pub(crate) fn read_again(&self) -> Reading {
        if let Some(inner) = self.inner.as_ref() {
            *lock(&inner.cache) = None;
        }
        self.reading()
    }

    /// The key and the index, from memory or read now (and what waited
    /// for the opening done to them). `None` if they do not read, or the
    /// vault locked meanwhile.
    fn opened(&self, inner: &Inner) -> Option<Arc<Opened>> {
        if let Some(opened) = lock(&inner.cache).clone() {
            return inner.vault.is_open().then_some(opened);
        }
        let _turn = lock(&inner.turn);
        if let Some(opened) = lock(&inner.cache).clone() {
            return inner.vault.is_open().then_some(opened);
        }
        // Before the read: what is written meanwhile is read again.
        let stamp = inner.vault.stamp(INDEX_NAME);
        let (mut opened, made) = read_or_make(inner.vault.as_ref())?;
        if made {
            self.note_set_up(inner);
        }
        let pending = std::mem::take(&mut *lock(&inner.pending));
        if !pending.is_empty() {
            let done = change_index(inner.vault.as_ref(), &opened.key, &mut |opened| {
                for item in &pending {
                    apply(opened, item);
                }
                true
            });
            match done {
                Some((changed, true)) => {
                    opened = changed;
                    inner.void_is_gone(&pending);
                }
                // Kept for the next try; what is in memory is what the
                // vault keeps.
                _ => {
                    lock(&inner.pending).extend(pending);
                    (opened, _) = read_or_make(inner.vault.as_ref())?;
                }
            }
        }
        // But for a seal that is none: that one counts for nothing meanwhile.
        inner.without_void(&mut opened);
        let opened = Arc::new(opened);
        *lock(&inner.remembered) = Some(remember(&opened));
        *lock(&inner.cached_at) = stamp;
        keep_while_open(inner, opened.clone()).then_some(opened)
    }

    /// Before a decision about a client: lets go of the copy of the index if
    /// any window wrote it since it was read, so that the next look reads it
    /// anew. A seal the user took away in another window still stands in the
    /// copy, and the old file, put back, would fit it. Quick, and waits for
    /// nobody.
    pub(crate) fn look_again(&self) {
        let Some(inner) = self.inner.as_ref() else {
            return;
        };
        let now = inner.vault.stamp(INDEX_NAME);
        let is_current = *lock(&inner.cached_at) == now;
        if !is_current {
            *lock(&inner.cache) = None;
        }
    }

    /// Whether the key or the index of the seals does not read right now,
    /// or is gone although the vault lists it ([`SealState::Unreadable`]):
    /// looked at without making anything and without keeping it, for the
    /// log after an opening of the vault. `false` without a vault, while it
    /// is not open, and where nothing of the seals was ever kept.
    pub fn unreadable_now(&self) -> bool {
        let Some(inner) = self.inner.as_ref() else {
            return false;
        };
        inner.vault.is_open()
            && (matches!(read_kept(inner.vault.as_ref()), Kept::Unreadable)
                || Self::limits_unreadable(inner))
    }

    /// Whether the log heard that they do not read ([`Seals::unreadable_now`]).
    pub(crate) fn unreadable_said(&self, said: bool) {
        if let Some(inner) = self.inner.as_ref() {
            inner.unreadable_said.store(said, Ordering::SeqCst);
        }
    }

    pub(crate) fn is_unreadable_said(&self) -> bool {
        self.inner
            .as_ref()
            .is_some_and(|inner| inner.unreadable_said.load(Ordering::SeqCst))
    }

    /// Makes the key and the index of the seals anew while they do not read
    /// or are gone although the vault lists them ([`SealState::Unreadable`];
    /// `docs/SPEC.md`, "Siegel neu anlegen"): what is there is replaced,
    /// not repaired. Whoever calls this has checked a fresh proof of the
    /// vault and written the entry of the log (`seals_started_anew`);
    /// here only the state of the seals is checked, under the one turn at
    /// the index.
    ///
    /// No rights entry is sealed by it, and what the window wrote while
    /// the vault was locked and waited for an opening is dropped with the
    /// old index: every rule, the developer mode, every profile that is no
    /// server and every remembered session that is not isolated is without
    /// its seal afterwards, grants nothing, and is listed on the page "AI"
    /// for the user to confirm again (`crate::access::Gate::unconfirmed`).
    ///
    /// Carried over is only what this run last read under valid seals of
    /// what makes Mimir stricter ([`Seals::remembered_of`]): the user's
    /// patterns, and the remembered sessions whose seal kept that they are
    /// isolated (the third review, M6). Nothing of it grants. It is kept in
    /// the new index as before, so that a pattern removed, or a session
    /// deleted or made not isolated, from outside while the seals did not
    /// read is listed for the user to confirm or undo, and is not taken for
    /// the user's word. Each carried seal is made without lineage
    /// ([`SealRecord::lineage`]): the old lineage was not kept in memory,
    /// and without it a content that grants never follows on its own.
    ///
    /// The new index is written first, then the new key, each in the place
    /// of what is there. A crash between the two leaves the old key beside
    /// the new index (whose seals then do not fit: nothing counts that the
    /// user did not confirm) or the old unreadable key (still
    /// [`SealState::Unreadable`]). Both are read back as an opening reads
    /// them. `false`, and nothing written, without a vault, while it is not
    /// open, or while the seals read; `false` as well if the vault did not
    /// take a write.
    ///
    /// What the user restricted is kept beside the seals, in its register
    /// (`limits`). Where that does not read it is written anew after them, and
    /// begins with nothing allowed. Where the seals read, only that is done.
    pub fn start_anew(&self) -> bool {
        let Some(inner) = self.inner.as_ref() else {
            return false;
        };
        if !inner.vault.is_open() {
            return false;
        }
        if matches!(read_kept(inner.vault.as_ref()), Kept::Unreadable) {
            // The mark of the register goes with the index: asked before.
            let lost = inner.limits_do_not_read();
            return self.start_index_anew(inner) && (!lost || self.limits_anew(inner));
        }
        self.limits() == limits::InForce::Unreadable && self.limits_anew(inner)
    }

    fn start_index_anew(&self, inner: &Inner) -> bool {
        let _turn = lock(&inner.turn);
        if !inner.vault.is_open() || !matches!(read_kept(inner.vault.as_ref()), Kept::Unreadable) {
            return false;
        }
        let Some(key) = random_key() else {
            return false;
        };
        // What this run read, else what the vault keeps beside the index: an
        // index damaged before the start was never read (finding N5 of the
        // fourth review).
        let remembered = lock(&inner.remembered)
            .clone()
            .or_else(|| read_strict(inner.vault.as_ref()))
            .unwrap_or_default();
        let index = carried_over(&key, &remembered);
        lock(&inner.pending).clear();
        lock(&inner.void).clear();
        inner.end();
        if !write_index(inner.vault.as_ref(), &index) {
            return false;
        }
        if inner.vault.put(KEY_NAME, key.0.as_slice()).is_err() {
            return false;
        }
        // What counts is what the vault keeps, read back the way every
        // opening reads it.
        let Kept::Read(opened) = read_kept(inner.vault.as_ref()) else {
            return false;
        };
        if opened.key.0.as_slice() != key.0.as_slice() || opened.index != index {
            return false;
        }
        let opened = Arc::new(opened);
        *lock(&inner.remembered) = Some(remember(&opened));
        keep_while_open(inner, opened)
    }

    /// Reads which entries wait for a confirmation without a vault, at the
    /// start of the core. `ended`: the second witness says that a vault
    /// ended here (`crate::vault_marker::VaultMarkers::ended`).
    ///
    /// Notes that cannot be listed, or one that does not read, leave it
    /// open what waits: then nothing that gives a right counts until the
    /// user confirms it, never everything (finding P9 of the fifth review).
    pub fn load_held(&self, store: &Arc<Store>, ended: bool) {
        let Some(inner) = self.inner.as_ref() else {
            return;
        };
        let (mut notes, unread) = match store.list::<HeldNote>(HELD_KIND) {
            Ok(listing) => {
                let notes: BTreeMap<(String, String), String> = listing
                    .live()
                    .filter_map(|entry| {
                        let note = entry.value.clone()?;
                        Some(((note.kind, note.entry), entry.id.clone()))
                    })
                    .collect();
                (notes, !listing.damaged.is_empty())
            }
            Err(_) => (BTreeMap::new(), true),
        };
        // That there has to be a register beside the vault is about no entry.
        notes.retain(|(about, _), _| !beside::is_mark(about));
        inner.limits.use_store(store);
        let (kind, entry) = ENDED_NOTE;
        let noted = notes.remove(&(kind.to_owned(), entry.to_owned())).is_some();
        let after_vault = noted || unread || ended;
        *lock(&inner.held) = Arc::new(HeldEntries {
            notes,
            store: Some(Arc::clone(store)),
            run: after_vault.then(BTreeMap::new),
            noted: !after_vault,
            taken_over: Vec::new(),
            taken_over_at: None,
        });
        // A run that broke off right after a vault ended left only the draft.
        // Where a vault is missing nobody said yet that it is gone.
        if matches!(self.reading(), Reading::Unsealed | Reading::Held(_)) {
            let _ = self.limits_from_draft(inner);
        }
    }

    /// What counts of the entries that give a right, and what does not,
    /// asked right before a vault ends: while it is locked or missing none
    /// counts. `None` if they cannot be listed.
    pub fn before_end(&self, store: &Store) -> Option<BeforeEnd> {
        let reading = self.reading();
        let mut found = BeforeEnd::default();
        for kind in GRANTING_KINDS {
            for read in reading.entries(store, kind).ok()? {
                let (kind, id) = ((*kind).to_owned(), read.id().to_owned());
                match read.counted() {
                    Some(value) => {
                        let content = sealed_content(&kind, value);
                        found.counting.push((kind, id, content));
                    }
                    None => found.waiting.push((kind, id)),
                }
            }
        }
        Some(found)
    }

    /// Notes that a vault ends here: from the next start on, no entry that
    /// gives a right counts before the user's word in that run. Written
    /// before the vault goes; while there is one, the note says nothing.
    /// `false` if it could not be kept.
    pub fn note_end(&self, store: &Arc<Store>) -> bool {
        if self.inner.is_none() {
            return true;
        }
        let (kind, entry) = ENDED_NOTE;
        let note = HeldNote {
            kind: kind.to_owned(),
            entry: entry.to_owned(),
        };
        let there = store.list::<HeldNote>(HELD_KIND).is_ok_and(|listing| {
            listing
                .entries
                .iter()
                .any(|kept| kept.deleted.is_none() && kept.value.as_ref() == Some(&note))
        });
        self.limits_place(store);
        (there || Store::new_id().is_ok_and(|id| store.put(HELD_KIND, &id, &note).is_ok()))
            && self.limits_draft()
    }

    /// The vault ends: what counted until now goes on counting in this run,
    /// as it stood, and everything else waits for the user's confirmation.
    /// `false` if a note for the next run could not be kept.
    pub fn end_with(&self, store: &Arc<Store>, before: BeforeEnd) -> bool {
        let Some(inner) = self.inner.as_ref() else {
            return true;
        };
        let kept = self.hold(store, before.waiting);
        let mut held = lock(&inner.held);
        let mut after = HeldEntries::clone(&held);
        after.run = Some(
            before
                .counting
                .into_iter()
                .map(|(kind, id, content)| ((kind, id), content))
                .collect(),
        );
        *held = Arc::new(after);
        kept
    }

    /// Whether an entry can be made to wait ([`Seals::hold`]): there is a
    /// place for a vault, set up or not.
    pub fn can_hold(&self) -> bool {
        self.inner.is_some()
    }

    /// These entries (kind and id) wait for the user's confirmation once
    /// there is no vault: they counted for nothing while there was one, and
    /// its end is no word of the user's for them. They wait in this run in
    /// any case; `false` if a note for the next one could not be kept.
    pub fn hold(&self, store: &Arc<Store>, entries: Vec<(String, String)>) -> bool {
        let Some(inner) = self.inner.as_ref() else {
            return true;
        };
        let mut held = lock(&inner.held);
        let mut more = HeldEntries::clone(&held);
        more.store = Some(Arc::clone(store));
        let mut kept = true;
        for (kind, entry) in entries {
            // What the user said yes to in this run is not said of what
            // comes under the same id now.
            if let Some(said) = more.run.as_mut() {
                said.remove(&(kind.clone(), entry.clone()));
            }
            if more.has(&kind, &entry) {
                continue;
            }
            let note = HeldNote { kind, entry };
            let id = Store::new_id().unwrap_or_default();
            kept &= store.put(HELD_KIND, &id, &note).is_ok();
            more.notes.insert((note.kind, note.entry), id);
        }
        *held = Arc::new(more);
        kept
    }

    /// The user confirmed or wrote this content of the entry in the window,
    /// or (`None`) the entry is gone by the user's hand: it waits no longer.
    /// `false` if its note stays.
    fn release_held(&self, kind: &str, id: &str, content: Option<&Value>) -> bool {
        let Some(inner) = self.inner.as_ref() else {
            return true;
        };
        let mut held = lock(&inner.held);
        let place = (kind.to_owned(), id.to_owned());
        let note = held.notes.get(&place).cloned();
        // With a vault its seal says it, and no note is written beside it.
        let noted = held.noted
            && held.run.is_none()
            && GRANTING_KINDS.contains(&kind)
            && inner.vault.state() == VaultState::NotSetUp;
        if noted {
            let kept = held
                .store
                .as_ref()
                .is_some_and(|store| known::keep(store, kind, id, content));
            if !kept {
                return false;
            }
        }
        if note.is_none() && held.run.is_none() {
            return true;
        }
        if let Some((store, note)) = held
            .store
            .as_ref()
            .zip(note.as_ref().filter(|note| !note.is_empty()))
        {
            if store.delete(HELD_KIND, note).is_err() {
                return false;
            }
        }
        let mut after = HeldEntries::clone(&held);
        after.notes.remove(&place);
        if let Some(said) = after.run.as_mut() {
            match content {
                Some(content) => said.insert(place, sealed_content(kind, content)),
                None => said.remove(&place),
            };
        }
        *held = Arc::new(after);
        true
    }

    /// The user ended the vault in the window: from now on there is no
    /// vault, and entries count as stored (as at a start without one).
    pub fn vault_ended(&self) {
        self.vault_ended_with(|| {});
    }

    /// The same. `leaves` takes away what else says that there is a vault: it
    /// is done once what was restricted stands beside the vault, and while the
    /// vault still counts as missing, so that none is set up in between. Where
    /// the disk does not take that, it is not done: the next start finds a
    /// missing vault then, and the strictest (finding L2 of the review of
    /// `9e941716`).
    pub fn vault_ended_with(&self, leaves: impl FnOnce()) {
        if self.limits_leave() {
            leaves();
        }
        self.vault_is_over();
    }

    /// The last step of an end, after [`Seals::limits_leave`]: there is no vault
    /// for this run any more.
    pub(crate) fn vault_is_over(&self) {
        if let Some(inner) = self.inner.as_ref() {
            inner.end();
            inner.limits.ended();
            inner.seen.ended();
            lock(&inner.pending).clear();
            lock(&inner.void).clear();
        }
    }

    /// What was kept with the seals of the user's patterns at the last read
    /// of the index in this run, whose seals fit. `None` if it was never
    /// read.
    pub fn remembered(&self) -> Option<Vec<(String, Value)>> {
        self.remembered_of(PATTERN_KIND)
    }

    /// What was kept with the seals of `kind` at the last read of the index
    /// in this run, whose seals fit: for the patterns and the remembered
    /// sessions ([`keeps_content`]). `None` if it was never read, and for
    /// every other kind.
    pub fn remembered_of(&self, kind: &str) -> Option<Vec<(String, Value)>> {
        let inner = self.inner.as_ref()?;
        let remembered = lock(&inner.remembered);
        remembered.as_ref()?.get(kind).cloned()
    }

    /// Gives every seal of `kind` that keeps no content yet
    /// ([`stores_content`]; a seal made before the kind kept it) the content
    /// of its entry, where the entry as it stands carries that very seal.
    /// No seal is made or changed by it: only what it was made over is
    /// written beside it. `false` if the vault is not open or the index
    /// cannot be written.
    pub fn keep_contents(&self, store: &Store, kind: &str) -> bool {
        let Some(inner) = self.inner.as_ref() else {
            return false;
        };
        if !stores_content(kind) {
            return true;
        }
        let Reading::Open(opened) = self.reading() else {
            return false;
        };
        let missing: Vec<(String, Value)> = opened
            .index
            .seals
            .iter()
            .filter(|((known, _), record)| known == kind && record.kept.is_none())
            .filter_map(|((_, id), _)| {
                let value = store.get::<Value>(kind, id).ok()??.value?;
                opened
                    .holds(kind, id, &value)
                    .then(|| (id.clone(), sealed_content(kind, &value)))
            })
            .collect();
        if missing.is_empty() {
            return true;
        }
        self.change(inner, |opened| {
            for (id, content) in &missing {
                // Only where the seal still fits what is kept beside it.
                if !opened.holds(kind, id, content) {
                    continue;
                }
                if let Some(record) = opened.index.seals.get_mut(&(kind.to_owned(), id.clone())) {
                    record.kept = Some(content.clone());
                }
            }
            true
        })
    }

    /// Seals `content` as the entry `id` of `kind`, as the user's word in
    /// the window, in the place of its seal before: the value the window
    /// has just written, or the one the user saw and confirmed on the page
    /// "AI". Never a value read back from the store for it: the file may
    /// have changed in between, and that change would get the seal
    /// (finding M2 of the third review). If the file differs from
    /// `content`, its seal does not fit it, and it counts for nothing.
    ///
    /// `true` if it is sealed now; `false` if there is no vault, it is not
    /// open or the index cannot be written. Nothing waits for a later
    /// opening: whoever calls this while the vault is locked refuses the
    /// change instead (`docs/SPEC.md`).
    pub fn seal_written(&self, kind: &str, id: &str, content: &Value) -> bool {
        // With a vault the seal is the user's word; a note of a time
        // without one that still waits goes with it.
        self.seal(kind, id, content, true) && self.release_held(kind, id, Some(content))
    }

    /// Seals this content of the entry `id` of `kind`.
    fn seal(&self, kind: &str, id: &str, content: &Value, lineage: bool) -> bool {
        let Some(inner) = self.inner.as_ref() else {
            return false;
        };
        match self.reading() {
            Reading::Open(_) => {}
            // Without a vault nothing is sealed; what waited is released.
            Reading::Held(_) => return self.release_held(kind, id, Some(content)),
            Reading::Unsealed | Reading::Withheld(_) => return false,
        }
        // An older seal of the entry that is none is replaced by this one.
        let was_void = lock(&inner.void).remove(&(kind.to_owned(), id.to_owned()));
        let is_sealed = self.change(inner, |opened| {
            let content = sealed_content(kind, content);
            let record = SealRecord {
                kind: kind.to_owned(),
                id: id.to_owned(),
                mac: hex(mac(&opened.key, kind, id, &content).as_slice()),
                lineage,
                kept: stores_content(kind).then(|| content.clone()),
            };
            let place = (kind.to_owned(), id.to_owned());
            if !opened.index.seals.contains_key(&place) && opened.index.seals.len() >= MAX_SEALS {
                return false;
            }
            opened.index.seals.insert(place, record);
            true
        });
        if is_sealed {
            inner.is_sealed_anew(kind, id);
        } else if was_void {
            lock(&inner.void).insert((kind.to_owned(), id.to_owned()));
            *lock(&inner.cache) = None;
        }
        is_sealed
    }

    /// Whether the index has no room for one more seal. An entry of the
    /// user's stays without one then: what gives a right gives nothing, and
    /// what takes one holds by its entry alone. The page "AI" says so.
    pub fn is_full(&self) -> bool {
        matches!(self.reading(), Reading::Open(opened) if opened.index.seals.len() >= MAX_SEALS)
    }

    /// Drops the seal of the entry `id` of `kind`. `true` if it is gone
    /// now (or there was none, or there is no vault); `false` while the
    /// vault is locked or the index cannot be written.
    pub fn unseal(&self, kind: &str, id: &str) -> bool {
        let Some(inner) = self.inner.as_ref() else {
            return true;
        };
        match self.reading() {
            Reading::Unsealed => true,
            Reading::Held(_) => self.release_held(kind, id, None),
            Reading::Withheld(_) => false,
            Reading::Open(_) => {
                // Asked of the vault, not of the copy of this window: another
                // one may have made the seal.
                let mut had_none = false;
                let dropped = self.change(inner, |opened| {
                    let place = (kind.to_owned(), id.to_owned());
                    had_none = opened.index.seals.remove(&place).is_none();
                    !had_none
                });
                let is_gone = dropped || had_none;
                if is_gone {
                    inner.is_sealed_anew(kind, id);
                }
                is_gone
            }
        }
    }

    /// The seal of an entry the window writes now from its own state (a
    /// remembered session, a profile the user saved), called right after
    /// the write. `before` is the content the entry had (`None` for a new
    /// entry); `after` the content the window has just written (`None`: it
    /// deleted the entry). The seal is made over `after` as the window
    /// wrote it, never over what the store holds a moment later. `grants`
    /// says whether the content written now grants or hides nothing less
    /// than the restrictive reading (a session that is not isolated, a
    /// profile that is no server); `user_edit` that the user typed or chose
    /// the sealed part of it now.
    ///
    /// The rule (`docs/SPEC.md`): what grants is sealed only if the entry
    /// is new, or the content before carried its seal and either the user
    /// chose the change now or that seal was the user's word
    /// ([`SealRecord::lineage`]). An edit of the user's over a content that
    /// does not carry its seal is no word for the rest of it: a field
    /// changed by hand beside the one the user typed would get the seal
    /// with it (finding M3 of the third review). Such an entry is left
    /// without a seal, and the page "AI" lists it with everything it says,
    /// for the user to confirm. So no write of the window turns a content
    /// nobody sealed into one with a seal on the way, also not through a
    /// step that grants nothing (an isolation of a pane the window lifts
    /// again by itself). What grants nothing is sealed always, so that an
    /// older version that granted cannot be put back. A write that leaves
    /// the sealed part as it was changes nothing. With the vault locked the
    /// same is decided at its next opening in this run, under the index as
    /// it reads then ([`decide`]). A seal of the form of before that does
    /// not hold now is left as it is where the rule would drop it, so that
    /// the page "AI" can say why the entry waits ([`Opened::holds_older`]).
    #[allow(clippy::too_many_arguments)]
    pub fn after_write(
        &self,
        store: &Arc<Store>,
        kind: &str,
        id: &str,
        before: Option<&Value>,
        after: Option<&Value>,
        grants: bool,
        user_edit: bool,
    ) {
        let Some(inner) = self.inner.as_ref() else {
            return;
        };
        let Some(content) = after else {
            self.dropped(kind, id);
            return;
        };
        // The part the seal is made over did not change: the seal it had
        // (or that it had none) stays as it is.
        if before
            .is_some_and(|before| sealed_content(kind, before) == sealed_content(kind, content))
        {
            return;
        }
        match self.reading() {
            Reading::Unsealed => {}
            // An entry that waits goes on waiting: a write of the window is
            // no word for all it says. Once a vault ended, a new entry and
            // one that counted before the write count for this run, by the
            // same rule as with a vault ([`decide`]).
            Reading::Held(held) => {
                let follows = !grants || before.is_none_or(|before| held.counts(kind, id, before));
                if (held.run.is_some() || held.noted) && follows {
                    let _ = self.release_held(kind, id, Some(content));
                }
            }
            // The seal is the word for another session: it stays.
            Reading::Open(opened) if opened.seals_other_session(kind, id, content) => {}
            Reading::Open(opened) => match decide(&opened, kind, id, before, grants, user_edit) {
                Decision::Seal { lineage } => {
                    let _ = self.seal(kind, id, content, lineage);
                }
                Decision::Drop => {
                    let _ = self.unseal(kind, id);
                }
                Decision::Keep => {}
            },
            Reading::Withheld(_) => {
                // Whether the content before carried its seal cannot be
                // told now: decided at the opening, from what is known now.
                lock(&inner.pending).push(Pending::Seal {
                    store: store.clone(),
                    kind: kind.to_owned(),
                    id: id.to_owned(),
                    content: sealed_content(kind, content),
                    before: before.map(|before| sealed_content(kind, before)),
                    grants,
                    user_edit,
                });
            }
        }
    }

    /// An entry the window deleted: its seal goes, now or at the next
    /// opening in this run, so that a copy put back counts for nothing.
    pub fn dropped(&self, kind: &str, id: &str) {
        let Some(inner) = self.inner.as_ref() else {
            return;
        };
        if !self.unseal(kind, id) {
            lock(&inner.pending).push(Pending::Drop {
                kind: kind.to_owned(),
                id: id.to_owned(),
                said: None,
            });
        }
    }

    /// As [`Seals::dropped`], for an entry about a session that was found by
    /// what it says (`said`) and not by what its seal keeps: the seal stays
    /// if it was made for another session, now or at the next opening.
    pub fn dropped_as(&self, kind: &str, id: &str, said: &Value) {
        let Some(inner) = self.inner.as_ref() else {
            return;
        };
        match self.reading() {
            Reading::Open(opened) if opened.seals_other_session(kind, id, said) => {}
            Reading::Withheld(_) => lock(&inner.pending).push(Pending::Drop {
                kind: kind.to_owned(),
                id: id.to_owned(),
                said: Some(said.clone()),
            }),
            _ => self.dropped(kind, id),
        }
    }

    /// One change of the index: read, changed, written into the
    /// vault, and only then taken as what holds. `false` if `change` said
    /// no or the vault did not take it.
    ///
    /// Read from the vault itself in the turn of the write, not from the copy
    /// of this window: another window has its own, and whichever wrote last
    /// took the other's seals away (survey of 26 December 2026, S1 3).
    fn change(&self, inner: &Inner, mut change: impl FnMut(&mut Opened) -> bool) -> bool {
        // Its key alone is used; the copy may go meanwhile ([`Seals::look_again`]).
        let Some(current) = self.opened(inner) else {
            return false;
        };
        let _turn = lock(&inner.turn);
        let stamp = inner.vault.stamp(INDEX_NAME);
        let changed = change_index(inner.vault.as_ref(), &current.key, &mut change);
        let Some((mut opened, written)) = changed else {
            return false;
        };
        inner.without_void(&mut opened);
        let opened = Arc::new(opened);
        *lock(&inner.remembered) = Some(remember(&opened));
        *lock(&inner.cached_at) = stamp;
        keep_while_open(inner, opened);
        written
    }
}

/// Keeps the key and the index in memory only while the vault is open, and
/// says whether it kept them. The one place that sets the copy.
///
/// Kept first, asked after (finding L1 of the third review): a lock takes
/// the key of the vault first and then wipes this copy
/// ([`Vault::lock`], [`HeldCopy::end`]). Asked first and kept after, a
/// lock between the two wiped an empty place, and the copy kept after it
/// stayed in memory while the vault was locked. This way either the lock's
/// wipe comes after the copy is kept, or the question here sees the vault
/// locked and wipes it itself.
fn keep_while_open(inner: &Inner, opened: Arc<Opened>) -> bool {
    *lock(&inner.cache) = Some(opened);
    if inner.vault.is_open() {
        return true;
    }
    *lock(&inner.cache) = None;
    false
}

/// Does one thing the window wrote while the vault was locked to the index
/// that was just read.
fn apply(opened: &mut Opened, item: &Pending) {
    match item {
        Pending::Drop { kind, id, said } => {
            if said
                .as_ref()
                .is_some_and(|said| opened.seals_other_session(kind, id, said))
            {
                return;
            }
            opened.index.seals.remove(&(kind.clone(), id.clone()));
        }
        Pending::Seal {
            store,
            kind,
            id,
            content,
            before,
            grants,
            user_edit,
        } => {
            if opened.seals_other_session(kind, id, content) {
                return;
            }
            // The register keeps it, and no seal beside that: whether there
            // is one could not be told while the vault was locked.
            if kind == LEVEL_KIND && opened.limits_were_made() {
                return;
            }
            let place = (kind.clone(), id.clone());
            let lineage = match decide(opened, kind, id, before.as_ref(), *grants, *user_edit) {
                Decision::Seal { lineage } => lineage,
                Decision::Drop => {
                    opened.index.seals.remove(&place);
                    return;
                }
                Decision::Keep => return,
            };
            // Only what the store still holds as it was written: a file
            // changed meanwhile is not sealed, and loses the seal it had.
            // Except where the seal takes by itself: there the user's word
            // is sealed as it was given, whatever became of its file.
            let same = matches!(
                store.get::<Value>(kind, id),
                Ok(Some(entry)) if entry.value.as_ref().map(|value| sealed_content(kind, value)).as_ref() == Some(content)
            );
            if !same && !takes_by_its_seal(kind, content) {
                opened.index.seals.remove(&place);
                return;
            }
            if !opened.index.seals.contains_key(&place) && opened.index.seals.len() >= MAX_SEALS {
                return;
            }
            let record = SealRecord {
                kind: kind.clone(),
                id: id.clone(),
                mac: hex(mac(&opened.key, kind, id, content).as_slice()),
                lineage,
                kept: stores_content(kind).then(|| content.clone()),
            };
            opened.index.seals.insert(place, record);
        }
    }
}

/// Whether a seal over this content holds something back with its entry gone
/// or changed: a level of a pane, a choice of sets, a pattern, what a bar
/// list names, a session kept isolated. What the user wrote of these while
/// the vault was locked gets its seal at the opening also if the file says
/// something else by then: dropping the seal of before for it left nothing
/// at all in place of what the user had just lowered (finding E4 of the
/// third review of 24 December 2026).
fn takes_by_its_seal(kind: &str, content: &Value) -> bool {
    match kind {
        SESSION_KIND => content.get("isolated") == Some(&Value::Bool(true)),
        crate::sets::PANE_SETS_KIND => true,
        _ => STRICT_KINDS.contains(&kind),
    }
}

/// Whether a content written now may carry a seal that a content granting
/// may follow ([`SealRecord::lineage`]): a new entry, or one whose content
/// before carried its seal and either the user chose the change now or
/// that seal was the user's word. The user's edit counts only over a
/// content that carried its seal: the rest of a content nobody sealed is
/// not the user's word (finding M3 of the third review).
fn may_follow(
    opened: &Opened,
    kind: &str,
    id: &str,
    before: Option<&Value>,
    user_edit: bool,
) -> bool {
    match before {
        None => true,
        Some(before) => opened.holds(kind, id, before) && (user_edit || opened.lineage(kind, id)),
    }
}

/// The index [`Seals::start_anew`] begins with, under its new key: the
/// user's patterns, the levels of panes and the remembered sessions kept
/// isolated, as this run last read them under valid seals, each without
/// lineage; nothing that grants. At most [`MAX_SEALS`].
fn carried_over(key: &SealKey, remembered: &Remembered) -> Index {
    let mut index = Index::default();
    let carried = STRICT_KINDS
        .into_iter()
        .flat_map(|kind| {
            remembered
                .get(kind)
                .into_iter()
                .flatten()
                .map(move |(id, content)| (kind, id, content))
        })
        .filter(|&(kind, _, content)| {
            kind != SESSION_KIND || content.get("isolated") == Some(&Value::Bool(true))
        });
    for (kind, id, content) in carried {
        if index.seals.len() >= MAX_SEALS {
            break;
        }
        let content = sealed_content(kind, content);
        let record = SealRecord {
            kind: kind.to_owned(),
            id: id.clone(),
            mac: hex(mac(key, kind, id, &content).as_slice()),
            lineage: false,
            kept: Some(content),
        };
        index.seals.insert((kind.to_owned(), id.clone()), record);
    }
    index
}

/// What is kept with the seals of every kind that keeps its content, whose
/// seals fit: what holds of them while the vault is locked.
/// What the last opening read under valid seals, by kind: each entry's id
/// and content.
type Remembered = BTreeMap<&'static str, Vec<(String, Value)>>;

/// The kinds whose kept content makes Mimir stricter (of the sessions, those
/// kept isolated): what a run remembers and what new seals begin with.
const STRICT_KINDS: [&str; 4] = [
    PATTERN_KIND,
    SESSION_KIND,
    LEVEL_KIND,
    crate::bar_sets::BAR_KIND,
];

fn remember(opened: &Opened) -> Remembered {
    STRICT_KINDS
        .into_iter()
        .chain([
            KNOWN_HOSTS_KIND,
            // Read while the vault is locked, and carried nowhere.
            crate::ssh_keys::KIND,
            crate::record::LEVEL_KIND,
        ])
        .map(|kind| (kind, opened.kept(kind)))
        .collect()
}

/// One change of the index as the vault has it at that moment, in one turn
/// with the write: no other window writes in between. What it is afterwards,
/// and whether `change` wanted it written. `None` if the index does not read,
/// the vault did not take it, or the seals were made anew under another key
/// meanwhile: then nothing was written.
fn change_index(
    vault: &dyn SealVault,
    key: &Arc<SealKey>,
    change: &mut dyn FnMut(&mut Opened) -> bool,
) -> Option<(Opened, bool)> {
    let kept_key = vault.get(KEY_NAME).ok()??;
    if kept_key.as_slice() != key.0.as_slice() {
        return None;
    }
    let mut done = None;
    let written = vault.change(INDEX_NAME, &mut |before| {
        let mut opened = Opened {
            key: Arc::clone(key),
            index: Index::read(before?)?,
        };
        let wanted = change(&mut opened);
        let bytes = if wanted {
            index_bytes(&opened.index)
        } else {
            None
        };
        // Wanted and too large to write: not done.
        if wanted == bytes.is_some() {
            done = Some((opened, wanted));
        }
        bytes
    });
    written.ok()?;
    let (opened, wanted) = done?;
    if wanted {
        // The index decides; what is kept beside it only helps to begin
        // anew, and one that cannot be written undoes nothing.
        write_strict(vault, &opened.index);
    }
    Some((opened, wanted))
}

/// The index as it goes into the vault.
fn index_bytes(index: &Index) -> Option<Zeroizing<Vec<u8>>> {
    match index.write() {
        // What was sealed of the profiles is there to be shown only: it
        // goes before a seal could find no room.
        Some(bytes) if bytes.len() > INDEX_ROOM => index.without_shown_content().write(),
        bytes => bytes,
    }
}

fn write_index(vault: &dyn SealVault, index: &Index) -> bool {
    let bytes = index_bytes(index);
    let written = bytes.is_some_and(|bytes| vault.put(INDEX_NAME, &bytes).is_ok());
    // The index decides; what is kept beside it only helps to begin anew,
    // and one that cannot be written undoes nothing.
    if written {
        write_strict(vault, index);
    }
    written
}

/// What [`STRICT_NAME`] holds.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Strict {
    v: u32,
    /// Id and words of every sealed pattern.
    patterns: Vec<(String, Value)>,
    /// Id and sealed fields of every session a seal keeps isolated.
    sessions: Vec<(String, Value)>,
    /// Id and content of every sealed level of a pane. Left out where there
    /// is none, as before there were levels of panes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    levels: Vec<(String, Value)>,
    /// Id and content of every sealed bar list of a host, left out likewise.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    bars: Vec<(String, Value)>,
}

/// Brings [`STRICT_NAME`] to what the index says, which is written already.
///
/// The two are two turns at the vault. Another window can change the index in
/// between, and an older list written after its newer one would win: so the
/// index is looked at again after the list, until it is the one the list was
/// made of. Whoever writes last looks last.
fn write_strict(vault: &dyn SealVault, index: &Index) {
    let mut of = Cow::Borrowed(index);
    for _ in 0..STRICT_TRIES {
        write_strict_of(vault, &of);
        let now = match vault.get(INDEX_NAME) {
            Ok(Some(bytes)) => Index::read(&bytes),
            _ => None,
        };
        match now {
            Some(now) if now.seals != of.seals => of = Cow::Owned(now),
            _ => return,
        }
    }
}

/// How often the list is written anew while other windows change the index.
const STRICT_TRIES: usize = 8;

/// Writes [`STRICT_NAME`] where it says something else than this index, or
/// is not there and there is something to keep.
fn write_strict_of(vault: &dyn SealVault, index: &Index) {
    let of = |wanted: &str| -> Vec<(String, Value)> {
        index
            .seals
            .iter()
            .filter(|((kind, _), _)| kind == wanted)
            .filter_map(|((_, id), record)| Some((id.clone(), record.kept.clone()?)))
            .collect()
    };
    let mut strict = Strict {
        v: INDEX_VERSION,
        patterns: of(PATTERN_KIND),
        sessions: of(SESSION_KIND),
        levels: of(LEVEL_KIND),
        bars: of(crate::bar_sets::BAR_KIND),
    };
    strict
        .sessions
        .retain(|(_, kept)| kept.get("isolated") == Some(&Value::Bool(true)));
    let Ok(bytes) = serde_json::to_vec(&strict) else {
        return;
    };
    let same = match vault.get(STRICT_NAME) {
        Ok(Some(before)) => before.as_slice() == bytes.as_slice(),
        Ok(None) => {
            strict.patterns.is_empty()
                && strict.sessions.is_empty()
                && strict.levels.is_empty()
                && strict.bars.is_empty()
        }
        Err(VaultUnreadable) => false,
    };
    if !same {
        let _ = vault.put(STRICT_NAME, &bytes);
    }
}

/// What [`STRICT_NAME`] keeps; `None` if it is not there or does not read.
fn read_strict(vault: &dyn SealVault) -> Option<Remembered> {
    let bytes = vault.get(STRICT_NAME).ok()??;
    let strict: Strict = serde_json::from_slice(bytes.as_slice()).ok()?;
    (strict.v == INDEX_VERSION).then(|| {
        BTreeMap::from([
            (PATTERN_KIND, strict.patterns),
            (SESSION_KIND, strict.sessions),
            (LEVEL_KIND, strict.levels),
            (crate::bar_sets::BAR_KIND, strict.bars),
        ])
    })
}

/// The seals of the core of this process, for the checking hook of agents,
/// which reads the user's patterns where no gate is: set once, by the core
/// that has the vault.
static PROCESS: OnceLock<Seals> = OnceLock::new();

/// Gives the process its seals; only the first call counts.
pub fn use_for_process(seals: Seals) {
    let _ = PROCESS.set(seals);
}

/// The seals of the process, or none.
pub fn for_process() -> Seals {
    PROCESS.get().cloned().unwrap_or_default()
}

fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the vault keeps of the seals, as read, before anything is made.
enum Kept {
    /// The key and the index read.
    Read(Opened),
    /// Nothing of them was ever kept, or an empty index alone (a crash
    /// between its write and the key's): a key may be made.
    Fresh { index_there: bool },
    /// [`SealState::Unreadable`]: nothing counts as sealed, and nothing is
    /// made or written over what is there.
    Unreadable,
}

/// The key and the index as the vault keeps them. The one place that
/// decides what may be made anew; unreadable ([`Kept::Unreadable`]) is:
///
/// - a key or an index that does not read;
/// - a key or an index the vault lists and whose file is gone, or that a
///   note says was deleted: the vault of format 3 refuses them
///   (`crate::secrets::OWN_SECRETS`), and that is taken as it is, never as
///   "none";
/// - no key beside an index that holds seals: a new key would make every
///   seal in it worthless, and the empty index it needs would be written
///   over the one there;
/// - neither key nor index (or an empty index alone) where a witness
///   outside the vault says that they were made
///   ([`SealVault::seals_witnessed`]);
/// - a key without an index in a vault of format 2, which cannot tell an
///   index deleted from its directory from one never written.
fn read_kept(vault: &dyn SealVault) -> Kept {
    let Ok(kept_key) = vault.get(KEY_NAME) else {
        return Kept::Unreadable;
    };
    let kept_index = match vault.get(INDEX_NAME) {
        Ok(Some(bytes)) => match Index::read(&bytes) {
            Some(index) => Some(index),
            None => return Kept::Unreadable,
        },
        Ok(None) => None,
        Err(VaultUnreadable) => return Kept::Unreadable,
    };
    match (kept_key, kept_index) {
        (Some(bytes), index) => {
            let Ok(bytes) = <[u8; KEY_LENGTH]>::try_from(bytes.as_slice()) else {
                return Kept::Unreadable;
            };
            let index = match index {
                Some(index) => index,
                // Format 3: the vault does not list it, so it was never
                // written (a crash of an older build between key and
                // index).
                None if vault.rollback_checked() => Index::default(),
                None => return Kept::Unreadable,
            };
            // They are there: said outside the vault as well, so that
            // taking both away later is not taken for "never made".
            vault.witness_seals();
            Kept::Read(Opened {
                key: Arc::new(SealKey(Zeroizing::new(bytes))),
                index,
            })
        }
        (None, Some(index)) if !index.seals.is_empty() => Kept::Unreadable,
        // No key, and no index or an empty one, where a witness outside the
        // vault says that they were made: taken away, not "never made"
        // (review of 25 December 2026, VH-M3). Nothing is made; the user
        // makes them anew on the page "Vault" ([`Seals::start_anew`]).
        (None, _) if vault.seals_witnessed() => Kept::Unreadable,
        (None, index) => Kept::Fresh {
            index_there: index.is_some(),
        },
    }
}

/// The key and the index as they are, or made where nothing of them was
/// ever kept ([`read_kept`]); and whether they were made now. `None` ([`SealState::Unreadable`]) for
/// whatever does not read, and nothing is written over it.
///
/// A key is made only where no seal can be lost by it: with no index, or
/// an empty one. The empty index is written first, then the key, so that a
/// crash between the two leaves an empty index and no key, which the next
/// opening finishes.
fn read_or_make(vault: &dyn SealVault) -> Option<(Opened, bool)> {
    let index_there = match read_kept(vault) {
        Kept::Read(opened) => return Some((opened, false)),
        Kept::Unreadable => return None,
        Kept::Fresh { index_there } => index_there,
    };
    if !index_there {
        let empty = Index::default().write()?;
        vault.put(INDEX_NAME, &empty).ok()?;
    }
    let made = random_key()?;
    vault.put(KEY_NAME, made.0.as_slice()).ok()?;
    // Read back, so that what counts is what the vault keeps.
    let back = vault.get(KEY_NAME).ok()??;
    if back.as_slice() != made.0.as_slice() {
        return None;
    }
    // Made now: said outside the vault in the same step, as for those that
    // were read ([`read_kept`]).
    vault.witness_seals();
    let opened = Opened {
        key: Arc::new(made),
        index: Index::default(),
    };
    Some((opened, true))
}

/// 32 bytes from the system's random source; `None` if it gives none.
fn random_key() -> Option<SealKey> {
    let mut bytes = Zeroizing::new([0u8; KEY_LENGTH]);
    // The one source of random bytes of the vault (`getrandom(2)`).
    crate::secrets::fill_random(bytes.as_mut_slice()).ok()?;
    Some(SealKey(bytes))
}

/// What of an entry a seal is made over:
///
/// - for a remembered session the fields of [`SESSION_SEALED`]: its
///   profile, its session and whether it is isolated (where its shell
///   works grants nothing);
/// - for an SSH profile the fields of [`PROFILE_SEALED`]: what it is for,
///   what it is called, where it leads, how it logs in, what it lets the
///   host do and what its hooks report, check and record. What
///   [`PROFILE_NOT_SEALED`] names (tmux, an offer declined) can change
///   without the profile losing its seal;
/// - for every other kind the whole value.
pub fn sealed_content(kind: &str, value: &Value) -> Value {
    match sealed_fields(kind) {
        Some(fields) => picked(fields, value),
        None => value.clone(),
    }
}

/// Whether a profile sets a field its seals of before could not cover.
fn sets_a_later_field(profile: &Value) -> bool {
    PROFILE_SEALED_WHERE_SET
        .iter()
        .any(|name| profile.get(*name).is_some_and(|field| !field.is_null()))
}

/// These fields of a value, each as it is or null where it is missing; one of
/// [`PROFILE_SEALED_WHERE_SET`] is left out where it is missing.
fn picked(fields: &[&str], value: &Value) -> Value {
    let mut picked = serde_json::Map::new();
    for name in fields {
        let field = value.get(*name).cloned().unwrap_or(Value::Null);
        if field.is_null() && PROFILE_SEALED_WHERE_SET.contains(name) {
            continue;
        }
        picked.insert((*name).to_owned(), field);
    }
    Value::Object(picked)
}

/// The seal of a content: HMAC-SHA-256 under the key over [`message`].
fn mac(key: &SealKey, kind: &str, id: &str, content: &Value) -> Zeroizing<[u8; 32]> {
    crate::secrets::hmac_sha256(key.0.as_slice(), &message(kind, id, content))
}

/// The message a seal is made over: what it is bound to, the kind, the id,
/// each with its length before it (8 bytes, big-endian), and then the
/// content in its canonical encoding. No two different triples give the
/// same message.
pub fn message(kind: &str, id: &str, content: &Value) -> Vec<u8> {
    let mut message = Vec::new();
    for part in [BOUND_TO, kind.as_bytes(), id.as_bytes()] {
        with_length(part, &mut message);
    }
    canonical(content, &mut message);
    message
}

/// A part with its length before it.
fn with_length(part: &[u8], out: &mut Vec<u8>) {
    out.extend_from_slice(&(part.len() as u64).to_be_bytes());
    out.extend_from_slice(part);
}

/// A JSON value in a canonical encoding, one byte that says what follows
/// and then:
///
/// - `z` null, `t` true, `f` false: nothing more;
/// - `n` a number, `s` a string: its text (the number as `serde_json`
///   writes it, the string as UTF-8) with its length before it;
/// - `a` an array: the number of its items (8 bytes, big-endian), then each
///   item;
/// - `o` an object: the number of its fields, then for each, sorted by
///   name, the name with its length before it and the value.
///
/// Every part says how long it is, so the encoding of one value is never
/// the beginning of another's, and two values that differ never encode the
/// same.
pub fn canonical(value: &Value, out: &mut Vec<u8>) {
    match value {
        Value::Null => out.push(b'z'),
        Value::Bool(true) => out.push(b't'),
        Value::Bool(false) => out.push(b'f'),
        Value::Number(number) => {
            out.push(b'n');
            with_length(number.to_string().as_bytes(), out);
        }
        Value::String(text) => {
            out.push(b's');
            with_length(text.as_bytes(), out);
        }
        Value::Array(items) => {
            out.push(b'a');
            out.extend_from_slice(&(items.len() as u64).to_be_bytes());
            for item in items {
                canonical(item, out);
            }
        }
        Value::Object(fields) => {
            out.push(b'o');
            out.extend_from_slice(&(fields.len() as u64).to_be_bytes());
            let mut names: Vec<&String> = fields.keys().collect();
            names.sort();
            for name in names {
                with_length(name.as_bytes(), out);
                canonical(&fields[name], out);
            }
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push(char::from(b"0123456789abcdef"[usize::from(byte >> 4)]));
        text.push(char::from(b"0123456789abcdef"[usize::from(byte & 0x0f)]));
    }
    text
}

/// A seal from its hex form; `None` for anything else.
fn decode_mac(text: &str) -> Option<[u8; 32]> {
    let digits = text.as_bytes();
    if digits.len() != 64 {
        return None;
    }
    let value = |digit: u8| match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        _ => None,
    };
    let mut made = [0u8; 32];
    for (at, pair) in digits.chunks(2).enumerate() {
        made[at] = (value(pair[0])? << 4) | value(pair[1])?;
    }
    Some(made)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A place for the seals that is locked right after it says the n-th
    /// time that it is open: a lock that comes between that question and
    /// whatever is done after it.
    struct LockedRightAfter {
        place: Arc<MemorySeals>,
        /// How many answers "open" are left until the lock; 0: none.
        left: AtomicUsize,
    }

    impl LockedRightAfter {
        fn after(&self, answers: usize) {
            self.left.store(answers, Ordering::SeqCst);
        }
    }

    impl SealVault for LockedRightAfter {
        fn state(&self) -> VaultState {
            self.place.state()
        }

        fn is_open(&self) -> bool {
            let open = self.place.is_open();
            if open {
                let left = self.left.load(Ordering::SeqCst);
                if left > 0 {
                    self.left.store(left - 1, Ordering::SeqCst);
                    if left == 1 {
                        self.place.lock();
                    }
                }
            }
            open
        }

        fn rollback_checked(&self) -> bool {
            self.place.rollback_checked()
        }

        fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, VaultUnreadable> {
            self.place.get(name)
        }

        fn put(&self, name: &str, value: &[u8]) -> Result<(), VaultUnreadable> {
            self.place.put(name, value)
        }

        fn change(&self, name: &str, change: &mut Changing<'_>) -> Result<bool, VaultUnreadable> {
            self.place.change(name, change)
        }

        fn tell_on_lock(&self, listener: Weak<dyn HeldCopy>) {
            self.place.tell_on_lock(listener);
        }
    }

    fn cached(seals: &Seals) -> bool {
        seals
            .inner
            .as_ref()
            .is_some_and(|inner| lock(&inner.cache).is_some())
    }

    /// Finding L1 of the third review: the copy of the key and the index
    /// was kept after the question whether the vault is open. A lock
    /// between the two wiped an empty place, and the key of the seals
    /// stayed in memory while the vault was locked. Before, both checks
    /// below found the copy kept.
    #[test]
    fn a_lock_right_after_the_question_leaves_no_key_of_the_seals_in_memory() {
        let place = MemorySeals::open();
        let racing = Arc::new(LockedRightAfter {
            place: place.clone(),
            left: AtomicUsize::new(0),
        });
        let seals = Seals::new(racing.clone());
        // The first reading makes and reads the key and the index; the
        // vault locks just as it is asked, the one time, whether it is
        // still open.
        racing.after(1);
        let _ = seals.reading();
        assert!(!place.is_open());
        assert!(!cached(&seals), "the key of the seals stayed in memory");

        // The same for a change of the index: the reading and the change
        // each find the copy (two answers), the third is the question
        // after the index was written.
        place.unlock();
        let id = Store::new_id().unwrap();
        let written = serde_json::json!({"tool": "focus_pane"});
        assert!(matches!(seals.reading(), Reading::Open(_)));
        assert!(cached(&seals));
        racing.after(3);
        let _ = seals.seal_written("approval_rule", &id, &written);
        assert!(!place.is_open());
        assert!(!cached(&seals), "the key of the seals stayed in memory");
    }

    #[test]
    fn the_canonical_encoding_puts_a_length_before_every_part() {
        let value = serde_json::json!({"b": [1, true, null], "a": "x"});
        let mut out = Vec::new();
        canonical(&value, &mut out);
        let mut wanted = vec![b'o'];
        wanted.extend_from_slice(&2u64.to_be_bytes());
        wanted.extend_from_slice(&1u64.to_be_bytes());
        wanted.push(b'a');
        wanted.push(b's');
        wanted.extend_from_slice(&1u64.to_be_bytes());
        wanted.push(b'x');
        wanted.extend_from_slice(&1u64.to_be_bytes());
        wanted.push(b'b');
        wanted.push(b'a');
        wanted.extend_from_slice(&3u64.to_be_bytes());
        wanted.push(b'n');
        wanted.extend_from_slice(&1u64.to_be_bytes());
        wanted.push(b'1');
        wanted.push(b't');
        wanted.push(b'z');
        assert_eq!(out, wanted);
    }

    /// What string joining would mix up, the lengths keep apart.
    #[test]
    fn parts_that_join_the_same_give_different_messages() {
        let content = serde_json::json!({});
        assert_ne!(message("ab", "c", &content), message("a", "bc", &content));
        let one = serde_json::json!({"words": ["rm -rf", "x"]});
        let two = serde_json::json!({"words": ["rm", "-rf x"]});
        assert_ne!(message("k", "i", &one), message("k", "i", &two));
        let text = serde_json::json!({"a": "1"});
        let number = serde_json::json!({"a": 1});
        assert_ne!(message("k", "i", &text), message("k", "i", &number));
    }

    #[test]
    fn a_seal_reads_back_from_hex_and_nothing_else_does() {
        let made = [0xa5u8; 32];
        assert_eq!(decode_mac(&hex(&made)), Some(made));
        assert_eq!(decode_mac(&hex(&made).to_uppercase()), None);
        assert_eq!(decode_mac("00"), None);
    }

    #[test]
    fn a_key_that_does_not_read_is_never_replaced() {
        let place = MemorySeals::open();
        place.put_raw(KEY_NAME, b"short");
        let seals = Seals::new(place.clone());
        assert_eq!(seals.state(), SealState::Unreadable);
        assert!(!seals.seal(
            "approval_rule",
            "0123",
            &serde_json::json!({"tool": "x"}),
            true
        ));
        assert_eq!(
            place.get_raw(KEY_NAME),
            Some(b"short".to_vec()),
            "the key that is there stays"
        );
    }

    #[test]
    fn an_index_that_does_not_read_seals_nothing() {
        let place = MemorySeals::open();
        place.put_raw(INDEX_NAME, b"{not an index");
        place.put_raw(KEY_NAME, &[7u8; 32]);
        let seals = Seals::new(place.clone());
        assert_eq!(seals.state(), SealState::Unreadable);
        assert!(!seals.seal(
            "approval_rule",
            "0123",
            &serde_json::json!({"tool": "x"}),
            true
        ));
        assert_eq!(place.get_raw(INDEX_NAME), Some(b"{not an index".to_vec()));
    }

    /// "Siegel neu anlegen": a key that does not read is replaced, with an
    /// empty index, and nothing that was sealed before counts afterwards.
    #[test]
    fn starting_anew_replaces_a_key_that_does_not_read_and_seals_nothing() {
        let place = MemorySeals::open();
        place.put_raw(KEY_NAME, b"short");
        let seals = Seals::new(place.clone());
        assert_eq!(seals.state(), SealState::Unreadable);
        assert!(seals.start_anew());
        assert_eq!(
            seals.state(),
            SealState::Open {
                rollback_checked: true
            }
        );
        let key = place.get_raw(KEY_NAME).expect("a new key");
        assert_eq!(key.len(), KEY_LENGTH);
        assert_ne!(key, b"short".to_vec());
        let Reading::Open(opened) = seals.reading() else {
            panic!("open");
        };
        assert!(opened.index.seals.is_empty(), "nothing is sealed by it");
        // Read back as the next opening reads it.
        let again = Seals::new(place.clone());
        assert!(matches!(again.reading(), Reading::Open(_)));
    }

    /// An index that does not read is replaced as well, and the key with
    /// it: a seal made under the old key over the old index is no seal.
    #[test]
    fn starting_anew_replaces_an_index_that_does_not_read_and_the_key_with_it() {
        let place = MemorySeals::open();
        place.put_raw(INDEX_NAME, b"{not an index");
        place.put_raw(KEY_NAME, &[7u8; 32]);
        let seals = Seals::new(place.clone());
        assert_eq!(seals.state(), SealState::Unreadable);
        assert!(seals.start_anew());
        assert!(matches!(seals.state(), SealState::Open { .. }));
        assert_ne!(place.get_raw(KEY_NAME), Some(vec![7u8; 32]));
        assert_ne!(place.get_raw(INDEX_NAME), Some(b"{not an index".to_vec()));
    }

    /// Only while the seals do not read: seals that read are never thrown
    /// away by it, and a locked vault gets nothing written.
    #[test]
    fn starting_anew_is_refused_while_the_seals_read_or_the_vault_is_locked() {
        let place = MemorySeals::open();
        let seals = Seals::new(place.clone());
        let content = serde_json::json!({"tool": "focus_pane"});
        assert!(seals.seal("approval_rule", "aa", &content, true));
        let writes = place.writes();
        assert!(!seals.start_anew());
        assert_eq!(place.writes(), writes, "nothing written");
        let Reading::Open(opened) = seals.reading() else {
            panic!("open");
        };
        assert!(opened.holds("approval_rule", "aa", &content));

        place.put_raw(KEY_NAME, b"short");
        place.lock();
        assert!(!seals.start_anew());
        assert_eq!(place.get_raw(KEY_NAME), Some(b"short".to_vec()));
        assert!(!Seals::none().start_anew());
    }

    /// The user's patterns this run last read under valid seals are kept in
    /// the new index, so that a removal from outside while the seals did
    /// not read is listed and not taken for the user's. Nothing else is.
    #[test]
    fn starting_anew_keeps_the_patterns_this_run_read_and_nothing_else() {
        let place = MemorySeals::open();
        let seals = Seals::new(place.clone());
        let pattern = serde_json::json!({"words": ["rm", "-rf"]});
        let rule = serde_json::json!({"tool": "focus_pane"});
        assert!(seals.seal(PATTERN_KIND, "p1", &pattern, true));
        assert!(seals.seal("approval_rule", "aa", &rule, true));
        // The index is damaged from outside; a lock wipes what was read.
        place.put_raw(INDEX_NAME, b"{not an index");
        place.lock();
        place.unlock();
        assert_eq!(seals.state(), SealState::Unreadable);
        assert!(seals.start_anew());
        let Reading::Open(opened) = seals.reading() else {
            panic!("open");
        };
        assert_eq!(opened.kept(PATTERN_KIND), vec![("p1".to_owned(), pattern)]);
        assert!(!opened.has_seal("approval_rule", "aa"));
        assert!(!opened.holds("approval_rule", "aa", &rule));
    }

    /// Finding N5 of the fourth review: the index was damaged before this run
    /// ever read it. What makes Mimir stricter still comes over, from what
    /// the vault keeps beside the index; what grants does not. On the old
    /// code nothing came over, and a pattern deleted from outside was gone
    /// without a word.
    #[test]
    fn starting_anew_in_a_run_that_never_read_the_index_keeps_what_is_strict() {
        let place = MemorySeals::open();
        let seals = Seals::new(place.clone());
        let pattern = serde_json::json!({"words": ["rm", "-rf"]});
        let isolated = serde_json::json!({"isolated": true, "profile": null, "session": "a"});
        let released = serde_json::json!({"isolated": false, "profile": null, "session": "b"});
        assert!(seals.seal(PATTERN_KIND, "p1", &pattern, true));
        assert!(seals.seal(SESSION_KIND, "s1", &isolated, true));
        assert!(seals.seal(SESSION_KIND, "s2", &released, true));
        drop(seals);
        place.put_raw(INDEX_NAME, b"{not an index");

        let next_run = Seals::new(place.clone());
        assert_eq!(next_run.state(), SealState::Unreadable);
        assert!(next_run.start_anew());
        let Reading::Open(opened) = next_run.reading() else {
            panic!("open");
        };
        assert_eq!(opened.kept(PATTERN_KIND), vec![("p1".to_owned(), pattern)]);
        assert_eq!(opened.kept(SESSION_KIND), vec![("s1".to_owned(), isolated)]);
        assert!(!opened.has_seal(SESSION_KIND, "s2"));

        // A pattern the user removes goes from there as well.
        assert!(next_run.unseal(PATTERN_KIND, "p1"));
        let kept = read_strict(place.as_ref()).expect("it reads");
        assert!(kept[PATTERN_KIND].is_empty());
    }

    /// Finding N6 of the fourth review, and its class: entries that counted
    /// for nothing when a vault ended go on waiting without it, also in the
    /// next run, until the user confirms each; one written after that
    /// counts as stored. A new API; on the old code every entry counted at
    /// once.
    #[test]
    fn what_did_not_count_when_the_vault_ended_waits_for_the_users_word() {
        let directory = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(directory.path()).unwrap());
        let place = MemorySeals::open();
        let seals = Seals::new(place.clone());
        let rule = serde_json::json!({"tool": "focus_pane"});
        for id in [
            "aa11aa11aa11aa11aa11aa11aa11aa11",
            "bb11bb11bb11bb11bb11bb11bb11bb11",
        ] {
            store.put(crate::access::RULE_KIND, id, &rule).unwrap();
        }
        let (sealed, planted) = (
            "aa11aa11aa11aa11aa11aa11aa11aa11",
            "bb11bb11bb11bb11bb11bb11bb11bb11",
        );
        assert!(seals.seal_written(crate::access::RULE_KIND, sealed, &rule));
        let before = seals.before_end(&store).expect("listed");
        assert_eq!(before.waiting.len(), 1, "{before:?}");
        assert!(seals.note_end(&store));
        assert!(seals.end_with(&store, before));
        place.remove();
        seals.vault_ended();

        let counts = |seals: &Seals, id: &str| {
            let read = seals
                .reading()
                .entry(&store, crate::access::RULE_KIND, id)
                .unwrap()
                .expect("there");
            read.counts()
        };
        assert_eq!(seals.state(), SealState::AfterVault);
        assert!(counts(&seals, sealed), "for the rest of this run");
        assert!(!counts(&seals, planted));
        // The next run reads the notes: nothing counts before the user's
        // word (finding P9 of the fifth review; before, what had counted
        // under the vault counted at every start).
        let next = Seals::new(MemorySeals::not_set_up());
        next.load_held(&store, false);
        assert!(!counts(&next, planted));
        assert!(!counts(&next, sealed));
        // Confirmed in the window: it counts, and its own note is gone.
        assert!(next.seal_written(crate::access::RULE_KIND, planted, &rule));
        assert!(counts(&next, planted));
        // That the vault ended is left, and what is about no entry: the marks
        // of the register beside the vault.
        let notes = store.list::<HeldNote>(HELD_KIND).unwrap();
        let about: Vec<&str> = notes
            .live()
            .filter_map(|note| note.value.as_ref())
            .map(|note| note.kind.as_str())
            .filter(|about| !beside::is_mark(about))
            .collect();
        assert_eq!(about, [ENDED_NOTE.0]);
        // Only as it was confirmed: changed by hand, it waits again.
        let wider = serde_json::json!({"tool": "write_text"});
        store
            .put(crate::access::RULE_KIND, planted, &wider)
            .unwrap();
        assert!(!counts(&next, planted));
    }

    /// Finding P9 of the fifth review: whoever plants an entry can remove
    /// the note that it waits, or make the notes unreadable. Neither
    /// releases anything once a vault ended here; without the note of the
    /// end its second witness says the same.
    ///
    /// On the old code each of the three let the planted rule count: a
    /// note that is gone is no note, a damaged one was left out, and a
    /// listing that failed was taken for "nothing waits".
    #[test]
    fn notes_that_are_gone_or_do_not_read_release_nothing() {
        let rule = serde_json::json!({"tool": "focus_pane"});
        let planted = "bb11bb11bb11bb11bb11bb11bb11bb11";
        let held = |spoil: &dyn Fn(&std::path::Path), ended: bool| {
            let directory = tempfile::tempdir().unwrap();
            let store = Arc::new(Store::open(directory.path()).unwrap());
            store.put(crate::access::RULE_KIND, planted, &rule).unwrap();
            let seals = Seals::new(MemorySeals::open());
            let before = seals.before_end(&store).unwrap();
            assert!(seals.note_end(&store) && seals.end_with(&store, before));
            spoil(&directory.path().join(HELD_KIND));
            let next = Seals::new(MemorySeals::not_set_up());
            next.load_held(&store, ended);
            let read = next
                .reading()
                .entry(&store, crate::access::RULE_KIND, planted)
                .unwrap()
                .expect("there");
            (next.state(), read.counts())
        };
        let files = |notes: &std::path::Path| -> Vec<std::path::PathBuf> {
            std::fs::read_dir(notes)
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .collect()
        };
        let expected = (SealState::AfterVault, false);
        // Every note is damaged.
        let damage = |notes: &std::path::Path| {
            for file in files(notes) {
                std::fs::write(file, b"{").unwrap();
            }
        };
        assert_eq!(held(&damage, false), expected);
        // The directory of the notes cannot be listed: a file stands there.
        let replace = |notes: &std::path::Path| {
            std::fs::remove_dir_all(notes).unwrap();
            std::fs::write(notes, b"").unwrap();
        };
        assert_eq!(held(&replace, false), expected);
        // Every note is gone; the second witness is there.
        let remove = |notes: &std::path::Path| std::fs::remove_dir_all(notes).unwrap();
        assert_eq!(held(&remove, true), expected);
    }

    /// Who never had a vault is asked once about an entry, and not at every
    /// start; one copied from another instance waits even though the window
    /// wrote it.
    #[test]
    fn without_a_vault_there_ever_was_a_copied_entry_waits_until_it_is_confirmed() {
        let directory = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(directory.path()).unwrap());
        let rule = serde_json::json!({"tool": "focus_pane"});
        let (own, copied) = (
            "aa11aa11aa11aa11aa11aa11aa11aa11",
            "bb11bb11bb11bb11bb11bb11bb11bb11",
        );
        for id in [own, copied] {
            store.put(crate::access::RULE_KIND, id, &rule).unwrap();
        }
        let counts = |seals: &Seals, id: &str| {
            let reading = seals.reading();
            let read = reading.entry(&store, crate::access::RULE_KIND, id);
            read.unwrap().expect("there").counts()
        };
        let seals = Seals::new(MemorySeals::not_set_up());
        seals.load_held(&store, false);
        assert_eq!(seals.state(), SealState::NoVault);
        for id in [own, copied] {
            assert!(!counts(&seals, id), "nobody said yes to it");
            assert!(seals.seal_written(crate::access::RULE_KIND, id, &rule));
            assert!(counts(&seals, id));
        }
        let waits = vec![(crate::access::RULE_KIND.to_owned(), copied.to_owned())];
        assert!(seals.hold(&store, waits));
        let next = Seals::new(MemorySeals::not_set_up());
        next.load_held(&store, false);
        assert_eq!(next.state(), SealState::NoVault);
        assert!(counts(&next, own) && !counts(&next, copied));
        assert!(next.seal_written(crate::access::RULE_KIND, copied, &rule));
        assert!(counts(&next, copied));
    }

    /// Once a vault ended, what the window writes counts for the run it was
    /// written in: a new entry, and a change over one that counted. A
    /// change over one that waits is no word for the rest of it.
    #[test]
    fn after_a_vault_ended_a_write_of_the_window_counts_for_its_run() {
        let directory = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(directory.path()).unwrap());
        let seals = Seals::new(MemorySeals::not_set_up());
        seals.load_held(&store, true);
        let write = |id: &str, before: Option<&Value>, after: &Value| {
            store.put(SESSION_KIND, id, after).unwrap();
            seals.after_write(&store, SESSION_KIND, id, before, Some(after), true, false);
            let reading = seals.reading();
            let read = reading.entry(&store, SESSION_KIND, id);
            read.unwrap().expect("there").counts()
        };
        let at = |session: &str| serde_json::json!({"isolated": false, "session": session});
        let (new, planted) = (
            "aa11aa11aa11aa11aa11aa11aa11aa11",
            "bb11bb11bb11bb11bb11bb11bb11bb11",
        );
        assert!(write(new, None, &at("a")));
        assert!(write(new, Some(&at("a")), &at("b")));
        store.put(SESSION_KIND, planted, &at("c")).unwrap();
        assert!(!write(planted, Some(&at("c")), &at("d")));
    }

    /// Finding P12: a seal over the fields of before still counts, and says
    /// that it does not cover all of them. A field it does cover, changed
    /// by hand, takes it away; one it does not cover leaves it.
    ///
    /// By mutation: without `Cover::Earlier` the first assertion fails, and
    /// every profile sealed before today would count as a server.
    #[test]
    fn a_seal_from_before_the_name_and_the_hooks_counts_for_what_it_covers() {
        let place = MemorySeals::open();
        let seals = Seals::new(place.clone());
        let Reading::Open(opened) = seals.reading() else {
            panic!("open");
        };
        let profile = serde_json::json!({"name": "Build", "host": "10.0.0.5", "hooks": true});
        let id = "aa11aa11aa11aa11aa11aa11aa11aa11";
        let earlier = picked(PROFILE_SEALED_EARLIER, &profile);
        let record = SealRecord {
            kind: PROFILE_KIND.to_owned(),
            id: id.to_owned(),
            mac: hex(mac(&opened.key, PROFILE_KIND, id, &earlier).as_slice()),
            lineage: true,
            kept: None,
        };
        let mut opened = (*opened).clone();
        opened
            .index
            .seals
            .insert((PROFILE_KIND.to_owned(), id.to_owned()), record);
        let cover = |value: &Value| opened.cover(PROFILE_KIND, id, value);
        assert_eq!(cover(&profile), Some(Cover::Earlier));
        let unhooked = serde_json::json!({"name": "Bild", "host": "10.0.0.5"});
        assert_eq!(cover(&unhooked), Some(Cover::Earlier));
        let moved = serde_json::json!({"name": "Build", "host": "10.6.6.6", "hooks": true});
        assert_eq!(cover(&moved), None);

        // Sealed again, it covers all of it.
        assert!(seals.seal_written(PROFILE_KIND, id, &profile));
        let Reading::Open(opened) = seals.reading() else {
            panic!("open");
        };
        assert_eq!(opened.cover(PROFILE_KIND, id, &profile), Some(Cover::Whole));
        assert_eq!(opened.cover(PROFILE_KIND, id, &unhooked), None);
    }

    /// Finding P13: the value of an entry that does not count is not given
    /// out for a use.
    #[test]
    fn an_entry_that_does_not_count_gives_its_value_out_to_be_shown_only() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let rule = serde_json::json!({"tool": "focus_pane"});
        let id = "aa11aa11aa11aa11aa11aa11aa11aa11";
        store.put(crate::access::RULE_KIND, id, &rule).unwrap();
        let read = |reading: Reading| {
            let read = reading.entry(&store, crate::access::RULE_KIND, id);
            read.unwrap().expect("there")
        };
        let withheld = read(Reading::Withheld(SealState::Locked));
        assert_eq!(withheld.counted(), None);
        assert_eq!(withheld.counted_as::<Value>(), None);
        assert_eq!(withheld.shown_only(), &rule);
        let counting = read(Reading::Unsealed);
        assert_eq!(counting.counted(), Some(&rule));
        assert_eq!(counting.counted_as::<Value>().as_ref(), Some(&rule));
    }

    /// A remembered session whose seal kept that it is isolated stays so
    /// after the seals are made anew (the third review, M6): its seal is
    /// carried with what it kept. A session that was not isolated is not:
    /// that would grant. Neither carried seal may be followed on its own by
    /// a content that grants.
    #[test]
    fn starting_anew_keeps_the_sessions_kept_isolated_and_no_lineage() {
        let place = MemorySeals::open();
        let seals = Seals::new(place.clone());
        let isolated = serde_json::json!({"isolated": true, "profile": null, "session": "a"});
        let released = serde_json::json!({"isolated": false, "profile": null, "session": "b"});
        assert!(seals.seal(SESSION_KIND, "s1", &isolated, true));
        assert!(seals.seal(SESSION_KIND, "s2", &released, true));
        place.put_raw(INDEX_NAME, b"{not an index");
        place.lock();
        place.unlock();
        assert_eq!(seals.state(), SealState::Unreadable);
        assert!(seals.start_anew());
        let Reading::Open(opened) = seals.reading() else {
            panic!("open");
        };
        assert_eq!(
            opened.kept(SESSION_KIND),
            vec![("s1".to_owned(), sealed_content(SESSION_KIND, &isolated))]
        );
        assert!(!opened.has_seal(SESSION_KIND, "s2"));
        assert!(!opened.lineage(SESSION_KIND, "s1"));
        assert_eq!(
            seals.remembered_of(SESSION_KIND),
            Some(vec![(
                "s1".to_owned(),
                sealed_content(SESSION_KIND, &isolated)
            )])
        );
    }

    #[test]
    fn a_seal_fits_its_kind_id_and_content_only() {
        let seals = Seals::new(MemorySeals::open());
        let content = serde_json::json!({"tool": "focus_pane"});
        assert!(seals.seal("approval_rule", "aa", &content, true));
        let Reading::Open(opened) = seals.reading() else {
            panic!("open");
        };
        assert!(opened.holds("approval_rule", "aa", &content));
        assert!(!opened.holds("approval_rule", "bb", &content));
        assert!(!opened.holds("developer_mode", "aa", &content));
        assert!(!opened.holds(
            "approval_rule",
            "aa",
            &serde_json::json!({"tool": "close_pane"})
        ));
    }

    #[test]
    fn the_key_and_the_index_are_read_once_and_wiped_at_a_lock() {
        let place = MemorySeals::open();
        let seals = Seals::new(place.clone());
        assert!(matches!(seals.reading(), Reading::Open(_)));
        // Made on first need: the key and an empty index.
        let made = place.writes();
        assert_eq!(made, 2);
        for _ in 0..5 {
            assert!(matches!(seals.reading(), Reading::Open(_)));
        }
        assert_eq!(place.writes(), made, "reading writes nothing");
        place.lock();
        assert!(
            lock(&seals.inner.as_ref().expect("a place").cache).is_none(),
            "the lock wiped the key from memory"
        );
        assert_eq!(seals.state(), SealState::Locked);
    }
}
