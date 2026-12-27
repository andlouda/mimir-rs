//! The keys of AI clients (`docs/SPEC.md`, "Schlüssel je KI-Client"): what a
//! key looks like, what the store keeps of a client, and how the program an
//! agent starts (`mimir mcp`) comes by its key. Who is let in, and what a
//! client may do, is the gate's to say (`crate::access`, `clients`).
//!
//! # A key
//!
//! 32 random bytes of the system, written as `mimir_` and 64 hexadecimal
//! digits. It is shown to the user once and kept nowhere: the entry of the
//! client holds a [`Digest`] of it, SHA-256 over a fixed word and the key. A
//! slow derivation would add nothing: the key cannot be guessed.
//!
//! No `Debug` form here says a key or a digest, and no error does.
//!
//! # Where a key comes from on the side of the client
//!
//! From a file the configuration of the agent names ([`from_file`]), which
//! Mimir wrote when the client was made ([`file`]), or from
//! the environment variable [`KEY_VARIABLE`]. Never from the command line,
//! which every program on the machine can read.

use std::fmt;
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;

use mimir_proto::control::{HelloKey, Level};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use subtle::ConstantTimeEq as _;
use zeroize::Zeroizing;

use crate::audit::is_profile_id;
use crate::plain_file;
use crate::secrets;

mod file;

pub use file::{key_file_of, KEY_DIRECTORY};
pub(crate) use file::{remove_key_file, write_key_file};

/// The kind of the entries of clients in the store.
pub const CLIENT_KIND: &str = "ai_client";
/// The most clients the user can have.
pub const MAX_CLIENTS: usize = 16;
/// The environment variable `mimir mcp` takes its key from where no file is
/// named.
pub const KEY_VARIABLE: &str = "MIMIR_CLIENT_KEY";
/// The most characters the name of a client has: what the log takes.
pub const MAX_CLIENT_NAME: usize = crate::audit::MAX_CLIENT_CHARS;

/// What every key begins with, so that it is known for one where it turns up.
const KEY_START: &str = "mimir_";
const KEY_BYTES: usize = 32;
/// What a digest is made over beside the key.
const BOUND_TO: &[u8] = b"mimir ai client key 1";
/// The most bytes a file with a key may have.
const MOST_KEY_FILE: u64 = 256;
/// The most bytes the path of a program may have.
const MAX_PROGRAM: usize = 4096;

/// The key of a client: a secret.
#[derive(Clone, PartialEq, Eq)]
pub struct ClientKey(Zeroizing<String>);

impl ClientKey {
    /// A new key. `None` if the system gives no random bytes.
    pub fn make() -> Option<Self> {
        let bytes = Zeroizing::new(secrets::random::<KEY_BYTES>().ok()?);
        let digits = Zeroizing::new(secrets::hex(bytes.as_slice()));
        // Made with its room at once: a text that grows leaves a copy of
        // its beginning behind.
        let mut text = Zeroizing::new(String::with_capacity(KEY_START.len() + digits.len()));
        text.push_str(KEY_START);
        text.push_str(&digits);
        Some(Self(text))
    }

    /// The key this text is, if it has the form of one. Blanks and a line
    /// break around it are passed over: a file ends with one.
    pub fn read(text: &str) -> Option<Self> {
        let text = text.trim();
        let digits = text.strip_prefix(KEY_START)?;
        let fits = digits.len() == KEY_BYTES * 2 && is_lower_hex(digits);
        fits.then(|| Self(Zeroizing::new(text.to_owned())))
    }

    /// The key itself: for the one place that shows it, and for the hello.
    pub fn reveal(&self) -> &str {
        &self.0
    }

    /// The key as it goes into a hello.
    pub fn for_hello(&self) -> HelloKey {
        HelloKey::new(self.reveal().to_owned())
    }

    /// What Mimir keeps of it.
    pub fn digest(&self) -> Digest {
        let mut hasher = Sha256::new();
        hasher.update(BOUND_TO);
        hasher.update(self.reveal().as_bytes());
        let mut digest = [0_u8; 32];
        digest.copy_from_slice(&hasher.finalize());
        Digest(digest)
    }
}

impl fmt::Debug for ClientKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ClientKey(not shown)")
    }
}

/// What is kept of a key. Compared in constant time and in no other way.
#[derive(Clone, Copy)]
pub struct Digest([u8; 32]);

impl Digest {
    /// The digest these 64 hexadecimal digits say.
    fn read(text: &str) -> Option<Self> {
        if text.len() != 64 || !is_lower_hex(text) {
            return None;
        }
        let mut digest = [0_u8; 32];
        for (byte, pair) in digest.iter_mut().zip(text.as_bytes().as_chunks::<2>().0) {
            let pair = std::str::from_utf8(pair).ok()?;
            *byte = u8::from_str_radix(pair, 16).ok()?;
        }
        Some(Self(digest))
    }

    fn text(self) -> String {
        secrets::hex(&self.0)
    }

    /// Whether both are of the same key, in a time that does not say where
    /// they differ.
    pub fn is_same(&self, other: &Self) -> bool {
        bool::from(self.0.as_slice().ct_eq(other.0.as_slice()))
    }
}

impl fmt::Debug for Digest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Digest(not shown)")
    }
}

/// The program a client is pinned to: the file it was started from, as it
/// was when the user pinned it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PinnedProgram {
    /// As `/proc/<pid>/exe` names it.
    pub path: String,
    pub device: u64,
    pub inode: u64,
    /// SHA-256 of the file, as hexadecimal digits.
    pub sha256: String,
}

impl PinnedProgram {
    fn is_sound(&self) -> bool {
        is_program(&self.path) && self.sha256.len() == 64 && is_lower_hex(&self.sha256)
    }
}

/// The shells: a client that is started through one could be anybody's.
const SHELLS: [&str; 10] = [
    "sh", "bash", "dash", "zsh", "fish", "ksh", "mksh", "csh", "tcsh", "busybox",
];

/// Whether this program is a shell. A client cannot be pinned to one: it says
/// nothing about the agent.
pub fn is_shell(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    SHELLS.contains(&name)
}

/// From how many digits on the beginning of a key is hidden like a whole one:
/// a text may have been cut in the middle of it.
const PART_OF_KEY: usize = 16;

/// Text without the keys of clients in it: a key that a client reads would let
/// it in as another. Every way out goes through this one function: what is
/// recorded of an agent (`crate::record`), and every line the control
/// interface sends (`crate::access_server`), whatever the tool. A key that a
/// line break cuts in two is not found behind the break.
pub fn hide_keys(text: &str) -> std::borrow::Cow<'_, str> {
    let mut found = Vec::new();
    for (at, _) in text.match_indices(KEY_START) {
        let digits = at + KEY_START.len();
        let length = text[digits..]
            .bytes()
            .take_while(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
            .count();
        if length >= PART_OF_KEY {
            found.push((at, digits + length));
        }
    }
    if found.is_empty() {
        return text.into();
    }
    let mut shown = String::with_capacity(text.len());
    let mut from = 0;
    for (at, end) in found {
        shown.push_str(&text[from..at]);
        shown.push_str("[key hidden by Mimir]");
        from = end;
    }
    shown.push_str(&text[from..]);
    shown.into()
}

/// What an entry of kind [`CLIENT_KIND`] holds. Not the key.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClientValue {
    /// What the user calls it.
    pub name: String,
    /// The digest of its key, as hexadecimal digits.
    digest: String,
    /// The highest level it may use.
    pub highest: Level,
    /// The one program that may use the key; `null` for any.
    pub program: Option<PinnedProgram>,
    /// When it was made, in milliseconds since the Unix epoch.
    pub made: u64,
}

impl ClientValue {
    /// A client that is not pinned to a program.
    pub fn new(name: String, key: &ClientKey, highest: Level, made: u64) -> Self {
        Self {
            name,
            digest: key.digest().text(),
            highest,
            program: None,
            made,
        }
    }

    /// The digest of its key; `None` where the entry holds none.
    pub fn digest(&self) -> Option<Digest> {
        Digest::read(&self.digest)
    }

    /// Whether it is one Mimir could have written.
    pub fn is_sound(&self) -> bool {
        self.digest().is_some()
            && !self.name.trim().is_empty()
            && self.name.chars().count() <= MAX_CLIENT_NAME
            && !self.name.chars().any(char::is_control)
            && self.program.as_ref().is_none_or(PinnedProgram::is_sound)
    }
}

impl fmt::Debug for ClientValue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ClientValue")
            .field("name", &self.name)
            .field("highest", &self.highest)
            .field("program", &self.program)
            .finish_non_exhaustive()
    }
}

/// Whether a client can be pinned to this: an absolute path on one line. One
/// the system says is gone (`… (deleted)`) names no program any more.
pub fn is_program(path: &str) -> bool {
    path.starts_with('/')
        && path.len() <= MAX_PROGRAM
        && !path.chars().any(char::is_control)
        && !path.ends_with(crate::lineage::DELETED)
}

fn is_lower_hex(text: &str) -> bool {
    text.bytes()
        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// What the audit log says beside a change of a client: which.
pub fn named_in_log(client: &str) -> String {
    format!("client:{client}")
}

/// The id of the client a text of [`named_in_log`] names.
pub fn read_named(by: &str) -> Option<&str> {
    by.strip_prefix("client:").filter(|id| is_profile_id(id))
}

/// Why a client has no key to say hello with. The words name no path and
/// nothing that is in the file: they reach the agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum KeyProblem {
    #[error("the key file does not exist or cannot be read")]
    Unread,
    #[error("the key file is a link, a directory or something else that is no regular file")]
    NotRegular,
    #[error("the key file belongs to another user")]
    NotYours,
    #[error("the key file is open to other users; close it with chmod 600")]
    OpenToOthers,
    #[error("the key file or MIMIR_CLIENT_KEY holds no key of Mimir's")]
    NoKey,
}

/// The key in this file. Only a regular file of this user's that is closed
/// to everybody else, no link, and nothing in it but the key: all of it
/// asked of the open file.
pub fn from_file(path: &Path) -> Result<ClientKey, KeyProblem> {
    use std::io::Read as _;

    let file = plain_file::open(path, false).map_err(|error| {
        if plain_file::is_not_regular(&error) {
            KeyProblem::NotRegular
        } else {
            KeyProblem::Unread
        }
    })?;
    let about = file.metadata().map_err(|_| KeyProblem::Unread)?;
    if about.uid() != crate::own_user() {
        return Err(KeyProblem::NotYours);
    }
    if about.mode() & 0o077 != 0 {
        return Err(KeyProblem::OpenToOthers);
    }
    let mut text = Zeroizing::new(String::new());
    file.take(MOST_KEY_FILE + 1)
        .read_to_string(&mut text)
        .map_err(|_| KeyProblem::NoKey)?;
    if text.len() as u64 > MOST_KEY_FILE {
        return Err(KeyProblem::NoKey);
    }
    ClientKey::read(&text).ok_or(KeyProblem::NoKey)
}

/// The key for a hello of `mimir mcp`: from the file, if one is named, else
/// from what [`KEY_VARIABLE`] says, else none.
pub fn for_client(
    file: Option<&Path>,
    variable: Option<&str>,
) -> Result<Option<HelloKey>, KeyProblem> {
    let key = match (file, variable) {
        (Some(file), _) => from_file(file)?,
        (None, Some(text)) => ClientKey::read(text).ok_or(KeyProblem::NoKey)?,
        (None, None) => return Ok(None),
    };
    Ok(Some(key.for_hello()))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    #[test]
    fn a_key_reads_back_and_nothing_else_does() {
        let key = ClientKey::make().unwrap();
        let read = ClientKey::read(&format!("{}\n", key.reveal())).unwrap();
        assert!(read.digest().is_same(&key.digest()));
        assert!(!ClientKey::make().unwrap().digest().is_same(&key.digest()));
        let digits = "0".repeat(64);
        for text in [
            String::new(),
            digits.clone(),
            format!("mimir_{}", &digits[1..]),
            format!("mimir_{digits}0"),
            format!("mimir_{}", "A".repeat(64)),
            format!("mimir_{}g", &digits[1..]),
        ] {
            assert!(ClientKey::read(&text).is_none(), "{text}");
        }
    }

    /// Fails where a `Debug` form is derived.
    #[test]
    fn no_debug_form_says_a_key_or_its_digest() {
        let key = ClientKey::make().unwrap();
        let value = ClientValue::new("laptop".to_owned(), &key, Level::Read, 1);
        let digest = key.digest().text();
        let secret = key.reveal().strip_prefix(KEY_START).unwrap();
        for shown in [
            format!("{key:?}"),
            format!("{:?}", key.for_hello()),
            format!("{:?}", key.digest()),
            format!("{value:?}"),
        ] {
            assert!(!shown.contains(secret), "{shown}");
            assert!(!shown.contains(&digest), "{shown}");
        }
    }

    #[test]
    fn an_entry_that_is_none_of_mimirs_is_not_sound() {
        let key = ClientKey::make().unwrap();
        let sound = ClientValue::new("laptop".to_owned(), &key, Level::Write, 1);
        assert!(sound.is_sound());
        let with = |change: fn(&mut ClientValue)| {
            let mut value = sound.clone();
            change(&mut value);
            value.is_sound()
        };
        fn pinned(path: &str) -> Option<PinnedProgram> {
            Some(PinnedProgram {
                path: path.into(),
                device: 1,
                inode: 2,
                sha256: "0".repeat(64),
            })
        }
        assert!(with(|value| value.program = pinned("/usr/bin/claude")));
        assert!(!with(|value| value.program = pinned("claude")));
        assert!(!with(|value| {
            value.program = pinned("/usr/bin/claude (deleted)")
        }));
        assert!(!with(|value| {
            value.program = pinned("/usr/bin/claude");
            value.program.as_mut().unwrap().sha256.clear();
        }));
        assert!(!with(|value| value.name = " ".into()));
        assert!(!with(|value| value.name = "a\nb".into()));
        assert!(!with(|value| value.digest = "00".into()));
    }

    /// Finding H2: a key on the screen of a pane let a client of level 1 in
    /// as another.
    #[test]
    fn a_key_in_the_text_of_a_pane_is_hidden() {
        let key = ClientKey::make().unwrap();
        let text = format!("$ cat\n{0} {0}x\nmimir_ grün mimir_0", key.reveal());
        let hidden = hide_keys(&text);
        assert!(!hidden.contains(key.reveal()));
        assert!(hidden.starts_with("$ cat\n[key") && hidden.ends_with("x\nmimir_ grün mimir_0"));
        assert_eq!(hide_keys("mimir_grün"), "mimir_grün");
    }

    #[test]
    fn a_shell_is_known_by_its_name() {
        assert!(is_shell("/usr/bin/dash") && is_shell("/bin/bash"));
        assert!(!is_shell("/usr/bin/claude") && !is_shell("/usr/bin/bash-like"));
    }

    #[test]
    fn a_key_file_is_a_regular_file_of_the_user_alone() {
        let place = tempfile::tempdir().unwrap();
        let path = place.path().join("key");
        let key = ClientKey::make().unwrap();
        std::fs::write(&path, format!("{}\n", key.reveal())).unwrap();
        let mode = |mode| {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        for open in [0o640, 0o604, 0o620] {
            mode(open);
            assert_eq!(from_file(&path), Err(KeyProblem::OpenToOthers), "{open:o}");
        }
        mode(0o600);
        assert_eq!(from_file(&path), Ok(key));
        let link = place.path().join("link");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert_eq!(from_file(&link), Err(KeyProblem::NotRegular));
        assert_eq!(from_file(place.path()), Err(KeyProblem::NotRegular));
        assert_eq!(
            from_file(&place.path().join("none")),
            Err(KeyProblem::Unread)
        );
        std::fs::write(&path, "x".repeat(300)).unwrap();
        assert_eq!(from_file(&path), Err(KeyProblem::NoKey));
    }

    /// The file goes before the variable, and one that cannot be used is
    /// never passed over for the variable.
    #[test]
    fn a_named_file_is_the_one_that_counts() {
        let place = tempfile::tempdir().unwrap();
        let none = place.path().join("none");
        let key = ClientKey::make().unwrap();
        let said = Some(key.reveal());
        assert_eq!(for_client(Some(&none), said), Err(KeyProblem::Unread));
        assert_eq!(for_client(None, said), Ok(Some(key.for_hello())));
        assert_eq!(for_client(None, Some("secret")), Err(KeyProblem::NoKey));
        assert_eq!(for_client(None, None), Ok(None));
    }
}
