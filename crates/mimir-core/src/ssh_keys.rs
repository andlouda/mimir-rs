//! SSH keys Mimir makes and keeps (`docs/SPEC.md`, "SSH-Schlüssel: auf dem
//! Hardware-Schlüssel und im Tresor").
//!
//! Two kinds, both Ed25519:
//!
//! - **On a hardware key**: OpenSSH's `ssh-keygen -t ed25519-sk` makes it,
//!   not resident, by default with `verify-required`. The private part
//!   never leaves the stick; what `ssh-keygen` writes into its "private"
//!   file is only a handle, and the handle is kept in the vault.
//! - **In the vault**: Mimir makes the key itself from 32 random bytes,
//!   which are kept only as a secret of the vault. Signing goes through
//!   Mimir's own agent ([`crate::ssh_agent`]).
//!
//! What this module keeps in the store ([`KIND`]) is public: a name, the
//! kind, the public key line and its fingerprint, when it was made. Never
//! a handle, never a seed: those go through the interface for secrets
//! ([`handle_secret_id`], [`seed_secret_id`]).
//!
//! The public key line is checked strictly ([`PublicKey::parse`]), so that
//! the command that puts it on a host ([`install_command`]) can quote it
//! between single quotes and nothing in it can ever end the quote.
//!
//! Files that a login needs for a moment (the handle for `ssh -i`, the
//! socket and public key of the agent) live in fresh private directories
//! below one runtime directory ([`RuntimeDir`]), on the tmpfs of
//! `$XDG_RUNTIME_DIR`, and go as soon as they are not needed; leftovers of
//! a run that ended badly are removed at the next start. In a login without
//! that directory they would lie below `/tmp`, which is a disk on many
//! machines: a handle is never written there ([`RuntimeDir::fresh_for_handle`]).

use std::ffi::OsString;
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions, TryLockError};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::secrets::{Secret, SecretError, SecretId, SecretSource, MAX_SECRET};
use crate::store::{Entry, Store, StoreError};
use crate::FALLBACK_BASE;

/// The kind of the entries of SSH keys in the store.
pub const KIND: &str = "ssh_key";
/// The directory below Mimir's runtime directory with the short-lived
/// files of logins.
pub const RUNTIME_DIRECTORY: &str = "ssh-keys";
/// The most characters of the name of a key.
pub const MAX_NAME_CHARS: usize = 64;
/// How many bytes the seed of a key in the vault has.
pub const SEED_LENGTH: usize = 32;
/// The word of a plain Ed25519 key.
pub const ED25519: &str = "ssh-ed25519";
/// The word of an Ed25519 key on a FIDO authenticator.
pub const SK_ED25519: &str = "sk-ssh-ed25519@openssh.com";
/// The option in `authorized_keys` that makes `sshd` ask for the PIN too.
pub const VERIFY_REQUIRED: &str = "verify-required";
/// The most characters of a comment in a public key line.
const MAX_COMMENT: usize = 64;
/// The most characters of the name that go into the comment of a key.
const NAME_IN_COMMENT: usize = 40;
/// The most bytes of a public key line that is read.
const MAX_LINE: usize = 4096;
/// The first line of the file `ssh-keygen` writes for the handle.
const HANDLE_HEAD: &[u8] = b"-----BEGIN OPENSSH PRIVATE KEY-----"; // gitleaks:allow (the first line of the format, not a key)
/// What `ssh-keygen` says when the authenticator refuses an option, such
/// as `verify-required` (`ssh_err(SSH_ERR_FEATURE_UNSUPPORTED)`).
const NOT_SUPPORTED: &[u8] = b"feature not supported";
/// The file `ssh-keygen` writes into its fresh directory.
const KEYGEN_FILE: &str = "id_ed25519_sk";
/// The file with the handle for a login.
const HANDLE_FILE: &str = "id_ed25519_sk";

/// Why a key was not made, read, used or given out.
#[derive(Debug, thiserror::Error)]
pub enum KeyError {
    #[error("a key needs a name of 1 to {MAX_NAME_CHARS} characters without control characters")]
    InvalidName,
    /// The public key line is not one Mimir takes; the words say which
    /// part, never what was in it.
    #[error("the public key line is not usable: {0}")]
    InvalidLine(&'static str),
    /// The entry contradicts itself (kind and line do not fit, or the
    /// fingerprint is not that of the line).
    #[error("the entry of the key is damaged")]
    Damaged,
    #[error("there is no such key")]
    NoSuchKey,
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Secret(#[from] SecretError),
    /// The system refused; the words are the kind of its refusal.
    #[error("a file of the key cannot be read or written: {0}")]
    Io(String),
    /// A directory of the runtime directory is not this user's alone.
    #[error("the runtime directory is not private")]
    NotPrivate,
    /// `ssh` would expand something in this path (`%`, `$`, `~`, a space).
    #[error("the runtime directory has characters that ssh would change")]
    UnsafePath,
    /// The runtime directory is the one Mimir makes below `/tmp` where the
    /// login has none: the handle of a hardware key is not written there.
    #[error("this login has no runtime directory of its own (XDG_RUNTIME_DIR), and the handle of a hardware key is not written below /tmp, which may be a disk")]
    HandleOnDisk,
    #[error("the system gave no random bytes")]
    Random,
    /// The authenticator does not do `verify-required`. The key can be
    /// made without it, but only if the user says so.
    #[error("the hardware key cannot ask for its PIN on every use")]
    VerifyRequiredUnsupported,
    #[error("ssh-keygen did not make the key")]
    KeygenFailed,
    /// `ssh-keygen` ended well but left no handle or public key Mimir
    /// takes.
    #[error("ssh-keygen left nothing usable")]
    KeygenOutput,
}

impl From<io::Error> for KeyError {
    fn from(error: io::Error) -> Self {
        Self::Io(format!("{:?}", error.kind()))
    }
}

// The public key line.

/// The kind of a public key, from a fixed list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyType {
    /// `ssh-ed25519`.
    Ed25519,
    /// `sk-ssh-ed25519@openssh.com`.
    SkEd25519,
}

impl KeyType {
    /// The word of the kind in a key line and in the blob.
    pub fn word(self) -> &'static str {
        match self {
            Self::Ed25519 => ED25519,
            Self::SkEd25519 => SK_ED25519,
        }
    }

    fn of_word(word: &str) -> Option<Self> {
        match word {
            ED25519 => Some(Self::Ed25519),
            SK_ED25519 => Some(Self::SkEd25519),
            _ => None,
        }
    }
}

/// A public key, checked: its kind is on the list, its blob is canonical
/// Base64 and fits the kind, its comment has only `A-Z a-z 0-9 . _ @ -`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicKey {
    key_type: KeyType,
    blob: Vec<u8>,
    comment: Option<String>,
}

impl PublicKey {
    /// Reads one line as `ssh-keygen` writes it into a `.pub` file: the
    /// kind, the Base64 of the blob and a comment, with one space between
    /// them; one line break at the end is allowed. Anything else is
    /// refused: other kinds, more or less space, Base64 that is not
    /// canonical, a blob of another kind or with bytes left over, a
    /// comment with any other character.
    pub fn parse(line: &str) -> Result<Self, KeyError> {
        if line.len() > MAX_LINE {
            return Err(KeyError::InvalidLine("too long"));
        }
        let line = line.strip_suffix('\n').unwrap_or(line);
        if line.chars().any(char::is_control) {
            return Err(KeyError::InvalidLine("control character"));
        }
        let parts: Vec<&str> = line.split(' ').collect();
        let (word, encoded, comment) = match parts.as_slice() {
            [word, encoded] => (*word, *encoded, None),
            [word, encoded, comment] => (*word, *encoded, Some(*comment)),
            _ => return Err(KeyError::InvalidLine("not two or three parts")),
        };
        let key_type = KeyType::of_word(word).ok_or(KeyError::InvalidLine("kind"))?;
        let base64_only = !encoded.is_empty()
            && encoded
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'='));
        if !base64_only {
            return Err(KeyError::InvalidLine("key"));
        }
        let blob = STANDARD
            .decode(encoded)
            .map_err(|_| KeyError::InvalidLine("key"))?;
        if STANDARD.encode(&blob) != encoded {
            return Err(KeyError::InvalidLine("key"));
        }
        check_blob(key_type, &blob)?;
        let comment = match comment {
            None => None,
            Some(comment) if is_comment(comment) => Some(comment.to_owned()),
            Some(_) => return Err(KeyError::InvalidLine("comment")),
        };
        Ok(Self {
            key_type,
            blob,
            comment,
        })
    }

    /// A plain Ed25519 key of these 32 bytes, with this comment.
    pub fn ed25519(public: &[u8; 32], comment: &str) -> Result<Self, KeyError> {
        if !is_comment(comment) {
            return Err(KeyError::InvalidLine("comment"));
        }
        let mut blob = Vec::with_capacity(4 + ED25519.len() + 4 + 32);
        put_string(&mut blob, ED25519.as_bytes());
        put_string(&mut blob, public);
        Ok(Self {
            key_type: KeyType::Ed25519,
            blob,
            comment: Some(comment.to_owned()),
        })
    }

    pub fn key_type(&self) -> KeyType {
        self.key_type
    }

    /// The key as the SSH wire format has it: what an agent names and
    /// what a server compares.
    pub fn blob(&self) -> &[u8] {
        &self.blob
    }

    pub fn comment(&self) -> Option<&str> {
        self.comment.as_deref()
    }

    /// The 32 bytes of the Ed25519 point, for either kind.
    pub fn ed25519_point(&self) -> [u8; 32] {
        let mut rest = self.blob.as_slice();
        let _ = read_string(&mut rest);
        let mut point = [0_u8; 32];
        if let Some(bytes) = read_string(&mut rest) {
            if bytes.len() == 32 {
                point.copy_from_slice(bytes);
            }
        }
        point
    }

    /// The line: kind, Base64, and the comment if there is one.
    pub fn line(&self) -> String {
        let mut line = format!("{} {}", self.key_type.word(), STANDARD.encode(&self.blob));
        if let Some(comment) = &self.comment {
            line.push(' ');
            line.push_str(comment);
        }
        line
    }

    /// The fingerprint as `ssh-keygen -l` shows it: `SHA256:` and the
    /// Base64 of the SHA-256 of the blob, without `=`.
    pub fn fingerprint(&self) -> String {
        format!(
            "SHA256:{}",
            STANDARD_NO_PAD.encode(Sha256::digest(&self.blob))
        )
    }
}

fn is_comment(comment: &str) -> bool {
    !comment.is_empty()
        && comment.len() <= MAX_COMMENT
        && comment
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'@' | b'-'))
}

/// Whether the blob is exactly one key of this kind: its word, the 32
/// bytes of the point and, for a key on an authenticator, the application
/// `ssh:`; nothing after.
fn check_blob(key_type: KeyType, blob: &[u8]) -> Result<(), KeyError> {
    let bad = KeyError::InvalidLine("key does not fit its kind");
    let mut rest = blob;
    if read_string(&mut rest) != Some(key_type.word().as_bytes()) {
        return Err(bad);
    }
    if read_string(&mut rest).map(<[u8]>::len) != Some(32) {
        return Err(bad);
    }
    if key_type == KeyType::SkEd25519 {
        let application = read_string(&mut rest).ok_or(KeyError::InvalidLine("application"))?;
        // Mimir makes its keys with OpenSSH's own application and no
        // other (docs/SPEC.md, "SSH-Schlüssel"); anything else is not one
        // of its keys.
        if application != b"ssh:" {
            return Err(KeyError::InvalidLine("application"));
        }
    }
    if !rest.is_empty() {
        return Err(bad);
    }
    Ok(())
}

/// Reads one SSH string (a 32-bit length, big endian, and that many bytes)
/// and moves past it.
pub(crate) fn read_string<'a>(input: &mut &'a [u8]) -> Option<&'a [u8]> {
    let (length, rest) = input.split_first_chunk::<4>()?;
    let length = usize::try_from(u32::from_be_bytes(*length)).ok()?;
    if rest.len() < length {
        return None;
    }
    let (string, rest) = rest.split_at(length);
    *input = rest;
    Some(string)
}

/// Appends one SSH string.
pub(crate) fn put_string(output: &mut Vec<u8>, bytes: &[u8]) {
    let length = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
    output.extend_from_slice(&length.to_be_bytes());
    output.extend_from_slice(bytes);
}

// The entry.

/// How a key signs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum KeyKind {
    /// On a FIDO authenticator; the vault keeps the handle.
    HardwareKey {
        /// Made with `-O verify-required`: the PIN on every signature.
        verify_required: bool,
    },
    /// In the vault; Mimir's agent signs.
    VaultKey,
}

/// What the store keeps of a key. Nothing of it is secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyEntry {
    /// What the user called it.
    pub name: String,
    pub kind: KeyKind,
    /// The public key line, as [`PublicKey::line`] writes it.
    pub public_key: String,
    /// As [`PublicKey::fingerprint`] writes it.
    pub fingerprint: String,
    /// When it was made, in milliseconds since the Unix epoch.
    pub created: u64,
}

impl KeyEntry {
    /// The public key, if the entry holds together: a line Mimir takes, of
    /// the kind the entry says, with the fingerprint the entry says.
    pub fn public(&self) -> Result<PublicKey, KeyError> {
        let public = PublicKey::parse(&self.public_key).map_err(|_| KeyError::Damaged)?;
        let fits = match self.kind {
            KeyKind::HardwareKey { .. } => public.key_type() == KeyType::SkEd25519,
            KeyKind::VaultKey => public.key_type() == KeyType::Ed25519,
        };
        if !fits || public.fingerprint() != self.fingerprint {
            return Err(KeyError::Damaged);
        }
        Ok(public)
    }
}

/// The line for `authorized_keys` on a host: the public key line, with
/// `verify-required ` before it for a hardware key made with that option,
/// so that `sshd` asks for the PIN as well.
pub fn authorized_line(entry: &KeyEntry) -> Result<String, KeyError> {
    let public = entry.public()?;
    Ok(match entry.kind {
        KeyKind::HardwareKey {
            verify_required: true,
        } => format!("{VERIFY_REQUIRED} {}", public.line()),
        _ => public.line(),
    })
}

/// The one line of POSIX `sh` that puts the key on a host, once:
///
/// ```sh
/// umask 077; mkdir -p ~/.ssh && chmod 700 ~/.ssh && grep -qxF '<line>' ~/.ssh/authorized_keys 2>/dev/null || printf '%s\n' '<line>' >> ~/.ssh/authorized_keys; chmod 600 ~/.ssh/authorized_keys
/// ```
///
/// The line is made from the checked public key only
/// ([`authorized_line`]), so it never holds a single quote.
pub fn install_command(entry: &KeyEntry) -> Result<String, KeyError> {
    let line = authorized_line(entry)?;
    // Holds by the checks of the line; said once more where it counts.
    if line.contains('\'') {
        return Err(KeyError::Damaged);
    }
    Ok(format!(
        "umask 077; mkdir -p ~/.ssh && chmod 700 ~/.ssh && grep -qxF '{line}' ~/.ssh/authorized_keys 2>/dev/null || printf '%s\\n' '{line}' >> ~/.ssh/authorized_keys; chmod 600 ~/.ssh/authorized_keys"
    ))
}

/// The name under which the vault keeps the handle of a hardware key:
/// `ssh-key/<id>/handle`. `None` if this is no id of an entry.
pub fn handle_secret_id(id: &str) -> Option<SecretId> {
    key_secret_id(id, "handle")
}

/// The name under which the vault keeps the seed of a key in the vault:
/// `ssh-key/<id>/seed`. `None` if this is no id of an entry.
pub fn seed_secret_id(id: &str) -> Option<SecretId> {
    key_secret_id(id, "seed")
}

fn key_secret_id(id: &str, part: &str) -> Option<SecretId> {
    is_entry_id(id)
        .then(|| SecretId::new(&format!("ssh-key/{id}/{part}")))
        .flatten()
}

/// 32 characters of 0-9 and a-f, the form of an id of the store.
fn is_entry_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// The name, trimmed, if it can be one.
fn clean_name(name: &str) -> Result<String, KeyError> {
    let name = name.trim();
    let count = name.chars().count();
    if count == 0 || count > MAX_NAME_CHARS || name.chars().any(char::is_control) {
        return Err(KeyError::InvalidName);
    }
    Ok(name.to_owned())
}

/// The comment of a key Mimir makes: `mimir-` and the name, with `-` for
/// every character a comment may not have, at most 40 of them.
pub fn comment_for(name: &str) -> String {
    let name: String = name
        .trim()
        .chars()
        .take(NAME_IN_COMMENT)
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-') {
                character
            } else {
                '-'
            }
        })
        .collect();
    format!("mimir-{name}")
}

// The keys in the store.

/// The SSH keys in the store.
#[derive(Debug, Clone, Copy)]
pub struct KeyStore<'s> {
    store: &'s Store,
}

impl<'s> KeyStore<'s> {
    pub fn new(store: &'s Store) -> Self {
        Self { store }
    }

    /// The keys that are not deleted and hold together, oldest first. An
    /// entry that does not hold together is left out; it is no key Mimir
    /// would use.
    pub fn list(&self) -> Result<Vec<Entry<KeyEntry>>, KeyError> {
        let listing = self.store.list::<KeyEntry>(KIND)?;
        let mut keys: Vec<Entry<KeyEntry>> = listing
            .entries
            .into_iter()
            .filter(|entry| {
                entry.deleted.is_none()
                    && entry
                        .value
                        .as_ref()
                        .is_some_and(|value| value.public().is_ok())
            })
            .collect();
        keys.sort_by(|one, other| {
            let created =
                |entry: &Entry<KeyEntry>| entry.value.as_ref().map_or(0, |key| key.created);
            created(one)
                .cmp(&created(other))
                .then_with(|| one.id.cmp(&other.id))
        });
        Ok(keys)
    }

    /// One key, if it is there, not deleted and holds together.
    pub fn get(&self, id: &str) -> Result<KeyEntry, KeyError> {
        if !is_entry_id(id) {
            return Err(KeyError::NoSuchKey);
        }
        let entry = self
            .store
            .get::<KeyEntry>(KIND, id)?
            .and_then(|entry| entry.value)
            .ok_or(KeyError::NoSuchKey)?;
        entry.public()?;
        Ok(entry)
    }

    /// Makes a key in the vault: 32 random bytes, kept only in `vault`
    /// under [`seed_secret_id`], and an entry with the public key. A
    /// locked vault is an error before anything is written; if the entry
    /// cannot be written, the secret is taken back.
    pub fn create_vault_key(
        &self,
        name: &str,
        vault: &dyn SecretSource,
    ) -> Result<Entry<KeyEntry>, KeyError> {
        let name = clean_name(name)?;
        let id = Store::new_id()?;
        let secret_id = seed_secret_id(&id).ok_or(KeyError::Random)?;
        let seed = random_seed()?;
        let signing = ed25519_dalek::SigningKey::from_bytes(&seed);
        let public = PublicKey::ed25519(&signing.verifying_key().to_bytes(), &comment_for(&name))?;
        drop(signing);
        vault.put(&secret_id, &Secret::new(seed.to_vec()))?;
        drop(seed);
        self.put_entry(
            &id,
            &secret_id,
            vault,
            KeyEntry {
                name,
                kind: KeyKind::VaultKey,
                public_key: public.line(),
                fingerprint: public.fingerprint(),
                created: crate::hook_server::now_ms(),
            },
        )
    }

    /// Makes a key on a hardware key by running `program` (OpenSSH's
    /// `ssh-keygen`) with the arguments of [`HardwareKeygen`], and keeps
    /// what it wrote. `ssh-keygen` asks for touch and PIN on the terminal
    /// itself; Mimir never sees the PIN.
    ///
    /// The standard output of `program` is dropped and its error output
    /// is only compared with fixed words, never passed on.
    pub fn create_hardware_key(
        &self,
        name: &str,
        verify_required: bool,
        program: &Path,
        runtime: &RuntimeDir,
        vault: &dyn SecretSource,
    ) -> Result<Entry<KeyEntry>, KeyError> {
        // Whoever calls this looks first that the vault is open: a
        // non-resident key whose handle cannot be kept is lost (it takes
        // no place on the stick, so nothing else is).
        let keygen = HardwareKeygen::prepare(runtime, name, verify_required)?;
        let started = crate::spawn::start_blocking(
            Command::new(program)
                .args(keygen.arguments())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped()),
        )?;
        let output = started.wait_with_output()?;
        if !output.status.success() {
            return Err(keygen_failure(verify_required, &output.stderr));
        }
        keygen.finish(self, vault)
    }

    /// Deletes a key: its secret in the vault and then its entry, which
    /// leaves a mark. `false` if there was no such key.
    pub fn delete(&self, id: &str, vault: &dyn SecretSource) -> Result<bool, KeyError> {
        if !is_entry_id(id) {
            return Ok(false);
        }
        let entry = self.store.get::<KeyEntry>(KIND, id)?;
        let Some(KeyEntry { kind, .. }) = entry.and_then(|entry| entry.value) else {
            return Ok(false);
        };
        let secret_id = match kind {
            KeyKind::HardwareKey { .. } => handle_secret_id(id),
            KeyKind::VaultKey => seed_secret_id(id),
        }
        .ok_or(KeyError::NoSuchKey)?;
        vault.delete(&secret_id)?;
        Ok(self.store.delete(KIND, id)?)
    }

    /// Writes the entry of a key whose secret is kept already; takes the
    /// secret back if that fails.
    fn put_entry(
        &self,
        id: &str,
        secret_id: &SecretId,
        vault: &dyn SecretSource,
        entry: KeyEntry,
    ) -> Result<Entry<KeyEntry>, KeyError> {
        match self.store.put(KIND, id, &entry) {
            Ok(written) => Ok(written),
            Err(error) => {
                let _ = vault.delete(secret_id);
                Err(error.into())
            }
        }
    }
}

/// What a failed `ssh-keygen` means, from its error output: that the
/// authenticator refused `verify-required`, or just that it failed.
pub fn keygen_failure(verify_required: bool, error_output: &[u8]) -> KeyError {
    let refused = error_output
        .windows(NOT_SUPPORTED.len())
        .any(|window| window.eq_ignore_ascii_case(NOT_SUPPORTED));
    if verify_required && refused {
        KeyError::VerifyRequiredUnsupported
    } else {
        KeyError::KeygenFailed
    }
}

/// 32 bytes from the random source of the system, in memory that is
/// wiped when it is let go.
fn random_seed() -> Result<Zeroizing<[u8; SEED_LENGTH]>, KeyError> {
    let mut seed = Zeroizing::new([0_u8; SEED_LENGTH]);
    File::open("/dev/urandom")
        .and_then(|mut source| source.read_exact(&mut seed[..]))
        .map_err(|_| KeyError::Random)?;
    Ok(seed)
}

// Making a key on a hardware key.

/// One run of `ssh-keygen` for a key on a hardware key: its fresh private
/// directory, the arguments, and what is kept afterwards. The directory
/// goes when this is dropped, whatever happened.
///
/// For a run in a pane (where `ssh-keygen` asks for touch and PIN), the
/// caller starts `ssh-keygen` with [`HardwareKeygen::arguments`] and calls
/// [`HardwareKeygen::finish`] once it ended well.
#[derive(Debug)]
pub struct HardwareKeygen {
    directory: PrivateDir,
    id: String,
    name: String,
    comment: String,
    verify_required: bool,
}

impl HardwareKeygen {
    pub fn prepare(
        runtime: &RuntimeDir,
        name: &str,
        verify_required: bool,
    ) -> Result<Self, KeyError> {
        let name = clean_name(name)?;
        let id = Store::new_id()?;
        // `ssh-keygen` writes the handle there.
        let directory = runtime.fresh_for_handle()?;
        Ok(Self {
            directory,
            id,
            comment: comment_for(&name),
            name,
            verify_required,
        })
    }

    /// The arguments of `ssh-keygen`: an Ed25519 key on the authenticator,
    /// not resident, `verify-required` if asked for, Mimir's comment, no
    /// passphrase, into the fresh directory.
    pub fn arguments(&self) -> Vec<OsString> {
        let mut arguments: Vec<OsString> = vec!["-t".into(), "ed25519-sk".into()];
        if self.verify_required {
            arguments.push("-O".into());
            arguments.push(VERIFY_REQUIRED.into());
        }
        arguments.extend([
            "-C".into(),
            self.comment.clone().into(),
            "-N".into(),
            OsString::new(),
            "-f".into(),
            self.key_file().into_os_string(),
        ]);
        arguments
    }

    /// Where `ssh-keygen` writes the handle; the public key is beside it,
    /// with `.pub`.
    pub fn key_file(&self) -> PathBuf {
        self.directory.path().join(KEYGEN_FILE)
    }

    /// Reads and checks what `ssh-keygen` wrote, keeps the handle in the
    /// vault and the public key in the store, and removes the directory.
    pub fn finish(
        self,
        keys: &KeyStore<'_>,
        vault: &dyn SecretSource,
    ) -> Result<Entry<KeyEntry>, KeyError> {
        let file = self.key_file();
        let mut public_file = file.clone().into_os_string();
        public_file.push(".pub");
        let line = read_limited(Path::new(&public_file), MAX_LINE)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes.to_vec()).ok())
            .ok_or(KeyError::KeygenOutput)?;
        let public = PublicKey::parse(&line).map_err(|_| KeyError::KeygenOutput)?;
        if public.key_type() != KeyType::SkEd25519
            || public.comment() != Some(self.comment.as_str())
        {
            return Err(KeyError::KeygenOutput);
        }
        let handle = read_limited(&file, MAX_SECRET).map_err(|_| KeyError::KeygenOutput)?;
        if !handle.starts_with(HANDLE_HEAD) {
            return Err(KeyError::KeygenOutput);
        }
        let secret_id = handle_secret_id(&self.id).ok_or(KeyError::KeygenOutput)?;
        vault.put(&secret_id, &Secret::new(handle.to_vec()))?;
        drop(handle);
        let written = keys.put_entry(
            &self.id,
            &secret_id,
            vault,
            KeyEntry {
                name: self.name.clone(),
                kind: KeyKind::HardwareKey {
                    verify_required: self.verify_required,
                },
                public_key: public.line(),
                fingerprint: public.fingerprint(),
                created: crate::hook_server::now_ms(),
            },
        );
        drop(self);
        written
    }
}

/// A regular file of at most `limit` bytes, in memory that is wiped.
fn read_limited(path: &Path, limit: usize) -> io::Result<Zeroizing<Vec<u8>>> {
    // No link: the directory is this user's alone, so nobody can swap
    // the file between this look and the opening.
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(io::Error::from(io::ErrorKind::InvalidData));
    }
    let file = File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::from(io::ErrorKind::InvalidData));
    }
    // Room for all of it at once: a buffer that grows leaves copies behind
    // that are not wiped.
    let mut bytes = Zeroizing::new(Vec::with_capacity(limit.saturating_add(1)));
    let most = u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1);
    file.take(most).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(io::Error::from(io::ErrorKind::InvalidData));
    }
    Ok(bytes)
}

// The runtime directory.

/// `$XDG_RUNTIME_DIR/mimir-rs/ssh-keys`, beside the other sockets of
/// Mimir. `None` without an absolute `XDG_RUNTIME_DIR`.
pub fn runtime_path(variable: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    Some(
        crate::instance::current()
            .runtime(variable)?
            .join(RUNTIME_DIRECTORY),
    )
}

/// Whether `ssh` takes this path as it is in `IdentityFile` and
/// `IdentityAgent`: absolute, and only `A-Z a-z 0-9 / . _ -`, so there is
/// nothing it expands (`%`, `$`, `~`) and no space that would split it.
pub fn is_safe_for_ssh(path: &Path) -> bool {
    path.is_absolute()
        && path.to_str().is_some_and(|text| {
            text.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'.' | b'_' | b'-')
            })
        })
}

/// Why a directory of Mimir's is not used ([`own_directory`]).
#[derive(Debug, thiserror::Error)]
pub enum DirectoryRefused {
    /// It is a link, no directory, or another user's.
    #[error("it is a link, no directory, or belongs to another user")]
    NotPrivate,
    /// Others could put something in it, and it is not empty: what is in
    /// it may be theirs (a socket that stands in for a connection, a file
    /// in the place of one of Mimir's). Left as it was.
    #[error("others could write in it and it is not empty, so what is in it may be theirs")]
    OpenWithContents,
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// Bits of a mode that let others than the owner make, rename or remove
/// entries in a directory.
const WRITABLE_BY_OTHERS: u32 = 0o022;

/// Makes ready a directory that is to be this user's alone: made with
/// what is missing above it (0700) if it is not there; refused if it is a
/// link (also one to a directory), no directory, or another user's; closed
/// to everyone else (0700) if it is open to them. One that others could
/// write in is used only if it is empty: closing it stops what comes, not
/// what is there, and Mimir cannot tell a planted entry from its own
/// (finding L5 of the second review); such a directory is refused and left
/// as it was. The one check for every private directory of Mimir's: the
/// runtime directory of logins ([`RuntimeDir`]), the directory of the
/// sockets of the shared SSH connections (`docs/SPEC.md`, "Private
/// Verzeichnisse", finding V5), the store's and the vault's.
pub fn own_directory(path: &Path) -> Result<(), DirectoryRefused> {
    DirBuilder::new().recursive(true).mode(0o700).create(path)?;
    // The entry itself, not where a link leads.
    let found = fs::symlink_metadata(path)?;
    if !found.is_dir() || found.uid() != rustix::process::getuid().as_raw() {
        return Err(DirectoryRefused::NotPrivate);
    }
    if found.mode() & 0o077 == 0 {
        return Ok(());
    }
    let writable = found.mode() & WRITABLE_BY_OTHERS != 0;
    // Refused before anything is changed: a refused directory stays as it
    // was, so that the next start refuses it as well.
    if writable && has_entries(path)? {
        return Err(DirectoryRefused::OpenWithContents);
    }
    fs::set_permissions(path, Permissions::from_mode(0o700))?;
    // Looked at again: what was closed is what was looked at.
    let closed = fs::symlink_metadata(path)?;
    if !closed.is_dir() || closed.ino() != found.ino() || closed.mode() & 0o077 != 0 {
        return Err(DirectoryRefused::NotPrivate);
    }
    // Something put in it between the look and the closing: given back
    // its old mode, so that it is not taken for private next time.
    if writable && has_entries(path)? {
        fs::set_permissions(path, Permissions::from_mode(found.mode() & 0o7777))?;
        return Err(DirectoryRefused::OpenWithContents);
    }
    Ok(())
}

/// Whether the directory has any entry (`.` and `..` are none).
fn has_entries(path: &Path) -> io::Result<bool> {
    Ok(fs::read_dir(path)?.next().transpose()?.is_some())
}

/// Whether a directory lies in the one Mimir makes below `base` for a login
/// without `XDG_RUNTIME_DIR` (`docs/SPEC.md`, "Start ohne
/// Laufzeitverzeichnis"), by whatever spelling.
fn in_fallback(path: &Path, base: &Path) -> bool {
    let user = rustix::process::getuid().as_raw();
    let fallback = base.join(crate::instance::runtime_fallback(user));
    let real = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    path.starts_with(&fallback) || real(path).starts_with(real(&fallback))
}

/// How long a run that starts waits for another one that is just clearing
/// the directory ([`RuntimeDir::for_run`]).
const CLEARING_PATIENCE: Duration = Duration::from_secs(2);

/// The directory of the short-lived files of logins: this user's alone
/// (0700), with a path `ssh` takes as it is.
#[derive(Debug, Clone)]
pub struct RuntimeDir {
    path: PathBuf,
    /// It lies in the directory that stands in for the one of the login
    /// ([`in_fallback`]).
    is_fallback: bool,
    /// The directory itself, with this run's shared lock on it
    /// ([`RuntimeDir::for_run`]): while it is held, no other Mimir takes
    /// what is in the directory for left behind.
    _in_use: Option<Arc<File>>,
}

impl RuntimeDir {
    /// Opens the directory at `path`, making it and what is missing above
    /// it with 0700. One that is there and open to others is closed to
    /// them; one that belongs to another user, or a link, is refused.
    pub fn open(path: &Path) -> Result<Self, KeyError> {
        Self::open_with(path, Path::new(FALLBACK_BASE))
    }

    /// [`RuntimeDir::open`], with the directory below which the fallback of a
    /// login lies: another one only in a test.
    pub fn open_with(path: &Path, fallback_base: &Path) -> Result<Self, KeyError> {
        if !is_safe_for_ssh(path) {
            return Err(KeyError::UnsafePath);
        }
        own_directory(path).map_err(|refused| match refused {
            DirectoryRefused::NotPrivate | DirectoryRefused::OpenWithContents => {
                KeyError::NotPrivate
            }
            DirectoryRefused::Io(error) => error.into(),
        })?;
        Ok(Self {
            path: path.to_owned(),
            is_fallback: in_fallback(path, fallback_base),
            _in_use: None,
        })
    }

    /// A fresh directory for the handle of a hardware key. Refused where the
    /// runtime directory is the fallback below `/tmp`: that is a disk on many
    /// machines and outlives the login, and a file that was removed can still
    /// be read off a disk. Every handle Mimir writes, or has `ssh-keygen`
    /// write, goes through here.
    pub fn fresh_for_handle(&self) -> Result<PrivateDir, KeyError> {
        if self.is_fallback {
            return Err(KeyError::HandleOnDisk);
        }
        self.fresh()
    }

    /// Opens the directory for a run of Mimir, before any login: removes
    /// what a run that ended badly left there, and marks the directory as
    /// in use for as long as this or a clone of it lives.
    ///
    /// Two Mimir share the directory. The mark is a shared `flock` on it,
    /// and only a run that gets the lock alone removes anything
    /// ([`RuntimeDir::clear_leftovers`]): the short-lived files of another
    /// run's logins are its own to remove. The system takes the lock back
    /// however a run ends, and does not pass it on to programs Mimir
    /// starts.
    pub fn for_run(path: &Path) -> Result<Self, KeyError> {
        let mut runtime = Self::open(path)?;
        // What cannot be removed is no reason against a login.
        let _ = runtime.clear_leftovers();
        let directory = File::open(&runtime.path)?;
        // Another run holds the lock alone only while it clears.
        let until = Instant::now() + CLEARING_PATIENCE;
        loop {
            match directory.try_lock_shared() {
                Ok(()) => break,
                Err(TryLockError::Error(error)) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(TryLockError::Error(error)) => return Err(error.into()),
                Err(TryLockError::WouldBlock) if Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(TryLockError::WouldBlock) => {
                    return Err(io::Error::from(io::ErrorKind::TimedOut).into());
                }
            }
        }
        runtime._in_use = Some(Arc::new(directory));
        Ok(runtime)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Removes everything in the directory: what a run that ended badly
    /// left behind. For the start of Mimir, before any login. Returns how
    /// many were removed: none while a run uses the directory
    /// ([`RuntimeDir::for_run`]), because what is in it may be that run's.
    pub fn clear_leftovers(&self) -> Result<usize, KeyError> {
        let alone = File::open(&self.path)?;
        match alone.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Ok(0),
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }
        let mut removed = 0;
        for found in fs::read_dir(&self.path)? {
            let found = found?;
            let path = found.path();
            let gone = if found.file_type()?.is_dir() {
                fs::remove_dir_all(&path)
            } else {
                fs::remove_file(&path)
            };
            match gone {
                Ok(()) => removed += 1,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(removed)
    }

    /// A fresh directory (0700) with a random name, removed when it is
    /// dropped.
    pub fn fresh(&self) -> Result<PrivateDir, KeyError> {
        let name = Store::new_id().map_err(|_| KeyError::Random)?;
        let path = self.path.join(name);
        // Not recursive: a directory that is there already is an error.
        DirBuilder::new().mode(0o700).create(&path)?;
        let directory = PrivateDir { path };
        fs::set_permissions(&directory.path, Permissions::from_mode(0o700))?;
        Ok(directory)
    }
}

/// A fresh private directory below the [`RuntimeDir`]; it and everything
/// in it go when this is dropped.
#[derive(Debug)]
pub struct PrivateDir {
    path: PathBuf,
}

impl PrivateDir {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Writes a new file of `bytes` here, for its owner alone (0600).
    pub(crate) fn write_private(&self, name: &str, bytes: &[u8]) -> Result<PathBuf, KeyError> {
        let path = self.path.join(name);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        file.set_permissions(Permissions::from_mode(0o600))?;
        file.write_all(bytes)?;
        Ok(path)
    }
}

impl Drop for PrivateDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

// The handle for one login.

/// The handle of a hardware key in a file (0600) in a fresh private
/// directory, for the `ssh` of one login. Gone when this is dropped or
/// [`HandleFile::remove`]d: as soon as the master is up or `ssh` has ended.
#[derive(Debug)]
pub struct HandleFile {
    directory: PrivateDir,
    file: PathBuf,
}

impl HandleFile {
    pub fn write(runtime: &RuntimeDir, handle: &Secret) -> Result<Self, KeyError> {
        if !handle.expose().starts_with(HANDLE_HEAD) {
            return Err(KeyError::Damaged);
        }
        let directory = runtime.fresh_for_handle()?;
        let file = directory.write_private(HANDLE_FILE, handle.expose())?;
        Ok(Self { directory, file })
    }

    pub fn path(&self) -> &Path {
        &self.file
    }

    /// What `ssh` gets for this login: only this key, no agent, no other
    /// way to log in ([`only_this_key`]).
    pub fn ssh_arguments(&self) -> Vec<OsString> {
        let mut arguments: Vec<OsString> = vec![
            "-o".into(),
            "IdentitiesOnly=yes".into(),
            "-o".into(),
            "IdentityAgent=none".into(),
            "-i".into(),
            self.file.clone().into_os_string(),
        ];
        only_this_key(&mut arguments);
        arguments
    }

    /// Removes the file and its directory now.
    pub fn remove(self) {
        drop(self);
    }

    /// Where the directory is, for tests that look that it is gone.
    pub fn directory(&self) -> &Path {
        self.directory.path()
    }
}

// The chosen key and no other.

/// What a login with a chosen key gets besides `IdentitiesOnly=yes` and
/// the key (`docs/SPEC.md`, "Nur der gewählte Schlüssel"): no other way to
/// log in than a key, and no keys of a PKCS#11 provider. Given on the
/// command line, they come before anything of the user's settings, and
/// `ssh` takes the first value of an option.
///
/// What these cannot take away are the `IdentityFile` lines of the user's
/// settings: `ssh` adds every one of them to the keys it offers, and no
/// option clears them. [`config_offers_other_keys`] finds them.
pub const ONLY_THIS_KEY: [&str; 4] = [
    "PreferredAuthentications=publickey",
    "PasswordAuthentication=no",
    "KbdInteractiveAuthentication=no",
    "PKCS11Provider=none",
];

/// Adds [`ONLY_THIS_KEY`] to the arguments of an `ssh`.
pub fn only_this_key(arguments: &mut Vec<OsString>) {
    for option in ONLY_THIS_KEY {
        arguments.push("-o".into());
        arguments.push(option.into());
    }
}

/// What stands in for the chosen key when `ssh -G` is asked which keys a
/// login would offer: a file that is always there, so that `ssh` lists it
/// and adds none of its default files (it does that only where no key was
/// named at all).
pub const STAND_IN_KEY: &str = "/dev/null";

/// Whether the effective configuration, as `ssh -G` prints it when it was
/// given [`STAND_IN_KEY`] as the only key, offers any key but the chosen
/// one: every `identityfile` line but exactly the stand-in counts, from the
/// user's own settings. A dump without the stand-in counts as well: not
/// known is not allowed.
///
/// `chosen` is the key file this login is given with `-i`, if it has one.
/// Settings that name that very file add no key ([`is_chosen`]).
pub fn config_offers_other_keys(dump: &str, chosen: Option<&str>) -> bool {
    let mut stand_ins = 0;
    let mut others = false;
    for path in dump
        .lines()
        .filter_map(|line| line.strip_prefix("identityfile "))
    {
        if path.trim() == STAND_IN_KEY {
            stand_ins += 1;
        } else if !is_chosen(path, chosen) {
            others = true;
        }
    }
    others || stand_ins != 1
}

/// Whether an `identityfile` line of `ssh -G` names the chosen key file: the
/// same text as Mimir gives `ssh` with `-i`, which `ssh` then reads the same
/// way, `~` and `%` included. Another way to write the path counts as
/// another key: which file it is only `ssh` could say, and asking once too
/// often is the safe side.
pub fn is_chosen(path: &str, chosen: Option<&str>) -> bool {
    chosen.is_some_and(|chosen| !chosen.is_empty() && path == chosen)
}

// Agent forwarding.

/// Whether the effective configuration, as `ssh -G` prints it, forwards
/// the agent: anything but exactly `forwardagent no`, and also a dump
/// without that line, counts as forwarding.
pub fn config_forwards_agent(dump: &str) -> bool {
    let mut said = None;
    for line in dump.lines() {
        if let Some(value) = line.strip_prefix("forwardagent ") {
            if said.is_some() {
                // Twice: nobody can tell which one ssh takes.
                return true;
            }
            said = Some(value.trim());
        }
    }
    said != Some("no")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_private_directory_is_made_for_the_user_alone() {
        let base = tempfile::tempdir().unwrap();
        let path = base.path().join("a").join("control");
        own_directory(&path).expect("made");
        let found = fs::symlink_metadata(&path).unwrap();
        assert!(found.is_dir());
        assert_eq!(found.mode() & 0o777, 0o700);
        // Asked again, it stays as it is.
        own_directory(&path).expect("there");
    }

    #[test]
    fn a_private_directory_open_to_others_is_closed() {
        let base = tempfile::tempdir().unwrap();
        for mode in [0o755, 0o711, 0o777, 0o750] {
            let path = base.path().join(format!("open-{mode:o}"));
            fs::create_dir(&path).unwrap();
            fs::set_permissions(&path, Permissions::from_mode(mode)).unwrap();
            own_directory(&path).expect("closed, not refused");
            let mode_now = fs::symlink_metadata(&path).unwrap().mode() & 0o777;
            assert_eq!(mode_now, 0o700, "{mode:o}");
        }
    }

    #[test]
    fn a_private_directory_others_could_write_in_is_refused_if_something_is_in_it() {
        // Finding L5 of the second review: the old check closed such a
        // directory and used it with what was in it, a socket put there by
        // someone else included. Now it is refused and left as it was, so
        // that the next look refuses it as well.
        let base = tempfile::tempdir().unwrap();
        for mode in [0o777, 0o1777, 0o770, 0o730, 0o703] {
            let path = base.path().join(format!("planted-{mode:o}"));
            fs::create_dir(&path).unwrap();
            let planted = std::os::unix::net::UnixListener::bind(path.join("master.sock")).unwrap();
            fs::set_permissions(&path, Permissions::from_mode(mode)).unwrap();
            for _ in 0..2 {
                assert!(
                    matches!(
                        own_directory(&path),
                        Err(DirectoryRefused::OpenWithContents)
                    ),
                    "{mode:o}"
                );
                let mode_now = fs::symlink_metadata(&path).unwrap().mode() & 0o7777;
                assert_eq!(mode_now, mode, "{mode:o}");
            }
            assert!(path.join("master.sock").exists());
            drop(planted);
        }
        // Open to others for reading only: nobody else could put anything
        // in it, so it is closed and used with what is in it.
        let path = base.path().join("readable");
        fs::create_dir(&path).unwrap();
        fs::write(path.join("kept"), b"").unwrap();
        fs::set_permissions(&path, Permissions::from_mode(0o755)).unwrap();
        own_directory(&path).expect("closed, not refused");
        assert_eq!(fs::symlink_metadata(&path).unwrap().mode() & 0o777, 0o700);
        // Writable by others but empty: closed and used.
        let path = base.path().join("empty");
        fs::create_dir(&path).unwrap();
        fs::set_permissions(&path, Permissions::from_mode(0o777)).unwrap();
        own_directory(&path).expect("closed, not refused");
        assert_eq!(fs::symlink_metadata(&path).unwrap().mode() & 0o777, 0o700);
    }

    #[test]
    fn a_link_in_the_place_of_a_private_directory_is_refused_and_left_alone() {
        let base = tempfile::tempdir().unwrap();
        // A link to a directory that is the user's and open to others:
        // neither used nor closed through the link.
        let target = base.path().join("elsewhere");
        fs::create_dir(&target).unwrap();
        fs::set_permissions(&target, Permissions::from_mode(0o755)).unwrap();
        let link = base.path().join("control");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(matches!(
            own_directory(&link),
            Err(DirectoryRefused::NotPrivate)
        ));
        assert_eq!(fs::metadata(&target).unwrap().mode() & 0o777, 0o755);
        // A link to nowhere is refused as well, and nothing is made where
        // it leads.
        let dangling = base.path().join("dangling");
        std::os::unix::fs::symlink(base.path().join("nowhere"), &dangling).unwrap();
        assert!(own_directory(&dangling).is_err());
        assert!(!base.path().join("nowhere").exists());
        // So is a file.
        let file = base.path().join("file");
        fs::write(&file, b"").unwrap();
        assert!(own_directory(&file).is_err());
    }

    #[test]
    fn another_users_directory_is_refused_and_left_alone() {
        // The root directory belongs to root: for anybody else it is
        // another user's, and nothing about it is changed.
        if rustix::process::getuid().is_root() {
            return;
        }
        let root = Path::new("/");
        let before = fs::symlink_metadata(root).unwrap().mode();
        assert!(matches!(
            own_directory(root),
            Err(DirectoryRefused::NotPrivate)
        ));
        assert_eq!(fs::symlink_metadata(root).unwrap().mode(), before);
    }
}
