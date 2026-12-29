//! Secrets: passwords, passphrases and keys of services, kept apart from
//! everything else the core stores.
//!
//! # One interface, several sources
//!
//! Whoever needs a secret asks a [`SecretSource`] for it by its name
//! ([`SecretId`]). The source of this machine is the [`Vault`]: a directory
//! with one sealed file for each secret. The system's keyring is a second
//! source ([`crate::keyring`]). A profile names its source, and without a
//! name the local one counts; [`Sources::named`] finds it and never puts
//! another one in its place.
//!
//! # The vault
//!
//! - **The key comes from the master password** through Argon2id with a
//!   random salt. The work that takes is written in the head of the vault,
//!   and a head that asks for less than this program sets is not trusted:
//!   nobody makes guessing cheap by editing a file.
//! - **Every secret is sealed for itself** with XChaCha20-Poly1305 under a
//!   nonce of its own, and bound to its name. A sealed secret that is
//!   moved under another name does not open: the password of one profile
//!   never comes out for another.
//! - **Locked means no access.** The key is in memory only while the vault
//!   is open and is wiped when it is locked. What is kept (the names) can
//!   be listed without the key, and a secret can be deleted without it:
//!   whoever wants a secret gone does not have to prove that they could
//!   read it. Mimir's own secrets ([`OWN_SECRETS`]) are the exception.
//! - **Nothing is guessed.** A file that does not open is damaged, and the
//!   answer says so. Why is not passed on: a reason could quote the file.
//! - Files are for their owner alone (0600 in a directory with 0700) and
//!   written whole or not at all. The directory of the vault belongs to
//!   the user who runs Mimir and is no link, or nothing is read from it or
//!   written to it; after every change of a name in it the directory is
//!   told to keep that change.
//! - **One at a time.** Whoever makes a key from a master password,
//!   changes the head or puts the key into memory waits for the one before:
//!   two changes of the head at the same moment would lose one of them (a
//!   master password that was just replaced could come back that way), and
//!   two keys made at once would take twice the memory.
//! - **One Mimir at a time, too.** Two windows (two cores) may have the
//!   same vault. Every turn at it that the directory of the vault is there
//!   for takes a lock on that directory as well (`VaultLock`, `flock` on
//!   the directory itself, which the system releases when a program ends,
//!   however it ends), and holds it from the first read of the head to the
//!   last write. Whatever writes the head, makes a new key or tidies takes
//!   the lock as an argument, so nothing of that can be written without it.
//!   Without it one window wrote its index over the new head of another, or
//!   tidied away the secrets of a new key it had not seen yet (findings M4
//!   of the second review). A window whose key is not that of the head any
//!   more (the other gave the vault a new key) is locked when it next uses
//!   it, and opens it again with the new one. Nothing slow is done under
//!   the lock: a key from a master password (Argon2id, seconds) is made
//!   before it is taken, for the head as read then, and used under it only
//!   if the ways of the head read under the lock ask for that very key;
//!   otherwise the turn starts again (`Vault::after_deriving`). Waiting for
//!   the lock is a blocking `flock` with a bound (`LOCK_WAIT`), after which
//!   the turn ends with `SecretError::Busy` and changes nothing. The thread
//!   left in `flock` then is taken on by the next turn, which waits for it
//!   at most `LEFT_WAIT`: one such thread per directory, never one more
//!   per turn (finding N12 of the fourth review).
//!
//! # Managing the vault
//!
//! - **A proof is not an opening.** [`Vault::proves_master`] and
//!   [`Vault::proves_key`] say whether something is a way into this vault,
//!   by unwrapping its key and throwing it away. They change nothing and
//!   leave a locked vault locked. Who may ask for one, and when, is for the
//!   core to say.
//! - **Another master password, or a way less, is a new key** (format 3).
//!   Whoever kept a copy of the old head with the old master password, or
//!   the answer of a key that was removed, opens nothing of what the vault
//!   keeps from then on: every secret is sealed again under a new key of
//!   the vault, and every way that stays wraps the new key. That needs
//!   every way that stays to prove itself once more: the master password,
//!   and each hardware key's answer to a salt it was never asked before.
//!   See [`Vault::change_master_password`] and [`Vault::remove_way`]; how
//!   it is written so that a crash at any point leaves one whole vault,
//!   the old or the new, is said at `Vault::rewrite`.
//! - **A sealed index** (format 3) in the head names every secret with a
//!   number that grows with each write of it, sealed under the key of the
//!   vault and bound to the head. A secret whose file is older than the
//!   index says (copied back), one that is gone, and one the index does
//!   not know are found and named ([`Vault::findings`]); the first and the
//!   last are refused. One of Mimir's own secrets ([`OWN_SECRETS`]) that
//!   is gone is refused as well, and a note of a deletion while locked
//!   counts for nothing for it: Mimir would otherwise make it anew and lose
//!   what it protected without a word.
//! - **A vault of format 2 is taken over once, on the owner's word**
//!   ([`Vault::take_over`]), never by itself. Until then it works as it
//!   did, without the two safeguards above.
//! - **The end of a vault** takes its head first: see [`Vault::destroy`].
//!
//! # Locking, and wrong master passwords
//!
//! (`docs/SPEC.md`, "Selbstsperre des Tresors"; owner's decision D2.)
//!
//! - **A lock wipes everything of the vault that is in memory**
//!   ([`Vault::lock`]): its key, the answers kept for a new key, and every
//!   copy of one of its secrets that a login holds outside it. Whoever
//!   holds such a copy gives the vault a way to end it ([`HeldCopy`],
//!   [`Vault::hold`]); whoever hands secrets out of it for a while (the
//!   password helper) is told of every lock ([`Vault::tell_on_lock`]).
//! - **Use** is what keeps an open vault open: an unlock, and every
//!   operation that needs its key (a secret read for a login, written or
//!   deleted, a way added or removed, an export, an import, an answer kept
//!   for a new key). Reading its state, its ways or what its index found
//!   is no use. [`Vault::locks_in`] says how long it has left; the core
//!   locks it when that is over.
//! - **Wrong master passwords cost time** ([`Vault::master_wait`]): the
//!   first [`FREE_TRIES`] in a row cost nothing more, then each one makes
//!   the next try wait, from [`FIRST_WAIT_SECONDS`] doubling up to
//!   [`LONGEST_WAIT_SECONDS`]; from [`CLOSED_AT`] in a row on, the way of
//!   the master password is closed for [`CLOSED_SECONDS`] after each one.
//!   Never for good, and never the hardware keys: nobody locks the owner
//!   out by typing wrong passwords. The count is kept in a small file
//!   beside the head ([`ATTEMPTS`], no secret, written whole), so a
//!   restart does not start it anew, and it is checked before any work is
//!   done with what was typed. A right one, or an opening with a hardware
//!   key, sets it back to nothing.
//!
//! # Export and import
//!
//! There is no export in clear. [`Vault::export_to`] writes the secrets of
//! SSH profiles that the open vault keeps ([`may_leave_in_export`]; never
//! the secret part of one of Mimir's SSH keys) into one new file, sealed
//! with XChaCha20-Poly1305 under a
//! key that Argon2id makes from a passphrase of the export's own, with the
//! work the vault itself asks for. In clear the file has a magic word, its
//! format, the work and the salt of Argon2id and the nonce; all of that is
//! bound to the sealed part, so a changed byte anywhere opens nothing. How
//! many secrets there are and what they are called is sealed too. The ways
//! into the vault are not exported: a hardware key is bound to its vault.
//!
//! [`read_export`] opens such a file; [`Vault::plan_import`] says what an
//! import would do, by name, never by value; [`Vault::import`] adds what is
//! new and replaces a secret of another value only where the caller names
//! it. Nothing is replaced without that.
//!
//! A secret is never written to a log, never part of a message of the
//! protocol except where the user types it, and does not show itself when
//! it is printed.

use std::fmt;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::hardware_key::PinBound;
use crate::keyring::{Keyring, KEYRING};

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

mod apart;
mod key_material;
mod open_key;
mod own;
mod way_pins;

pub use apart::{Apart, Mine, NotApart};
use key_material::WorkMemory;
pub use key_material::{key_memory, KeyMemory, VaultKey};
use open_key::{proved_by, OpenKey, OpenedFrom};
pub use own::{
    given_up, is_own, on_new_key, retired_number, when_gone, GivenUp, OnNewKey, OwnFamily,
    OwnSecret, WhenBegun, WhenGone, GONE, MANY_RETIRED, OWN, OWN_FAMILIES, OWN_SECRETS,
    RECORD_KEY_RETIRED,
};
pub use way_pins::{WaysStand, WAY_PINS};

/// The largest secret the vault takes, in bytes.
pub const MAX_SECRET: usize = 64 * 1024;
/// The fewest characters a master password may have.
pub const MIN_MASTER: usize = 12;
/// The longest name of a secret, in bytes.
pub const MAX_ID: usize = 200;

/// The work Argon2id does for a new vault: 64 MiB of memory, three passes,
/// one lane. An opened head may ask for more, up to the limits below, and
/// never for less.
const MEMORY_KIB: u32 = WORK[0];
const PASSES: u32 = WORK[1];
const LANES: u32 = WORK[2];
/// The one place the work is set: memory in KiB, passes, lanes.
#[cfg(not(test))]
const WORK: [u32; 3] = [64 * 1024, 3, 1];
/// In the unit tests of this crate only: the smallest work Argon2id takes
/// (8 KiB, one pass, one lane), so that the many vaults the tests set up
/// and open cost milliseconds and no memory to speak of on the Pi. Never
/// in a program: the tests in `tests/` build the crate as a program does
/// and keep the real work, and so does every release.
#[cfg(test)]
const WORK: [u32; 3] = [8, 1, 1];
// What a program is built with never asks for less than this.
#[cfg(not(test))]
const _: () = assert!(WORK[0] >= 64 * 1024 && WORK[1] >= 3 && WORK[2] >= 1);
/// More than this a head does not get: a file must not be able to make the
/// program fill the machine's memory.
const MOST_MEMORY_KIB: u32 = 1024 * 1024;
const MOST_PASSES: u32 = 16;
const MOST_LANES: u32 = 8;

const SALT_LENGTH: usize = 32;
const NONCE_LENGTH: usize = 24;
const KEY_LENGTH: usize = 32;
/// The format of the files. Another number is not read.
/// The format of a vault whose key comes straight from the master
/// password. It is read and moved over, never written.
const FIRST_FORMAT: u32 = 1;
/// The format with a key of the vault's own and ways in that wrap it, and
/// no index. A vault in it works as it did until its owner has it taken
/// over ([`Vault::take_over`]); nothing new is made in it.
const SECOND_FORMAT: u32 = 2;
/// The format of a new vault: a sealed index in the head, and a new key
/// of the vault whenever a way in changes.
const FORMAT: u32 = 3;
/// The same, for a vault that holds something a build before 27 December 2026
/// does not know: what a hardware key granted for its PIN (in a way, and in
/// [`WAY_PINS`]), a retired secret of Mimir's own, or the mark [`GONE`]. Such a
/// build refuses the number; without it, it would open the vault and take
/// the retired keys for secrets of the user's. Written only where one of them is
/// ([`needs_fourth_format`]); a vault never goes back.
const FOURTH_FORMAT: u32 = 4;
/// What the proof in a head of format 3, the wrapped key of a way (in format
/// 4 as well: nobody has its key while a head is raised), a
/// sealed secret and the index are bound to.
const CHECK_BOUND_TO_3: &str = "mimir vault head 3";
const CHECK_BOUND_TO_4: &str = "mimir vault head 4";
const WAY_BOUND_TO_3: &str = "mimir vault way 3";
const ENTRY_BOUND_TO_3: &str = "mimir vault secret 3";
const INDEX_BOUND_TO: &str = "mimir vault index 3";
/// What a key made from the key of the vault for one purpose is bound to.
const SUB_KEY_BOUND_TO: &str = "mimir vault sub-key 1";
/// How many secrets the index of one vault names at most.
pub const MAX_LISTED: usize = 4096;
/// The largest head that is read: the index makes it grow with the
/// secrets.
const MAX_HEAD: u64 = 4 << 20;
/// The ending of the note a secret that was deleted while the vault was
/// locked leaves behind: without the key the index cannot say so.
const GONE_ENDING: &str = ".gone";
/// How long a turn at the vault waits for another Mimir that holds the
/// lock on its directory ([`VaultLock`]) before it gives up
/// ([`SecretError::Busy`]).
///
/// Why this long: since the second version of the lock (23 December 2026)
/// no key is made from a master password under it (Argon2id runs before
/// it is taken, [`Vault::after_deriving`]); what is held longest is a new
/// key of a full vault: every secret sealed anew and written whole, each
/// file and each change of a name brought to the disk, then all of it read
/// back. That is seconds, more on a Pi under load with a slow disk. The
/// bound is several times that, so that a window that is merely working
/// never makes the other fail, and still short enough that a window that
/// hangs (stopped, or on a file system that does not answer) does not hold
/// the other one for good. The first version waited 30 s while Argon2id
/// ran under the lock, and that failed under load.
const LOCK_WAIT: Duration = Duration::from_secs(120);
/// How often a turn that makes a key from a master password does that work
/// again because the head it was made for changed before the lock was
/// taken ([`Vault::after_deriving`]); then it gives up ([`SecretError::Busy`]).
/// Each round needs another run to change the ways in within the few
/// seconds of one Argon2id: five in a row is a vault being changed without
/// a pause, and an error says so instead of working on without end.
const DERIVE_ROUNDS: usize = 5;
/// The directory of entries of a vault that got a new key: this, and 16
/// hex digits. A vault that was set up has [`ENTRIES`].
const ENTRIES_PREFIX: &str = "secrets-";
/// How many ways into one vault there may be.
const MAX_WAYS: usize = 16;
/// How long the name of a hardware key may be, in characters.
const MAX_WAY_NAME: usize = 64;
/// What a hardware key is asked in the name of: the same for every vault
/// of Mimir, so that a key that was added on one machine answers on
/// another.
pub const RELYING_PARTY: &str = "vault.mimir";
/// The way of the master password of a vault in the first format, which
/// has no ways written down.
const FIRST_WAY: &str = "first";
const HEAD: &str = "vault.json";
const ENTRIES: &str = "secrets";
/// The largest file of the vault that is read: a sealed secret as hex with
/// its name and nonce.
const MAX_FILE: u64 = 4 * MAX_SECRET as u64;
/// What is sealed in the head. It opens with the right master password
/// and with no other.
const CHECK: &[u8] = b"mimir vault";
const FIRST_CHECK_BOUND_TO: &[u8] = b"mimir vault head 1";
const CHECK_BOUND_TO: &[u8] = b"mimir vault head 2";
/// What the wrapped key of a way is bound to, before the id of the way
/// and its kind: a wrapped key that is moved to another way opens nothing.
const WAY_BOUND_TO: &str = "mimir vault way 2";
const ENTRY_BOUND_TO: &str = "mimir vault secret 1";

/// The file beside the head that counts the wrong master passwords in a
/// row: no secret, for its owner alone, written whole.
pub const ATTEMPTS: &str = "attempts.json";
/// What the name of [`ATTEMPTS`] is without its ending: a write of it that
/// broke off leaves `attempts.<16 hex>.new`.
const ATTEMPTS_STEM: &str = "attempts";
/// The largest file of the count that is read.
const MAX_ATTEMPTS_FILE: u64 = 1024;
/// Wrong master passwords in a row that cost nothing but the work of each:
/// room for typing errors.
pub const FREE_TRIES: u32 = 5;
/// The wait after the first wrong master password beyond the free ones,
/// in seconds. It doubles with each further one.
pub const FIRST_WAIT_SECONDS: u64 = 2;
/// The longest wait before the limit, in seconds: five minutes.
pub const LONGEST_WAIT_SECONDS: u64 = 300;
/// From this many wrong master passwords in a row on, the way of the
/// master password is closed for [`CLOSED_SECONDS`] after each one.
pub const CLOSED_AT: u32 = 20;
/// How long the way of the master password is closed at the limit: an
/// hour. Never for good.
pub const CLOSED_SECONDS: u64 = 60 * 60;

/// How long the master password has to wait before its next try after
/// `failed` wrong ones in a row.
pub fn wait_after(failed: u32) -> u64 {
    if failed >= CLOSED_AT {
        CLOSED_SECONDS
    } else if failed <= FREE_TRIES {
        0
    } else {
        FIRST_WAIT_SECONDS
            .checked_shl(failed - FREE_TRIES - 1)
            .unwrap_or(u64::MAX)
            .min(LONGEST_WAIT_SECONDS)
    }
}

/// The wrong master passwords in a row, and when the last one came (whole
/// seconds since the Unix epoch), as they are kept.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Attempts {
    failed: u32,
    last: u64,
}

impl Attempts {
    /// The later of two counts: the one with more wrong ones, and of two
    /// with as many the one whose last came later.
    fn later(self, other: Self) -> Self {
        if (other.failed, other.last) > (self.failed, self.last) {
            other
        } else {
            self
        }
    }

    /// Whole seconds until the next try, at `now`. Never more than the
    /// wait itself, also where the clock went back since the last one: a
    /// clock that is set back does not close the way for good.
    fn wait(self, now: u64) -> u64 {
        let wait = wait_after(self.failed);
        self.last.saturating_add(wait).saturating_sub(now).min(wait)
    }
}

/// How the way of the master password stands, as the page shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MasterWait {
    /// Wrong master passwords in a row.
    pub failed: u32,
    /// Whole seconds until the next try; 0 for now.
    pub seconds: u64,
    /// The limit is reached: closed for a while after each wrong one.
    pub closed: bool,
}

/// Something outside the vault that holds a copy of one of its secrets
/// for a while (the key in Mimir's agent of a login), or hands secrets out
/// of it (the password helper). A lock of the vault ends it.
pub trait HeldCopy: Send + Sync {
    /// Wipes the copy, or ends what would hand out more. Called at a lock,
    /// on the thread that locks, with no lock of the vault held: it must
    /// be quick and must not call the vault.
    fn end(&self);

    /// The same with what the lock was, for whoever tells others of it. A
    /// lock of a vault that was locked already comes here as well: whatever
    /// is held has to end at any lock.
    fn locked(&self, _lock: LockSeen) {
        self.end();
    }
}

/// What a lock of the vault was, as the vault itself knows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LockSeen {
    /// The vault was open until then. If not, nothing has changed.
    pub was_open: bool,
    /// Why the vault locked itself; `None` if somebody asked for it.
    pub by_itself: Option<OwnLock>,
}

/// Why the vault locks itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnLock {
    /// The key in memory does not fit the vault any more: another Mimir
    /// gave it a new one.
    KeyReplaced,
    /// A new key could be neither proved nor undone
    /// ([`SecretError::NewKeyUnproved`]).
    NewKeyUnproved,
}

/// Seconds since the Unix epoch by the clock of the system.
fn system_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// The first word of an export file: what it is.
pub const EXPORT_MAGIC: &str = "mimir-vault-export";
/// The format of an export file. Another number is not read.
const EXPORT_FORMAT: u32 = 1;
/// What the sealed part of an export is bound to, before what stands in
/// clear beside it.
const EXPORT_BOUND_TO: &str = "mimir vault export 1";
/// The most secrets one export holds.
pub const MAX_EXPORT_ENTRIES: usize = 4096;
/// The most bytes the sealed part of an export may have once it is open.
const MAX_EXPORT_PLAIN: usize = 8 << 20;
/// The largest export file that is read: the sealed part as hex, and room
/// for what stands beside it.
const MAX_EXPORT_FILE: u64 = 2 * (MAX_EXPORT_PLAIN as u64 + 64) + 4096;

/// A secret in memory. It is wiped when it is dropped, and printing it
/// shows nothing of it.
pub struct Secret(Zeroizing<Vec<u8>>);

impl Secret {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(Zeroizing::new(bytes))
    }

    /// The secret itself. Whoever calls this hands it to the program that
    /// needs it and to nobody else.
    pub fn expose(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Secret(..)")
    }
}

/// Fails to build if the type implements one of the traits: a guard for
/// the types that hold secret bytes, so that none of them can be printed
/// (`Display`), written out (`Serialize`) or copied where nobody wipes the
/// copy (`Clone`) by a derive somebody adds one day. Their `Debug` is
/// written by hand and shows nothing of the secret; a test reads it.
///
/// The way it works: the call of `some_item` is ambiguous, and so no
/// program, as soon as a second impl of the helper trait applies.
macro_rules! never_implements {
    ($type:ty: $($bound:path),+ $(,)?) => {
        const _: fn() = || {
            trait AmbiguousIfImplemented<A> {
                fn some_item() {}
            }
            impl<T: ?Sized> AmbiguousIfImplemented<()> for T {}
            $({
                #[allow(dead_code)]
                struct Implemented;
                impl<T: ?Sized + $bound> AmbiguousIfImplemented<Implemented> for T {}
            })+
            let _ = <$type as AmbiguousIfImplemented<_>>::some_item;
        };
    };
}
pub(crate) use never_implements;

never_implements!(Secret: Clone, fmt::Display, serde::Serialize);
never_implements!(Exported: Clone, fmt::Display, serde::Serialize);

/// The name of a secret: parts of small ASCII letters, digits, `-` and `_`
/// with a slash between them, such as `ssh/<id of the profile>/password`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SecretId(String);

impl SecretId {
    /// `None` for anything that is no such name.
    pub fn new(name: &str) -> Option<Self> {
        let plain = |byte: u8| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-' || byte == b'_'
        };
        let usable = !name.is_empty()
            && name.len() <= MAX_ID
            && name
                .split('/')
                .all(|part| !part.is_empty() && part.bytes().all(plain));
        usable.then(|| Self(name.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The file of the secret: its name with dots for the slashes. A name
    /// has no dot of its own, so the way back is certain.
    fn file_name(&self) -> String {
        format!("{}.json", self.0.replace('/', "."))
    }

    fn of_file(file_name: &str) -> Option<Self> {
        Self::new(&file_name.strip_suffix(".json")?.replace('.', "/"))
    }
}

/// Why a secret was not handed out, kept or deleted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SecretError {
    #[error("the vault is not set up")]
    NotSetUp,
    #[error("the vault is set up already")]
    AlreadySetUp,
    #[error("the vault is locked")]
    Locked,
    #[error("this is not the master password of the vault")]
    Wrong,
    #[error("the master password has fewer than {min} characters", min = MIN_MASTER)]
    WeakMasterPassword,
    /// The head or an entry does not open or is no file of the vault.
    #[error("the vault or one of its entries is damaged")]
    Damaged,
    #[error("the secret has more than {max} bytes", max = MAX_SECRET)]
    TooLarge,
    /// The system refused; the words are the kind of its refusal, never a
    /// path or what a file holds.
    #[error("the vault cannot be read or written: {0}")]
    Io(String),
    /// The vault has no way in of this id, or it is of another kind.
    #[error("the vault has no such way in")]
    NoSuchWay,
    /// Removing the way would leave the vault hanging on too little: no
    /// master password and fewer than two other ways.
    #[error("the vault needs a master password or at least two other ways in")]
    TooFewWays,
    #[error("the vault has as many ways in as it takes")]
    TooManyWays,
    /// The hardware key that was to be added answered for one that is a way
    /// in already: it is that very device. `name` is what the user called
    /// it. Nothing was made on the key, and nothing was written.
    #[error("{said}{name}", said = mimir_proto::KEY_ALREADY_A_WAY)]
    KeyAlreadyAWay { name: String },
    /// The vault would hang on hardware keys alone, and it does not know
    /// that they are different devices: one of them lost could be all of
    /// them. Nothing was written.
    #[error("the hardware keys are not known to be different devices, so the master password stays")]
    KeysNotApart,
    /// The vault has no master password, so no key can be added: the proof
    /// would need a key that is a way already, and the same request the new
    /// one. No key was asked for anything.
    #[error("without a master password no further hardware key can be added")]
    NoFurtherKey,
    /// Nothing is left of what a hardware key was called once that is one
    /// plain line: a key without a name could not be told from another.
    #[error("the hardware key has no name")]
    NoName,
    /// An export passphrase shorter than a master password may be.
    #[error("the passphrase of the export has fewer than {min} characters", min = MIN_MASTER)]
    WeakPassphrase,
    /// Something is at the path of an export already. It is never
    /// written over.
    #[error("a file is there already: nothing was written")]
    FileThere,
    /// The path of an export is not absolute, has no directory, lies in
    /// a directory anybody may write to, or in the vault itself.
    #[error("this is no place for an export of the vault")]
    NoPlace,
    /// The profile names a source of secrets this run does not have. No
    /// other source stands in for it.
    #[error("this run has no such source of secrets")]
    NoSuchSource,
    /// The system's keyring cannot be reached.
    #[error("the system keyring cannot be reached")]
    KeyringMissing,
    #[error("the system keyring is locked")]
    KeyringLocked,
    /// The keyring answered, and not with what was asked.
    #[error("the system keyring refused")]
    KeyringRefused,
    /// The keyring did not answer within the time Mimir waits for it, or
    /// the user did not answer its question to open in that time.
    #[error("the system keyring did not answer in time")]
    KeyringSlow,
    /// A new key of the vault is wrapped for every way that stays, and a
    /// hardware key among them has not answered a fresh question yet
    /// ([`Vault::questions_for_new_key`]). Nothing was written.
    #[error("every hardware key that stays has to answer first")]
    KeysNeeded,
    /// The same for the way of the master password: a new key is wrapped
    /// for it only with the master password itself.
    #[error("the master password is needed for this")]
    MasterNeeded,
    /// The index of the vault and its files do not agree
    /// ([`Vault::findings`] names which secrets). A new key is not made
    /// over that: it would carry some secrets and lose others.
    #[error("the index of the vault and its secrets do not agree")]
    Inconsistent,
    /// The vault is in the format of today already, or in none that can
    /// be taken over.
    #[error("there is nothing to take over")]
    NothingToTakeOver,
    /// Too many wrong master passwords in a row: the master password is not
    /// tried before this many seconds are over ([`Vault::master_wait`]).
    /// Nothing was done with what was typed. A hardware key that is a way
    /// in is not held by this.
    #[error("too many wrong master passwords: try again in {seconds} s")]
    TryLater { seconds: u64 },
    /// The directory of the vault is a link (also one to a directory), no
    /// directory, another user's, or others could write in it and
    /// something is in it ([`crate::ssh_keys::own_directory`]). Nothing
    /// was read from it or written to it.
    #[error("the directory of the vault is a link, not a directory, another user's, or was open to others")]
    PlaceRefused,
    /// The file system of the vault makes no hard links: a new key keeps
    /// the old head by a hard link until the new one is read back, and
    /// does not go on without that. The vault stays as it was.
    #[error("the file system of the vault has no hard links")]
    NoHardLinks,
    /// A new key of the vault stood on disk and did not read back as it
    /// was written, and the old head could not be put back in its place
    /// (finding L3 of the second review). The vault is locked: the key in
    /// memory was the old one, and nothing more is read or written with
    /// it. The new head and the backup of the old one both stay.
    #[error("the new key of the vault did not prove itself and the old one could not be put back: the vault is locked")]
    NewKeyUnproved,
    /// Another Mimir on the same vault held it for longer than a turn
    /// waits (`LOCK_WAIT`, 120 s), or changed its ways in over and over
    /// while this one made a key from a master password (`DERIVE_ROUNDS`).
    /// Nothing was changed; trying again later is safe.
    #[error("another Mimir is using the vault: nothing was changed, try again")]
    Busy,
}

impl From<io::Error> for SecretError {
    fn from(error: io::Error) -> Self {
        Self::Io(format!("{:?}", error.kind()))
    }
}

/// Where secrets come from and go to.
pub trait SecretSource: Send + Sync {
    /// What the source is called in a profile.
    fn name(&self) -> &'static str;

    /// The secret of this name, or `None` if there is none.
    fn get(&self, id: &SecretId) -> Result<Option<Secret>, SecretError>;

    /// The same for a login, which writes down who answered and calls the
    /// question off when it ends ([`crate::keyring::Asking`]). A source
    /// that asks nobody has no use for either.
    fn get_for(
        &self,
        id: &SecretId,
        asking: &Arc<crate::keyring::Asking>,
    ) -> Result<Option<Secret>, SecretError> {
        let _ = asking;
        self.get(id)
    }

    /// Keeps the secret under this name, in the place of what was there.
    fn put(&self, id: &SecretId, secret: &Secret) -> Result<(), SecretError>;

    /// The same, with a few words on what the secret is for (the name of
    /// its profile), for a source that shows its entries to the user in a
    /// program of its own: the system's keyring. Never anything secret.
    /// A source that has no use for them keeps the secret without them.
    fn put_described(
        &self,
        id: &SecretId,
        secret: &Secret,
        description: &str,
    ) -> Result<(), SecretError> {
        let _ = description;
        self.put(id, secret)
    }

    /// Deletes the secret of this name. `false` if there was none.
    fn delete(&self, id: &SecretId) -> Result<bool, SecretError>;

    /// The names of the secrets that are kept, sorted.
    fn kept(&self) -> Result<Vec<SecretId>, SecretError>;
}

/// The name of the local source in a profile: the vault. A profile that
/// names no source has this one.
pub const VAULT: &str = "vault";

/// The sources of secrets of a run, and which one a profile names.
///
/// A profile reads and writes its secrets in the one source it names and
/// in no other. A source that is not there is an error that says so,
/// never a reason to go to another one: a secret the user put in the
/// keyring does not turn up in the vault, nor the other way round.
#[derive(Clone, Default)]
pub struct Sources {
    vault: Option<Arc<Vault>>,
    keyring: Option<Arc<Keyring>>,
}

impl Sources {
    pub fn new(vault: Option<Arc<Vault>>, keyring: Option<Arc<Keyring>>) -> Self {
        Self { vault, keyring }
    }

    /// The names of the sources this run has right now, the local one
    /// first. The keyring is named only while one could answer
    /// ([`Keyring::available`]): a desktop without a keyring has no such
    /// source, and one whose keyring is started later has it from then on.
    ///
    /// Asking may wait for the session bus, for a short and bounded time:
    /// never on the task of the core itself.
    pub fn names(&self) -> Vec<String> {
        let mut names = Vec::new();
        if self.vault.is_some() {
            names.push(VAULT.to_owned());
        }
        if self
            .keyring
            .as_ref()
            .is_some_and(|keyring| keyring.available())
        {
            names.push(KEYRING.to_owned());
        }
        names
    }

    /// Whether this run was given a way to a keyring at all. Whether one
    /// answers right now is another question ([`Sources::names`]).
    pub fn has_keyring(&self) -> bool {
        self.keyring.is_some()
    }

    /// The keyring of this run, for what only a keyring is asked: what it
    /// holds under Mimir's mark, by description.
    pub fn keyring(&self) -> Option<&Arc<Keyring>> {
        self.keyring.as_ref()
    }

    /// The source a profile names; `None` is the local vault. A keyring
    /// that this run does not reach is [`SecretError::KeyringMissing`], a
    /// vault it has no place for or a name no source has
    /// [`SecretError::NoSuchSource`]. No source stands in for another.
    pub fn named(&self, source: Option<&str>) -> Result<Arc<dyn SecretSource>, SecretError> {
        match source.unwrap_or(VAULT) {
            VAULT => self
                .vault
                .clone()
                .map(|vault| vault as Arc<dyn SecretSource>)
                .ok_or(SecretError::NoSuchSource),
            KEYRING => self
                .keyring
                .clone()
                .map(|keyring| keyring as Arc<dyn SecretSource>)
                .ok_or(SecretError::KeyringMissing),
            _ => Err(SecretError::NoSuchSource),
        }
    }
}

/// Whether the vault can hand out secrets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VaultState {
    /// There is no vault yet: nobody chose a master password.
    NotSetUp,
    /// The vault is there, and its key is not in memory.
    Locked,
    Unlocked,
}

/// What kind a way into the vault is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WayKind {
    MasterPassword,
    /// A FIDO2 key that makes key material for the vault (`hmac-secret`).
    HardwareKey,
}

/// A way into the vault as anybody may know it: which, of what kind, and
/// what the user calls it. Never anything a key is made of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Way {
    pub id: String,
    pub kind: WayKind,
    /// The user's name for a hardware key; empty for the master password.
    pub name: String,
    /// For a hardware key: what makes its PIN a part of what opens the
    /// vault, as the key said when the way was made ([`PinBound`]; unknown
    /// for a way from before 25 December 2026). `None` for the master
    /// password.
    pub pin: Option<PinBound>,
}

/// What a hardware key has to be asked so that its answer opens the vault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyQuestion {
    pub relying_party: String,
    /// The credential the key made when it was added.
    pub credential: Vec<u8>,
    /// What the key mixes its secret with: no secret itself.
    pub salt: [u8; KEY_LENGTH],
}

impl KeyQuestion {
    /// What a key is asked that is to become a way in: its answer for the
    /// credential it has just made, to a salt that nobody has used before.
    /// The answer to exactly this question is what the new way wraps the
    /// key of the vault under ([`Vault::add_hardware_key`]).
    pub fn for_new_key(credential: Vec<u8>) -> Result<Self, SecretError> {
        Ok(Self {
            relying_party: RELYING_PARTY.to_owned(),
            credential,
            salt: random::<KEY_LENGTH>()?,
        })
    }
}

/// What a hardware key that stays answered to a question asked for a new
/// key of the vault ([`Vault::questions_for_new_key`]): the way, the salt
/// it was asked with, and its answer.
pub struct KeyAnswer {
    pub way: String,
    pub salt: [u8; KEY_LENGTH],
    pub answer: Secret,
}

impl fmt::Debug for KeyAnswer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("KeyAnswer")
            .field("way", &self.way)
            .finish_non_exhaustive()
    }
}

/// What every way that stays brings, so that a new key of the vault can be
/// wrapped for it: the master password (for its way), and the answers of
/// the hardware keys.
#[derive(Debug, Default)]
pub struct Proofs<'a> {
    pub master: Option<&'a Secret>,
    pub keys: &'a [KeyAnswer],
}

/// What the index of a vault of format 3 and its files say together, by
/// the names of the secrets. Every list is sorted.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Findings {
    /// The index names it, and its file is gone. Nothing is handed out.
    pub missing: Vec<SecretId>,
    /// Its file is older than the index says: an old copy was put back.
    /// Refused.
    pub rolled_back: Vec<SecretId>,
    /// A file the index does not know, or one that does not open as what
    /// it says it is. Refused.
    pub foreign: Vec<SecretId>,
    /// Deleted while the vault was locked: told, and no fault. (Without
    /// the key the index could not say so; whoever can write the files can
    /// delete one this way as well, which is why it is named.) Never one
    /// of [`OWN_SECRETS`]: for them a note counts for nothing, and a file
    /// that is gone is `missing`.
    pub deleted_while_locked: Vec<SecretId>,
}

impl Findings {
    /// Whether nothing is wrong. What was deleted while the vault was
    /// locked is told, and is no fault.
    pub fn is_clean(&self) -> bool {
        self.missing.is_empty() && self.rolled_back.is_empty() && self.foreign.is_empty()
    }
}

/// Which format the vault on disk has, as the page tells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    NotSetUp,
    /// Format 1 or 2: works, without the sealed index and without a new
    /// key when a way changes, until the owner has it taken over.
    Old,
    Current,
}

/// What is left where a vault was once it is destroyed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Destroyed {
    /// Nothing: the directory of the vault is gone as well.
    Whole,
    /// The vault is gone, and something in its directory is where it was,
    /// with the directory: what the vault did not write (it removes no
    /// file it cannot name, follows no link and removes none), or a file
    /// of its own that the system did not let go.
    SomethingStayed,
}

/// The head of a vault in the first format, as it was written.
#[derive(Deserialize)]
struct FirstHead {
    format: u32,
    key_from: String,
    memory_kib: u32,
    passes: u32,
    lanes: u32,
    salt: String,
    check: Sealed,
}

/// The head of the vault as it is written: a proof that a key is the
/// vault's, and the ways in.
///
/// Format 2 has neither `entries` nor `index`; format 3 has both.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Head {
    format: u32,
    /// Format 3: the directory of the entries, a name in the directory of
    /// the vault ([`ENTRIES`], or [`ENTRIES_PREFIX`] and 16 hex digits).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    entries: Option<String>,
    check: Sealed,
    ways: Vec<WayOnDisk>,
    /// Format 3: the index, sealed under the key of the vault and bound to
    /// this head ([`index_bound_to`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    index: Option<Sealed>,
}

impl Head {
    /// Whether the head is one this program wrote, as far as can be seen
    /// without the key.
    fn is_whole(&self) -> bool {
        let shape = match self.format {
            SECOND_FORMAT => self.entries.is_none() && self.index.is_none(),
            FORMAT | FOURTH_FORMAT => {
                self.index.is_some() && self.entries.as_deref().is_some_and(is_entries_name)
            }
            _ => false,
        };
        // Mimir never writes more than one way of a master password. A
        // head with more was written by somebody else, and each of them
        // would cost an unlock the work of one Argon2id, up to the limits a
        // head may ask for (finding V-L5 of the audit of 25 December 2026).
        let passwords = self
            .ways
            .iter()
            .filter(|way| way.kind() == WayKind::MasterPassword)
            .count();
        shape && !self.ways.is_empty() && self.ways.len() <= MAX_WAYS && passwords <= 1
    }

    /// Whether this is a head of a format with a sealed index (3 or 4).
    fn has_index(&self) -> bool {
        matches!(self.format, FORMAT | FOURTH_FORMAT)
    }

    /// The name of the directory of the entries.
    fn entries_name(&self) -> &str {
        self.entries.as_deref().unwrap_or(ENTRIES)
    }

    /// What the proof in this head is bound to.
    fn check_bound_to(&self) -> Vec<u8> {
        check_bound_to(self.format, self.entries_name())
    }
}

/// What the proof of a head is bound to: in format 3 and 4 with the directory of
/// its entries, so that a head cannot be pointed at another one.
fn check_bound_to(format: u32, entries: &str) -> Vec<u8> {
    match format {
        FORMAT => format!("{CHECK_BOUND_TO_3}\0{entries}").into_bytes(),
        FOURTH_FORMAT => format!("{CHECK_BOUND_TO_4}\0{entries}").into_bytes(),
        _ => CHECK_BOUND_TO.to_vec(),
    }
}

/// What the index is bound to: the head it stands in, by the directory of
/// the entries and the nonce of the proof, which is new with every key.
fn index_bound_to(entries: &str, check: &Sealed) -> Vec<u8> {
    format!("{INDEX_BOUND_TO}\0{entries}\0{}", check.nonce).into_bytes()
}

/// A name the directory of entries may have.
fn is_entries_name(name: &str) -> bool {
    name == ENTRIES
        || name.strip_prefix(ENTRIES_PREFIX).is_some_and(|rest| {
            rest.len() == 16
                && rest
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
}

/// The index of a vault of format 3, open: every secret by its name, with
/// the number of its last write. Sorted by name, each name once.
#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Index {
    /// The number of the last write of any secret of this vault. Numbers
    /// are never given twice under one key, so an old copy of a file can
    /// never carry the number the index names, not even after its secret
    /// was deleted and put anew.
    next: u64,
    listed: Vec<Listed>,
}

/// One secret in the index.
///
/// A write of a secret is written in three steps, so that a crash between
/// two of them leaves nothing that looks like an attack: the index says a
/// write is begun (`pending`), the file is written with that number, the
/// index takes the number. A deletion the same way (`gone`).
#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Listed {
    id: String,
    /// The number of the last write; 0 for a secret whose first write is
    /// begun and not yet done.
    version: u64,
    /// A write with this number is begun: the file may have `version` or
    /// this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pending: Option<u64>,
    /// A deletion is begun: the file may be there or not, and is not
    /// handed out.
    #[serde(default)]
    gone: bool,
}

impl Index {
    /// The number for the next write.
    fn take(&mut self) -> Result<u64, SecretError> {
        self.next = self.next.checked_add(1).ok_or(SecretError::Damaged)?;
        Ok(self.next)
    }

    fn find(&self, id: &SecretId) -> Option<&Listed> {
        self.listed.iter().find(|listed| listed.id == id.as_str())
    }

    fn set(&mut self, listed: Listed) {
        self.listed.retain(|known| known.id != listed.id);
        self.listed.push(listed);
        self.listed.sort_by(|a, b| a.id.cmp(&b.id));
    }

    fn drop_id(&mut self, id: &SecretId) {
        self.listed.retain(|known| known.id != id.as_str());
    }

    /// Whether the index is one this program wrote.
    fn is_whole(&self) -> bool {
        self.listed.len() <= MAX_LISTED
            && self.listed.iter().all(|listed| {
                SecretId::new(&listed.id).is_some()
                    && listed.version <= self.next
                    && listed.pending.is_none_or(|pending| pending <= self.next)
            })
            && self.listed.windows(2).all(|pair| pair[0].id < pair[1].id)
    }
}

/// What came of looking at one secret of a vault of format 3.
enum Judged {
    Fine {
        secret: Secret,
        version: u64,
    },
    /// Nothing is there, and nothing is wrong with that.
    Absent,
    Missing,
    RolledBack,
    Foreign,
    DeletedWhileLocked,
}

/// A way in as it is written: how its key is made, and the key of the
/// vault wrapped under that key.
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum WayOnDisk {
    MasterPassword {
        id: String,
        /// Always "argon2id"; written so that the file says what it is.
        key_from: String,
        memory_kib: u32,
        passes: u32,
        lanes: u32,
        salt: String,
        wrapped: Sealed,
    },
    HardwareKey {
        id: String,
        name: String,
        relying_party: String,
        credential: String,
        salt: String,
        wrapped: Sealed,
        /// What binds the PIN of the key into its credential, as the key
        /// said when the way was made (finding V-M2 of the audit of 25
        /// December 2026). Not written for a way that does not know: a way
        /// from before, which reads as it always did.
        ///
        /// What stands here is part of what the wrapped key is bound to
        /// ([`WayOnDisk::bound_to`]), so a changed word makes the way open
        /// nothing. It is still only a hint, read without a key: what the
        /// key granted is kept under the key of the vault (`way_pins`), and
        /// a new key of the vault wraps the way with that, never with this.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pin: Option<PinOnDisk>,
    },
}

/// [`PinBound`] as a way keeps it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum PinOnDisk {
    Proved,
    Required,
    ByVersion,
    No,
}

impl PinOnDisk {
    /// What a way keeps of this; nothing where it is not known.
    fn of(pin: PinBound) -> Option<Self> {
        match pin {
            PinBound::Proved => Some(Self::Proved),
            PinBound::Required => Some(Self::Required),
            PinBound::ByVersion => Some(Self::ByVersion),
            PinBound::No => Some(Self::No),
            PinBound::Unknown => None,
        }
    }

    fn told(kept: Option<Self>) -> PinBound {
        match kept {
            Some(Self::Proved) => PinBound::Proved,
            Some(Self::Required) => PinBound::Required,
            Some(Self::ByVersion) => PinBound::ByVersion,
            Some(Self::No) => PinBound::No,
            None => PinBound::Unknown,
        }
    }

    /// The word the wrapped key of the way is bound to.
    fn word(self) -> &'static str {
        match self {
            Self::Proved => "proved",
            Self::Required => "required",
            Self::ByVersion => "by_version",
            Self::No => "no",
        }
    }
}

impl WayOnDisk {
    fn id(&self) -> &str {
        match self {
            Self::MasterPassword { id, .. } | Self::HardwareKey { id, .. } => id,
        }
    }

    fn kind(&self) -> WayKind {
        match self {
            Self::MasterPassword { .. } => WayKind::MasterPassword,
            Self::HardwareKey { .. } => WayKind::HardwareKey,
        }
    }

    fn wrapped(&self) -> &Sealed {
        match self {
            Self::MasterPassword { wrapped, .. } | Self::HardwareKey { wrapped, .. } => wrapped,
        }
    }

    fn told(&self) -> Way {
        Way {
            id: self.id().to_owned(),
            kind: self.kind(),
            name: match self {
                Self::MasterPassword { .. } => String::new(),
                // As it was written, it is one plain line. The file may
                // have been written by somebody else since: what is in it
                // is data, and is told as one plain line whatever it is.
                Self::HardwareKey { name, .. } => way_name(name),
            },
            pin: match self {
                Self::MasterPassword { .. } => None,
                Self::HardwareKey { pin, .. } => Some(PinOnDisk::told(*pin)),
            },
        }
    }

    /// Whether the way holds what its key granted for its PIN.
    fn says_of_its_pin(&self) -> bool {
        matches!(self, Self::HardwareKey { pin: Some(_), .. })
    }

    /// What the wrapped key of this way is bound to, in a head of this
    /// format: its id and kind, and for a hardware key that records what
    /// binds its PIN, that as well.
    fn bound_to(&self, format: u32) -> String {
        match self {
            Self::MasterPassword { id, .. } => way_bound_to(id, WayKind::MasterPassword, format),
            Self::HardwareKey { id, pin, .. } => key_way_bound_to(id, *pin, format),
        }
    }
}

/// What the wrapped key of the way of a hardware key is bound to. A way
/// that records nothing of its PIN is bound as before that was recorded.
fn key_way_bound_to(id: &str, pin: Option<PinOnDisk>, format: u32) -> String {
    let bound = way_bound_to(id, WayKind::HardwareKey, format);
    match pin {
        Some(pin) => format!("{bound}\0pin\0{}", pin.word()),
        None => bound,
    }
}

/// What the wrapped key of a way is bound to, in a head of this format.
fn way_bound_to(id: &str, kind: WayKind, format: u32) -> String {
    let kind = match kind {
        WayKind::MasterPassword => "master_password",
        WayKind::HardwareKey => "hardware_key",
    };
    let bound = if matches!(format, FORMAT | FOURTH_FORMAT) {
        WAY_BOUND_TO_3
    } else {
        WAY_BOUND_TO
    };
    format!("{bound}\0{id}\0{kind}")
}

/// Whether a vault may hang on these ways: a master password, or at least
/// two others, so that one key that is lost or locked is not the end of
/// what the vault keeps.
fn enough(ways: &[WayOnDisk]) -> bool {
    let passwords = ways
        .iter()
        .filter(|way| way.kind() == WayKind::MasterPassword)
        .count();
    passwords > 0 || ways.len() >= 2
}

/// The name of a hardware key as it is kept: one plain line, not too long.
fn way_name(name: &str) -> String {
    let plain: String = name
        .chars()
        .map(|character| {
            if character.is_whitespace() {
                ' '
            } else {
                character
            }
        })
        .filter(|character| !character.is_control())
        .collect();
    let words: Vec<&str> = plain.split(' ').filter(|word| !word.is_empty()).collect();
    words.join(" ").chars().take(MAX_WAY_NAME).collect()
}

/// What a head on disk is.
enum HeadOnDisk {
    First(FirstHead),
    Now(Head),
}

/// Something sealed, with the nonce it was sealed under, both as hex.
#[derive(Clone, Serialize, Deserialize)]
struct Sealed {
    nonce: String,
    sealed: String,
}

/// An entry of the vault as it is written.
#[derive(Serialize, Deserialize)]
struct Entry {
    /// The name of the secret. It is also what the secret is bound to, so
    /// a changed name makes the entry useless, not another one's.
    id: String,
    /// Format 3: the number of this write of the secret, bound to it as
    /// well. An entry of format 2 has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    version: Option<u64>,
    nonce: String,
    sealed: String,
}

/// What a sealed secret of format 3 is bound to: its name and the number
/// of its write.
fn entry_bound_to(id: &SecretId, version: u64) -> String {
    format!("{ENTRY_BOUND_TO_3}\0{version}\0{}", id.as_str())
}

/// The lock on the directory of the vault that keeps every other run of
/// Mimir out (findings M4 of the second review): `flock` on the directory
/// itself, opened without following a link. No file is made for it, so a
/// vault that is destroyed leaves nothing of it behind, and the system
/// releases it when the program ends, however it ends.
///
/// Whatever writes the head, makes a new key, or tidies what is beside the
/// head takes `&VaultLock`: without one in hand none of it can be called.
/// It is held from the read of the head that a change is decided on to the
/// last write of it, so no other run reads a head between the two, or
/// writes one. Nothing slow is done under it: a key from a master password
/// is made before it is taken ([`Vault::after_deriving`]).
struct VaultLock {
    directory: File,
    /// Where it was taken, for the check that it is this vault's.
    place: PathBuf,
    /// A change of the vault is several files: none of them may be written
    /// at the moment the end looks, and the change is cut off all the same.
    _writes: crate::writing::UnderWay,
}

impl VaultLock {
    /// Takes the lock on `directory`, waiting at most [`LOCK_WAIT`] for
    /// another run that holds it. `None` if there is no directory, so no
    /// vault: then there is nothing to keep anybody out of, and nothing is
    /// made. The directory is checked as everywhere ([`check_vault_directory`]):
    /// a link or another user's directory is refused.
    fn take(directory: &Path) -> Result<Option<Self>, SecretError> {
        Self::take_within(directory, LOCK_WAIT)
    }

    /// The same with a bound of the caller's (tests use a short one).
    ///
    /// The wait is a blocking `flock` ([`lock_within`]), not a try now and
    /// then: the system hands the lock over the moment the other run lets
    /// go of it. (The first version tried every 10 ms, and a run that let
    /// go and took the lock again at once could keep it from another for
    /// good.)
    ///
    /// A directory that was replaced while this waited (a vault destroyed
    /// and set up anew in its place) is not the one the lock is on: it is
    /// opened and locked again, within the same bound.
    fn take_within(directory: &Path, wait: Duration) -> Result<Option<Self>, SecretError> {
        let until = Instant::now() + wait;
        loop {
            if fs::symlink_metadata(directory).is_err() {
                return Ok(None);
            }
            check_vault_directory(directory)?;
            let handle = match open_directory(directory) {
                Ok(handle) => handle,
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(error.into()),
            };
            let handle = lock_within(handle, until.saturating_duration_since(Instant::now()))?;
            let locked = handle.metadata()?;
            match fs::symlink_metadata(directory) {
                Ok(now) if now.dev() == locked.dev() && now.ino() == locked.ino() => {
                    return Ok(Some(Self {
                        directory: handle,
                        place: directory.to_owned(),
                        _writes: crate::writing::under_way(),
                    }));
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
                // Another directory under the name: the lock on the old
                // one goes with its handle, here.
                _ if Instant::now() < until => {}
                _ => return Err(SecretError::Busy),
            }
        }
    }

    fn is_for(&self, directory: &Path) -> bool {
        self.place == directory
    }
}

impl Drop for VaultLock {
    fn drop(&mut self) {
        let _ = self.directory.unlock();
    }
}

/// The one check of the directory of the vault, for [`Vault::check_directory`]
/// and for the lock on it ([`VaultLock`]): what `store::own_directory` does
/// where a link is refused (made if it is not there), with the refusal kept
/// apart from a failure of the system, so that the page can say why
/// (finding L7 of the second review). The lock refuses exactly what every
/// other access refuses, with the same reason.
fn check_vault_directory(directory: &Path) -> Result<(), SecretError> {
    crate::ssh_keys::own_directory(directory).map_err(|refused| match refused {
        crate::ssh_keys::DirectoryRefused::Io(error) => SecretError::from(error),
        crate::ssh_keys::DirectoryRefused::NotPrivate
        | crate::ssh_keys::DirectoryRefused::OpenWithContents => SecretError::PlaceRefused,
    })
}

/// Waits at most `wait` for the lock on the directory open as `handle`:
/// a blocking `flock(LOCK_EX)` ([`File::lock`]) on a thread of its own,
/// and the caller waits for that thread's word. The handle comes back
/// locked; [`SecretError::Busy`] if the bound is over first.
///
/// A caller that gave up leaves the thread blocked in `flock` until the
/// other run lets go. The lock is handed over only to a caller that still
/// waits ([`LockWaiter`]), so a thread that gets the lock after its caller
/// is gone finds nobody to take it, and the handle goes with the thread,
/// and the lock with the handle. Nothing holds the vault for a caller that
/// is gone.
///
/// Nothing piles up (finding N12 of the fourth review): a thread whose
/// caller gave up is taken on by the next call on the same directory
/// (device and inode), which waits for it instead of starting one more
/// thread with one more handle, and waits at most [`LEFT_WAIT`]: such a
/// thread still waits only while another program has held the lock longer
/// than the whole bound without a break. Before, every turn waited the
/// whole bound again under the turn of this run, and left one more thread
/// and handle behind, without end. So there are never more threads in
/// `flock` on a directory than calls that wait on it right now, and at
/// most one more.
fn lock_within(handle: File, wait: Duration) -> Result<File, SecretError> {
    let metadata = handle.metadata()?;
    let place = (metadata.dev(), metadata.ino());
    let (waiter, wait) = {
        let mut waiters = lock_waiters();
        let left = waiters
            .iter()
            .find(|waiter| waiter.place == place && waiter.left())
            .cloned();
        match left {
            Some(waiter) => {
                // Taken on: this call's own handle is not needed.
                waiter.state().wanted = true;
                drop(handle);
                (waiter, wait.min(LEFT_WAIT))
            }
            None => {
                let waiter = Arc::new(LockWaiter {
                    place,
                    state: Mutex::new(WaiterState {
                        wanted: true,
                        result: None,
                        over: false,
                    }),
                    done: Condvar::new(),
                });
                waiters.push(Arc::clone(&waiter));
                let for_thread = Arc::clone(&waiter);
                let started = std::thread::Builder::new()
                    .name("vault-lock".to_owned())
                    .spawn(move || wait_in_flock(handle, for_thread));
                if let Err(error) = started {
                    waiters.retain(|known| !Arc::ptr_eq(known, &waiter));
                    return Err(error.into());
                }
                (waiter, wait)
            }
        }
    };
    let state = waiter.state();
    let (mut state, _) = waiter
        .done
        .wait_timeout_while(state, wait, |state| state.result.is_none() && !state.over)
        .unwrap_or_else(PoisonError::into_inner);
    if let Some(result) = state.result.take() {
        return result.map_err(SecretError::from);
    }
    // Given up: the thread stays in `flock`, for the next call to take on.
    state.wanted = false;
    if state.over {
        // Cannot be while this call was the one that waited; said as the
        // wait that ends without the lock.
        return Err(SecretError::Io("BrokenPipe".to_owned()));
    }
    Err(SecretError::Busy)
}

/// How long a call waits at most for a thread in `flock` that an earlier
/// call gave up on ([`lock_within`]): that thread waits only while another
/// program has held the lock for longer than the whole bound without a
/// break, so the turns of this run are refused after a short wait each,
/// and not after the whole bound each, while it hangs.
const LEFT_WAIT: Duration = Duration::from_secs(10);

/// One thread blocked in `flock` on a directory, and the one call that
/// waits for it, if any.
struct LockWaiter {
    /// Device and inode of the directory.
    place: (u64, u64),
    state: Mutex<WaiterState>,
    done: Condvar,
}

struct WaiterState {
    /// A call waits for the lock right now. At most one: a call takes on
    /// only a thread nobody waits for.
    wanted: bool,
    /// What `flock` gave, for the call that waits; set only while one
    /// does, and taken by it.
    result: Option<io::Result<File>>,
    /// `flock` returned: the thread is gone or going.
    over: bool,
}

impl LockWaiter {
    fn state(&self) -> MutexGuard<'_, WaiterState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Still in `flock`, with nobody waiting for it.
    fn left(&self) -> bool {
        let state = self.state();
        !state.wanted && !state.over
    }
}

/// The threads in `flock` of this process, every directory together. The
/// lock of this list is always taken before the lock of a waiter's state.
static LOCK_WAITERS: Mutex<Vec<Arc<LockWaiter>>> = Mutex::new(Vec::new());

fn lock_waiters() -> MutexGuard<'static, Vec<Arc<LockWaiter>>> {
    LOCK_WAITERS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The thread of [`lock_within`]: a blocking `flock(LOCK_EX)`, then the
/// handle to the call that waits for it, or dropped (and the lock with it)
/// if none does.
fn wait_in_flock(handle: File, waiter: Arc<LockWaiter>) {
    let locked = loop {
        match handle.lock() {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            result => break result,
        }
    };
    let mut waiters = lock_waiters();
    waiters.retain(|known| !Arc::ptr_eq(known, &waiter));
    let mut state = waiter.state();
    state.over = true;
    if state.wanted {
        state.result = Some(locked.map(|()| handle));
    }
    drop(state);
    drop(waiters);
    waiter.done.notify_all();
    // Nobody waited: the handle, and the lock with it, goes here.
}

/// How many threads of [`lock_within`] are in `flock` on this directory
/// right now, and how many of them nobody waits for; for the tests.
#[cfg(test)]
fn waiting_in_flock_on(directory: &Path) -> (usize, usize) {
    let Ok(metadata) = fs::metadata(directory) else {
        return (0, 0);
    };
    let place = (metadata.dev(), metadata.ino());
    let waiters = lock_waiters();
    let here: Vec<&Arc<LockWaiter>> = waiters
        .iter()
        .filter(|waiter| waiter.place == place)
        .collect();
    let left = here.iter().filter(|waiter| waiter.left()).count();
    (here.len(), left)
}

/// The directory itself, open for the lock on it: no link is followed, and
/// the handle is not passed on to programs that Mimir starts.
fn open_directory(directory: &Path) -> io::Result<File> {
    use rustix::fs::{Mode, OFlags};
    let handle = rustix::fs::open(
        directory,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    Ok(File::from(handle))
}

/// One turn at the vault ([`Vault::turn`]): this run's own, and the lock on
/// the directory for as long as there is one. The lock goes first when the
/// turn ends, then the turn of this run.
struct Turn<'a> {
    held: Option<VaultLock>,
    _this_run: MutexGuard<'a, ()>,
}

impl Turn<'_> {
    /// The lock on the directory, which whatever writes the head, makes a
    /// new key or tidies needs in hand. Without a directory there is no
    /// vault to write to.
    fn held(&self) -> Result<&VaultLock, SecretError> {
        self.held.as_ref().ok_or(SecretError::NotSetUp)
    }

    /// Takes the lock on a directory that was made during this turn.
    fn hold(&mut self, directory: &Path) -> Result<&VaultLock, SecretError> {
        if self.held.is_none() {
            self.held = VaultLock::take(directory)?;
        }
        self.held()
    }
}

/// Keys made from a master password with Argon2id for one turn at the
/// vault, before the lock on its directory is taken
/// ([`Vault::after_deriving`]; second version of the lock, 23 December
/// 2026). Argon2id takes seconds (64 MiB, three passes; much longer on a
/// Pi under load), and under the lock another window waited all that time.
///
/// It is used twice. First without the lock, *making*: whatever asks for a
/// key from a master password and a salt ([`key_by_master`],
/// [`first_key`]) or for one under a new salt ([`password_way_as`]) gets it
/// made, and it is kept here. Then under the lock, *looking up*, by the
/// same code over the head read again: every key is taken from what was
/// made, and nothing is made. Is one not there (the ways of the head
/// changed in between: another salt, another work, another way), that is
/// a miss: what was asked fails, nothing has been written yet, and the
/// whole turn is done again from a new read of the head.
///
/// So what is compared is exactly what the work depended on: the master
/// password, the salt and the work of the way, never the rest of the head.
/// Another window that only writes a secret (which writes the index into
/// the head) causes no second round; one that gives the vault a new key
/// (new salts) does. Nothing made for one head is ever used for another:
/// a key from a master password is the same for the same salt and work,
/// whichever head names them, and everything else is read under the lock.
struct Derivations<'a> {
    looking_up: bool,
    made: Vec<Derived<'a>>,
    /// A key was asked for under the lock that was not made before it.
    missed: bool,
    /// Making a key failed (memory, randomness): said as it is, without a
    /// second round.
    failed: Option<SecretError>,
    #[cfg(test)]
    fault: Option<&'a faults::Fault>,
}

/// One key made from a master password.
struct Derived<'a> {
    from: &'a Secret,
    salt: Vec<u8>,
    /// Memory in KiB, passes, lanes.
    work: [u32; 3],
    /// Made under a new random salt, for a way wrapped anew.
    fresh: bool,
    key: VaultKey,
}

impl<'a> Derivations<'a> {
    /// The key from `from` with this salt and work.
    fn key(
        &mut self,
        from: &'a Secret,
        salt: &[u8],
        memory_kib: u32,
        passes: u32,
        lanes: u32,
    ) -> Result<VaultKey, SecretError> {
        let work = [memory_kib, passes, lanes];
        let found = self.made.iter().find(|made| {
            !made.fresh
                && made.work == work
                && made.salt == salt
                && made.from.expose() == from.expose()
        });
        if let Some(found) = found {
            return Ok(found.key.share());
        }
        if self.looking_up {
            self.missed = true;
            return Err(SecretError::Busy);
        }
        self.while_making();
        let key = self.noted(key_from(from, salt, memory_kib, passes, lanes))?;
        self.made.push(Derived {
            from,
            salt: salt.to_vec(),
            work,
            fresh: false,
            key: key.share(),
        });
        Ok(key)
    }

    /// A new random salt and the key from `from` with it, at the work of
    /// this program: for the way of a master password that is wrapped
    /// anew. Under the lock it is the one made before it, for the same
    /// master password.
    fn fresh(&mut self, from: &'a Secret) -> Result<([u8; SALT_LENGTH], VaultKey), SecretError> {
        if self.looking_up {
            let found = self
                .made
                .iter()
                .find(|made| made.fresh && made.from.expose() == from.expose());
            let Some(found) = found else {
                self.missed = true;
                return Err(SecretError::Busy);
            };
            let salt: [u8; SALT_LENGTH] = found
                .salt
                .as_slice()
                .try_into()
                .map_err(|_| SecretError::Damaged)?;
            return Ok((salt, found.key.share()));
        }
        let salt = self.noted(random::<SALT_LENGTH>())?;
        self.while_making();
        let key = self.noted(key_from(from, &salt, MEMORY_KIB, PASSES, LANES))?;
        self.made.push(Derived {
            from,
            salt: salt.to_vec(),
            work: [MEMORY_KIB, PASSES, LANES],
            fresh: true,
            key: key.share(),
        });
        Ok((salt, key))
    }

    /// From now on only what was made is handed out.
    fn only_look_up(&mut self) {
        self.looking_up = true;
    }

    fn noted<T>(&mut self, made: Result<T, SecretError>) -> Result<T, SecretError> {
        if let Err(error) = &made {
            self.failed.get_or_insert_with(|| error.clone());
        }
        made
    }

    /// Tests only: told just before Argon2id runs.
    fn while_making(&self) {
        #[cfg(test)]
        if let Some(fault) = self.fault {
            fault.while_deriving();
        }
    }
}

/// The vault of this machine: a directory with a head and one sealed file
/// for each secret.
pub struct Vault {
    directory: PathBuf,
    /// The key of the open vault with what it opened; `None` while it is
    /// locked. It leaves this place through [`Vault::key_and_head`] and
    /// through nothing else.
    key: Mutex<Option<OpenKey>>,
    /// How often the locked vault was opened in this run ([`Vault::opening`]).
    openings: std::sync::atomic::AtomicU64,
    /// Held by whoever makes a key from a master password, reads or
    /// changes the head or puts the key into memory, for as long as that
    /// takes: one at a time in this run. The lock on the directory
    /// ([`VaultLock`]) is taken under it, for the other runs, but only once
    /// the keys from a master password are made ([`Vault::after_deriving`]):
    /// other runs never wait for Argon2id. It guards no
    /// value; whoever holds it never asks for it a second time, and it is
    /// always taken before the lock of the key.
    turn: Mutex<()>,
    /// What hardware keys answered for a new key of the vault, until it is
    /// made or the vault is locked ([`Vault::keep_answer`]). Its lock is
    /// never held while another lock of the vault is taken.
    answers: Mutex<Vec<KeyAnswer>>,
    /// What each new key of the vault gave up, the oldest first, until
    /// somebody writes it into the log ([`Vault::take_new_key_note`]).
    new_key_notes: Mutex<std::collections::VecDeque<NewKeyNote>>,
    /// When the open vault was last used, by the clock that only runs
    /// while the machine does; `None` while it is locked.
    used: Mutex<Option<Instant>>,
    /// Whoever watched over this vault is gone ([`Vault::lock_for_good`]):
    /// it does not open again in this run.
    closed_for_good: std::sync::atomic::AtomicBool,
    /// The copies of its secrets that logins hold, ended and forgotten at
    /// the next lock ([`Vault::hold`]).
    copies: Mutex<Vec<Weak<dyn HeldCopy>>>,
    /// Whoever hands secrets out of the vault for a while, told of every
    /// lock ([`Vault::tell_on_lock`]).
    listeners: Mutex<Vec<Weak<dyn HeldCopy>>>,
    /// The wrong master passwords in a row as this run has seen them: what
    /// stands if the file of the count cannot be written.
    attempts: Mutex<Attempts>,
    /// Told of every wrong master password, after it is counted: the core
    /// writes it into the log.
    on_wrong_master: OnceLock<Box<dyn Fn() + Send + Sync>>,
    /// Told whenever deletions while the vault was locked are taken in:
    /// their files are removed then and the index forgets them. The core
    /// writes it into the log, so that a note somebody else planted never
    /// takes a secret away without a trace (finding L1 of the second
    /// review).
    on_taken_in: OnceLock<Box<dyn Fn() + Send + Sync>>,
    /// Told whenever the file of the count of wrong master passwords is no
    /// count and closes the way of the master password: the core writes it
    /// into the log.
    on_damaged_attempts: OnceLock<Box<dyn Fn() + Send + Sync>>,
    /// Seconds since the Unix epoch: the clock of the count of wrong
    /// master passwords, which has to go on over a restart.
    wall: Box<dyn Fn() -> u64 + Send + Sync>,
    /// The last wrong master password of this run and how many there were
    /// by then, by the clock that cannot be set: beside the count on disk,
    /// so that a system clock set ahead does not end the wait for what this
    /// run saw (finding R5 of the audit of robustness). Over a restart only
    /// the clock of the day can count.
    last_wrong: Mutex<Option<(Instant, u32)>>,
    /// Whether [`Vault::last_wrong`] counts: not where the caller brought
    /// the only clock ([`Vault::open_with_clock`]).
    steady_counts: bool,
    /// Tests only: the step of [`Vault::rewrite`] at which the run stops
    /// as if the machine had gone off, without cleaning anything up.
    #[cfg(test)]
    fault: faults::Fault,
}

impl Vault {
    /// The vault in this directory. Nothing is read or made yet: a vault
    /// that nobody sets up leaves no trace.
    pub fn open(directory: &Path) -> Self {
        Self::open_as(directory, Box::new(system_seconds), true)
    }

    /// The same with a clock of the caller's for the count of wrong master
    /// passwords, for tests: seconds since the Unix epoch.
    ///
    /// That clock is then the only one: the wait is not held beside it by
    /// the clock that cannot be set.
    pub fn open_with_clock(
        directory: &Path,
        clock: impl Fn() -> u64 + Send + Sync + 'static,
    ) -> Self {
        Self::open_as(directory, Box::new(clock), false)
    }

    /// For a test of the wait: the caller's clock of the day, and the clock
    /// that cannot be set beside it as in the program.
    #[cfg(test)]
    pub(crate) fn open_with_clock_beside_the_steady_one(
        directory: &Path,
        clock: impl Fn() -> u64 + Send + Sync + 'static,
    ) -> Self {
        Self::open_as(directory, Box::new(clock), true)
    }

    fn open_as(
        directory: &Path,
        clock: Box<dyn Fn() -> u64 + Send + Sync>,
        steady_counts: bool,
    ) -> Self {
        Self {
            directory: directory.to_owned(),
            key: Mutex::new(None),
            openings: std::sync::atomic::AtomicU64::new(0),
            turn: Mutex::new(()),
            answers: Mutex::new(Vec::new()),
            new_key_notes: Mutex::default(),
            used: Mutex::new(None),
            closed_for_good: std::sync::atomic::AtomicBool::new(false),
            copies: Mutex::new(Vec::new()),
            listeners: Mutex::new(Vec::new()),
            attempts: Mutex::new(Attempts::default()),
            on_wrong_master: OnceLock::new(),
            on_taken_in: OnceLock::new(),
            on_damaged_attempts: OnceLock::new(),
            wall: clock,
            last_wrong: Mutex::new(None),
            steady_counts,
            #[cfg(test)]
            fault: faults::Fault::default(),
        }
    }

    /// Puts the key into memory: the one place an opening ends at. Refused
    /// once the vault is locked for good ([`Vault::lock_for_good`]). That is
    /// asked with the lock of the key in hand: a lock for good says so before
    /// it takes the key away, so an opening under way is either wiped by it
    /// or sees it here.
    ///
    /// `from` is the head the key opened, as it stands on disk now (read or
    /// written under the lock that is still held): what every later access
    /// measures the head against ([`Vault::key_and_head`]).
    fn keep_key(&self, key: VaultKey, from: OpenedFrom) -> Result<(), SecretError> {
        let mut open = self.key();
        if self
            .closed_for_good
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            return Err(SecretError::Locked);
        }
        if open.is_none() {
            self.openings
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        *open = Some(OpenKey { key, from });
        drop(open);
        self.touch();
        Ok(())
    }

    fn answers(&self) -> MutexGuard<'_, Vec<KeyAnswer>> {
        self.answers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn new_key_notes(&self) -> MutexGuard<'_, std::collections::VecDeque<NewKeyNote>> {
        self.new_key_notes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// What a new key of the vault gave up, and how its ways stood: said
    /// once, by the new key itself, also where the vault was locked and
    /// nobody could look before. The oldest that was not taken yet; `None`
    /// if none was made since.
    pub(crate) fn take_new_key_note(&self) -> Option<NewKeyNote> {
        self.new_key_notes().pop_front()
    }

    fn used(&self) -> MutexGuard<'_, Option<Instant>> {
        self.used.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn copies(&self) -> MutexGuard<'_, Vec<Weak<dyn HeldCopy>>> {
        self.copies.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn listeners(&self) -> MutexGuard<'_, Vec<Weak<dyn HeldCopy>>> {
        self.listeners
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Keeps what a hardware key answered to a question of
    /// [`Vault::questions_for_new_key`], until the new key it is for is
    /// made or the vault is locked. One answer for each way: a later one
    /// takes the place of an earlier one. (A locked vault keeps them too:
    /// the master password can be changed while it is locked. The next
    /// lock wipes them.) Keeping one is a use of an open vault.
    pub fn keep_answer(&self, answer: KeyAnswer) {
        self.touch();
        let mut kept = self.answers();
        kept.retain(|known| known.way != answer.way);
        kept.push(answer);
    }

    // Use, and the lock.

    /// The open vault was used now: the time until it locks itself starts
    /// anew. A locked vault is not touched.
    pub fn touch(&self) {
        if self.key().is_some() {
            *self.used() = Some(Instant::now());
        }
    }

    /// How long the open vault has, at `now`, until it has gone `after`
    /// without use; zero once that is over. `None` while it is locked.
    pub fn locks_in(&self, now: Instant, after: Duration) -> Option<Duration> {
        if self.key().is_none() {
            return None;
        }
        // An open vault without a time of use is one that nothing has
        // touched since it was opened in a way that forgot to: it counts
        // from now, never as used for good.
        let used = *self.used().get_or_insert(now);
        match used.checked_add(after) {
            Some(until) => Some(until.saturating_duration_since(now)),
            None => Some(Duration::MAX),
        }
    }

    /// Whether the key is in memory. Unlike [`Vault::state`] this reads no
    /// disk.
    pub fn is_open(&self) -> bool {
        self.key().is_some()
    }

    /// Which opening of this run the vault is open by; `None` while it is
    /// locked. The same number twice: it was not locked in between, so a proof
    /// made meanwhile was held against the head its key proves
    /// ([`Vault::head_to_prove`]). A new key of the open vault is no opening.
    pub(crate) fn opening(&self) -> Option<u64> {
        // The number first: an opening in between gives a number that is
        // over, never one that is to come.
        let number = self.openings.load(std::sync::atomic::Ordering::SeqCst);
        self.is_open().then_some(number)
    }

    /// Whether the open vault has gone `after` without use at `now`.
    pub fn idle_for(&self, now: Instant, after: Duration) -> bool {
        self.locks_in(now, after) == Some(Duration::ZERO)
    }

    /// Ends `copy` at the next lock: a copy of a secret of this vault that
    /// a login holds outside it. Is the vault locked already, the copy is
    /// ended at once.
    pub fn hold(&self, copy: Weak<dyn HeldCopy>) {
        let mut copies = self.copies();
        copies.retain(|known| known.strong_count() > 0);
        // Asked with the list in hand: a lock sets the key aside before it
        // takes the list, so a copy is either in the list it ends or sees
        // the vault locked here.
        if self.key().is_some() {
            copies.push(copy);
            return;
        }
        drop(copies);
        if let Some(copy) = copy.upgrade() {
            copy.end();
        }
    }

    /// Tells `listener` of every lock from now on, for as long as it is
    /// there.
    pub fn tell_on_lock(&self, listener: Weak<dyn HeldCopy>) {
        let mut listeners = self.listeners();
        listeners.retain(|known| known.strong_count() > 0);
        listeners.push(listener);
    }

    /// Has `told` called after every wrong master password, once it is
    /// counted. Only the first call counts.
    pub fn when_master_is_wrong(&self, told: Box<dyn Fn() + Send + Sync>) {
        let _ = self.on_wrong_master.set(told);
    }

    /// Has `told` called whenever the file of the count of wrong master
    /// passwords is found to be no count, which closes the way of the
    /// master password for a while. Only the first call counts.
    pub fn when_attempts_are_damaged(&self, told: Box<dyn Fn() + Send + Sync>) {
        let _ = self.on_damaged_attempts.set(told);
    }

    /// Has `told` called whenever the open vault takes in deletions of
    /// secrets of the user's that were made while it was locked (notes
    /// beside the entries): their files are removed then, and the index
    /// forgets them. Called after the index without them is written, with
    /// no name: the log says that it happened, the page of the vault named
    /// which ones until then. Only the first call counts.
    pub fn when_deletions_are_taken_in(&self, told: Box<dyn Fn() + Send + Sync>) {
        let _ = self.on_taken_in.set(told);
    }

    /// The ways whose keys have answered for a new key.
    pub fn answered(&self) -> Vec<String> {
        self.answers()
            .iter()
            .map(|answer| answer.way.clone())
            .collect()
    }

    /// Takes the answers that are kept, for the new key they are for.
    /// Whoever takes them and does not make the new key gives them back
    /// ([`Vault::give_back_answers`]).
    pub fn take_answers(&self) -> Vec<KeyAnswer> {
        std::mem::take(&mut *self.answers())
    }

    /// Gives answers back that were taken and not used, unless the vault
    /// was locked in the meantime or another answer of the same way came.
    pub fn give_back_answers(&self, answers: Vec<KeyAnswer>) {
        if self.key().is_none() {
            return;
        }
        let mut kept = self.answers();
        for answer in answers {
            if !kept.iter().any(|known| known.way == answer.way) {
                kept.push(answer);
            }
        }
    }

    /// One step of a write that has to survive a crash at any point. In a
    /// test the run may stop here as if the machine had gone off.
    fn step(&self) -> Result<(), SecretError> {
        #[cfg(test)]
        if self.fault.stops_here() {
            return Err(SecretError::Io("Interrupted".to_owned()));
        }
        Ok(())
    }

    /// Whether the run "went off" at a step: then nothing is cleaned up,
    /// as nothing would be after a real crash.
    fn crashed(&self) -> bool {
        #[cfg(test)]
        {
            self.fault.crashed()
        }
        #[cfg(not(test))]
        {
            false
        }
    }

    /// Tests only: the proof of a new key from the disk ([`Vault::verify`])
    /// fails as if it had not read back.
    fn proof_fails(&self) -> bool {
        #[cfg(test)]
        {
            self.fault.proof_fails()
        }
        #[cfg(not(test))]
        {
            false
        }
    }

    /// Tests only: the backup of the old head cannot be put back
    /// ([`Vault::undo`]).
    fn restore_fails(&self) -> bool {
        #[cfg(test)]
        {
            self.fault.restore_fails()
        }
        #[cfg(not(test))]
        {
            false
        }
    }

    /// Tests only: the last step of a write of a secret fails
    /// ([`Vault::put_listed`]).
    fn last_step_fails(&self) -> bool {
        #[cfg(test)]
        {
            self.fault.last_step_fails()
        }
        #[cfg(not(test))]
        {
            false
        }
    }

    /// The directory of the vault, checked: it belongs to the user who
    /// runs Mimir, is no link, and is for its owner alone (a mode that
    /// lets others in is closed; one others could write in is refused if
    /// something is in it). The same check as the store's
    /// ([`crate::ssh_keys::own_directory`]). A directory that is not there is
    /// made only if `make`; otherwise there is nothing to check.
    fn check_directory(&self, make: bool) -> Result<(), SecretError> {
        if !make && fs::symlink_metadata(&self.directory).is_err() {
            return Ok(());
        }
        check_vault_directory(&self.directory)
    }

    /// Which format the vault on disk has.
    pub fn layout(&self) -> Result<Layout, SecretError> {
        Ok(match self.head()? {
            None => Layout::NotSetUp,
            Some(HeadOnDisk::Now(head)) if head.has_index() => Layout::Current,
            Some(HeadOnDisk::Now(_) | HeadOnDisk::First(_)) => Layout::Old,
        })
    }

    /// A key for one purpose, made from the key of the open vault with
    /// HMAC-SHA-256 (as the expansion of HKDF does, with the key of the
    /// vault as its pseudo-random key) and bound to `purpose`. Two
    /// purposes get keys that tell nothing of each other or of the key of
    /// the vault.
    ///
    /// It is a new key whenever the vault gets one (another master
    /// password, a way less, the takeover): whoever keeps something sealed
    /// or signed with it makes it anew then.
    ///
    /// Asking for it is no use of the vault: Mimir checks with it what it
    /// keeps, and that must not keep the vault open.
    pub fn purpose_key(&self, purpose: &str) -> Result<VaultKey, SecretError> {
        let turn = self.turn()?;
        let (key, _head) = self.key_and_head(&turn, Use::Quiet)?;
        let info = format!("{SUB_KEY_BOUND_TO}\0{purpose}\u{1}");
        VaultKey::filled(|made| {
            hmac_sha256_into(key.as_slice(), info.as_bytes(), made);
            Ok(())
        })
    }

    fn key(&self) -> MutexGuard<'_, Option<OpenKey>> {
        self.key.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Tests only: the key in memory, without a look at the head.
    #[cfg(test)]
    fn key_in_memory(&self) -> Option<VaultKey> {
        self.key().as_ref().map(|open| open.key.share())
    }

    /// Waits for the one before: in this run, and, while the directory of
    /// the vault is there, in every other run that has the same vault
    /// ([`VaultLock`]). Somebody who failed while it was their turn left
    /// nothing half done that the next one would build on: the head is
    /// written whole or not at all.
    ///
    /// An error if the directory is no place for a vault (a link, another
    /// user's), or if another run holds it for longer than [`LOCK_WAIT`].
    fn turn(&self) -> Result<Turn<'_>, SecretError> {
        crate::turns::taking("the turn of the vault");
        let this_run = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        let held = VaultLock::take(&self.directory)?;
        Ok(Turn {
            held,
            _this_run: this_run,
        })
    }

    /// Keys from a master password, to be made now ([`Derivations`]).
    fn derivations(&self) -> Derivations<'_> {
        Derivations {
            looking_up: false,
            made: Vec::new(),
            missed: false,
            failed: None,
            #[cfg(test)]
            fault: Some(&self.fault),
        }
    }

    /// A turn at the vault that needs keys from a master password, with
    /// the slow work of Argon2id done before the lock on the directory is
    /// taken (second version of the lock, 23 December 2026): no other
    /// window waits for it.
    ///
    /// In each round, with this run's turn held throughout:
    ///
    /// 1. the head is read without the lock, and `prepare` asks for every
    ///    key from a master password that the turn will need for it
    ///    ([`Derivations`], making);
    /// 2. the lock is taken, the head is read again, and `locked` does the
    ///    turn over that head, taking each key from what was made
    ///    (looking up);
    /// 3. if `locked` asked for a key that was not made (the ways of the
    ///    head changed between 1 and 2), the lock is let go and the round
    ///    begins anew. `locked` meets such a miss before it writes
    ///    anything: every key it needs comes before its first write.
    ///
    /// After [`DERIVE_ROUNDS`] rounds without success,
    /// [`SecretError::Busy`]. A vault that is not set up goes to `locked`
    /// as `None`; without a directory there is no lock either.
    fn after_deriving<'a, T>(
        &'a self,
        prepare: impl Fn(&HeadOnDisk, &mut Derivations<'a>),
        mut locked: impl FnMut(
            &Turn<'_>,
            Option<HeadOnDisk>,
            &mut Derivations<'a>,
        ) -> Result<T, SecretError>,
    ) -> Result<T, SecretError> {
        let mut this_run = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        for _ in 0..DERIVE_ROUNDS {
            let mut made = self.derivations();
            if let Some(found) = self.head()? {
                prepare(&found, &mut made);
            }
            if let Some(failed) = made.failed.take() {
                return Err(failed);
            }
            made.only_look_up();
            #[cfg(test)]
            self.fault.before_lock();
            let held = VaultLock::take(&self.directory)?;
            let turn = Turn {
                held,
                _this_run: this_run,
            };
            let found = self.head();
            let done = match found {
                Ok(found) => locked(&turn, found, &mut made),
                Err(error) => Err(error),
            };
            if !made.missed {
                return done;
            }
            // The lock goes before the next round makes its keys; this
            // run's turn stays.
            let Turn {
                held,
                _this_run: kept,
            } = turn;
            drop(held);
            this_run = kept;
        }
        Err(SecretError::Busy)
    }

    /// Whether a master password may be tried now: not while the wait of
    /// the wrong ones before is running ([`Vault::master_attempt`]). Asked
    /// before any key is made for it, so that a wait costs no Argon2id;
    /// under the lock [`Vault::master_attempt`] asks again, with the count
    /// as it is then.
    fn may_try_master(&self, counts: bool) -> bool {
        !counts || self.master_wait().seconds == 0
    }

    /// Writes the head, whole. Only with the lock on the directory in hand:
    /// every change of the head goes through here, through
    /// [`Vault::write_new_head`] or through the one rename of
    /// [`Vault::rewrite`], which has the lock as well.
    fn write_head(&self, held: &VaultLock, head: &Head) -> Result<(), SecretError> {
        debug_assert!(held.is_for(&self.directory));
        write_whole(&self.head_file(), &as_text(head)?)
    }

    /// Writes the first head of a vault, never over one that is there.
    ///
    /// Whole or not at all (finding V-L3 of the audit of 25 December 2026):
    /// a head that was begun and not finished would be a damaged vault
    /// that can neither be opened nor set up again.
    fn write_new_head(&self, held: &VaultLock, head: &Head) -> Result<(), SecretError> {
        debug_assert!(held.is_for(&self.directory));
        write_new_whole(&self.head_file(), &as_text(head)?)
    }

    /// The key of the open vault, together with the head that is on disk
    /// now and that the key was proved against: the one way the key leaves
    /// the memory of the vault. Whatever reads, writes, deletes, looks at
    /// the index or changes the ways gets both from here, so nobody holds
    /// the key beside a head it was not proved with (finding V-H1 of the
    /// audit of 25 December 2026; the rule is `open_key::proved_by`).
    ///
    /// The vault locks itself, as by any lock, unless the head proves the
    /// key and is of the format it was opened in or a newer one. Otherwise
    /// another Mimir gave the vault a new key (another master password, a
    /// way less, the takeover), or somebody put another file in the place
    /// of the head, or took the head away. Nothing is called damaged for
    /// that; the vault opens again with the ways of the head that is there
    /// then.
    ///
    /// Only with this run's turn in hand (`_turn`): a new key that this run
    /// is writing has its head on disk a moment before its key is in
    /// memory, and nobody may look in between.
    ///
    /// `counted` says whether this is a use of the vault ([`Vault::touch`]).
    fn key_and_head(
        &self,
        _turn: &Turn<'_>,
        counted: Use,
    ) -> Result<(VaultKey, HeadOnDisk), SecretError> {
        // Said first, as it always was: a vault that is not open is locked
        // or not set up, whatever its head is like.
        if self.key().is_none() {
            return Err(match self.state() {
                VaultState::NotSetUp => SecretError::NotSetUp,
                VaultState::Locked | VaultState::Unlocked => SecretError::Locked,
            });
        }
        let head = match self.head() {
            Ok(head) => head,
            // Mimir writes a head whole or not at all: one that does not
            // read under an open vault was put there by somebody else. As
            // every head the key cannot be proved against, it locks the
            // vault (review of 25 December 2026, VH-L2); the answer still
            // says what was found.
            Err(SecretError::Damaged) => {
                self.lock_as(Some(OwnLock::KeyReplaced));
                return Err(SecretError::Damaged);
            }
            Err(failure) => return Err(failure),
        };
        let mut open = self.key();
        let Some(held) = open.as_mut() else {
            return Err(SecretError::Locked);
        };
        let stands = head
            .as_ref()
            .and_then(|head| proved_by(&held.key, &held.from, head));
        match (head, stands) {
            (Some(head), Some(now)) => {
                held.from = now;
                let key = held.key.share();
                drop(open);
                if counted == Use::Counted {
                    self.touch();
                }
                Ok((key, head))
            }
            (head, _) => {
                drop(open);
                self.lock_as(Some(OwnLock::KeyReplaced));
                Err(match head {
                    None => SecretError::NotSetUp,
                    Some(HeadOnDisk::First(_) | HeadOnDisk::Now(_)) => SecretError::Locked,
                })
            }
        }
    }

    /// Whether the vault is open, as a use of it. No key is handed out:
    /// for what only has to know before it asks for a secret.
    fn used_open(&self) -> Result<(), SecretError> {
        match (self.state(), self.is_open()) {
            (VaultState::NotSetUp, _) => Err(SecretError::NotSetUp),
            (VaultState::Locked | VaultState::Unlocked, true) => {
                self.touch();
                Ok(())
            }
            (VaultState::Locked | VaultState::Unlocked, false) => Err(SecretError::Locked),
        }
    }

    /// The name of the vault: that of its directory. It is what the user
    /// types out to say that they mean this vault, and no secret. (Not the
    /// name of the source, which [`SecretSource::name`] gives.)
    pub fn name(&self) -> String {
        self.directory
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    fn head_file(&self) -> PathBuf {
        self.directory.join(HEAD)
    }

    /// The directory of the entries of a vault of format 1 or 2, and of a
    /// new one.
    #[cfg(test)]
    fn entries(&self) -> PathBuf {
        self.directory.join(ENTRIES)
    }

    /// The directory of the entries under this name, if it is no link. A
    /// directory that is not there yet is no fault.
    fn entries_named(&self, name: &str) -> Result<PathBuf, SecretError> {
        let entries = self.directory.join(name);
        match fs::symlink_metadata(&entries) {
            Ok(found) if !found.is_dir() => Err(SecretError::Io("PermissionDenied".to_owned())),
            Ok(_) => Ok(entries),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(entries),
            Err(error) => Err(error.into()),
        }
    }

    /// Something that changes when any window writes this secret or takes it
    /// away: which file it is, how long, and when it was written. Told without
    /// the turn of the vault and without its key. `None` if there is no such
    /// file.
    pub(crate) fn stamp(&self, id: &SecretId) -> Option<String> {
        use std::os::unix::fs::MetadataExt;

        let entries = self.entries_of(self.head().ok()?.as_ref()).ok()?;
        let seen = std::fs::symlink_metadata(entries.join(id.file_name())).ok()?;
        Some(format!(
            "{} {} {} {} {} {}",
            seen.ino(),
            seen.len(),
            seen.mtime(),
            seen.mtime_nsec(),
            seen.ctime(),
            seen.ctime_nsec()
        ))
    }

    /// The directory of the entries of the vault as its head names it.
    fn entries_of(&self, head: Option<&HeadOnDisk>) -> Result<PathBuf, SecretError> {
        match head {
            Some(HeadOnDisk::Now(head)) => self.entries_named(head.entries_name()),
            Some(HeadOnDisk::First(_)) | None => self.entries_named(ENTRIES),
        }
    }

    pub fn state(&self) -> VaultState {
        if !self.head_file().is_file() {
            VaultState::NotSetUp
        } else if self.key().is_some() {
            VaultState::Unlocked
        } else {
            VaultState::Locked
        }
    }

    /// The head as it is on disk; `None` if there is no vault.
    fn head(&self) -> Result<Option<HeadOnDisk>, SecretError> {
        self.check_directory(false)?;
        let Some(text) = read_small(&self.head_file(), MAX_HEAD)? else {
            return Ok(None);
        };
        #[derive(Deserialize)]
        struct Format {
            format: u32,
        }
        let format: Format = serde_json::from_str(&text).map_err(|_| SecretError::Damaged)?;
        let head = match format.format {
            FIRST_FORMAT => {
                HeadOnDisk::First(serde_json::from_str(&text).map_err(|_| SecretError::Damaged)?)
            }
            SECOND_FORMAT | FORMAT | FOURTH_FORMAT => {
                let head: Head = serde_json::from_str(&text).map_err(|_| SecretError::Damaged)?;
                if head.format != format.format || !head.is_whole() {
                    return Err(SecretError::Damaged);
                }
                HeadOnDisk::Now(head)
            }
            _ => return Err(SecretError::Damaged),
        };
        Ok(Some(head))
    }

    /// Tests only: the head of format 3, or `None` for a vault of an older
    /// format.
    #[cfg(test)]
    fn current_head(&self) -> Result<Option<Head>, SecretError> {
        match self.head()?.ok_or(SecretError::NotSetUp)? {
            HeadOnDisk::Now(head) if head.has_index() => Ok(Some(head)),
            HeadOnDisk::Now(_) | HeadOnDisk::First(_) => Ok(None),
        }
    }

    /// The head in the form that has ways (format 2 or 3), as it is on
    /// disk; `None` for a vault of the first format and where there is no
    /// vault. For what needs no key of the vault to know.
    fn head_with_ways(&self) -> Result<Option<Head>, SecretError> {
        Ok(match self.head()? {
            Some(HeadOnDisk::Now(head)) => Some(head),
            Some(HeadOnDisk::First(_)) | None => None,
        })
    }

    /// The key and the head of an open vault in the form that has ways.
    fn ways_to_change(&self, turn: &Turn<'_>) -> Result<(VaultKey, Head), SecretError> {
        match self.key_and_head(turn, Use::Counted)? {
            (key, HeadOnDisk::Now(head)) => Ok((key, head)),
            // An open vault was moved over when it was opened; if that
            // could not be written, nothing can be added to it either.
            (_, HeadOnDisk::First(_)) => Err(SecretError::Io("ReadOnlyFilesystem".to_owned())),
        }
    }

    /// The ways into the vault. No key is needed to know them.
    pub fn ways(&self) -> Result<Vec<Way>, SecretError> {
        match self.head()? {
            None => Err(SecretError::NotSetUp),
            Some(HeadOnDisk::First(_)) => Ok(vec![Way {
                id: FIRST_WAY.to_owned(),
                kind: WayKind::MasterPassword,
                name: String::new(),
                pin: None,
            }]),
            Some(HeadOnDisk::Now(head)) => Ok(head.ways.iter().map(WayOnDisk::told).collect()),
        }
    }

    /// Makes the vault with this master password and leaves it open. A
    /// vault that is there is never made again: its secrets would be
    /// locked out for good.
    pub fn set_up(&self, master: &Secret) -> Result<(), SecretError> {
        // A place that is refused is said before any work is done.
        self.check_directory(false)?;
        if self.head_file().exists() {
            return Err(SecretError::AlreadySetUp);
        }
        // The key from the master password is made before the lock is
        // taken: nothing of it depends on what is on disk.
        let key = VaultKey::random()?;
        let (way, _) = password_way(master, &key, FORMAT, &mut self.derivations())?;
        let head = new_head(&key, FORMAT, ENTRIES, vec![way], &Index::default())?;
        let mut turn = self.turn()?;
        if self.head_file().exists() {
            return Err(SecretError::AlreadySetUp);
        }
        self.check_directory(true)?;
        // The directory may have been made just now: its lock is taken
        // before anything is written into it.
        let held = turn.hold(&self.directory)?;
        private_directory(&self.entries_named(ENTRIES)?)?;
        // Made anew and never over a head that appeared in the meantime,
        // by another run that set one up before this one had the lock.
        self.write_new_head(held, &head)?;
        let _ = sync_directory(&self.directory);
        self.keep_key(key, OpenedFrom::of(&head))
    }

    /// Tests only: a vault as this program set one up before format 3,
    /// with today's code of format 2 for everything after.
    #[cfg(test)]
    pub(crate) fn set_up_second_format(&self, master: &Secret) -> Result<(), SecretError> {
        let key = VaultKey::random()?;
        let (way, _) = password_way(master, &key, SECOND_FORMAT, &mut self.derivations())?;
        let mut turn = self.turn()?;
        let head = Head {
            format: SECOND_FORMAT,
            entries: None,
            check: seal(&key, CHECK, CHECK_BOUND_TO)?,
            ways: vec![way],
            index: None,
        };
        private_directory(&self.directory)?;
        let held = turn.hold(&self.directory)?;
        private_directory(&self.entries())?;
        self.write_new_head(held, &head)?;
        self.keep_key(key, OpenedFrom::of(&head))
    }

    /// Opens the vault with its master password. A vault in the first
    /// format is moved over to the one with ways as it is opened; its
    /// secrets stay as they are.
    ///
    /// Too many wrong master passwords before make this wait
    /// ([`SecretError::TryLater`]); a wrong one is counted.
    pub fn unlock(&self, master: &Secret) -> Result<(), SecretError> {
        self.after_deriving(
            |found, made| match found {
                HeadOnDisk::First(first) => {
                    if self.may_try_master(true) {
                        let _ = first_key(first, master, made);
                        let _ = made.fresh(master);
                    }
                }
                HeadOnDisk::Now(head) => {
                    if self.may_try_master(has_master_way(head)) {
                        let _ = key_by_master(head, master, made);
                    }
                }
            },
            |turn, found, made| {
                let found = found.ok_or(SecretError::NotSetUp)?;
                let held = turn.held()?;
                match found {
                    HeadOnDisk::First(first) => {
                        let key =
                            self.master_attempt(held, true, || first_key(&first, master, made))?;
                        // The key the secrets are sealed under stays the
                        // key of the vault; the master password becomes
                        // one way to it. That is format 2: format 3 is the
                        // owner's choice ([`Vault::take_over`]).
                        let head = second_head(&key, master, made)?;
                        // A vault that cannot be written is opened all the
                        // same, as it is: it is moved over the next time.
                        // What the key opened is the head that stands now.
                        let from = match self.write_head(held, &head) {
                            Ok(()) => OpenedFrom::of(&head),
                            Err(_) => OpenedFrom::of_first(&first),
                        };
                        self.keep_key(key, from)
                    }
                    HeadOnDisk::Now(head) => {
                        let (key, _) = self.master_attempt(held, has_master_way(&head), || {
                            key_by_master(&head, master, made)
                        })?;
                        self.tidy_after_opening(held, &key, &head);
                        self.keep_key(key, OpenedFrom::of(&head))
                    }
                }
            },
        )
    }

    /// Whether this is the master password of the vault, found out by
    /// doing what opening does: the key of the vault is unwrapped with it
    /// and thrown away. Nothing is compared but how that comes out.
    ///
    /// Changes nothing but the count of wrong master passwords, which this
    /// is a try of like any other ([`Vault::master_wait`]): a locked vault
    /// stays locked, an open one open, and a vault in the first format is
    /// not moved over. A wrong master password costs the work of a right
    /// one: the key is made from it either way, even for a vault that has
    /// no master password at all.
    ///
    /// Under an open vault only the head its key proves counts
    /// ([`Vault::head_to_prove`]).
    pub fn proves_master(&self, master: &Secret) -> Result<(), SecretError> {
        self.after_deriving(
            |found, made| match found {
                HeadOnDisk::First(first) => {
                    if self.may_try_master(true) {
                        let _ = first_key(first, master, made);
                    }
                }
                HeadOnDisk::Now(head) => {
                    if self.may_try_master(has_master_way(head)) {
                        let _ = key_by_master(head, master, made);
                    }
                }
            },
            // Under the lock for the head it is proved against, and for the
            // count of wrong master passwords, which another window may be
            // counting as well.
            |turn, found, made| {
                let found = self.head_to_prove(turn, found)?;
                let held = turn.held()?;
                match found {
                    HeadOnDisk::First(first) => self
                        .master_attempt(held, true, || first_key(&first, master, made))
                        .map(|_| ()),
                    HeadOnDisk::Now(head) => self
                        .master_attempt(held, has_master_way(&head), || {
                            key_by_master(&head, master, made)
                        })
                        .map(|_| ()),
                }
            },
        )
    }

    /// The head a proof counts against, in this turn. Of an open vault that
    /// is the one its key proves ([`Vault::key_and_head`]), never one that is
    /// only sound in itself: whoever can write the files puts a head of their
    /// own there, proves with their own password, and puts the real one back
    /// (finding H2 of the review of `ea61f7d0`). It may also be an older
    /// state of this vault (review of the branch, L2). The vault locks then,
    /// as for any other access, which is what the log hears.
    ///
    /// `found`: the head as it was read in this turn. For a locked vault that
    /// is all there is, so whatever needs the vault open must not go by a
    /// proof that was made while it was locked.
    fn head_to_prove(
        &self,
        turn: &Turn<'_>,
        found: Option<HeadOnDisk>,
    ) -> Result<HeadOnDisk, SecretError> {
        if self.is_open() {
            Ok(self.key_and_head(turn, Use::Quiet)?.1)
        } else {
            found.ok_or(SecretError::NotSetUp)
        }
    }

    /// Gives the vault another master password. The old one is checked by
    /// doing what opening does, and before the new one is looked at.
    ///
    /// In format 3 the vault gets a new key: every secret is sealed again
    /// under it, the new master password wraps it under a new salt, and
    /// every hardware key that stays wraps it under its answer to a new
    /// salt (`keys`, one for each, asked with
    /// [`Vault::questions_for_new_key`]; [`SecretError::KeysNeeded`] if one
    /// is missing). The old head with the old master password opens
    /// nothing of the new vault. Every way keeps its id. The vault is left
    /// as it was, open (with the new key) or locked.
    ///
    /// In format 2 (and 1) it is as it was before format 3: the key of
    /// the vault and everything sealed under it stay, and only the way of
    /// the master password is wrapped anew; `keys` is not looked at. The
    /// page says that the takeover is what makes this a new key.
    ///
    /// A new master password that would not be taken at set-up is not
    /// taken here ([`SecretError::WeakMasterPassword`]). A vault that has
    /// no master password gets none this way ([`SecretError::NoSuchWay`]):
    /// that it has none can be seen without its key, so saying so tells
    /// nobody anything.
    ///
    /// A vault in the first format is moved over to format 2 by this: its
    /// key stays, and the new master password is the one way to it.
    pub fn change_master_password(
        &self,
        old: &Secret,
        new: &Secret,
        keys: &[KeyAnswer],
    ) -> Result<(), SecretError> {
        self.after_deriving(
            |found, made| {
                // The old master password, as opening makes its key; then
                // the new one under a new salt, unless it would be refused.
                let tried = match found {
                    HeadOnDisk::First(first) => {
                        self.may_try_master(true) && first_key(first, old, made).is_ok()
                    }
                    HeadOnDisk::Now(head) => {
                        has_master_way(head)
                            && self.may_try_master(true)
                            && key_by_master(head, old, made).is_ok()
                    }
                };
                if tried && characters(new) >= MIN_MASTER {
                    let _ = made.fresh(new);
                }
            },
            |turn, found, made| self.change_master_locked(turn, found, old, new, keys, made),
        )
    }

    /// [`Vault::change_master_password`] under the lock, over the head as
    /// it is read under it; every key from a master password comes from
    /// `made`, and before anything is written.
    fn change_master_locked<'a>(
        &self,
        turn: &Turn<'_>,
        found: Option<HeadOnDisk>,
        old: &'a Secret,
        new: &'a Secret,
        keys: &'a [KeyAnswer],
        made: &mut Derivations<'a>,
    ) -> Result<(), SecretError> {
        // An open vault is changed under the head its key proves, never under
        // one that only opens with the same master password.
        let found = self.head_to_prove(turn, found)?;
        let held = turn.held()?;
        let head = match found {
            HeadOnDisk::First(first) => {
                let key = self.master_attempt(held, true, || first_key(&first, old, made))?;
                second_head(&key, new, made)?
            }
            HeadOnDisk::Now(head) if head.has_index() => {
                let has_one = head
                    .ways
                    .iter()
                    .any(|way| way.kind() == WayKind::MasterPassword);
                if !has_one {
                    return Err(SecretError::NoSuchWay);
                }
                let (key, _) = self.master_attempt(held, has_master_way(&head), || {
                    key_by_master(&head, old, made)
                })?;
                if characters(new) < MIN_MASTER {
                    return Err(SecretError::WeakMasterPassword);
                }
                let proofs = Proofs {
                    master: Some(new),
                    keys,
                };
                let renewed = self.rekey(held, &key, &head, None, &proofs, NewMaster::Yes, made)?;
                self.open_again_unless_locked(renewed);
                return Ok(());
            }
            HeadOnDisk::Now(mut head) => {
                let has_one = head
                    .ways
                    .iter()
                    .any(|way| way.kind() == WayKind::MasterPassword);
                if !has_one {
                    return Err(SecretError::NoSuchWay);
                }
                let (key, at) = self.master_attempt(held, has_master_way(&head), || {
                    key_by_master(&head, old, made)
                })?;
                let id = head.ways[at].id().to_owned();
                head.ways[at] = password_way_as(id, new, &key, head.format, made)?.0;
                self.write_head(held, &head)?;
                return Ok(());
            }
        };
        // Whole or not at all: until the new head stands in the place of
        // the old one, the old master password is the one that opens.
        self.write_head(held, &head)
    }

    /// What the hardware key of this way has to be asked. No key of the
    /// vault is needed to know.
    pub fn key_question(&self, way: &str) -> Result<KeyQuestion, SecretError> {
        let Some(head) = self.head_with_ways()? else {
            return Err(SecretError::NoSuchWay);
        };
        for known in &head.ways {
            if let WayOnDisk::HardwareKey {
                id,
                relying_party,
                credential,
                salt,
                ..
            } = known
            {
                if id == way {
                    return apart::question(relying_party, credential, salt);
                }
            }
        }
        Err(SecretError::NoSuchWay)
    }

    /// Opens the vault with what the hardware key of this way answered.
    pub fn unlock_with_key(&self, way: &str, answer: &Secret) -> Result<(), SecretError> {
        let turn = self.turn()?;
        let Some(head) = self.head_with_ways()? else {
            return Err(SecretError::NoSuchWay);
        };
        let held = turn.held()?;
        let key = key_by_answer(&head, way, answer)?;
        // What a new key left beside this head goes only now that a way of
        // it opened it: in a vault on hardware keys alone that is the old
        // vault, kept until then ([`Vault::rewrite`]).
        self.tidy_after_opening(held, &key, &head);
        self.keep_key(key, OpenedFrom::of(&head))?;
        // The owner is here, with a key that is a way in: what wrong
        // master passwords were typed before is over.
        if self.master_wait().failed > 0 {
            self.clear_attempts();
        }
        Ok(())
    }

    /// Whether this is what the hardware key of this way answers, found
    /// out by doing what opening does: the key of the vault is unwrapped
    /// with it and thrown away. Changes nothing and opens nothing. Under an
    /// open vault only the head its key proves counts
    /// ([`Vault::head_to_prove`]).
    pub fn proves_key(&self, way: &str, answer: &Secret) -> Result<(), SecretError> {
        let turn = self.turn()?;
        let found = self.head()?;
        match self.head_to_prove(&turn, found)? {
            // A vault in the first format has its master password and no
            // other way in.
            HeadOnDisk::First(_) => Err(SecretError::NoSuchWay),
            HeadOnDisk::Now(head) => key_by_answer(&head, way, answer).map(|_| ()),
        }
    }

    /// Whether the vault takes a further hardware key at all: not without a
    /// master password ([`SecretError::NoFurtherKey`]). No key of the vault
    /// is needed to know, so it is said before a proof is asked for. A head
    /// that does not read is for the proof to judge.
    pub fn takes_a_key(&self) -> Result<(), SecretError> {
        match self.head_with_ways() {
            Ok(Some(head)) if !has_master_way(&head) => Err(SecretError::NoFurtherKey),
            Ok(_) | Err(_) => Ok(()),
        }
    }

    /// Whether a hardware key could become a way in right now under this
    /// name: the vault is open, has a master password and room for one more
    /// way, and the name is one. Asked before the key is, so that nobody touches a key twice to
    /// hear that it was for nothing.
    pub fn room_for_key(&self, name: &str) -> Result<(), SecretError> {
        let turn = self.turn()?;
        let (_key, head) = self.ways_to_change(&turn)?;
        // Once more under the head the key proves.
        if !has_master_way(&head) {
            return Err(SecretError::NoFurtherKey);
        }
        if head.ways.len() >= MAX_WAYS {
            return Err(SecretError::TooManyWays);
        }
        if way_name(name).is_empty() {
            return Err(SecretError::NoName);
        }
        Ok(())
    }

    /// Adds a hardware key as a way into the open vault, without a word of
    /// the key on what binds its PIN ([`PinBound::Unknown`], which the page
    /// tells as "not bound"), and without asking whether it is one of the
    /// vault's already: it counts as never checked, and the master password
    /// does not go over it ([`SecretError::KeysNotApart`]). Mimir adds no
    /// key so; see [`Vault::add_protected_hardware_key`].
    pub fn add_hardware_key(
        &self,
        name: &str,
        credential: &[u8],
        salt: [u8; KEY_LENGTH],
        answer: &Secret,
    ) -> Result<Way, SecretError> {
        self.add_key(name, credential, salt, answer, PinBound::Unknown, None)
    }

    /// Adds a hardware key as a way into the open vault. `credential` is
    /// what the key made for the vault, `salt` what it was asked with,
    /// and `answer` what it answered: its key material, 32 bytes. `pin` is
    /// what the key said binds its PIN into the credential; it is kept with
    /// the way, and the page warns of a way whose PIN is not bound
    /// (finding V-M2 of the audit of 25 December 2026). `apart`: that the
    /// key denied every hardware key of the vault ([`Vault::tell_apart`]);
    /// if the vault has one by now that it was not asked for, nothing is
    /// written ([`SecretError::Busy`]).
    pub fn add_protected_hardware_key(
        &self,
        name: &str,
        credential: &[u8],
        salt: [u8; KEY_LENGTH],
        answer: &Secret,
        pin: PinBound,
        apart: &Apart,
    ) -> Result<Way, SecretError> {
        self.add_key(name, credential, salt, answer, pin, Some(apart))
    }

    fn add_key(
        &self,
        name: &str,
        credential: &[u8],
        salt: [u8; KEY_LENGTH],
        answer: &Secret,
        pin: PinBound,
        apart: Option<&Apart>,
    ) -> Result<Way, SecretError> {
        let turn = self.turn()?;
        let (key, head) = self.ways_to_change(&turn)?;
        if head.ways.len() >= MAX_WAYS {
            return Err(SecretError::TooManyWays);
        }
        let name = way_name(name);
        if name.is_empty() {
            return Err(SecretError::NoName);
        }
        let own = key_of_answer(answer).ok_or(SecretError::Damaged)?;
        if credential.is_empty() || credential.len() > 1024 {
            return Err(SecretError::Damaged);
        }
        let id = hex(&random::<8>()?);
        // A vault of format 2 has no index that could keep the record of the
        // ways, and older builds read it: it gets nothing they do not know,
        // and the key is told as "not bound or unknown".
        let pin = PinOnDisk::of(pin).filter(|_| head.has_index());
        let way = WayOnDisk::HardwareKey {
            wrapped: seal(
                &own,
                key.as_slice(),
                key_way_bound_to(&id, pin, head.format).as_bytes(),
            )?,
            id,
            name,
            relying_party: RELYING_PARTY.to_owned(),
            credential: hex(credential),
            salt: hex(&salt),
            pin,
        };
        let told = way.told();
        // Which ways there are from now on, and what this key granted, are
        // kept under the key of the vault first: the head is read without a
        // key and is only a hint (`way_pins`). If the way is not written
        // after this, the page says that the head and the vault disagree.
        if head.ways.len() >= MAX_WAYS {
            return Err(SecretError::TooManyWays);
        }
        let mut ways = head.ways.clone();
        ways.push(way.clone());
        let new = way_pins::NewKey {
            id: &told.id,
            pin,
            apart,
        };
        self.begin_ways(&turn, &key, HeadOnDisk::Now(head), &ways, Some(new))?;
        self.step()?;
        // The head as it stands now: keeping the record wrote its index.
        let (key, mut head) = self.ways_to_change(&turn)?;
        let held = turn.held()?;
        if head.ways.len() >= MAX_WAYS {
            return Err(SecretError::TooManyWays);
        }
        // The record of the ways has made it a head of format 4 already;
        // whatever holds this way is one in any case.
        if head.format == FORMAT {
            head = raised(&key, &head)?;
        }
        head.ways.push(way);
        self.write_head(held, &head)?;
        self.step()?;
        // The way is in. That the record says so as well is finished here;
        // if this does not get written, the note of before names exactly
        // these ways, and nothing reads as changed.
        if let Ok((key, head)) = self.ways_to_change(&turn) {
            let _ = self.finish_ways(&turn, &key, head);
        }
        Ok(told)
    }

    /// Removes a way into the open vault, unless the vault would hang on
    /// too little afterwards.
    ///
    /// In format 3 the vault gets a new key, so that the way that goes
    /// opens nothing any more even with a copy of the old head: every way
    /// that stays proves itself (`proofs`: the master password for its
    /// way, and each hardware key's answer to a new salt, asked with
    /// [`Vault::questions_for_new_key`]) and wraps the new key. Without
    /// one of them nothing is written ([`SecretError::MasterNeeded`],
    /// [`SecretError::KeysNeeded`]). Whether the vault would hang on too
    /// little is said first, and with it, for the last master password,
    /// whether the hardware keys that stay are known to be different devices
    /// ([`SecretError::KeysNotApart`]).
    ///
    /// In format 2 the way is struck from the head, as it was before
    /// format 3, and `proofs` is not looked at.
    pub fn remove_way(&self, way: &str, proofs: &Proofs) -> Result<(), SecretError> {
        self.after_deriving(
            |found, made| match found {
                HeadOnDisk::Now(head) => {
                    if head.has_index() {
                        self.prepare_rekey(head, Some(way), proofs, NewMaster::No, made);
                    }
                }
                HeadOnDisk::First(_) => {}
            },
            |turn, _found, made| {
                let (key, mut head) = self.ways_to_change(turn)?;
                let held = turn.held()?;
                let Some(at) = head.ways.iter().position(|known| known.id() == way) else {
                    return Err(SecretError::NoSuchWay);
                };
                let gone = head.ways.remove(at);
                if !enough(&head.ways) {
                    return Err(SecretError::TooFewWays);
                }
                // The step that gives up the way back: only over keys that
                // are known to be different devices (`apart`). A hardware
                // key that goes is not held by this: a lost one has to be
                // removable.
                if gone.kind() == WayKind::MasterPassword && !has_master_way(&head) {
                    self.keys_stand_alone(turn, &key, &head)?;
                }
                if head.has_index() {
                    head.ways.insert(at, gone);
                    let renewed =
                        self.rekey(held, &key, &head, Some(way), proofs, NewMaster::No, made)?;
                    self.open_again_unless_locked(renewed);
                    return Ok(());
                }
                // Format 2 keeps no record of the ways (`way_pins`).
                self.write_head(held, &head)?;
                let _ = sync_directory(&self.directory);
                Ok(())
            },
        )
    }

    /// Asks `made` (without the lock, [`Vault::after_deriving`]) for the
    /// keys from a master password that [`Vault::rekey`] will want over
    /// this head: with [`NewMaster::No`] the proof of the master password
    /// given, and in either case its way wrapped anew under a new salt, if
    /// a way of a master password stays. Asks for nothing an open vault
    /// would not get to, so that a locked one costs no Argon2id.
    fn prepare_rekey<'a>(
        &self,
        head: &Head,
        leaving: Option<&str>,
        proofs: &Proofs<'a>,
        master: NewMaster,
        made: &mut Derivations<'a>,
    ) {
        let stays = head
            .ways
            .iter()
            .any(|way| way.kind() == WayKind::MasterPassword && Some(way.id()) != leaving);
        let Some(given) = proofs.master.filter(|_| stays) else {
            return;
        };
        if master == NewMaster::No {
            if !self.is_open() || !self.may_try_master(has_master_way(head)) {
                return;
            }
            if key_by_master(head, given, made).is_err() {
                return;
            }
        }
        if characters(given) >= MIN_MASTER {
            let _ = made.fresh(given);
        }
    }

    /// What each hardware key that stays has to be asked before the vault
    /// can get a new key: its credential with a salt nobody asked it
    /// before. `leaving` is the way that is about to be removed, if any;
    /// it is asked nothing. The answers go to
    /// [`Vault::change_master_password`], [`Vault::remove_way`] or
    /// [`Vault::take_over`] as [`KeyAnswer`]s, each with its salt. A real
    /// key wants a touch (and its PIN) for this: the page asks for one
    /// key after the other.
    ///
    /// No key of the vault is needed to know.
    pub fn questions_for_new_key(
        &self,
        leaving: Option<&str>,
    ) -> Result<Vec<(Way, KeyQuestion)>, SecretError> {
        let Some(head) = self.head_with_ways()? else {
            return Ok(Vec::new());
        };
        let mut questions = Vec::new();
        for way in &head.ways {
            if way.kind() != WayKind::HardwareKey || Some(way.id()) == leaving {
                continue;
            }
            let asked = self.key_question(way.id())?;
            let fresh = KeyQuestion::for_new_key(asked.credential)?;
            questions.push((way.told(), fresh));
        }
        Ok(questions)
    }

    /// Takes a vault of format 2 over into format 3, once and only on the
    /// owner's word: never by itself. The vault is open, and every way
    /// proves itself as for a new key (`proofs`): the vault gets a new key
    /// on the way, so that a copy of the old head opens nothing of the new
    /// vault either.
    ///
    /// Every secret of the old vault has to open under its key first; one
    /// that does not ([`SecretError::Damaged`]) stops the takeover before
    /// anything is written, so that none is lost. The old head and the old
    /// entries stay where they are until the new vault opens and every
    /// secret reads back from it; only then do they go. A crash at any
    /// point leaves the old vault or the new one, whole.
    pub fn take_over(&self, proofs: &Proofs) -> Result<(), SecretError> {
        self.after_deriving(
            |found, made| match found {
                HeadOnDisk::Now(head) => {
                    if head.format == SECOND_FORMAT {
                        self.prepare_rekey(head, None, proofs, NewMaster::No, made);
                    }
                }
                HeadOnDisk::First(_) => {}
            },
            |turn, _found, made| {
                let (key, head) = match self.key_and_head(turn, Use::Counted)? {
                    (key, HeadOnDisk::Now(head)) if head.format == SECOND_FORMAT => (key, head),
                    (_, HeadOnDisk::Now(_) | HeadOnDisk::First(_)) => {
                        return Err(SecretError::NothingToTakeOver);
                    }
                };
                let held = turn.held()?;
                let renewed = self.rekey(held, &key, &head, None, proofs, NewMaster::No, made)?;
                self.open_again_unless_locked(renewed);
                Ok(())
            },
        )
    }

    /// Puts the new key of the vault in the place of the old one, unless
    /// the vault was locked while the new key was made (by the user, by the
    /// time without use, by a suspend): a lock is never undone by work
    /// that was under way. The vault on disk has the new key either way.
    /// `renewed` is the new key with the head it was written and read back
    /// with ([`Vault::rewrite`]).
    fn open_again_unless_locked(&self, renewed: OpenKey) {
        let mut open = self.key();
        if open.is_some() {
            *open = Some(renewed);
            drop(open);
            self.touch();
        }
    }

    /// The retired secrets of Mimir's own under `prefix` (the keys the
    /// record had before the vault got a new key, `own::OWN`), each with
    /// its number, the oldest first. Never a use of the vault.
    ///
    /// They are named by the sealed index of the vault and by nothing else
    /// (finding VH-M4 of the review of 25 December 2026): a file somebody
    /// put among the entries under such a name is not asked, so planted
    /// names cannot stand in the place of the real ones. One whose file is
    /// gone or does not open is left out; [`Vault::findings`] names it. A
    /// vault of format 1 or 2 has none: only a new key retires a secret,
    /// and a new key always writes format 3.
    pub fn retired_under(&self, prefix: &str) -> Result<Vec<(u64, Secret)>, SecretError> {
        let turn = self.turn()?;
        let (key, head) = self.key_and_head(&turn, Use::Quiet)?;
        let head = match head {
            HeadOnDisk::Now(head) if head.has_index() => head,
            HeadOnDisk::Now(_) | HeadOnDisk::First(_) => return Ok(Vec::new()),
        };
        let entries = self.entries_named(head.entries_name())?;
        let index = open_index(&key, &head)?;
        let mut retired = Vec::new();
        for listed in &index.listed {
            let named =
                SecretId::new(&listed.id).and_then(|id| Some((retired_number(prefix, &id)?, id)));
            let Some((number, id)) = named else {
                continue;
            };
            if let Judged::Fine { secret, .. } = judge(&key, &entries, &index, &id)? {
                retired.push((number, secret));
            }
        }
        retired.sort_by_key(|(number, _)| *number);
        Ok(retired)
    }

    /// What the index of the open vault and its files say together
    /// ([`Findings`]). A vault of format 2 has no index, and nothing is
    /// found in it. Looking is no use of the vault.
    pub fn findings(&self) -> Result<Findings, SecretError> {
        let turn = self.turn()?;
        match self.key_and_head(&turn, Use::Quiet)? {
            (key, HeadOnDisk::Now(head)) if head.has_index() => self.findings_with(&key, &head),
            (_, HeadOnDisk::Now(_) | HeadOnDisk::First(_)) => Ok(Findings::default()),
        }
    }

    /// Destroys the vault: its head, every secret, what writes of its own
    /// that broke off left behind, and its directory if nothing else is in
    /// it. Afterwards there is no vault here, and one can be set up anew.
    ///
    /// The vault asks for no key, as it asks for none to delete a single
    /// secret. Whether the user means it, and can prove that the vault is
    /// theirs, is for whoever calls this to make sure of first.
    ///
    /// # The order, and why
    ///
    /// 1. **The key leaves the memory**, before anything on disk is
    ///    touched: whatever comes of the rest, this run reads no secret of
    ///    this vault again.
    /// 2. **The head goes**, in one step that happens or does not, and the
    ///    directory is told to make that last. The head holds the only
    ///    copies of the key of the vault, each wrapped for one way in.
    ///    Without it no way leads to the key, and every secret is sealed
    ///    for good, whether its file is still there or not. From here on
    ///    the vault is "not set up".
    /// 3. **Then the secrets**, file by file, then what writes that broke
    ///    off left beside them and beside the head, then the two
    ///    directories if they are empty.
    ///
    /// Secrets first and the head last is the order this must not be. A
    /// run that broke off in the middle would leave a head that opens with
    /// every way in, over none of its secrets or half of them: an intact
    /// vault to look at, with nothing in it, and no sign that it is what
    /// is left of one that was being destroyed. With the head first, a run
    /// that breaks off leaves sealed files without a head, which is no
    /// vault. (Such files are still named as kept. They open under no
    /// key, not that of a vault set up later in the same place either, and
    /// go when they are forgotten or replaced.)
    ///
    /// Until the head is gone a failure is an error, and nothing was
    /// changed but that the vault is locked. After that nothing is an
    /// error any more: the vault is gone, and what cannot be removed stays
    /// and is said to have stayed.
    ///
    /// # What is removed
    ///
    /// Only what the vault itself could have written, told by its name:
    /// the head, the files among the entries under the name of a secret,
    /// the count of wrong master passwords ([`ATTEMPTS`]), and files with
    /// the ending of a write that broke off. Among the
    /// entries only regular files: a link is neither followed nor removed,
    /// and a directory under such a name is not the vault's. A directory
    /// of entries that is itself a link is left alone with all it leads
    /// to. Whatever else is found stays where it is, and the directory
    /// with it. Under the name of the head a link goes as well, the link
    /// and never what it leads to: otherwise the vault would not be gone.
    ///
    /// What this cannot hold: somebody who can write in the directory of
    /// the vault and puts a link where a directory was, between the look
    /// at it and the removal. That is the user of the vault themselves.
    pub fn destroy(&self) -> Result<Destroyed, SecretError> {
        self.destroy_while(|| true)
    }

    /// The same, if `holds` says so once nobody can write into the vault any
    /// more, in this window or another one: what was put aside of it before
    /// is still what it says. Otherwise it stays, locked, and the answer is
    /// [`SecretError::Busy`].
    pub fn destroy_while(&self, holds: impl FnOnce() -> bool) -> Result<Destroyed, SecretError> {
        let turn = self.turn()?;
        self.lock();
        if self.state() == VaultState::NotSetUp {
            return Err(SecretError::NotSetUp);
        }
        // No other run reads the head or writes one until it is gone.
        let _held = turn.held()?;
        if !holds() {
            return Err(SecretError::Busy);
        }
        fs::remove_file(self.head_file())?;
        // Without this a loss of power could bring the head back over
        // secrets that are gone already. A directory that cannot be told
        // to keep the change is one this cannot be helped on: the head is
        // gone from it all the same.
        let _ = sync_directory(&self.directory);

        // Every directory of entries: the one the head named, and what a
        // new key that broke off left beside it.
        for entries in self.entries_directories() {
            sweep(&entries, names_an_entry);
            // Only if it is empty: what the vault did not write keeps it.
            let _ = fs::remove_dir(&entries);
        }
        sweep(&self.directory, names_beside_the_head);
        // The count of wrong master passwords is the vault's as well; who
        // destroys it has proved a way in.
        sweep(&self.directory, |name| name == ATTEMPTS);
        *self.attempts.lock().unwrap_or_else(PoisonError::into_inner) = Attempts::default();
        match fs::remove_dir(&self.directory) {
            Ok(()) => Ok(Destroyed::Whole),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Destroyed::Whole),
            Err(_) => Ok(Destroyed::SomethingStayed),
        }
    }

    /// Locks the vault and wipes what of it is in memory: the key, the
    /// answers kept for a new key, the time of its last use, and every copy
    /// of one of its secrets that a login holds ([`Vault::hold`]); whoever
    /// hands its secrets out is told ([`Vault::tell_on_lock`]). Nothing is
    /// read or written until the vault is opened again.
    ///
    /// Every way to lock goes through here: the user's, the time without
    /// use, a suspend, the end of the vault, a key in memory that the head
    /// on disk does not prove any more (`key_and_head`: another run gave the
    /// vault a new key, or the head was replaced), and a new key that
    /// neither proved
    /// itself nor could be undone ([`SecretError::NewKeyUnproved`]).
    pub fn lock(&self) {
        self.lock_as(None);
    }

    /// [`Vault::lock`], with why where it is the vault's own doing.
    fn lock_as(&self, by_itself: Option<OwnLock>) {
        // The key first, so that nothing new is handed out while the rest
        // goes ([`Vault::hold`] counts on this order).
        let was_open = self.key().take().is_some();
        self.answers().clear();
        *self.used() = None;
        let copies = std::mem::take(&mut *self.copies());
        let listeners: Vec<Arc<dyn HeldCopy>> = {
            let mut listeners = self.listeners();
            listeners.retain(|known| known.strong_count() > 0);
            listeners.iter().filter_map(Weak::upgrade).collect()
        };
        // Without a lock of the vault in hand: whoever ends takes locks of
        // its own.
        for copy in copies.iter().filter_map(Weak::upgrade) {
            copy.end();
        }
        for listener in listeners {
            listener.locked(LockSeen {
                was_open,
                by_itself,
            });
        }
    }

    /// Locks the vault and keeps it locked for the rest of this run, also
    /// against an opening that is under way on another thread (making a key
    /// from a master password takes a while): whoever locks the vault by
    /// time, at a suspend and at a screen lock is gone, so nothing may open
    /// it any more (finding R1 of the seventh review).
    pub fn lock_for_good(&self) {
        self.closed_for_good
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.lock();
    }

    // The wrong master passwords.

    fn attempts_file(&self) -> PathBuf {
        self.directory.join(ATTEMPTS)
    }

    /// The count as it stands: the file and what this run saw, the later
    /// of the two. A file that is no count counts as the limit, from now:
    /// somebody wrote it who should not have, and the way is closed for a
    /// while, never for good (it is written back so, and the wait runs).
    fn attempts(&self, now: u64) -> Attempts {
        let seen = *self.attempts.lock().unwrap_or_else(PoisonError::into_inner);
        let on_disk = match read_small(&self.attempts_file(), MAX_ATTEMPTS_FILE) {
            Ok(None) => Attempts::default(),
            Ok(Some(text)) => match serde_json::from_str::<Attempts>(&text) {
                // More than the limit waits no longer than the limit: a
                // count beyond it is read as the limit, so that the page
                // never shows a number nobody typed.
                Ok(read) => Attempts {
                    failed: read.failed.min(CLOSED_AT),
                    ..read
                },
                Err(_) => self.damaged_attempts(now),
            },
            Err(SecretError::Damaged) => self.damaged_attempts(now),
            // Not readable at all: what this run saw is what holds.
            Err(_) => Attempts::default(),
        };
        let counted = seen.later(on_disk);
        // A last wrong one after now: the clock was set back, or the file
        // was written by somebody else. The wait runs from now, so that it
        // ends; it is never longer than the wait itself.
        if counted.last > now {
            let from_now = Attempts {
                last: now,
                ..counted
            };
            self.keep_attempts(from_now);
            return from_now;
        }
        counted
    }

    /// A file of the count that is no count: written by somebody who
    /// should not have. The way is closed for a while, never for good; the
    /// file is written back as a count, and the core is told, which writes
    /// it into the log (finding L4 of the third review): whoever can write
    /// the user's files can close the way of the master password for an
    /// hour at a time, but never without a trace. The hardware keys still
    /// open.
    fn damaged_attempts(&self, now: u64) -> Attempts {
        let closed = Attempts {
            failed: CLOSED_AT,
            last: now,
        };
        self.keep_attempts(closed);
        if let Some(told) = self.on_damaged_attempts.get() {
            told();
        }
        closed
    }

    /// Keeps the count, in this run and in its file. A file that cannot be
    /// written leaves the count of this run, which holds until the end of
    /// it.
    fn keep_attempts(&self, attempts: Attempts) {
        *self.attempts.lock().unwrap_or_else(PoisonError::into_inner) = attempts;
        if fs::symlink_metadata(&self.directory).is_err() {
            return;
        }
        if self.check_directory(false).is_err() {
            return;
        }
        if let Ok(text) = serde_json::to_string(&attempts) {
            let _ = write_whole(&self.attempts_file(), &text);
        }
    }

    /// The count back to nothing: a right master password or a hardware
    /// key opened the vault.
    fn clear_attempts(&self) {
        *self.attempts.lock().unwrap_or_else(PoisonError::into_inner) = Attempts::default();
        *self
            .last_wrong
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        if self.check_directory(false).is_ok() && fs::remove_file(self.attempts_file()).is_ok() {
            let _ = sync_directory(&self.directory);
        }
    }

    /// Whole seconds until the next try by the clock that cannot be set,
    /// for the wrong master passwords this run saw; 0 where it does not
    /// count. Never more than the wait itself: that clock only runs
    /// forward.
    fn steady_wait(&self) -> u64 {
        if !self.steady_counts {
            return 0;
        }
        let last = *self
            .last_wrong
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some((at, failed)) = last else {
            return 0;
        };
        let left = Duration::from_secs(wait_after(failed)).saturating_sub(at.elapsed());
        left.as_secs() + u64::from(left.subsec_nanos() > 0)
    }

    /// How the way of the master password stands now.
    pub fn master_wait(&self) -> MasterWait {
        let now = (self.wall)();
        let attempts = self.attempts(now);
        MasterWait {
            failed: attempts.failed,
            seconds: attempts.wait(now).max(self.steady_wait()),
            closed: attempts.failed >= CLOSED_AT,
        }
    }

    /// One try of a master password: refused before any work is done with
    /// it while the wait of the wrong ones before is not over; a wrong one
    /// is counted (and told), a right one sets the count back.
    ///
    /// `counts` is false where the vault has no way of a master password:
    /// then nothing typed can be right, nothing is guessed, and a wrong
    /// one is neither counted nor kept on disk.
    ///
    /// Only with the lock on the directory in hand (finding L4 of the third
    /// review): reading the count, the try and writing the count are one
    /// step for this run and for every other run on the vault, so that two
    /// tries at once cannot each see the wait of the other as over.
    fn master_attempt<T>(
        &self,
        held: &VaultLock,
        counts: bool,
        attempt: impl FnOnce() -> Result<T, SecretError>,
    ) -> Result<T, SecretError> {
        debug_assert!(held.is_for(&self.directory));
        if !counts {
            return attempt();
        }
        let now = (self.wall)();
        let before = self.attempts(now);
        // By both clocks: the one of the day, which goes on over a restart,
        // and for what this run saw the one that cannot be set.
        let seconds = before.wait(now).max(self.steady_wait());
        if seconds > 0 {
            return Err(SecretError::TryLater { seconds });
        }
        let tried = attempt();
        match &tried {
            Ok(_) => {
                let seen = self
                    .last_wrong
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .is_some();
                if before != Attempts::default() || seen {
                    self.clear_attempts();
                }
            }
            Err(SecretError::Wrong) => {
                // The clock when it was found wrong: the work of the key
                // takes a while, and the wait counts from its end.
                let counted = Attempts {
                    failed: before.failed.saturating_add(1),
                    last: (self.wall)().max(now),
                };
                self.keep_attempts(counted);
                *self
                    .last_wrong
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) =
                    Some((Instant::now(), counted.failed));
                if let Some(told) = self.on_wrong_master.get() {
                    told();
                }
            }
            Err(_) => {}
        }
        tried
    }
}

impl Vault {
    /// A secret of the vault without counting as a use of it: for what
    /// serves Mimir itself and must not keep the vault open, like
    /// [`Vault::purpose_key`]. The key of the record of the agents is read
    /// so (`crate::record`): a client that reads the record now and then
    /// would otherwise keep the vault from locking itself.
    pub fn get_quietly(&self, id: &SecretId) -> Result<Option<Secret>, SecretError> {
        self.get_as(id, Use::Quiet)
    }

    /// The secret of this name out of the open vault, under the key and
    /// the head that [`Vault::key_and_head`] hands out together.
    fn get_as(&self, id: &SecretId, counted: Use) -> Result<Option<Secret>, SecretError> {
        let turn = self.turn()?;
        let (key, head) = self.key_and_head(&turn, counted)?;
        self.secret_under(&key, &head, id)
    }

    /// The secret of this name under a key and the head it was proved
    /// against ([`Vault::key_and_head`], or a head a way just opened).
    fn secret_under(
        &self,
        key: &VaultKey,
        head: &HeadOnDisk,
        id: &SecretId,
    ) -> Result<Option<Secret>, SecretError> {
        let head = match head {
            HeadOnDisk::Now(head) => head,
            // A vault that was opened in the first format and could not be
            // moved over: its entries are those of format 2.
            HeadOnDisk::First(_) => {
                return unlisted_secret(key, &self.entries_named(ENTRIES)?, id);
            }
        };
        let entries = self.entries_named(head.entries_name())?;
        if head.has_index() {
            let index = open_index(key, head)?;
            return handed_out(id, judge(key, &entries, &index, id)?);
        }
        unlisted_secret(key, &entries, id)
    }
}

/// A secret of a vault of format 1 or 2, which has no index: its file as
/// it is, `None` if there is none. Such a vault cannot tell a secret that
/// was deleted from one that never was (`docs/SPEC.md`).
fn unlisted_secret(
    key: &VaultKey,
    entries: &Path,
    id: &SecretId,
) -> Result<Option<Secret>, SecretError> {
    let Some(text) = read_small(&entries.join(id.file_name()), MAX_FILE)? else {
        return Ok(None);
    };
    let entry: Entry = serde_json::from_str(&text).map_err(|_| SecretError::Damaged)?;
    if entry.id != id.as_str() {
        return Err(SecretError::Damaged);
    }
    let sealed = Sealed {
        nonce: entry.nonce,
        sealed: entry.sealed,
    };
    open(key, &sealed, bound_to(id).as_bytes())
        .map(Some)
        .ok_or(SecretError::Damaged)
}

/// Whether an access counts as a use of the vault, which keeps it from
/// locking itself after its time without use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Use {
    /// The user did it, in the window.
    Counted,
    /// Mimir did it by itself, or for a client, an agent or a host: it
    /// never keeps the vault open (finding M8 of the third review).
    Quiet,
}

impl Vault {
    /// Keeps a secret without counting as a use of the vault: for what
    /// Mimir keeps by itself (the index of the seals, the key of the
    /// record), which a client, an agent or a host can set off.
    pub fn put_quietly(&self, id: &SecretId, secret: &Secret) -> Result<(), SecretError> {
        self.put_as(id, secret, Use::Quiet)
    }

    /// The vault as a source of secrets that never counts as a use of it
    /// ([`Quietly`]).
    pub fn quietly(&self) -> Quietly<'_> {
        Quietly(self)
    }

    /// In format 3 in three steps, each written whole: see
    /// [`SecretSource::put`].
    fn put_as(&self, id: &SecretId, secret: &Secret, counted: Use) -> Result<(), SecretError> {
        let turn = self.turn()?;
        let (key, head) = self.key_and_head(&turn, counted)?;
        self.put_under(&turn, &key, head, id, secret)
    }

    /// Keeps a secret under a key and the head it was proved against, with
    /// the turn in hand.
    fn put_under(
        &self,
        turn: &Turn<'_>,
        key: &VaultKey,
        head: HeadOnDisk,
        id: &SecretId,
        secret: &Secret,
    ) -> Result<(), SecretError> {
        if secret.expose().len() > MAX_SECRET {
            return Err(SecretError::TooLarge);
        }
        let entries = self.entries_of(Some(&head))?;
        match head {
            HeadOnDisk::Now(head) if head.has_index() => {
                self.put_listed(turn.held()?, key, head, &entries, id, secret)
            }
            HeadOnDisk::Now(_) | HeadOnDisk::First(_) => {
                let sealed = seal(key, secret.expose(), bound_to(id).as_bytes())?;
                let entry = Entry {
                    id: id.as_str().to_owned(),
                    version: None,
                    nonce: sealed.nonce,
                    sealed: sealed.sealed,
                };
                private_directory(&entries)?;
                write_whole(&entries.join(id.file_name()), &as_text(&entry)?)
            }
        }
    }
}

/// The vault read and written without counting as a use of it: what a
/// login, Mimir's SSH agent or the seals take out of it or put into it.
/// None of them is the user at the window: a login a client opened, a host
/// that asks the agent for signatures again and again, or a client whose
/// calls make the window write the index of the seals would otherwise keep
/// the vault from ever locking itself by time (finding M8 of the third
/// review). Deleting is as with the vault itself: it is only ever the
/// user's.
pub struct Quietly<'a>(&'a Vault);

impl SecretSource for Quietly<'_> {
    fn name(&self) -> &'static str {
        SecretSource::name(self.0)
    }

    fn get(&self, id: &SecretId) -> Result<Option<Secret>, SecretError> {
        self.0.get_quietly(id)
    }

    fn put(&self, id: &SecretId, secret: &Secret) -> Result<(), SecretError> {
        self.0.put_quietly(id, secret)
    }

    fn delete(&self, id: &SecretId) -> Result<bool, SecretError> {
        SecretSource::delete(self.0, id)
    }

    fn kept(&self) -> Result<Vec<SecretId>, SecretError> {
        SecretSource::kept(self.0)
    }
}

impl SecretSource for Vault {
    fn name(&self) -> &'static str {
        "vault"
    }

    /// In format 3 a secret is handed out only if its file is the write the
    /// index names; one that is older (copied back) or that the index does
    /// not know is refused as damaged, and one that is gone is not there,
    /// except one of [`OWN_SECRETS`], which is damaged then
    /// (`handed_out`). [`Vault::findings`] names each of them.
    fn get(&self, id: &SecretId) -> Result<Option<Secret>, SecretError> {
        self.get_as(id, Use::Counted)
    }

    /// In format 3 in three steps, each written whole: the index says a
    /// write is begun, the file is written with the next number, the
    /// index takes that number. A crash between two of them leaves the
    /// old secret or the new one, and nothing that is taken for an attack.
    fn put(&self, id: &SecretId, secret: &Secret) -> Result<(), SecretError> {
        self.put_as(id, secret, Use::Counted)
    }

    /// Needs no key, as before: whoever wants a secret gone does not have
    /// to prove that they could read it. In format 3 an open vault strikes
    /// it from the index as well (in steps, as a write); a locked one
    /// cannot, and leaves a note beside it instead, which the next write
    /// of the index takes in and [`Vault::findings`] names until then. One
    /// of [`OWN_SECRETS`] is not deleted while the vault is locked
    /// ([`SecretError::Locked`]): a note counts for nothing for them.
    fn delete(&self, id: &SecretId) -> Result<bool, SecretError> {
        let turn = self.turn()?;
        // Deleting a secret of the open vault is a use of it. A vault that
        // is locked deletes without a key, over the head as it is. A vault
        // that was open and locks itself in this very call (the head does
        // not prove its key any more) deletes nothing: the head that is
        // there is not one this run knows, and what it names is not removed
        // on its word (review of 25 December 2026, VH-L3).
        let was_open = self.is_open();
        let (key, head) = match self.key_and_head(&turn, Use::Counted) {
            Ok((key, head)) => (Some(key), Some(head)),
            Err(SecretError::Locked | SecretError::NotSetUp) if !was_open => (None, self.head()?),
            Err(failure) => return Err(failure),
        };
        let entries = self.entries_of(head.as_ref())?;
        let file = entries.join(id.file_name());
        let head = match head {
            Some(HeadOnDisk::Now(head)) if head.has_index() => head,
            Some(HeadOnDisk::Now(_) | HeadOnDisk::First(_)) | None => {
                return remove_entry_file(&file, &entries);
            }
        };
        let held = turn.held()?;
        if key.is_none() && is_own(id) {
            return Err(SecretError::Locked);
        }
        let Some(key) = key else {
            // Locked: a note first, then the file, so that a crash between
            // the two leaves a file that the note says is gone.
            if fs::symlink_metadata(&file).is_err() {
                return Ok(false);
            }
            write_note(&entries.join(gone_note(id)))?;
            let _ = sync_directory(&entries);
            return remove_entry_file(&file, &entries);
        };
        let mut index = self.settled(held, &key, &head, &entries)?;
        let Some(listed) = index.find(id).cloned() else {
            // The index does not know it: a foreign file, which goes.
            return remove_entry_file(&file, &entries);
        };
        index.set(Listed {
            gone: true,
            pending: None,
            ..listed
        });
        self.write_index(held, &key, &head, &index)?;
        let removed = remove_entry_file(&file, &entries)?;
        index.drop_id(id);
        self.write_index(held, &key, &head, &index)?;
        Ok(removed)
    }

    fn kept(&self) -> Result<Vec<SecretId>, SecretError> {
        // Under the lock: a new key of another run removes the directory
        // the head named a moment before.
        let _turn = self.turn()?;
        let head = self.head()?;
        let listing = match fs::read_dir(self.entries_of(head.as_ref())?) {
            Ok(listing) => listing,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut kept = Vec::new();
        for file in listing {
            let file = file?;
            let name = file.file_name();
            let Some(id) = name.to_str().and_then(SecretId::of_file) else {
                continue;
            };
            // Only what could be an entry counts as kept: a file that says
            // which secret it is, under the name of that secret.
            let is_entry = read_small(&file.path(), MAX_FILE)
                .ok()
                .flatten()
                .and_then(|text| serde_json::from_str::<Entry>(&text).ok())
                .is_some_and(|entry| entry.id == id.as_str());
            if is_entry {
                kept.push(id);
            }
        }
        kept.sort();
        Ok(kept)
    }
}

/// What a new key of the vault was made over ([`Vault::take_new_key_note`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NewKeyNote {
    /// The secrets of Mimir's own that were gone or did not open.
    pub(crate) given_up: Vec<GivenUp>,
    /// How the ways in the head stood to what the vault kept of them.
    pub(crate) stand: WaysStand,
}

/// How [`Vault::rekey`] takes the master password of [`Proofs`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NewMaster {
    /// It is the new master password; the old one has proved itself.
    Yes,
    /// It is the master password of the vault, and proves itself first.
    No,
}

/// What [`Vault::rewrite`] has made so far: what an error undoes.
#[derive(Default)]
struct Made {
    entries: Option<PathBuf>,
    head: Option<PathBuf>,
    backup: Option<PathBuf>,
    committed: bool,
}

/// A secret that is carried into a vault with a new key: its name, the
/// secret, and the number of its last write.
type Carried = (SecretId, Secret, u64);

// The parts of a vault of format 3 that write, judge and make a new key.
impl Vault {
    /// A write of a secret into a vault of format 3, in the three steps
    /// that [`SecretSource::put`] describes.
    fn put_listed(
        &self,
        held: &VaultLock,
        key: &VaultKey,
        head: Head,
        entries: &Path,
        id: &SecretId,
        secret: &Secret,
    ) -> Result<(), SecretError> {
        let mut index = self.settled(held, key, &head, entries)?;
        // The first thing in this vault that an older build does not know:
        // the head that names it is one such a build refuses. Written with
        // the first step below, so there is no moment between the two.
        let head = if head.format == FORMAT && needs_fourth_format(id, secret) {
            raised(key, &head)?
        } else {
            head
        };
        no_note_stands(entries, id)?;
        let known = index.find(id).map(|listed| listed.version);
        if known.is_none() && index.listed.len() >= MAX_LISTED {
            return Err(SecretError::TooLarge);
        }
        let version = known.unwrap_or(0);
        let next = index.take()?;
        index.set(Listed {
            id: id.as_str().to_owned(),
            version,
            pending: Some(next),
            gone: false,
        });
        self.write_index(held, key, &head, &index)?;
        let Sealed { nonce, sealed } =
            seal(key, secret.expose(), entry_bound_to(id, next).as_bytes())?;
        let entry = Entry {
            id: id.as_str().to_owned(),
            version: Some(next),
            nonce,
            sealed,
        };
        let file = entries.join(id.file_name());
        let text = as_text(&entry)?;
        let written = private_directory(entries).and_then(|()| write_whole(&file, &text));
        if let Err(failure) = written {
            // The first write of this secret, and no file came of it: it
            // goes from the index again, or one of Mimir's own could read as
            // gone from now on (`own::WhenBegun`) although this run knows
            // better.
            let no_file = fs::symlink_metadata(&file)
                .is_err_and(|error| error.kind() == io::ErrorKind::NotFound);
            if known.is_none() && no_file {
                index.drop_id(id);
                let _ = self.write_index(held, key, &head, &index);
            }
            return Err(failure);
        }
        let _ = sync_directory(entries);
        index.set(Listed {
            id: id.as_str().to_owned(),
            version: next,
            pending: None,
            gone: false,
        });
        // From here on the write has happened: the index of the first step
        // names this file, so every reader takes it, now and after a restart,
        // and the next write settles the rest (`settled`). To call it failed
        // would say that nothing changed while the new secret counts: a
        // right given, or a restriction lifted, that the user is told was
        // refused (finding M2 of the review of 26 December 2026).
        let _settled = if self.last_step_fails() {
            Err(SecretError::Io("StorageFull".to_owned()))
        } else {
            self.write_index(held, key, &head, &index)
        };
        Ok(())
    }

    /// The index of the open vault with what crashes and deletions while
    /// locked left behind taken in, written if anything changed. The notes
    /// of deletions go only after the index without those secrets stands.
    /// A note that does not go is caught by the next write of its secret
    /// (`no_note_stands`), which it would otherwise hide.
    ///
    /// Deletions while locked that are taken in are told
    /// ([`Vault::when_deletions_are_taken_in`]) once the index without
    /// them stands: their files are gone, and a note anybody who can write
    /// the files could have left behind must not take a secret away without
    /// a trace (finding L1 of the second review).
    fn settled(
        &self,
        held: &VaultLock,
        key: &VaultKey,
        head: &Head,
        entries: &Path,
    ) -> Result<Index, SecretError> {
        let mut index = open_index(key, head)?;
        let (changed, notes) = settle(key, entries, &mut index)?;
        if changed {
            self.write_index(held, key, head, &index)?;
            remove_notes(entries, &notes);
            if let Some(told) = self.on_taken_in.get().filter(|_| !notes.is_empty()) {
                told();
            }
        }
        Ok(index)
    }

    /// Writes the head with this index, whole, and has the directory keep
    /// it.
    fn write_index(
        &self,
        held: &VaultLock,
        key: &VaultKey,
        head: &Head,
        index: &Index,
    ) -> Result<(), SecretError> {
        let mut written = head.clone();
        written.index = Some(seal_index(key, &written, index)?);
        self.write_head(held, &written)?;
        let _ = sync_directory(&self.directory);
        Ok(())
    }

    /// What the index and the files of this head say together.
    fn findings_with(&self, key: &VaultKey, head: &Head) -> Result<Findings, SecretError> {
        let entries = self.entries_named(head.entries_name())?;
        let index = open_index(key, head)?;
        let mut ids: Vec<SecretId> = index
            .listed
            .iter()
            .filter_map(|listed| SecretId::new(&listed.id))
            .collect();
        if let Ok(listing) = fs::read_dir(&entries) {
            for found in listing.flatten() {
                let name = found.file_name();
                let id = name
                    .to_str()
                    .and_then(|name| SecretId::of_file(name).or_else(|| of_gone_note(name)));
                ids.extend(id);
            }
        }
        ids.sort();
        ids.dedup();
        let mut findings = Findings::default();
        for id in ids {
            match judge(key, &entries, &index, &id)? {
                Judged::Missing => findings.missing.push(id),
                Judged::RolledBack => findings.rolled_back.push(id),
                Judged::Foreign => findings.foreign.push(id),
                Judged::DeletedWhileLocked => findings.deleted_while_locked.push(id),
                Judged::Fine { .. } | Judged::Absent => {}
            }
        }
        Ok(findings)
    }

    /// Removes what new keys (or a takeover) that broke off left behind,
    /// once the vault has opened. In format 3 only if the vault of this
    /// head is whole: only then is nothing of the rest needed any more. A
    /// vault of format 2 never uses another directory of entries than
    /// [`ENTRIES`], so another one is what a takeover that did not get to
    /// its end left.
    ///
    /// `head` is the head that a way of it opened, read under the lock that
    /// is still held (`held`): no other run can have put a new key in its
    /// place in between, whose secrets this would take for left over.
    fn tidy_after_opening(&self, held: &VaultLock, key: &VaultKey, head: &Head) {
        let whole = !head.has_index()
            || self
                .findings_with(key, head)
                .is_ok_and(|findings| findings.is_clean());
        if whole {
            self.tidy(held, head.entries_name());
        }
    }

    /// Removes every directory of entries but `keep`, and what stands
    /// beside the head. Only what the vault itself could have written, and
    /// only with the lock on the directory in hand.
    fn tidy(&self, held: &VaultLock, keep: &str) {
        debug_assert!(held.is_for(&self.directory));
        for entries in self.entries_directories() {
            if entries.file_name().is_some_and(|name| name != keep) {
                remove_entries_directory(&entries);
            }
        }
        sweep(&self.directory, names_beside_the_head);
        let _ = sync_directory(&self.directory);
    }

    /// The directories of entries in the directory of the vault: real
    /// directories (no link) under a name the vault gives them.
    fn entries_directories(&self) -> Vec<PathBuf> {
        let Ok(listing) = fs::read_dir(&self.directory) else {
            return Vec::new();
        };
        listing
            .flatten()
            .filter(|found| found.file_type().is_ok_and(|kind| kind.is_dir()))
            .filter(|found| found.file_name().to_str().is_some_and(is_entries_name))
            .map(|found| found.path())
            .collect()
    }

    /// A new key for the vault: every secret read under the old key, the
    /// ways that stay proved and wrapped anew, all of it written by
    /// [`Vault::rewrite`]. Returns the new key with the head it opens;
    /// nothing is in memory yet.
    ///
    /// `head` is the head as it is, `leaving` a way that is to go. In
    /// format 3 the index and the files have to agree first
    /// ([`SecretError::Inconsistent`]); in format 2 every file under the
    /// name of a secret has to open ([`SecretError::Damaged`]). Either
    /// way no secret is left behind.
    ///
    /// `held` is the lock on the directory under which `head` was read:
    /// the head is the one on disk from the decision to the last write.
    /// Every key from a master password (the proof of the master password
    /// and its way wrapped anew) comes from `made`, made before the lock
    /// ([`Vault::prepare_rekey`]), and is asked for before anything is
    /// written: a miss writes nothing ([`Vault::after_deriving`]).
    #[allow(clippy::too_many_arguments)]
    fn rekey<'a>(
        &self,
        held: &VaultLock,
        key: &VaultKey,
        head: &Head,
        leaving: Option<&str>,
        proofs: &Proofs<'a>,
        master: NewMaster,
        made: &mut Derivations<'a>,
    ) -> Result<OpenKey, SecretError> {
        // What is needed is there, before anything costs work.
        let staying: Vec<&WayOnDisk> = head
            .ways
            .iter()
            .filter(|way| Some(way.id()) != leaving)
            .collect();
        needs_are_met(&staying, leaving, proofs)?;
        if master == NewMaster::No
            && staying
                .iter()
                .any(|way| way.kind() == WayKind::MasterPassword)
        {
            let given = proofs.master.ok_or(SecretError::MasterNeeded)?;
            self.master_attempt(held, has_master_way(head), || {
                key_by_master(head, given, made)
            })?;
        }
        // The last key from a master password comes before the first write
        // (a miss writes nothing, [`Vault::after_deriving`]): the ways that
        // stay, wrapping the new key.
        let new_key = VaultKey::random()?;
        // What each hardware key granted for its PIN, as the vault keeps it
        // under its key: the word in the head is never taken for it.
        // Of a way that stays and of which the head says something else
        // than the vault keeps, nothing is known (`way_pins`).
        let for_new_key = self.ways_for_new_key(key, head, &staying)?;
        let stand = self.stand_under(key, head)?;
        let pins = &for_new_key.pins;
        let ways = wrapped_anew(&staying, proofs, &new_key, made, pins)?;
        let entries = self.entries_named(head.entries_name())?;
        // Deletions while the vault was locked are taken in first, by the
        // one place that takes them in and tells of it (`settled`): a new
        // key carries only what the index names, and a secret with a note
        // beside it went without the entry in the log otherwise (finding
        // V-L2 of the audit of 25 December 2026). The head is the one on
        // disk with the index as it stands after that.
        let settled;
        let head = if head.has_index() {
            let index = self.settled(held, key, head, &entries)?;
            let mut now = head.clone();
            now.index = Some(seal_index(key, &now, &index)?);
            settled = now;
            &settled
        } else {
            head
        };
        let mut gone: Vec<SecretId> = Vec::new();
        // Those of them that the index lists, not only a file by that name.
        let mut lost: Vec<SecretId> = Vec::new();
        let (carried, next) = if head.has_index() {
            // What is carried is what the index names and whose file is
            // the one it names. An old copy put back or a file the index
            // does not know stops the new key, and so does a secret of the
            // user's that is gone (the user sees it named and deletes it).
            // One of Mimir's own that is gone does not: nothing could ever
            // write it again, and the vault could then never get a new key
            // (no way removed, no master password changed). What stands in
            // its place under the new key is what `own::WhenGone` says for
            // it: a mark that reads as "gone" to its keeper (never "none",
            // which a keeper answers by making a new one), its strictest
            // reading where "none" would open something (the marks of
            // isolation), or nothing where "none" does no harm. The page
            // names it as missing before (second review of 25 December
            // 2026, VH2-M2).
            //
            // One of Mimir's own that is there and does not open (a disk
            // fault, an old copy put back, a file put in its place) is
            // treated as one that is gone: the mark or the strictest
            // reading is as strict as "damaged", and whoever can spoil the
            // file can delete it, so nothing is given away; while stopping
            // here froze the ways for good (third review, VH3-M3). An old
            // copy or a foreign file under a name of the user's still stops
            // the new key.
            let found = self.findings_with(key, head)?;
            gone = found.missing.clone();
            for id in found.rolled_back.iter().chain(&found.foreign) {
                if !is_own(id) {
                    return Err(SecretError::Inconsistent);
                }
                if !gone.contains(id) {
                    gone.push(id.clone());
                }
            }
            let index = open_index(key, head)?;
            lost.extend(gone.iter().filter(|id| index.find(id).is_some()).cloned());
            let mut carried = Vec::new();
            for listed in &index.listed {
                let id = SecretId::new(&listed.id).ok_or(SecretError::Damaged)?;
                match judge(key, &entries, &index, &id)? {
                    Judged::Fine { secret, version } => carried.push((id, secret, version)),
                    // Nothing is kept under it any more.
                    Judged::Absent => {}
                    // Found above, and named by what stands in its place.
                    Judged::Missing
                    | Judged::RolledBack
                    | Judged::Foreign
                    | Judged::DeletedWhileLocked
                        if gone.contains(&id) => {}
                    // It read a moment ago and does not now: nothing is left
                    // behind without a word.
                    Judged::Missing
                    | Judged::RolledBack
                    | Judged::Foreign
                    | Judged::DeletedWhileLocked => return Err(SecretError::Inconsistent),
                }
            }
            // Left out, or its strictest reading in its place (`own`).
            let now_ms = system_seconds().saturating_mul(1000);
            own::carried_for_the_gone(carried, index.next, &gone, now_ms)?
                .ok_or(SecretError::Inconsistent)?
        } else {
            second_format_secrets(key, &entries)?
        };
        // What this new key gives up, for whoever writes it into the log
        // once the key stands ([`Vault::take_new_key_note`]).
        let given_up: Vec<GivenUp> = gone.iter().filter_map(given_up).collect();
        // Nobody can have been told of it while the vault was locked: the
        // index opens with its key alone. Refused, as it was before Mimir's
        // own secrets had a way out (review of the branch, M1).
        if !given_up.is_empty() && !self.is_open() {
            return Err(SecretError::Inconsistent);
        }
        // What a new key does with each of Mimir's own secrets: the key of
        // the record is retired, so that a new one is made (`own::OWN`;
        // finding V-M3 of the audit of 25 December 2026).
        let (carried, next) = own::carried_under_a_new_key(carried, next, &lost)?;
        // And the list of the ways that stay, with what each key granted and
        // denied; and what this new key gives up, until the log has it.
        let staying_ways: Vec<WayOnDisk> = ways.iter().map(|(way, _)| way.clone()).collect();
        let (carried, next) = way_pins::carried_with_ways(
            carried,
            next,
            &staying_ways,
            &for_new_key,
            &given_up,
        )?;
        if carried.len() > MAX_LISTED {
            return Err(SecretError::TooLarge);
        }
        let renewed = self.rewrite(held, head, &carried, next, &ways, new_key)?;
        self.new_key_notes()
            .push_back(NewKeyNote { given_up, stand });
        Ok(renewed)
    }

    /// Writes a vault with a new key beside the old one and makes it the
    /// vault in one step. In this order:
    ///
    /// 1. a new directory of entries under a random name;
    /// 2. every secret into it, sealed under the new key, each file
    ///    written whole and kept by the disk;
    /// 3. the new head beside the old one, under a random name;
    /// 4. the old head gets a second name (a link), the backup;
    /// 5. the new head takes the place of the old one: one rename, the one
    ///    step that makes the new vault the vault;
    /// 6. the new vault is read back from the disk: every way is there as
    ///    it was made (its salt, its work, its credential) and opens it
    ///    with what it was wrapped under, and every secret reads back as it
    ///    was;
    /// 7. only then the old entries go, and then the backup.
    ///
    /// The directory is told to keep each change of a name. A crash before
    /// 5 leaves the old vault whole (the new files are left over and go
    /// with the next tidy); a crash after it the new vault, whole (the old
    /// files are left over). An error before 6 removes what was made; an
    /// error at 6 puts the backup back in the place of the head first. If
    /// that fails too, the new head stays with its entries, the backup
    /// stays beside it, and the vault is locked
    /// ([`SecretError::NewKeyUnproved`]): the key in memory is the old one,
    /// which opens nothing of the head on disk (finding L3 of the second
    /// review).
    ///
    /// **A vault on hardware keys alone** (no way of a master password
    /// stays) keeps the old vault beside the new one after 6: step 7 waits
    /// until a way of the new head has opened it once, and the tidy after
    /// that opening does it (`tidy_after_opening`). Step 6 proves a
    /// hardware key only with the answer it gave for the new salt, which is
    /// in memory; whether the key gives that answer again is known only
    /// when it opens the vault. If none does, the old head (the backup,
    /// `vault.<…>.old`) and its entries are still there (finding L4 of the
    /// second review). That keeps nothing open that was not open before:
    /// the old vault holds the secrets as they were when the new key was
    /// made, under the old key, which every old way had already. A vault
    /// with a master password needs no such wait: the master password
    /// makes its key the same way every time.
    fn rewrite(
        &self,
        held: &VaultLock,
        old: &Head,
        carried: &[Carried],
        next: u64,
        ways: &[(WayOnDisk, VaultKey)],
        new_key: VaultKey,
    ) -> Result<OpenKey, SecretError> {
        let name = format!("{ENTRIES_PREFIX}{}", hex(&random::<8>()?));
        let keep_old = !ways
            .iter()
            .any(|(way, _)| way.kind() == WayKind::MasterPassword);
        let mut made = Made::default();
        let written = self.rewrite_steps(
            held, old, carried, next, ways, &new_key, &name, keep_old, &mut made,
        );
        match written {
            Ok(from) => {
                // What earlier new keys that broke off left behind; with
                // the old vault, if it is kept, after the next opening.
                if !keep_old {
                    self.tidy(held, &name);
                }
                Ok(OpenKey { key: new_key, from })
            }
            Err(error) if self.crashed() => Err(error),
            Err(error) => {
                if self.undo(held, &made) {
                    return Err(error);
                }
                // The new head stands, unproved, and the old one could not
                // be put back: the old key in memory opens nothing of what
                // is on disk. Locked, as by any lock.
                self.lock_as(Some(OwnLock::NewKeyUnproved));
                Err(SecretError::NewKeyUnproved)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn rewrite_steps(
        &self,
        held: &VaultLock,
        old: &Head,
        carried: &[Carried],
        next: u64,
        ways: &[(WayOnDisk, VaultKey)],
        new_key: &VaultKey,
        name: &str,
        keep_old: bool,
        made: &mut Made,
    ) -> Result<OpenedFrom, SecretError> {
        debug_assert!(held.is_for(&self.directory));
        // 1.
        let entries = self.directory.join(name);
        DirBuilder::new().mode(0o700).create(&entries)?;
        made.entries = Some(entries.clone());
        sync_directory(&self.directory)?;
        self.step()?;
        // 2.
        let mut index = Index {
            next,
            listed: Vec::new(),
        };
        for (id, secret, version) in carried {
            let Sealed { nonce, sealed } = seal(
                new_key,
                secret.expose(),
                entry_bound_to(id, *version).as_bytes(),
            )?;
            let entry = Entry {
                id: id.as_str().to_owned(),
                version: Some(*version),
                nonce,
                sealed,
            };
            write_new(&entries.join(id.file_name()), &as_text(&entry)?)?;
            index.set(Listed {
                id: id.as_str().to_owned(),
                version: *version,
                pending: None,
                gone: false,
            });
            self.step()?;
        }
        sync_directory(&entries)?;
        // 3.
        let all = ways.iter().map(|(way, _)| way.clone()).collect();
        // Format 4 only with something an older build does not know, and
        // never back from it.
        let fourth = old.format == FOURTH_FORMAT
            || ways.iter().any(|(way, _)| way.says_of_its_pin())
            || carried
                .iter()
                .any(|(id, secret, _)| needs_fourth_format(id, secret));
        let format = if fourth { FOURTH_FORMAT } else { FORMAT };
        let head = new_head(new_key, format, name, all, &index)?;
        // What the new key opens, for whoever keeps it in memory.
        let from = OpenedFrom::of(&head);
        let beside = self
            .head_file()
            .with_extension(format!("{}.new", hex(&random::<8>()?)));
        made.head = Some(beside.clone());
        write_new(&beside, &as_text(&head)?)?;
        self.step()?;
        // 4.
        let backup = self
            .head_file()
            .with_extension(format!("{}.old", hex(&random::<8>()?)));
        fs::hard_link(self.head_file(), &backup).map_err(hard_link_refusal)?;
        made.backup = Some(backup.clone());
        sync_directory(&self.directory)?;
        self.step()?;
        // 5.
        crate::writing::file(|| fs::rename(&beside, self.head_file()))?;
        made.head = None;
        made.committed = true;
        sync_directory(&self.directory)?;
        self.step()?;
        // 6.
        self.verify(new_key, ways, carried)?;
        self.step()?;
        // 7. Nothing here is an error any more: the new vault stands and
        // is proved, and what is not removed now goes with the next tidy.
        // A vault on hardware keys alone keeps the old one until a way of
        // the new one has opened it ([`Vault::rewrite`]).
        if keep_old {
            return Ok(from);
        }
        if old.entries_name() != name {
            remove_entries_directory(&self.directory.join(old.entries_name()));
        }
        self.step()?;
        let _ = fs::remove_file(&backup);
        made.backup = None;
        let _ = sync_directory(&self.directory);
        Ok(from)
    }

    /// Step 6 of [`Vault::rewrite`]: the vault on disk is the new one.
    fn verify(
        &self,
        new_key: &VaultKey,
        ways: &[(WayOnDisk, VaultKey)],
        carried: &[Carried],
    ) -> Result<(), SecretError> {
        if self.proof_fails() {
            return Err(SecretError::Damaged);
        }
        let Some(head) = self.head_with_ways()? else {
            return Err(SecretError::Damaged);
        };
        if !head.has_index() || head.ways.len() != ways.len() {
            return Err(SecretError::Damaged);
        }
        for (way, own) in ways {
            let on_disk = head
                .ways
                .iter()
                .find(|known| known.id() == way.id() && known.kind() == way.kind())
                .ok_or(SecretError::Damaged)?;
            // The way on disk is the one that was made, field by field:
            // the salt a key is asked next time, the work of the master
            // password, the credential. That it opens with what it was
            // wrapped under says nothing of those (finding L4).
            if as_text(on_disk)? != as_text(way)? {
                return Err(SecretError::Damaged);
            }
            let bound_to = on_disk.bound_to(FORMAT);
            let key =
                unwrapped(own, on_disk.wrapped(), &bound_to, &head).ok_or(SecretError::Damaged)?;
            if key.as_slice() != new_key.as_slice() {
                return Err(SecretError::Damaged);
            }
        }
        let entries = self.entries_named(head.entries_name())?;
        let index = open_index(new_key, &head)?;
        if index.listed.len() != carried.len() {
            return Err(SecretError::Damaged);
        }
        for (id, secret, _) in carried {
            match judge(new_key, &entries, &index, id)? {
                Judged::Fine { secret: back, .. } if back.expose() == secret.expose() => {}
                _ => return Err(SecretError::Damaged),
            }
        }
        Ok(())
    }

    /// Undoes what [`Vault::rewrite`] made before an error. The new
    /// entries go only once the old head stands again. Whether the old
    /// vault is the one on disk afterwards; `false` if the new head stood
    /// already and the backup could not be put back in its place.
    fn undo(&self, held: &VaultLock, made: &Made) -> bool {
        debug_assert!(held.is_for(&self.directory));
        if made.committed {
            let restored = !self.restore_fails()
                && made
                    .backup
                    .as_ref()
                    .is_some_and(|backup| fs::rename(backup, self.head_file()).is_ok());
            let _ = sync_directory(&self.directory);
            if !restored {
                // The new head stays, and with it its entries, and the
                // backup beside it: nothing of either is lost.
                return false;
            }
        } else if let Some(backup) = &made.backup {
            let _ = fs::remove_file(backup);
        }
        if let Some(head) = &made.head {
            let _ = fs::remove_file(head);
        }
        if let Some(entries) = &made.entries {
            remove_entries_directory(entries);
        }
        let _ = sync_directory(&self.directory);
        true
    }
}

/// Whether every way that stays brings what wrapping a new key for it
/// needs: the master password for its way, an answer to a new salt for
/// each hardware key. No answer for a way that is not among them.
fn needs_are_met(
    staying: &[&WayOnDisk],
    leaving: Option<&str>,
    proofs: &Proofs,
) -> Result<(), SecretError> {
    for way in staying {
        match way {
            WayOnDisk::MasterPassword { .. } => {
                if proofs.master.is_none() {
                    return Err(SecretError::MasterNeeded);
                }
            }
            WayOnDisk::HardwareKey {
                id,
                salt,
                relying_party,
                ..
            } => {
                if relying_party != RELYING_PARTY {
                    return Err(SecretError::Damaged);
                }
                let Some(answer) = proofs.keys.iter().find(|answer| answer.way == *id) else {
                    return Err(SecretError::KeysNeeded);
                };
                // The salt it was asked before: its old answer would wrap
                // the new key, and whoever kept that answer would open it.
                if hex(&answer.salt) == *salt {
                    return Err(SecretError::KeysNeeded);
                }
                if key_of_answer(&answer.answer).is_none() {
                    return Err(SecretError::Wrong);
                }
            }
        }
    }
    // The answer of the way that leaves may come along (whoever asked
    // asked every key); it is used for nothing.
    let unknown = proofs.keys.iter().any(|answer| {
        Some(answer.way.as_str()) != leaving
            && !staying
                .iter()
                .any(|way| way.kind() == WayKind::HardwareKey && way.id() == answer.way)
    });
    if unknown {
        return Err(SecretError::NoSuchWay);
    }
    Ok(())
}

/// Every way that stays, wrapping the new key: the master password under
/// a new salt, each hardware key under its answer to its new salt. Each
/// with the key it wraps under, for the proof from the disk.
fn wrapped_anew<'a>(
    staying: &[&WayOnDisk],
    proofs: &Proofs<'a>,
    new_key: &VaultKey,
    made: &mut Derivations<'a>,
    pins: &std::collections::BTreeMap<String, PinOnDisk>,
) -> Result<Vec<(WayOnDisk, VaultKey)>, SecretError> {
    let mut ways = Vec::with_capacity(staying.len());
    for way in staying {
        match way {
            WayOnDisk::MasterPassword { id, .. } => {
                let master = proofs.master.ok_or(SecretError::MasterNeeded)?;
                ways.push(password_way_as(id.clone(), master, new_key, FORMAT, made)?);
            }
            WayOnDisk::HardwareKey {
                id,
                name,
                credential,
                ..
            } => {
                let answer = proofs
                    .keys
                    .iter()
                    .find(|answer| answer.way == *id)
                    .ok_or(SecretError::KeysNeeded)?;
                let own = key_of_answer(&answer.answer).ok_or(SecretError::Wrong)?;
                // The credential stays the one the key made, and with it
                // what the key granted for its PIN then, as the vault keeps
                // it under its key (`way_pins`). The word in the head is not
                // asked: whoever wrote "bound" there does not get it made
                // genuine by a new key (review of 25 December 2026, VH-M2).
                let pin = pins.get(id).copied();
                let wrapped = seal(
                    &own,
                    new_key.as_slice(),
                    key_way_bound_to(id, pin, FORMAT).as_bytes(),
                )?;
                ways.push((
                    WayOnDisk::HardwareKey {
                        id: id.clone(),
                        name: name.clone(),
                        relying_party: RELYING_PARTY.to_owned(),
                        credential: credential.clone(),
                        salt: hex(&answer.salt),
                        wrapped,
                        pin,
                    },
                    own,
                ));
            }
        }
    }
    Ok(ways)
}

/// Every secret of a vault of format 2, opened under its key, numbered
/// for the index; and the last number. Every file under the name of a
/// secret has to open: one that does not stops the takeover before
/// anything is written, so that none is lost.
fn second_format_secrets(
    key: &VaultKey,
    entries: &Path,
) -> Result<(Vec<Carried>, u64), SecretError> {
    let listing = match fs::read_dir(entries) {
        Ok(listing) => listing,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok((Vec::new(), 0)),
        Err(error) => return Err(error.into()),
    };
    let mut ids = Vec::new();
    for found in listing {
        let found = found?;
        if let Some(id) = found.file_name().to_str().and_then(SecretId::of_file) {
            ids.push(id);
        }
    }
    ids.sort();
    let mut carried = Vec::with_capacity(ids.len());
    let mut next = 0;
    for id in ids {
        let text =
            read_small(&entries.join(id.file_name()), MAX_FILE)?.ok_or(SecretError::Damaged)?;
        let entry: Entry = serde_json::from_str(&text).map_err(|_| SecretError::Damaged)?;
        if entry.id != id.as_str() {
            return Err(SecretError::Damaged);
        }
        let sealed = Sealed {
            nonce: entry.nonce,
            sealed: entry.sealed,
        };
        let secret = open(key, &sealed, bound_to(&id).as_bytes()).ok_or(SecretError::Damaged)?;
        next += 1;
        carried.push((id, secret, next));
    }
    Ok((carried, next))
}

/// A head of format 3 for this key, directory of entries, ways and index.
fn new_head(
    key: &VaultKey,
    format: u32,
    entries: &str,
    ways: Vec<WayOnDisk>,
    index: &Index,
) -> Result<Head, SecretError> {
    let mut head = Head {
        format,
        entries: Some(entries.to_owned()),
        check: seal(key, CHECK, &check_bound_to(format, entries))?,
        ways,
        index: None,
    };
    head.index = Some(seal_index(key, &head, index)?);
    Ok(head)
}

/// The same head in format 4, under the same key: its proof and its index
/// sealed anew. The ways stay as they are wrapped.
fn raised(key: &VaultKey, head: &Head) -> Result<Head, SecretError> {
    let index = open_index(key, head)?;
    let mut raised = head.clone();
    raised.format = FOURTH_FORMAT;
    raised.check = seal(
        key,
        CHECK,
        &check_bound_to(FOURTH_FORMAT, head.entries_name()),
    )?;
    raised.index = Some(seal_index(key, &raised, &index)?);
    Ok(raised)
}

/// Whether a build that knows format 3 and not format 4 would take this
/// secret for something else ([`FOURTH_FORMAT`]).
fn needs_fourth_format(id: &SecretId, secret: &Secret) -> bool {
    id.as_str() == WAY_PINS || own::is_of_a_family(id) || (is_own(id) && secret.expose() == GONE)
}

/// A head of format 2 with one way, of this master password: what a vault
/// of the first format is moved over to.
fn second_head<'a>(
    key: &VaultKey,
    master: &'a Secret,
    made: &mut Derivations<'a>,
) -> Result<Head, SecretError> {
    Ok(Head {
        format: SECOND_FORMAT,
        entries: None,
        check: seal(key, CHECK, CHECK_BOUND_TO)?,
        ways: vec![password_way(master, key, SECOND_FORMAT, made)?.0],
        index: None,
    })
}

/// The index, sealed for this head.
fn seal_index(key: &VaultKey, head: &Head, index: &Index) -> Result<Sealed, SecretError> {
    let plain = serde_json::to_vec(index).map_err(|_| SecretError::Damaged)?;
    seal(
        key,
        &plain,
        &index_bound_to(head.entries_name(), &head.check),
    )
}

/// The index of a head of format 3, opened and checked.
fn open_index(key: &VaultKey, head: &Head) -> Result<Index, SecretError> {
    let sealed = head.index.as_ref().ok_or(SecretError::Damaged)?;
    let bound = index_bound_to(head.entries_name(), &head.check);
    let plain = open(key, sealed, &bound).ok_or(SecretError::Damaged)?;
    let index: Index = serde_json::from_slice(plain.expose()).map_err(|_| SecretError::Damaged)?;
    if !index.is_whole() {
        return Err(SecretError::Damaged);
    }
    Ok(index)
}

/// What one secret of a vault of format 3 is, by its index and its file.
fn judge(
    key: &VaultKey,
    entries: &Path,
    index: &Index,
    id: &SecretId,
) -> Result<Judged, SecretError> {
    // A note of a deletion while locked is written by whoever deletes
    // without the key; Mimir never deletes one of its own secrets so
    // ([`Vault::delete`]). For them a note counts for nothing: their file
    // is judged as if there were none.
    let noted = !is_own(id) && fs::symlink_metadata(entries.join(gone_note(id))).is_ok();
    // `None`: no file; `Some(None)`: a file that does not open as this
    // secret; else the secret with the number of its write.
    let found = match read_small(&entries.join(id.file_name()), MAX_FILE) {
        Ok(None) => None,
        Ok(Some(text)) => Some(opened_entry(key, id, &text)),
        Err(SecretError::Damaged) => Some(None),
        Err(error) => return Err(error),
    };
    let Some(listed) = index.find(id) else {
        return Ok(match found {
            None => Judged::Absent,
            // A deletion while locked that broke off between its note and
            // the file, after the index let the secret go.
            Some(_) if noted => Judged::Absent,
            Some(_) => Judged::Foreign,
        });
    };
    if listed.gone {
        return Ok(Judged::Absent);
    }
    if noted {
        return Ok(Judged::DeletedWhileLocked);
    }
    Ok(match found {
        // A first write that was begun. Its file may have been there: the
        // index says the same of a write whose last step failed. For one of
        // Mimir's own that nothing else tells of, like the marks of
        // isolation, that is `Missing`, or whoever deletes the file makes it
        // "never there" (finding L3 of the review of `ea61f7d0`; the table
        // says which, `own::WhenBegun`).
        None if listed.version == 0 && !own::begun_is_missing(id) => Judged::Absent,
        None => Judged::Missing,
        Some(None) => Judged::Foreign,
        Some(Some((secret, version))) => {
            let named = version == listed.version && version > 0;
            if named || listed.pending == Some(version) {
                Judged::Fine { secret, version }
            } else if version < listed.version.max(listed.pending.unwrap_or(0)) {
                Judged::RolledBack
            } else {
                Judged::Foreign
            }
        }
    })
}

/// What a read of the secret `id` of a vault of format 3 gives, by what
/// [`judge`] found: the one place that decides between "not there" and
/// "damaged".
///
/// A secret the sealed index lists and whose file is gone (`Missing`), or
/// that a note says was deleted while the vault was locked, is not there
/// for a secret of the user's: the page of the vault names it, and the user
/// types it anew. For one of [`OWN_SECRETS`] it is damaged: Mimir would
/// otherwise make it anew and lose, without a word, what it protected (the
/// seals over rights entries, the user's dangerous patterns, what the
/// record sealed).
fn handed_out(id: &SecretId, judged: Judged) -> Result<Option<Secret>, SecretError> {
    match judged {
        Judged::Fine { secret, .. } => Ok(Some(secret)),
        Judged::Absent => Ok(None),
        Judged::Missing | Judged::DeletedWhileLocked if is_own(id) => Err(SecretError::Damaged),
        Judged::Missing | Judged::DeletedWhileLocked => Ok(None),
        Judged::RolledBack | Judged::Foreign => Err(SecretError::Damaged),
    }
}

/// The secret in the text of an entry of format 3, and the number of its
/// write; `None` if it does not open as this secret under this key.
fn opened_entry(key: &VaultKey, id: &SecretId, text: &str) -> Option<(Secret, u64)> {
    let entry: Entry = serde_json::from_str(text).ok()?;
    if entry.id != id.as_str() {
        return None;
    }
    let version = entry.version?;
    let sealed = Sealed {
        nonce: entry.nonce,
        sealed: entry.sealed,
    };
    let secret = open(key, &sealed, entry_bound_to(id, version).as_bytes())?;
    Some((secret, version))
}

/// Takes into the index what crashes and deletions while locked left
/// behind: a write that was begun takes the number its file has, one that
/// never got to its file goes (but for what [`judge`] calls missing then);
/// a deletion that was begun is finished; a secret with a note of a deletion while locked goes. Says whether the
/// index changed, and the notes that may go once it is written. A note for
/// one of [`OWN_SECRETS`] is left as it is and changes nothing.
fn settle(
    key: &VaultKey,
    entries: &Path,
    index: &mut Index,
) -> Result<(bool, Vec<String>), SecretError> {
    let mut changed = false;
    let mut notes = Vec::new();
    if let Ok(listing) = fs::read_dir(entries) {
        for found in listing.flatten() {
            let name = found.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            let Some(id) = of_gone_note(name) else {
                continue;
            };
            // Mimir never writes such a note for one of its own secrets:
            // it takes away neither the file nor the place in the index
            // ([`judge`] does not read it either).
            if is_own(&id) {
                continue;
            }
            if found.file_type().is_ok_and(|kind| kind.is_file()) {
                remove_entry_file(&entries.join(id.file_name()), entries)?;
                index.drop_id(&id);
                notes.push(name.to_owned());
                changed = true;
            }
        }
    }
    let open_writes: Vec<SecretId> = index
        .listed
        .iter()
        .filter(|listed| listed.pending.is_some() || listed.gone)
        .filter_map(|listed| SecretId::new(&listed.id))
        .collect();
    for id in open_writes {
        let Some(listed) = index.find(&id).cloned() else {
            continue;
        };
        if listed.gone {
            remove_entry_file(&entries.join(id.file_name()), entries)?;
            index.drop_id(&id);
            changed = true;
            continue;
        }
        match judge(key, entries, index, &id)? {
            Judged::Fine { version, .. } => {
                index.set(Listed {
                    version,
                    pending: None,
                    ..listed
                });
                changed = true;
            }
            Judged::Absent => {
                index.drop_id(&id);
                changed = true;
            }
            // Something is wrong with it: left as it is, for the findings
            // to name.
            _ => {}
        }
    }
    Ok((changed, notes))
}

/// Removes the file of an entry, if it is there, and has the directory
/// keep that. Whether there was one.
fn remove_entry_file(file: &Path, entries: &Path) -> Result<bool, SecretError> {
    match fs::remove_file(file) {
        Ok(()) => {
            let _ = sync_directory(entries);
            Ok(true)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

/// Removes a directory of entries: what the vault wrote in it, and then
/// the directory if it is empty. A link is no such directory.
fn remove_entries_directory(entries: &Path) {
    let is_directory = fs::symlink_metadata(entries).is_ok_and(|found| found.file_type().is_dir());
    if is_directory {
        sweep(entries, names_an_entry);
        let _ = fs::remove_dir(entries);
    }
}

/// The note of a secret deleted while the vault was locked.
fn gone_note(id: &SecretId) -> String {
    format!("{}{GONE_ENDING}", id.as_str().replace('/', "."))
}

/// The secret a note of a deletion is for; `None` for any other name.
fn of_gone_note(name: &str) -> Option<SecretId> {
    SecretId::new(&name.strip_suffix(GONE_ENDING)?.replace('.', "/"))
}

/// Before a write of the secret `id`: no note of a deletion stands beside
/// it. One that does would take the new write for a secret deleted while
/// locked: [`judge`] would hide it, and the next [`settle`] would remove
/// its file (finding L2 of the second review). Whatever stands under the
/// name of the note once the index is settled was taken in already (its
/// removal failed then) or is no note Mimir wrote (no file): it is removed
/// now, and if anything stays there the write is refused, before anything
/// of it is written. For one of [`OWN_SECRETS`] a note counts for nothing,
/// and nothing is looked at.
fn no_note_stands(entries: &Path, id: &SecretId) -> Result<(), SecretError> {
    if is_own(id) {
        return Ok(());
    }
    let note = entries.join(gone_note(id));
    if fs::symlink_metadata(&note).is_err() {
        return Ok(());
    }
    if fs::remove_file(&note).is_ok() {
        let _ = sync_directory(entries);
    }
    match fs::symlink_metadata(&note) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        _ => Err(SecretError::Io("AlreadyExists".to_owned())),
    }
}

/// Writes a note: an empty file for its owner alone, kept by the disk.
fn write_note(file: &Path) -> Result<(), SecretError> {
    crate::writing::file(|| write_note_uncounted(file))
}

fn write_note_uncounted(file: &Path) -> Result<(), SecretError> {
    let note = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(file)?;
    note.sync_all()?;
    Ok(())
}

/// Removes the notes of deletions, once the index without their secrets
/// stands. One that does not go is no error here: the next write of its
/// secret removes it or is refused (`no_note_stands`).
fn remove_notes(entries: &Path, notes: &[String]) {
    for note in notes {
        let _ = fs::remove_file(entries.join(note));
    }
    if !notes.is_empty() {
        let _ = sync_directory(entries);
    }
}

/// HMAC-SHA-256 (RFC 2104) of `message` under `key`, which has at most
/// the 64 bytes of a block of SHA-256. Also the HKDF of the sealed record
/// (`crate::record_seal`), so that there is one HMAC in Mimir, tested
/// against RFC 4231.
pub(crate) fn hmac_sha256(key: &[u8], message: &[u8]) -> Zeroizing<[u8; KEY_LENGTH]> {
    let mut made = Zeroizing::new([0u8; KEY_LENGTH]);
    hmac_sha256_into(key, message, &mut made);
    made
}

/// [`hmac_sha256`], written into the place where it stays: for a key that
/// is made by it ([`Vault::purpose_key`]).
fn hmac_sha256_into(key: &[u8], message: &[u8], made: &mut [u8; KEY_LENGTH]) {
    const BLOCK: usize = 64;
    let mut block = Zeroizing::new([0u8; BLOCK]);
    if key.len() > BLOCK {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let inner_pad = Zeroizing::new((*block).map(|byte| byte ^ 0x36));
    let outer_pad = Zeroizing::new((*block).map(|byte| byte ^ 0x5c));
    let mut inner = Sha256::new();
    inner.update(inner_pad.as_slice());
    inner.update(message);
    let inner = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(outer_pad.as_slice());
    outer.update(inner.as_slice());
    made.copy_from_slice(outer.finalize().as_slice());
}

/// An export file as it is written. Everything but `sealed` is in clear,
/// and all of it is bound to `sealed`.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportFile {
    magic: String,
    format: u32,
    /// Always "argon2id".
    key_from: String,
    memory_kib: u32,
    passes: u32,
    lanes: u32,
    salt: String,
    nonce: String,
    sealed: String,
}

/// What the sealed part of an export is bound to: everything that stands
/// in clear beside it but the nonce, which the cipher binds itself.
fn export_bound_to(file: &ExportFile) -> String {
    let ExportFile {
        magic,
        format,
        key_from,
        memory_kib,
        passes,
        lanes,
        salt,
        ..
    } = file;
    format!(
        "{EXPORT_BOUND_TO}\0{magic}\0{format}\0{key_from}\0{memory_kib}\0{passes}\0{lanes}\0{salt}"
    )
}

/// The one rule for what may leave the vault in an export, and come into
/// it from one (`docs/SPEC.md`, "Export und Import"): the passwords and
/// passphrases of SSH profiles, under the name the core gives them
/// (`ssh/<id of the profile>/login` or `…/jump`), and nothing else. The
/// secret parts of Mimir's SSH keys (`ssh-key/…`) never leave the vault:
/// the specification forbids exporting a private key. A name of any other
/// form is not exported either, so a secret that comes one day is kept in
/// the vault until the specification says otherwise.
///
/// [`Vault::export_to`] writes only what this allows, [`read_export`]
/// leaves out of what it opens whatever this does not allow (an export of
/// an older build may hold a key's seed: it is not planted here), and the
/// core counts the kept secrets the page shows by the same rule.
pub fn may_leave_in_export(id: &SecretId) -> bool {
    crate::askpass::profile_secret(id).is_some()
}

/// The secrets of an export file, opened. Printing it shows the names and
/// never a secret.
pub struct Exported {
    entries: Vec<(SecretId, Secret)>,
}

impl Exported {
    /// The names of the secrets, sorted.
    pub fn ids(&self) -> Vec<SecretId> {
        let mut ids: Vec<SecretId> = self.entries.iter().map(|(id, _)| id.clone()).collect();
        ids.sort();
        ids
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

impl fmt::Debug for Exported {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Exported")
            .field("ids", &self.ids())
            .finish()
    }
}

/// What an import of an export would do to the open vault, by name.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ImportPlan {
    /// Names the vault does not have: they are added.
    pub new: Vec<SecretId>,
    /// Names the vault has with the same value: nothing changes.
    pub same: Vec<SecretId>,
    /// Names the vault has with another value: kept, unless the user
    /// chose to replace them one by one.
    pub conflicts: Vec<SecretId>,
}

/// What an import did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Imported {
    pub added: usize,
    pub replaced: usize,
    /// Conflicts that were not chosen for replacing.
    pub kept: usize,
    /// Secrets that were in the vault with the same value already.
    pub same: usize,
}

impl Vault {
    /// Writes every secret of the open vault that may leave it
    /// ([`may_leave_in_export`]: those of SSH profiles, never a part of an
    /// SSH key) into a new file at `file`, sealed under a key that Argon2id
    /// makes from `passphrase` with the work the vault asks for. Returns
    /// how many secrets were written.
    ///
    /// Refused: a locked vault ([`SecretError::Locked`]), a passphrase
    /// shorter than a master password may be ([`SecretError::WeakPassphrase`]),
    /// a path that is no place for it ([`SecretError::NoPlace`]: not
    /// absolute, no directory, a directory anybody may write to, or the
    /// vault's own), and anything at the path already
    /// ([`SecretError::FileThere`]): an export never writes over a file.
    /// The new file is for its owner alone (0600).
    ///
    /// Whether the user may export, and has proved that the vault is
    /// theirs, is for whoever calls this to make sure of first.
    pub fn export_to(&self, file: &Path, passphrase: &Secret) -> Result<usize, SecretError> {
        self.may_export_to(file, passphrase)?;
        let mut entries = Vec::new();
        for id in self.kept()?.into_iter().filter(may_leave_in_export) {
            if let Some(secret) = self.get(&id)? {
                entries.push((id, secret));
            }
        }
        let plain = plain_of(&entries)?;
        let salt = random::<SALT_LENGTH>()?;
        let own = key_from(passphrase, &salt, MEMORY_KIB, PASSES, LANES)?;
        let mut written = ExportFile {
            magic: EXPORT_MAGIC.to_owned(),
            format: EXPORT_FORMAT,
            key_from: "argon2id".to_owned(),
            memory_kib: MEMORY_KIB,
            passes: PASSES,
            lanes: LANES,
            salt: hex(&salt),
            nonce: String::new(),
            sealed: String::new(),
        };
        let bound = export_bound_to(&written);
        let Sealed { nonce, sealed } = seal(&own, &plain, bound.as_bytes())?;
        written.nonce = nonce;
        written.sealed = sealed;
        write_once(file, &as_text(&written)?)?;
        Ok(entries.len())
    }

    /// Whether [`Vault::export_to`] would write this export, judged without
    /// writing anything: the vault is open, the passphrase long enough,
    /// the place one for an export and nothing there yet.
    pub fn may_export_to(&self, file: &Path, passphrase: &Secret) -> Result<(), SecretError> {
        self.used_open()?;
        if characters(passphrase) < MIN_MASTER {
            return Err(SecretError::WeakPassphrase);
        }
        self.place_for_export(file)
    }

    /// Whether an export may be written at `file`.
    fn place_for_export(&self, file: &Path) -> Result<(), SecretError> {
        if !file.is_absolute() || file.file_name().is_none() {
            return Err(SecretError::NoPlace);
        }
        let parent = file.parent().ok_or(SecretError::NoPlace)?;
        let found = fs::metadata(parent).map_err(|_| SecretError::NoPlace)?;
        // A directory anybody may write to (such as /tmp) is no place for
        // the vault, sealed or not: somebody else could put something in
        // its place or watch it come.
        if !found.is_dir() || found.permissions().mode() & 0o002 != 0 {
            return Err(SecretError::NoPlace);
        }
        let parent = fs::canonicalize(parent).map_err(|_| SecretError::NoPlace)?;
        let own = fs::canonicalize(&self.directory).unwrap_or_else(|_| self.directory.clone());
        if parent.starts_with(&own) {
            return Err(SecretError::NoPlace);
        }
        // Whatever stands there, a link too, stays as it is.
        if fs::symlink_metadata(file).is_ok() {
            return Err(SecretError::FileThere);
        }
        Ok(())
    }

    /// What an import of `exported` would do to the open vault. Changes
    /// nothing.
    pub fn plan_import(&self, exported: &Exported) -> Result<ImportPlan, SecretError> {
        self.used_open()?;
        let mut plan = ImportPlan::default();
        // [`read_export`] has left out what may not come in already; the
        // rule is kept here as well, where an import decides.
        let allowed = exported
            .entries
            .iter()
            .filter(|(id, _)| may_leave_in_export(id));
        for (id, secret) in allowed {
            match self.get(id)? {
                None => plan.new.push(id.clone()),
                Some(there) if there.expose() == secret.expose() => plan.same.push(id.clone()),
                Some(_) => plan.conflicts.push(id.clone()),
            }
        }
        plan.new.sort();
        plan.same.sort();
        plan.conflicts.sort();
        Ok(plan)
    }

    /// Imports `exported` into the open vault: what is new is added, a
    /// secret of another value is replaced only if its name is in
    /// `replace`, and kept otherwise. A name in `replace` that is no
    /// conflict changes nothing.
    pub fn import(
        &self,
        exported: &Exported,
        replace: &[SecretId],
    ) -> Result<Imported, SecretError> {
        let plan = self.plan_import(exported)?;
        let mut done = Imported {
            same: plan.same.len(),
            ..Imported::default()
        };
        for (id, secret) in &exported.entries {
            if plan.new.contains(id) {
                self.put(id, secret)?;
                done.added += 1;
            } else if plan.conflicts.contains(id) {
                if replace.contains(id) {
                    self.put(id, secret)?;
                    done.replaced += 1;
                } else {
                    done.kept += 1;
                }
            }
        }
        Ok(done)
    }
}

/// Opens the export file at `file` with its passphrase. A passphrase that
/// does not open it is [`SecretError::Wrong`]; a file that is no export,
/// or asks for less work than the vault or for more than the limits, is
/// [`SecretError::Damaged`].
pub fn read_export(file: &Path, passphrase: &Secret) -> Result<Exported, SecretError> {
    let opened = File::open(file)?;
    let mut text = String::new();
    match opened.take(MAX_EXPORT_FILE + 1).read_to_string(&mut text) {
        Ok(read) if read as u64 <= MAX_EXPORT_FILE => {}
        _ => return Err(SecretError::Damaged),
    }
    let written: ExportFile = serde_json::from_str(&text).map_err(|_| SecretError::Damaged)?;
    let salt = unhex(&written.salt).ok_or(SecretError::Damaged)?;
    if written.magic != EXPORT_MAGIC
        || written.format != EXPORT_FORMAT
        || written.key_from != "argon2id"
        || !work_is_trusted(written.memory_kib, written.passes, written.lanes)
        || salt.len() != SALT_LENGTH
    {
        return Err(SecretError::Damaged);
    }
    let own = key_from(
        passphrase,
        &salt,
        written.memory_kib,
        written.passes,
        written.lanes,
    )?;
    let sealed = Sealed {
        nonce: written.nonce.clone(),
        sealed: written.sealed.clone(),
    };
    // The wrong passphrase, or a byte changed anywhere: nothing tells the
    // two apart, and the answer does not guess.
    let bound = export_bound_to(&written);
    let plain = open(&own, &sealed, bound.as_bytes()).ok_or(SecretError::Wrong)?;
    let mut entries = entries_of(plain.expose()).ok_or(SecretError::Damaged)?;
    // What may not leave a vault does not come into one either: an export
    // of an older build may hold the seed of an SSH key, and that is not
    // planted in this vault, not even shown as something to import.
    entries.retain(|(id, _)| may_leave_in_export(id));
    Ok(Exported { entries })
}

/// The sealed part of an export, open: the number of secrets, then each
/// with the length of its name, the name, the length of the secret and
/// the secret, every length big-endian.
fn plain_of(entries: &[(SecretId, Secret)]) -> Result<Zeroizing<Vec<u8>>, SecretError> {
    let size = 4 + entries
        .iter()
        .map(|(id, secret)| 6 + id.as_str().len() + secret.expose().len())
        .sum::<usize>();
    if entries.len() > MAX_EXPORT_ENTRIES || size > MAX_EXPORT_PLAIN {
        return Err(SecretError::TooLarge);
    }
    let count = u32::try_from(entries.len()).map_err(|_| SecretError::TooLarge)?;
    // Room for all of it at once: a buffer that grew would leave copies of
    // secrets behind that nobody wipes.
    let mut plain = Zeroizing::new(Vec::with_capacity(size));
    plain.extend_from_slice(&count.to_be_bytes());
    for (id, secret) in entries {
        let name = u16::try_from(id.as_str().len()).map_err(|_| SecretError::TooLarge)?;
        let length = u32::try_from(secret.expose().len()).map_err(|_| SecretError::TooLarge)?;
        plain.extend_from_slice(&name.to_be_bytes());
        plain.extend_from_slice(id.as_str().as_bytes());
        plain.extend_from_slice(&length.to_be_bytes());
        plain.extend_from_slice(secret.expose());
    }
    Ok(plain)
}

/// The secrets of an open export; `None` for anything that is not what
/// [`plain_of`] writes: a name that is none, a secret too large, a name
/// twice, a byte left over.
fn entries_of(plain: &[u8]) -> Option<Vec<(SecretId, Secret)>> {
    let mut rest = plain;
    let count = u32::from_be_bytes(take(&mut rest, 4)?.try_into().ok()?);
    let count = usize::try_from(count).ok()?;
    if count > MAX_EXPORT_ENTRIES {
        return None;
    }
    let mut entries: Vec<(SecretId, Secret)> = Vec::with_capacity(count);
    for _ in 0..count {
        let name = u16::from_be_bytes(take(&mut rest, 2)?.try_into().ok()?);
        let name = std::str::from_utf8(take(&mut rest, usize::from(name))?).ok()?;
        let id = SecretId::new(name)?;
        let length = u32::from_be_bytes(take(&mut rest, 4)?.try_into().ok()?);
        let length = usize::try_from(length).ok()?;
        if length > MAX_SECRET || entries.iter().any(|(known, _)| *known == id) {
            return None;
        }
        let secret = Secret::new(take(&mut rest, length)?.to_vec());
        entries.push((id, secret));
    }
    rest.is_empty().then_some(entries)
}

/// The next `count` bytes, and `rest` moved past them.
fn take<'a>(rest: &mut &'a [u8], count: usize) -> Option<&'a [u8]> {
    if rest.len() < count {
        return None;
    }
    let (taken, left) = rest.split_at(count);
    *rest = left;
    Some(taken)
}

/// How many characters a typed secret has: as text, or as bytes if it is
/// none.
fn characters(secret: &Secret) -> usize {
    let bytes = secret.expose();
    std::str::from_utf8(bytes).map_or(bytes.len(), |text| text.chars().count())
}

/// Writes a file that must not be there yet, for its owner alone. If the
/// writing fails, the file that was begun is removed again: an export is
/// there whole or not at all.
fn write_once(file: &Path, text: &str) -> Result<(), SecretError> {
    crate::writing::file(|| write_once_uncounted(file, text))
}

fn write_once_uncounted(file: &Path, text: &str) -> Result<(), SecretError> {
    let mut made = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(file)
        .map_err(|error| match error.kind() {
            io::ErrorKind::AlreadyExists => SecretError::FileThere,
            _ => error.into(),
        })?;
    let written = made
        .write_all(text.as_bytes())
        .and_then(|()| made.sync_all());
    if let Err(error) = written {
        drop(made);
        let _ = fs::remove_file(file);
        return Err(error.into());
    }
    if let Some(parent) = file.parent() {
        let _ = sync_directory(parent);
    }
    Ok(())
}

/// What a sealed secret is bound to: the format and its name.
fn bound_to(id: &SecretId) -> String {
    format!("{ENTRY_BOUND_TO}\0{}", id.as_str())
}

/// Whether the work a head asks of Argon2id is what this program trusts.
fn work_is_trusted(memory_kib: u32, passes: u32, lanes: u32) -> bool {
    (MEMORY_KIB..=MOST_MEMORY_KIB).contains(&memory_kib)
        && (PASSES..=MOST_PASSES).contains(&passes)
        && (LANES..=MOST_LANES).contains(&lanes)
}

/// The way of a master password to this key of the vault: a key made from
/// the master password with a salt of its own, and the key of the vault
/// wrapped under it.
/// Also the key the way wraps under. The key from the master password
/// comes from `made` ([`Derivations::fresh`]).
fn password_way<'a>(
    master: &'a Secret,
    key: &VaultKey,
    format: u32,
    made: &mut Derivations<'a>,
) -> Result<(WayOnDisk, VaultKey), SecretError> {
    let id = hex(&random::<8>()?);
    password_way_as(id, master, key, format, made)
}

/// The same under an id that is given: the way of a master password that
/// is wrapped anew is still that way. The salt is a new one every time.
fn password_way_as<'a>(
    id: String,
    master: &'a Secret,
    key: &VaultKey,
    format: u32,
    made: &mut Derivations<'a>,
) -> Result<(WayOnDisk, VaultKey), SecretError> {
    if characters(master) < MIN_MASTER {
        return Err(SecretError::WeakMasterPassword);
    }
    let (salt, own) = made.fresh(master)?;
    let way = WayOnDisk::MasterPassword {
        wrapped: seal(
            &own,
            key.as_slice(),
            way_bound_to(&id, WayKind::MasterPassword, format).as_bytes(),
        )?,
        id,
        key_from: "argon2id".to_owned(),
        memory_kib: MEMORY_KIB,
        passes: PASSES,
        lanes: LANES,
        salt: hex(&salt),
    };
    Ok((way, own))
}

/// The key a way wraps with, from what a hardware key answered: exactly
/// as many bytes as a key has, or it is no answer.
fn key_of_answer(answer: &Secret) -> Option<VaultKey> {
    VaultKey::from_slice(answer.expose())
}

/// The key of the vault out of a way's wrapping, if `own` is the key of
/// that way and what comes out is the key the head was made with.
fn unwrapped(own: &VaultKey, wrapped: &Sealed, bound_to: &str, head: &Head) -> Option<VaultKey> {
    let inner = open(own, wrapped, bound_to.as_bytes())?;
    let key = VaultKey::from_slice(inner.expose())?;
    let proof = open(&key, &head.check, &head.check_bound_to())?;
    (proof.expose() == CHECK).then_some(key)
}

/// The key of a vault in the first format as its master password makes
/// it: what opening such a vault does, and nothing written.
fn first_key<'a>(
    first: &FirstHead,
    master: &'a Secret,
    made: &mut Derivations<'a>,
) -> Result<VaultKey, SecretError> {
    let salt = unhex(&first.salt).ok_or(SecretError::Damaged)?;
    if first.format != FIRST_FORMAT
        || first.key_from != "argon2id"
        || !work_is_trusted(first.memory_kib, first.passes, first.lanes)
        || salt.len() != SALT_LENGTH
    {
        return Err(SecretError::Damaged);
    }
    let key = made.key(master, &salt, first.memory_kib, first.passes, first.lanes)?;
    match open(&key, &first.check, FIRST_CHECK_BOUND_TO) {
        Some(check) if check.expose() == CHECK => Ok(key),
        _ => Err(SecretError::Wrong),
    }
}

/// The key of the vault as a master password unwraps it, and the place
/// among the ways of the one that opened: what opening does, and nothing
/// written or kept.
///
/// A vault without the way of a master password makes a key from what was
/// typed all the same, and throws it away: how long the answer takes does
/// not say what the vault hangs on.
/// Whether the head has a way of a master password, so that a master
/// password typed for it is a guess worth counting.
fn has_master_way(head: &Head) -> bool {
    head.ways
        .iter()
        .any(|way| matches!(way, WayOnDisk::MasterPassword { .. }))
}

fn key_by_master<'a>(
    head: &Head,
    master: &'a Secret,
    made: &mut Derivations<'a>,
) -> Result<(VaultKey, usize), SecretError> {
    let mut asked = false;
    for (at, way) in head.ways.iter().enumerate() {
        let WayOnDisk::MasterPassword {
            id,
            key_from: made_by,
            memory_kib,
            passes,
            lanes,
            salt,
            wrapped,
        } = way
        else {
            continue;
        };
        let salt = unhex(salt).ok_or(SecretError::Damaged)?;
        // Less work than this program sets makes guessing cheap; much
        // more is a file that wants the machine's memory.
        if made_by != "argon2id"
            || !work_is_trusted(*memory_kib, *passes, *lanes)
            || salt.len() != SALT_LENGTH
        {
            return Err(SecretError::Damaged);
        }
        asked = true;
        let own = made.key(master, &salt, *memory_kib, *passes, *lanes)?;
        let bound_to = way_bound_to(id, WayKind::MasterPassword, head.format);
        if let Some(key) = unwrapped(&own, wrapped, &bound_to, head) {
            return Ok((key, at));
        }
    }
    if !asked {
        made.key(master, &[0; SALT_LENGTH], MEMORY_KIB, PASSES, LANES)?;
    }
    // No way of a master password opens with this one: the wrong master
    // password is what that nearly always is.
    Err(SecretError::Wrong)
}

/// The key of the vault as the answer of a hardware key unwraps it by
/// this way: what opening with a key does, and nothing written or kept.
fn key_by_answer(head: &Head, way: &str, answer: &Secret) -> Result<VaultKey, SecretError> {
    let Some(known) = head
        .ways
        .iter()
        .find(|known| known.kind() == WayKind::HardwareKey && known.id() == way)
    else {
        return Err(SecretError::NoSuchWay);
    };
    // Only Mimir's own relying party is ever asked: a head that names
    // another was written by somebody else.
    if let WayOnDisk::HardwareKey { relying_party, .. } = known {
        if relying_party != RELYING_PARTY {
            return Err(SecretError::Damaged);
        }
    }
    let Some(own) = key_of_answer(answer) else {
        return Err(SecretError::Wrong);
    };
    let bound_to = known.bound_to(head.format);
    unwrapped(&own, known.wrapped(), &bound_to, head).ok_or(SecretError::Wrong)
}

/// The key of the vault from the master password.
///
/// Argon2id works in memory of Mimir's own ([`WorkMemory`]), which is wiped
/// before it is freed, and writes the key into the place where it stays
/// (finding V-M1 of the audit of 25 December 2026).
fn key_from(
    master: &Secret,
    salt: &[u8],
    memory_kib: u32,
    passes: u32,
    lanes: u32,
) -> Result<VaultKey, SecretError> {
    let params = Params::new(memory_kib, passes, lanes, Some(KEY_LENGTH))
        .map_err(|_| SecretError::Damaged)?;
    let mut work = WorkMemory::new(params.block_count())?;
    let argon2id = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    VaultKey::filled(|key| {
        argon2id
            .hash_password_into_with_memory(master.expose(), salt, key, work.blocks())
            .map_err(|_| SecretError::Io("OutOfMemory".to_owned()))
    })
}

/// Seals `plain` under a new random nonce, bound to `bound_to`.
fn seal(key: &VaultKey, plain: &[u8], bound_to: &[u8]) -> Result<Sealed, SecretError> {
    let nonce = random::<NONCE_LENGTH>()?;
    // The cipher takes the key by reference and wipes its own state.
    let cipher =
        XChaCha20Poly1305::new_from_slice(key.as_slice()).map_err(|_| SecretError::Damaged)?;
    let payload = Payload {
        msg: plain,
        aad: bound_to,
    };
    let sealed = cipher
        .encrypt(&XNonce::from(nonce), payload)
        .map_err(|_| SecretError::Damaged)?;
    Ok(Sealed {
        nonce: hex(&nonce),
        sealed: hex(&sealed),
    })
}

/// Opens what was sealed for `bound_to`. `None` for anything else: the
/// wrong key, another binding, a changed byte, a file that is no hex.
fn open(key: &VaultKey, sealed: &Sealed, bound_to: &[u8]) -> Option<Secret> {
    let nonce: [u8; NONCE_LENGTH] = unhex(&sealed.nonce)?.try_into().ok()?;
    let bytes = unhex(&sealed.sealed)?;
    let cipher = XChaCha20Poly1305::new_from_slice(key.as_slice()).ok()?;
    let payload = Payload {
        msg: &bytes,
        aad: bound_to,
    };
    cipher
        .decrypt(&XNonce::from(nonce), payload)
        .ok()
        .map(Secret::new)
}

/// Random bytes from the system: for salts, nonces and names, which are
/// no secrets. A key is filled where it stays ([`VaultKey::random`]).
pub(crate) fn random<const N: usize>() -> Result<[u8; N], SecretError> {
    let mut bytes = [0u8; N];
    fill_random(&mut bytes)?;
    Ok(bytes)
}

/// Fills `bytes` with random bytes from the system: `getrandom(2)`, which
/// needs no file (it cannot run out of descriptors, and nothing can stand
/// in the place of a device) and waits until the system's source has been
/// seeded once (finding V-L6 of the audit of 25 December 2026). The one
/// place the vault, its seals and its markers take random bytes from.
pub(crate) fn fill_random(bytes: &mut [u8]) -> Result<(), SecretError> {
    use rustix::rand::{getrandom, GetRandomFlags};
    let mut filled = 0;
    while filled < bytes.len() {
        match getrandom(&mut bytes[filled..], GetRandomFlags::empty()) {
            // Nothing came and nothing failed: not a state to wait in.
            Ok(0) => return Err(SecretError::Io("UnexpectedEof".to_owned())),
            Ok(count) => filled += count,
            Err(failure) if failure == rustix::io::Errno::INTR => {}
            Err(failure) => return Err(io::Error::from(failure).into()),
        }
    }
    Ok(())
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push(char::from(DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    text
}

pub(crate) fn unhex(text: &str) -> Option<Vec<u8>> {
    let digit = |byte: u8| match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    };
    // Two digits a byte, and none left over.
    let (pairs, rest) = text.as_bytes().as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    pairs
        .iter()
        .map(|[high, low]| Some(digit(*high)? << 4 | digit(*low)?))
        .collect()
}

fn as_text<T: Serialize>(value: &T) -> Result<String, SecretError> {
    serde_json::to_string_pretty(value).map_err(|_| SecretError::Damaged)
}

/// A directory for its owner alone. One that is there is left as it is.
fn private_directory(directory: &Path) -> Result<(), SecretError> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)?;
    Ok(())
}

/// Why a hard link in the directory of the vault was not made: a file
/// system that makes none (`EPERM` on FAT and others, `EOPNOTSUPP`,
/// `ENOSYS`) is said as such (finding L7 of the second review); anything
/// else is a failure of the system. The head linked is the user's own, so
/// `EPERM` is not the kernel's guard against links to others' files.
fn hard_link_refusal(error: io::Error) -> SecretError {
    use rustix::io::Errno;
    let no_links = [Errno::PERM, Errno::OPNOTSUPP, Errno::NOSYS];
    match error.raw_os_error() {
        Some(code) if no_links.iter().any(|errno| errno.raw_os_error() == code) => {
            SecretError::NoHardLinks
        }
        _ => SecretError::from(error),
    }
}

/// Tells a directory to keep what was done to the names in it, so that it
/// lasts through a loss of power.
fn sync_directory(directory: &Path) -> io::Result<()> {
    File::open(directory)?.sync_all()
}

/// Removes the regular files in `directory` whose names `ours` takes for
/// names of the vault. A link is a link here, wherever it leads, and no
/// regular file; nothing below the directory is looked at. What cannot be
/// listed or removed stays: whoever calls this finds out by what is left.
fn sweep(directory: &Path, ours: impl Fn(&str) -> bool) {
    let Ok(listing) = fs::read_dir(directory) else {
        return;
    };
    for found in listing.flatten() {
        // The kind of the entry itself: asking this follows no link.
        let is_file = found.file_type().is_ok_and(|kind| kind.is_file());
        if is_file && found.file_name().to_str().is_some_and(&ours) {
            let _ = fs::remove_file(found.path());
        }
    }
}

/// Whether the vault could have written a file of this name among its
/// entries: a secret, or what a write of one that broke off left beside
/// it.
fn names_an_entry(name: &str) -> bool {
    SecretId::of_file(name).is_some()
        || of_gone_note(name).is_some()
        || beside(name, ".new")
            .is_some_and(|stem| SecretId::of_file(&format!("{stem}.json")).is_some())
}

/// Whether the vault could have written a file of this name beside its
/// head: a head that a write which broke off left there, or the backup of
/// a head that a new key which broke off left there.
fn names_beside_the_head(name: &str) -> bool {
    let head = HEAD.trim_end_matches(".json");
    beside(name, ".new") == Some(head)
        || beside(name, ".old") == Some(head)
        // A write of the count of wrong master passwords that broke off.
        || beside(name, ".new") == Some(ATTEMPTS_STEM)
}

/// What a file was to become that [`write_whole`] wrote beside its place
/// and did not get to move there (`.new`), or what a backup was the head
/// of (`.old`), without its ending: the name less a dot, sixteen digits of
/// hex and the ending. `None` for any other name.
fn beside<'a>(name: &'a str, ending: &str) -> Option<&'a str> {
    let (stem, random) = name.strip_suffix(ending)?.rsplit_once('.')?;
    let digit = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    (random.len() == 16 && random.bytes().all(digit)).then_some(stem)
}

/// The text of a file of the vault; `None` if there is no such file. A
/// file that is larger than `limit`, larger than any such file of the
/// vault, is not one.
fn read_small(file: &Path, limit: u64) -> Result<Option<String>, SecretError> {
    let opened = match File::open(file) {
        Ok(opened) => opened,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let mut text = String::new();
    match opened.take(limit + 1).read_to_string(&mut text) {
        Ok(read) if read as u64 <= limit => Ok(Some(text)),
        // Too large, or no text at all.
        _ => Err(SecretError::Damaged),
    }
}

/// Writes a file that must not be there yet.
fn write_new(file: &Path, text: &str) -> Result<(), SecretError> {
    crate::writing::file(|| write_new_uncounted(file, text))
}

fn write_new_uncounted(file: &Path, text: &str) -> Result<(), SecretError> {
    let mut made = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(file)
        .map_err(|error| match error.kind() {
            io::ErrorKind::AlreadyExists => SecretError::AlreadySetUp,
            _ => error.into(),
        })?;
    made.write_all(text.as_bytes())?;
    made.sync_all()?;
    Ok(())
}

/// Writes a file that must not be there yet, whole or not at all: beside
/// its place first, then given its name with a hard link, which the system
/// makes in one step and never over a file that is there (a rename would
/// replace one). What was written beside it goes either way.
///
/// On a file system that makes no hard links the file is written in its
/// place as before ([`write_new`]): a crash in that moment can leave a
/// file that was begun.
fn write_new_whole(file: &Path, text: &str) -> Result<(), SecretError> {
    crate::writing::file(|| write_new_whole_uncounted(file, text))
}

fn write_new_whole_uncounted(file: &Path, text: &str) -> Result<(), SecretError> {
    let beside = file.with_extension(format!("{}.new", hex(&random::<8>()?)));
    let written = (|| {
        let mut made = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&beside)?;
        made.write_all(text.as_bytes())?;
        made.sync_all()
    })();
    if let Err(error) = written {
        let _ = fs::remove_file(&beside);
        return Err(error.into());
    }
    let linked = fs::hard_link(&beside, file);
    let _ = fs::remove_file(&beside);
    match linked {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            Err(SecretError::AlreadySetUp)
        }
        Err(error) => match hard_link_refusal(error) {
            SecretError::NoHardLinks => write_new(file, text),
            other => Err(other),
        },
    }
}

/// Writes a file whole or not at all: beside its place first, then over
/// it.
fn write_whole(file: &Path, text: &str) -> Result<(), SecretError> {
    crate::writing::file(|| write_whole_uncounted(file, text))
}

fn write_whole_uncounted(file: &Path, text: &str) -> Result<(), SecretError> {
    let beside = file.with_extension(format!("{}.new", hex(&random::<8>()?)));
    let written = (|| {
        let mut made = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&beside)?;
        made.write_all(text.as_bytes())?;
        made.sync_all()?;
        fs::rename(&beside, file)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&beside);
    }
    written?;
    // The new name lasts through a loss of power only once the directory
    // keeps it. A directory that cannot be told to is no reason to call a
    // write failed that has happened.
    if let Some(directory) = file.parent() {
        let _ = sync_directory(directory);
    }
    Ok(())
}

#[cfg(test)]
mod faults {
    //! A crash at a chosen step, for tests: the run stops there as if the
    //! machine had gone off, and nothing is cleaned up.

    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Mutex, MutexGuard, PoisonError};

    /// What a test has called at a point of a turn.
    type Told = Mutex<Option<Box<dyn FnMut() + Send>>>;

    #[derive(Default)]
    pub(super) struct Fault {
        /// Called just before Argon2id runs.
        deriving: Told,
        /// Called after the keys of a round are made, before the lock.
        before_lock: Told,
        /// The step to stop at, counted from 1; 0 for none.
        at: AtomicUsize,
        steps: AtomicUsize,
        crashed: AtomicBool,
        /// The proof of a new key from the disk fails, and the backup of
        /// the old head cannot be put back: no crash, an error the run
        /// lives through.
        unproved: AtomicBool,
        /// The last step of the next write of a secret fails, as on a disk
        /// that is full by then.
        last_step: AtomicBool,
    }

    impl Fault {
        pub(super) fn fail_the_last_step(&self) {
            self.last_step.store(true, Ordering::SeqCst);
        }

        pub(super) fn last_step_fails(&self) -> bool {
            self.last_step.swap(false, Ordering::SeqCst)
        }

        /// From now on, stop at this step of the next writes.
        pub(super) fn stop_at(&self, step: usize) {
            self.steps.store(0, Ordering::SeqCst);
            self.crashed.store(false, Ordering::SeqCst);
            self.at.store(step, Ordering::SeqCst);
        }

        pub(super) fn stops_here(&self) -> bool {
            let step = self.steps.fetch_add(1, Ordering::SeqCst) + 1;
            let stops = self.at.load(Ordering::SeqCst) == step;
            if stops {
                self.crashed.store(true, Ordering::SeqCst);
            }
            stops
        }

        pub(super) fn crashed(&self) -> bool {
            self.crashed.load(Ordering::SeqCst)
        }

        /// From now on the next new key does not prove itself from the
        /// disk, and the old head cannot be put back.
        pub(super) fn leave_unproved(&self) {
            self.unproved.store(true, Ordering::SeqCst);
        }

        pub(super) fn proof_fails(&self) -> bool {
            self.unproved.load(Ordering::SeqCst)
        }

        pub(super) fn restore_fails(&self) -> bool {
            self.unproved.load(Ordering::SeqCst)
        }

        /// From now on `told` is called just before Argon2id makes a key
        /// from a master password for this vault (`Derivations`).
        pub(super) fn when_deriving(&self, told: impl FnMut() + Send + 'static) {
            *lock(&self.deriving) = Some(Box::new(told));
        }

        pub(super) fn while_deriving(&self) {
            if let Some(told) = lock(&self.deriving).as_mut() {
                told();
            }
        }

        /// From now on `told` is called in every round of
        /// `Vault::after_deriving`, after the keys are made and before the
        /// lock on the directory is taken.
        pub(super) fn when_before_lock(&self, told: impl FnMut() + Send + 'static) {
            *lock(&self.before_lock) = Some(Box::new(told));
        }

        pub(super) fn before_lock(&self) {
            if let Some(told) = lock(&self.before_lock).as_mut() {
                told();
            }
        }
    }

    fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
        mutex.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

mod change;

#[cfg(test)]
#[path = "secrets_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "secrets/head_swap_tests.rs"]
mod head_swap_tests;

#[cfg(test)]
#[path = "secrets/pin_bound_tests.rs"]
mod pin_bound_tests;

#[cfg(test)]
#[path = "secrets/low_tests.rs"]
mod low_tests;

#[cfg(test)]
#[path = "secrets/witness_tests.rs"]
mod witness_tests;

#[cfg(test)]
#[path = "secrets/only_way_tests.rs"]
mod only_way_tests;

#[cfg(test)]
#[path = "secrets/way_out_tests.rs"]
mod way_out_tests;

#[cfg(test)]
#[path = "secrets/one_turn_tests.rs"]
mod one_turn_tests;

#[cfg(test)]
#[path = "secrets/renewal_tests.rs"]
mod renewal_tests;

#[cfg(test)]
#[path = "secrets/apart_tests.rs"]
mod apart_tests;
