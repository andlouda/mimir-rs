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
const FORMAT: u32 = 1;
const HEAD: &str = "vault.json";
const ENTRIES: &str = "secrets";
/// The largest file of the vault that is read: a sealed secret as hex with
/// its name and nonce.
const MAX_FILE: u64 = 4 * MAX_SECRET as u64;
/// What is sealed in the head. It opens with the right master password
/// and with no other.
const CHECK: &[u8] = b"mimir vault";
const CHECK_BOUND_TO: &[u8] = b"mimir vault head 1";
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

/// The head of the vault as it is written.
#[derive(Serialize, Deserialize)]
struct Head {
    format: u32,
    /// Always "argon2id"; written so that the file says what it is.
    key_from: String,
    memory_kib: u32,
    passes: u32,
    lanes: u32,
    salt: String,
    check: Sealed,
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

    /// Makes the vault with this master password and leaves it open. A
    /// vault that is there is never made again: its secrets would be
    /// locked out for good.
    pub fn set_up(&self, master: &Secret) -> Result<(), SecretError> {
        if self.head_file().exists() {
            return Err(SecretError::AlreadySetUp);
        }
        let characters = std::str::from_utf8(master.expose())
            .map_or(master.expose().len(), |text| text.chars().count());
        if characters < MIN_MASTER {
            return Err(SecretError::WeakMasterPassword);
        }
        let salt = random::<SALT_LENGTH>()?;
        let key = key_from(master, &salt, MEMORY_KIB, PASSES, LANES)?;
        let head = Head {
            format: FORMAT,
            key_from: "argon2id".to_owned(),
            memory_kib: MEMORY_KIB,
            passes: PASSES,
            lanes: LANES,
            salt: hex(&salt),
            check: seal(&key, CHECK, CHECK_BOUND_TO)?,
        };
        private_directory(&self.directory)?;
        private_directory(&self.entries())?;
        // Made anew and never over a head that appeared in the meantime.
        write_new(&self.head_file(), &as_text(&head)?)?;
        *self.key() = Some(key);
        Ok(())
    }

    /// Opens the vault with its master password.
    pub fn unlock(&self, master: &Secret) -> Result<(), SecretError> {
        let Some(text) = read_small(&self.head_file())? else {
            return Err(SecretError::NotSetUp);
        };
        let head: Head = serde_json::from_str(&text).map_err(|_| SecretError::Damaged)?;
        let salt = unhex(&head.salt).ok_or(SecretError::Damaged)?;
        // Less work than this program sets makes guessing cheap; much more
        // is a file that wants the machine's memory.
        let trusted = head.format == FORMAT
            && head.key_from == "argon2id"
            && (MEMORY_KIB..=MOST_MEMORY_KIB).contains(&head.memory_kib)
            && (PASSES..=MOST_PASSES).contains(&head.passes)
            && (LANES..=MOST_LANES).contains(&head.lanes)
            && salt.len() == SALT_LENGTH;
        if !trusted {
            return Err(SecretError::Damaged);
        }
        let key = key_from(master, &salt, head.memory_kib, head.passes, head.lanes)?;
        match open(&key, &head.check, CHECK_BOUND_TO) {
            Some(check) if check.expose() == CHECK => {
                *self.key() = Some(key);
                Ok(())
            }
            // A head that does not open with this key: the wrong master
            // password is what that nearly always is.
            _ => Err(SecretError::Wrong),
        }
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
