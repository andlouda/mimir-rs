//! Secrets: passwords, passphrases and keys of services, kept apart from
//! everything else the core stores.
//!
//! # One interface, several sources
//!
//! Whoever needs a secret asks a [`SecretSource`] for it by its name
//! ([`SecretId`]). The source of this machine is the [`Vault`]: a directory
//! with one sealed file for each secret. The system's keyring is to become
//! a second source; a profile names its source, and without a name the
//! local one counts.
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
//!   read it.
//! - **Nothing is guessed.** A file that does not open is damaged, and the
//!   answer says so. Why is not passed on: a reason could quote the file.
//! - Files are for their owner alone (0600 in a directory with 0700) and
//!   written whole or not at all.
//!
//! A secret is never written to a log, never part of a message of the
//! protocol except where the user types it, and does not show itself when
//! it is printed.

use std::fmt;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// The largest secret the vault takes, in bytes.
pub const MAX_SECRET: usize = 64 * 1024;
/// The fewest characters a master password may have.
pub const MIN_MASTER: usize = 12;
/// The longest name of a secret, in bytes.
pub const MAX_ID: usize = 200;

/// The work Argon2id does for a new vault: 64 MiB of memory, three passes,
/// one lane. An opened head may ask for more, up to the limits below, and
/// never for less.
const MEMORY_KIB: u32 = 64 * 1024;
const PASSES: u32 = 3;
const LANES: u32 = 1;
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
/// The format with a key of the vault's own and ways in that wrap it.
const FORMAT: u32 = 2;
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

    /// Keeps the secret under this name, in the place of what was there.
    fn put(&self, id: &SecretId, secret: &Secret) -> Result<(), SecretError>;

    /// Deletes the secret of this name. `false` if there was none.
    fn delete(&self, id: &SecretId) -> Result<bool, SecretError>;

    /// The names of the secrets that are kept, sorted.
    fn kept(&self) -> Result<Vec<SecretId>, SecretError>;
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
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Head {
    format: u32,
    check: Sealed,
    ways: Vec<WayOnDisk>,
}

/// A way in as it is written: how its key is made, and the key of the
/// vault wrapped under that key.
#[derive(Serialize, Deserialize)]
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
    },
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
                Self::HardwareKey { name, .. } => name.clone(),
            },
        }
    }
}

/// What the wrapped key of a way is bound to.
fn way_bound_to(id: &str, kind: WayKind) -> String {
    let kind = match kind {
        WayKind::MasterPassword => "master_password",
        WayKind::HardwareKey => "hardware_key",
    };
    format!("{WAY_BOUND_TO}\0{id}\0{kind}")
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
#[derive(Serialize, Deserialize)]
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
    nonce: String,
    sealed: String,
}

type VaultKey = Zeroizing<[u8; KEY_LENGTH]>;

/// The vault of this machine: a directory with a head and one sealed file
/// for each secret.
pub struct Vault {
    directory: PathBuf,
    key: Mutex<Option<VaultKey>>,
}

impl Vault {
    /// The vault in this directory. Nothing is read or made yet: a vault
    /// that nobody sets up leaves no trace.
    pub fn open(directory: &Path) -> Self {
        Self {
            directory: directory.to_owned(),
            key: Mutex::new(None),
        }
    }

    fn key(&self) -> MutexGuard<'_, Option<VaultKey>> {
        self.key.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn head_file(&self) -> PathBuf {
        self.directory.join(HEAD)
    }

    fn entries(&self) -> PathBuf {
        self.directory.join(ENTRIES)
    }

    fn entry_file(&self, id: &SecretId) -> PathBuf {
        self.entries().join(id.file_name())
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
        let Some(text) = read_small(&self.head_file())? else {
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
            FORMAT => {
                let head: Head = serde_json::from_str(&text).map_err(|_| SecretError::Damaged)?;
                if head.ways.is_empty() || head.ways.len() > MAX_WAYS {
                    return Err(SecretError::Damaged);
                }
                HeadOnDisk::Now(head)
            }
            _ => return Err(SecretError::Damaged),
        };
        Ok(Some(head))
    }

    /// The head of an open vault in the form that has ways.
    fn ways_to_change(&self) -> Result<(VaultKey, Head), SecretError> {
        let key = self.opened()?;
        match self.head()? {
            Some(HeadOnDisk::Now(head)) => Ok((key, head)),
            // An open vault was moved over when it was opened; if that
            // could not be written, nothing can be added to it either.
            Some(HeadOnDisk::First(_)) => Err(SecretError::Io("ReadOnlyFilesystem".to_owned())),
            None => Err(SecretError::NotSetUp),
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
            }]),
            Some(HeadOnDisk::Now(head)) => Ok(head.ways.iter().map(WayOnDisk::told).collect()),
        }
    }

    /// Makes the vault with this master password and leaves it open. A
    /// vault that is there is never made again: its secrets would be
    /// locked out for good.
    pub fn set_up(&self, master: &Secret) -> Result<(), SecretError> {
        if self.head_file().exists() {
            return Err(SecretError::AlreadySetUp);
        }
        let key: VaultKey = Zeroizing::new(random::<KEY_LENGTH>()?);
        let head = Head {
            format: FORMAT,
            check: seal(&key, CHECK, CHECK_BOUND_TO)?,
            ways: vec![password_way(master, &key)?],
        };
        private_directory(&self.directory)?;
        private_directory(&self.entries())?;
        // Made anew and never over a head that appeared in the meantime.
        write_new(&self.head_file(), &as_text(&head)?)?;
        *self.key() = Some(key);
        Ok(())
    }

    /// Opens the vault with its master password. A vault in the first
    /// format is moved over to the one with ways as it is opened; its
    /// secrets stay as they are.
    pub fn unlock(&self, master: &Secret) -> Result<(), SecretError> {
        match self.head()?.ok_or(SecretError::NotSetUp)? {
            HeadOnDisk::First(first) => {
                let salt = unhex(&first.salt).ok_or(SecretError::Damaged)?;
                if first.format != FIRST_FORMAT
                    || first.key_from != "argon2id"
                    || !work_is_trusted(first.memory_kib, first.passes, first.lanes)
                    || salt.len() != SALT_LENGTH
                {
                    return Err(SecretError::Damaged);
                }
                let key = key_from(master, &salt, first.memory_kib, first.passes, first.lanes)?;
                match open(&key, &first.check, FIRST_CHECK_BOUND_TO) {
                    Some(check) if check.expose() == CHECK => {}
                    _ => return Err(SecretError::Wrong),
                }
                // The key the secrets are sealed under stays the key of
                // the vault; the master password becomes one way to it.
                let head = Head {
                    format: FORMAT,
                    check: seal(&key, CHECK, CHECK_BOUND_TO)?,
                    ways: vec![password_way(master, &key)?],
                };
                // A vault that cannot be written is opened all the same,
                // as it is: it is moved over the next time.
                let _ = write_whole(&self.head_file(), &as_text(&head)?);
                *self.key() = Some(key);
                Ok(())
            }
            HeadOnDisk::Now(head) => {
                for way in &head.ways {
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
                    // Less work than this program sets makes guessing
                    // cheap; much more is a file that wants the machine's
                    // memory.
                    if made_by != "argon2id"
                        || !work_is_trusted(*memory_kib, *passes, *lanes)
                        || salt.len() != SALT_LENGTH
                    {
                        return Err(SecretError::Damaged);
                    }
                    let own = key_from(master, &salt, *memory_kib, *passes, *lanes)?;
                    let bound_to = way_bound_to(id, WayKind::MasterPassword);
                    if let Some(key) = unwrapped(&own, wrapped, &bound_to, &head.check) {
                        *self.key() = Some(key);
                        return Ok(());
                    }
                }
                // No way of a master password opens with this one: the
                // wrong master password is what that nearly always is.
                Err(SecretError::Wrong)
            }
        }
    }

    /// What the hardware key of this way has to be asked. No key of the
    /// vault is needed to know.
    pub fn key_question(&self, way: &str) -> Result<KeyQuestion, SecretError> {
        let Some(HeadOnDisk::Now(head)) = self.head()? else {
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
                    let credential = unhex(credential).ok_or(SecretError::Damaged)?;
                    let salt: [u8; KEY_LENGTH] = unhex(salt)
                        .and_then(|salt| salt.try_into().ok())
                        .ok_or(SecretError::Damaged)?;
                    if credential.is_empty() {
                        return Err(SecretError::Damaged);
                    }
                    return Ok(KeyQuestion {
                        relying_party: relying_party.clone(),
                        credential,
                        salt,
                    });
                }
            }
        }
        Err(SecretError::NoSuchWay)
    }

    /// Opens the vault with what the hardware key of this way answered.
    pub fn unlock_with_key(&self, way: &str, answer: &Secret) -> Result<(), SecretError> {
        let Some(HeadOnDisk::Now(head)) = self.head()? else {
            return Err(SecretError::NoSuchWay);
        };
        let Some(known) = head
            .ways
            .iter()
            .find(|known| known.kind() == WayKind::HardwareKey && known.id() == way)
        else {
            return Err(SecretError::NoSuchWay);
        };
        let Some(own) = key_of_answer(answer) else {
            return Err(SecretError::Wrong);
        };
        let bound_to = way_bound_to(way, WayKind::HardwareKey);
        match unwrapped(&own, known.wrapped(), &bound_to, &head.check) {
            Some(key) => {
                *self.key() = Some(key);
                Ok(())
            }
            None => Err(SecretError::Wrong),
        }
    }

    /// Adds a hardware key as a way into the open vault. `credential` is
    /// what the key made for the vault, `salt` what it was asked with,
    /// and `answer` what it answered: its key material, 32 bytes.
    pub fn add_hardware_key(
        &self,
        name: &str,
        credential: &[u8],
        salt: [u8; KEY_LENGTH],
        answer: &Secret,
    ) -> Result<Way, SecretError> {
        let (key, mut head) = self.ways_to_change()?;
        if head.ways.len() >= MAX_WAYS {
            return Err(SecretError::TooManyWays);
        }
        let own = key_of_answer(answer).ok_or(SecretError::Damaged)?;
        if credential.is_empty() || credential.len() > 1024 {
            return Err(SecretError::Damaged);
        }
        let id = hex(&random::<8>()?);
        let way = WayOnDisk::HardwareKey {
            wrapped: seal(
                &own,
                key.as_slice(),
                way_bound_to(&id, WayKind::HardwareKey).as_bytes(),
            )?,
            id,
            name: way_name(name),
            relying_party: RELYING_PARTY.to_owned(),
            credential: hex(credential),
            salt: hex(&salt),
        };
        let told = way.told();
        head.ways.push(way);
        write_whole(&self.head_file(), &as_text(&head)?)?;
        Ok(told)
    }

    /// Removes a way into the open vault, unless the vault would hang on
    /// too little afterwards.
    pub fn remove_way(&self, way: &str) -> Result<(), SecretError> {
        let (_key, mut head) = self.ways_to_change()?;
        let Some(at) = head.ways.iter().position(|known| known.id() == way) else {
            return Err(SecretError::NoSuchWay);
        };
        head.ways.remove(at);
        if !enough(&head.ways) {
            return Err(SecretError::TooFewWays);
        }
        write_whole(&self.head_file(), &as_text(&head)?)
    }

    /// Forgets the key. Nothing is read or written until the vault is
    /// opened again.
    pub fn lock(&self) {
        *self.key() = None;
    }

    /// The key, or why there is none.
    fn opened(&self) -> Result<VaultKey, SecretError> {
        match (self.state(), self.key().as_ref()) {
            (VaultState::NotSetUp, _) => Err(SecretError::NotSetUp),
            (_, Some(key)) => Ok(key.clone()),
            (_, None) => Err(SecretError::Locked),
        }
    }
}

impl SecretSource for Vault {
    fn name(&self) -> &'static str {
        "vault"
    }

    fn get(&self, id: &SecretId) -> Result<Option<Secret>, SecretError> {
        let key = self.opened()?;
        let Some(text) = read_small(&self.entry_file(id))? else {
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
        open(&key, &sealed, bound_to(id).as_bytes())
            .map(Some)
            .ok_or(SecretError::Damaged)
    }

    fn put(&self, id: &SecretId, secret: &Secret) -> Result<(), SecretError> {
        let key = self.opened()?;
        if secret.expose().len() > MAX_SECRET {
            return Err(SecretError::TooLarge);
        }
        let Sealed { nonce, sealed } = seal(&key, secret.expose(), bound_to(id).as_bytes())?;
        let entry = Entry {
            id: id.as_str().to_owned(),
            nonce,
            sealed,
        };
        private_directory(&self.entries())?;
        write_whole(&self.entry_file(id), &as_text(&entry)?)
    }

    fn delete(&self, id: &SecretId) -> Result<bool, SecretError> {
        match fs::remove_file(self.entry_file(id)) {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error.into()),
        }
    }

    fn kept(&self) -> Result<Vec<SecretId>, SecretError> {
        let listing = match fs::read_dir(self.entries()) {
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
            let is_entry = read_small(&file.path())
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
fn password_way(master: &Secret, key: &VaultKey) -> Result<WayOnDisk, SecretError> {
    let characters = std::str::from_utf8(master.expose())
        .map_or(master.expose().len(), |text| text.chars().count());
    if characters < MIN_MASTER {
        return Err(SecretError::WeakMasterPassword);
    }
    let salt = random::<SALT_LENGTH>()?;
    let own = key_from(master, &salt, MEMORY_KIB, PASSES, LANES)?;
    let id = hex(&random::<8>()?);
    Ok(WayOnDisk::MasterPassword {
        wrapped: seal(
            &own,
            key.as_slice(),
            way_bound_to(&id, WayKind::MasterPassword).as_bytes(),
        )?,
        id,
        key_from: "argon2id".to_owned(),
        memory_kib: MEMORY_KIB,
        passes: PASSES,
        lanes: LANES,
        salt: hex(&salt),
    })
}

/// The key a way wraps with, from what a hardware key answered: exactly
/// as many bytes as a key has, or it is no answer.
fn key_of_answer(answer: &Secret) -> Option<VaultKey> {
    let bytes: [u8; KEY_LENGTH] = answer.expose().try_into().ok()?;
    Some(Zeroizing::new(bytes))
}

/// The key of the vault out of a way's wrapping, if `own` is the key of
/// that way and what comes out is the key the head was made with.
fn unwrapped(own: &VaultKey, wrapped: &Sealed, bound_to: &str, check: &Sealed) -> Option<VaultKey> {
    let inner = open(own, wrapped, bound_to.as_bytes())?;
    let key: VaultKey = Zeroizing::new(inner.expose().try_into().ok()?);
    let proof = open(&key, check, CHECK_BOUND_TO)?;
    (proof.expose() == CHECK).then_some(key)
}

/// The key of the vault from the master password.
fn key_from(
    master: &Secret,
    salt: &[u8],
    memory_kib: u32,
    passes: u32,
    lanes: u32,
) -> Result<VaultKey, SecretError> {
    let params = Params::new(memory_kib, passes, lanes, Some(KEY_LENGTH))
        .map_err(|_| SecretError::Damaged)?;
    let mut key = Zeroizing::new([0u8; KEY_LENGTH]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(master.expose(), salt, key.as_mut_slice())
        .map_err(|_| SecretError::Io("OutOfMemory".to_owned()))?;
    Ok(key)
}

/// Seals `plain` under a new random nonce, bound to `bound_to`.
fn seal(key: &VaultKey, plain: &[u8], bound_to: &[u8]) -> Result<Sealed, SecretError> {
    let nonce = random::<NONCE_LENGTH>()?;
    let cipher = XChaCha20Poly1305::new(&Key::from(**key));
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
    let cipher = XChaCha20Poly1305::new(&Key::from(**key));
    let payload = Payload {
        msg: &bytes,
        aad: bound_to,
    };
    cipher
        .decrypt(&XNonce::from(nonce), payload)
        .ok()
        .map(Secret::new)
}

/// Random bytes from the system.
fn random<const N: usize>() -> Result<[u8; N], SecretError> {
    let mut bytes = [0u8; N];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push(char::from(DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    text
}

fn unhex(text: &str) -> Option<Vec<u8>> {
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

/// The text of a file of the vault; `None` if there is no such file. A
/// file that is larger than any file of the vault is not one.
fn read_small(file: &Path) -> Result<Option<String>, SecretError> {
    let opened = match File::open(file) {
        Ok(opened) => opened,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let mut text = String::new();
    match opened.take(MAX_FILE + 1).read_to_string(&mut text) {
        Ok(read) if read as u64 <= MAX_FILE => Ok(Some(text)),
        // Too large, or no text at all.
        _ => Err(SecretError::Damaged),
    }
}

/// Writes a file that must not be there yet.
fn write_new(file: &Path, text: &str) -> Result<(), SecretError> {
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

/// Writes a file whole or not at all: beside its place first, then over
/// it.
fn write_whole(file: &Path, text: &str) -> Result<(), SecretError> {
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
    Ok(written?)
}
