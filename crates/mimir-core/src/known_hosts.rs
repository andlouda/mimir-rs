//! Mimir's own file of known hosts, and the import of the known hosts of
//! the Go version into it (`docs/SPEC.md`, "Übernahme aus der Go-Version").
//!
//! The file is in the format of OpenSSH and `ssh` reads it beside the
//! user's own files, as one of its global files, which it never writes
//! (`crate::ssh::SshClient::own_known_hosts`). Only this import writes it.
//! Nothing of the user's `~/.ssh` is read or written here.
//!
//! The file of the Go version is data. Every line is checked on its own,
//! and what is written is made from the checked parts alone: the names,
//! the kind of the key and the key, never a comment. A line is taken only
//! if it is plainly an entry `ssh` reads as meant:
//!
//! - Names are host names or addresses, `host` or `[host]:port`, or one
//!   hashed name (`|1|salt|hash`). A pattern (`*`, `?`, `!`) would trust
//!   one key for many hosts: the line is skipped.
//! - The key is of a kind OpenSSH takes as a host key today, its Base64 is
//!   canonical and what it holds has the form of that kind. RSA keys need
//!   at least 2048 bits; DSA keys and certificates are not taken.
//! - Lines with a marker (`@cert-authority`, `@revoked`) are not taken: a
//!   certificate authority trusts every host it signs, and a revocation
//!   that is not taken over would be worse than none only if Mimir took
//!   the authority, which it does not. They are counted and said.
//! - A line that names a host for which Mimir's file has another key of
//!   the same kind is not taken and is said as a conflict: nothing that is
//!   there is overwritten, and no second key for a host is trusted
//!   unasked. A line whose names and key are all there already is counted
//!   as known. Hashed names are compared by computing the hash of the
//!   plain names (HMAC-SHA1, as OpenSSH does; `docs/BLOCKED.md`, "Gehashte
//!   Einträge in `known_hosts` importieren?").

use std::collections::BTreeSet;
use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;
use std::sync::Mutex;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use mimir_proto::Response;

/// The most bytes of a file of known hosts that are read.
pub const MAX_FILE_BYTES: usize = 1024 * 1024;
/// The longest line that is looked at.
const MAX_LINE: usize = 16 * 1024;
/// The longest host name or address.
const MAX_HOST: usize = 253;

/// The kinds of host keys that are taken over.
pub const KEY_KINDS: [&str; 7] = [
    "ssh-ed25519",
    "sk-ssh-ed25519@openssh.com",
    "ecdsa-sha2-nistp256",
    "ecdsa-sha2-nistp384",
    "ecdsa-sha2-nistp521",
    "sk-ecdsa-sha2-nistp256@openssh.com",
    "ssh-rsa",
];

/// The fewest bytes of the modulus of an RSA key that is taken (2048 bits).
const MIN_RSA_BYTES: usize = 256;

/// One import at a time reads and writes Mimir's file.
static WRITING: Mutex<()> = Mutex::new(());

/// What an import did, counted by lines of the file of the Go version.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// The names of the lines that were taken, each once.
    pub taken: BTreeSet<String>,
    /// How many hashed lines were taken.
    pub taken_hashed: u32,
    /// How many lines Mimir's file knew already.
    pub known: u32,
    /// The names for which Mimir's file has another key of the same kind.
    pub conflicts: BTreeSet<String>,
    /// How many hashed lines were not taken for the same reason.
    pub conflicts_hashed: u32,
    /// How many lines carry a marker.
    pub markers: u32,
    /// How many lines are no entry that is taken.
    pub skipped: u32,
}

impl Report {
    /// The answer of the core.
    pub fn response(self) -> Response {
        Response::KnownHostsImported {
            taken: self.taken.into_iter().collect(),
            taken_hashed: self.taken_hashed,
            known: self.known,
            conflicts: self.conflicts.into_iter().collect(),
            conflicts_hashed: self.conflicts_hashed,
            markers: self.markers,
            skipped: self.skipped,
        }
    }
}

/// Why an import did not happen.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ImportError {
    #[error("no file with known hosts of the earlier Mimir could be read")]
    NoFile,
    #[error("the file with known hosts of the earlier Mimir is larger than 1 MiB")]
    TooLarge,
    #[error("the file with known hosts of the earlier Mimir is not text")]
    NotText,
    #[error("Mimir's own file of known hosts could not be read or written")]
    OwnFile,
}

/// The names of an entry.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Names {
    /// Host names and addresses, in small letters, as `ssh` looks them up
    /// (`host`, or `[host]:port`).
    Plain(Vec<String>),
    /// One hashed name: HMAC-SHA1 of the name under the salt.
    Hashed {
        salt: Vec<u8>,
        hash: [u8; 20],
        text: String,
    },
}

/// An entry that passed every check.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    names: Names,
    kind: String,
    /// The key as it is in the line (canonical Base64).
    key: String,
}

impl Entry {
    /// The line that is written: the checked parts and nothing else.
    fn line(&self) -> String {
        let names = match &self.names {
            Names::Plain(names) => names.join(","),
            Names::Hashed { text, .. } => text.clone(),
        };
        format!("{names} {} {}", self.kind, self.key)
    }
}

/// What a line of a file of known hosts is.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Line {
    /// Empty, or a comment.
    Nothing,
    /// A line with a marker.
    Marker,
    /// Something that is not taken.
    Unusable,
    Entry(Entry),
}

fn read_line(line: &str) -> Line {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return Line::Nothing;
    }
    if line.starts_with('@') {
        return Line::Marker;
    }
    if line.len() > MAX_LINE {
        return Line::Unusable;
    }
    let mut words = line.split_ascii_whitespace();
    // What follows the key is a comment: it is not taken over.
    let (Some(names), Some(kind), Some(key)) = (words.next(), words.next(), words.next()) else {
        return Line::Unusable;
    };
    if !KEY_KINDS.contains(&kind) || !key_fits(kind, key) {
        return Line::Unusable;
    }
    let Some(names) = read_names(names) else {
        return Line::Unusable;
    };
    Line::Entry(Entry {
        names,
        kind: kind.to_owned(),
        key: key.to_owned(),
    })
}

/// The names of a line, if every one of them is plainly a host or the
/// line has one hashed name.
fn read_names(field: &str) -> Option<Names> {
    if let Some(rest) = field.strip_prefix("|1|") {
        let (salt, hash) = rest.split_once('|')?;
        let salt = canonical(salt)?;
        let hash: [u8; 20] = canonical(hash)?.try_into().ok()?;
        if salt.len() != 20 {
            return None;
        }
        return Some(Names::Hashed {
            salt,
            hash,
            text: field.to_owned(),
        });
    }
    let names: Option<Vec<String>> = field.split(',').map(read_name).collect();
    let names = names?;
    (!names.is_empty()).then_some(Names::Plain(names))
}

/// One plain name: `host` or `[host]:port`, in small letters.
fn read_name(name: &str) -> Option<String> {
    let host_fits = |host: &str| {
        !host.is_empty()
            && host.len() <= MAX_HOST
            && !host.starts_with('-')
            && host
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b".-_:".contains(&byte))
    };
    if let Some(rest) = name.strip_prefix('[') {
        let (host, port) = rest.split_once("]:")?;
        let fits = !port.is_empty()
            && port.len() <= 5
            && !port.starts_with('0')
            && port.bytes().all(|byte| byte.is_ascii_digit())
            && port
                .parse::<u32>()
                .is_ok_and(|port| (1..=65535).contains(&port));
        if !fits || !host_fits(host) {
            return None;
        }
        return Some(format!("[{}]:{port}", host.to_ascii_lowercase()));
    }
    host_fits(name).then(|| name.to_ascii_lowercase())
}

/// Bytes from canonical Base64 with its padding: what is decoded encodes
/// to the same text.
fn canonical(text: &str) -> Option<Vec<u8>> {
    let bytes = STANDARD.decode(text).ok()?;
    (STANDARD.encode(&bytes) == text).then_some(bytes)
}

/// Takes one string of the SSH wire format off the front.
fn take<'a>(bytes: &mut &'a [u8]) -> Option<&'a [u8]> {
    let all: &'a [u8] = bytes;
    let (length, rest) = all.split_first_chunk::<4>()?;
    let length = usize::try_from(u32::from_be_bytes(*length)).ok()?;
    if rest.len() < length {
        return None;
    }
    let (string, rest) = rest.split_at(length);
    *bytes = rest;
    Some(string)
}

/// Takes the curve and the point of an ECDSA key off the front: the curve
/// has to be this one and the point uncompressed and this long.
fn take_point(rest: &mut &[u8], curve: &str, length: usize) -> bool {
    take(rest) == Some(curve.as_bytes())
        && take(rest).is_some_and(|point| point.len() == length && point[0] == 4)
}

/// Whether the key in the line is canonical Base64 and holds a key of the
/// kind the line names, in the form of that kind and nothing after it.
fn key_fits(kind: &str, key: &str) -> bool {
    let Some(blob) = canonical(key) else {
        return false;
    };
    let mut rest = blob.as_slice();
    if take(&mut rest) != Some(kind.as_bytes()) {
        return false;
    }
    let fits = match kind {
        "ssh-ed25519" => take(&mut rest).is_some_and(|key| key.len() == 32),
        "sk-ssh-ed25519@openssh.com" => {
            take(&mut rest).is_some_and(|key| key.len() == 32)
                && take(&mut rest).is_some_and(|application| !application.is_empty())
        }
        "ecdsa-sha2-nistp256" => take_point(&mut rest, "nistp256", 65),
        "ecdsa-sha2-nistp384" => take_point(&mut rest, "nistp384", 97),
        "ecdsa-sha2-nistp521" => take_point(&mut rest, "nistp521", 133),
        "sk-ecdsa-sha2-nistp256@openssh.com" => {
            take_point(&mut rest, "nistp256", 65)
                && take(&mut rest).is_some_and(|application| !application.is_empty())
        }
        "ssh-rsa" => {
            let exponent = take(&mut rest).is_some_and(|exponent| !exponent.is_empty());
            let modulus = take(&mut rest).is_some_and(|modulus| {
                let first = modulus
                    .iter()
                    .position(|byte| *byte != 0)
                    .unwrap_or(modulus.len());
                modulus.len() - first >= MIN_RSA_BYTES
            });
            exponent && modulus
        }
        _ => false,
    };
    fits && rest.is_empty()
}

/// HMAC-SHA1 of `message` under `key`, as OpenSSH hashes the names in a
/// file of known hosts. Used to compare names, never to keep a secret.
fn hmac_sha1(key: &[u8], message: &[u8]) -> [u8; 20] {
    let mut block = [0u8; 64];
    if key.len() > block.len() {
        block[..20].copy_from_slice(&sha1_smol::Sha1::from(key).digest().bytes());
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = sha1_smol::Sha1::new();
    inner.update(&block.map(|byte| byte ^ 0x36));
    inner.update(message);
    let inner = inner.digest().bytes();
    let mut outer = sha1_smol::Sha1::new();
    outer.update(&block.map(|byte| byte ^ 0x5c));
    outer.update(&inner);
    outer.digest().bytes()
}

/// What two entries have in common by their names.
enum Overlap {
    None,
    /// These plain names.
    Named(Vec<String>),
    /// The same hashed name.
    Hidden,
}

/// The plain names that are the hashed one.
fn hashed_names(salt: &[u8], hash: &[u8; 20], names: &[String]) -> Overlap {
    let found: Vec<String> = names
        .iter()
        .filter(|name| hmac_sha1(salt, name.as_bytes()) == *hash)
        .cloned()
        .collect();
    if found.is_empty() {
        Overlap::None
    } else {
        Overlap::Named(found)
    }
}

fn overlap(a: &Entry, b: &Entry) -> Overlap {
    match (&a.names, &b.names) {
        (Names::Plain(ours), Names::Plain(theirs)) => {
            let shared: Vec<String> = ours
                .iter()
                .filter(|name| theirs.contains(name))
                .cloned()
                .collect();
            if shared.is_empty() {
                Overlap::None
            } else {
                Overlap::Named(shared)
            }
        }
        (Names::Hashed { salt, hash, .. }, Names::Plain(names))
        | (Names::Plain(names), Names::Hashed { salt, hash, .. }) => {
            hashed_names(salt, hash, names)
        }
        (
            Names::Hashed {
                salt: ours,
                hash: our_hash,
                ..
            },
            Names::Hashed {
                salt: theirs,
                hash: their_hash,
                ..
            },
        ) => {
            if ours == theirs && our_hash == their_hash {
                Overlap::Hidden
            } else {
                Overlap::None
            }
        }
    }
}

/// Goes through the file of the Go version (`old`) against what Mimir's
/// file holds (`own`): the lines to add to Mimir's file, in the order of
/// the old file, and what was done. Nothing in `own` is changed.
pub fn merge(own: &str, old: &str) -> (Vec<String>, Report) {
    let mut there: Vec<Entry> = own
        .lines()
        .filter_map(|line| match read_line(line) {
            Line::Entry(entry) => Some(entry),
            _ => None,
        })
        .collect();
    let mut added = Vec::new();
    let mut report = Report::default();
    for line in old.lines() {
        let entry = match read_line(line) {
            Line::Nothing => continue,
            Line::Marker => {
                report.markers += 1;
                continue;
            }
            Line::Unusable => {
                report.skipped += 1;
                continue;
            }
            Line::Entry(entry) => entry,
        };
        let mut covered = BTreeSet::new();
        let mut covered_hidden = false;
        let mut conflicting = BTreeSet::new();
        let mut conflict_hidden = false;
        for known in there.iter().filter(|known| known.kind == entry.kind) {
            let same = known.key == entry.key;
            match overlap(&entry, known) {
                Overlap::None => {}
                Overlap::Named(names) if same => covered.extend(names),
                Overlap::Named(names) => conflicting.extend(names),
                Overlap::Hidden if same => covered_hidden = true,
                Overlap::Hidden => conflict_hidden = true,
            }
        }
        if !conflicting.is_empty() || conflict_hidden {
            // Said by the plain names that clash; a hashed line that
            // clashes with a hashed one has none to say.
            if conflicting.is_empty() {
                report.conflicts_hashed += 1;
            } else {
                report.conflicts.extend(conflicting);
            }
            continue;
        }
        let known = match &entry.names {
            Names::Plain(names) => names.iter().all(|name| covered.contains(name)),
            // A hashed line names one host: if that host is there with
            // this key, so is the line.
            Names::Hashed { .. } => covered_hidden || !covered.is_empty(),
        };
        if known {
            report.known += 1;
            continue;
        }
        match &entry.names {
            Names::Plain(names) => report.taken.extend(names.iter().cloned()),
            Names::Hashed { .. } => report.taken_hashed += 1,
        }
        added.push(entry.line());
        there.push(entry);
    }
    (added, report)
}

/// Reads at most [`MAX_FILE_BYTES`] of a file as text. `Ok(None)` if there
/// is no file.
fn read_text(file: &Path) -> Result<Option<String>, ReadFailure> {
    let opened = match File::open(file) {
        Ok(opened) => opened,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(ReadFailure::Unreadable),
    };
    let mut bytes = Vec::new();
    opened
        .take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ReadFailure::Unreadable)?;
    if bytes.len() > MAX_FILE_BYTES {
        return Err(ReadFailure::TooLarge);
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| ReadFailure::NotText)
}

enum ReadFailure {
    Unreadable,
    TooLarge,
    NotText,
}

/// Takes over the known hosts in the file of the Go version (`old`, only
/// read) into Mimir's own file (`own`). Mimir's file is written only if
/// there is something to add, for its owner alone and whole: into a file
/// beside it first, then in its place.
pub fn import_file(old: &Path, own: &Path) -> Result<Report, ImportError> {
    let old_text = match read_text(old) {
        Ok(Some(text)) => text,
        Ok(None) | Err(ReadFailure::Unreadable) => return Err(ImportError::NoFile),
        Err(ReadFailure::TooLarge) => return Err(ImportError::TooLarge),
        Err(ReadFailure::NotText) => return Err(ImportError::NotText),
    };
    let _writing = WRITING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let own_text = match read_text(own) {
        Ok(text) => text.unwrap_or_default(),
        Err(_) => return Err(ImportError::OwnFile),
    };
    let (added, report) = merge(&own_text, &old_text);
    if added.is_empty() {
        return Ok(report);
    }
    let mut text = own_text;
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    for line in &added {
        text.push_str(line);
        text.push('\n');
    }
    write_whole(own, text.as_bytes()).map_err(|_| ImportError::OwnFile)?;
    Ok(report)
}

/// Puts `bytes` in the place of `file`, so that it is the old file or the
/// new one and never half of either.
fn write_whole(file: &Path, bytes: &[u8]) -> io::Result<()> {
    let directory = file
        .parent()
        .ok_or_else(|| io::Error::other("the file has no directory"))?;
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)?;
    let name = file
        .file_name()
        .ok_or_else(|| io::Error::other("the file has no name"))?;
    let mut beside_name = std::ffi::OsString::from(".");
    beside_name.push(name);
    beside_name.push(".new");
    let beside = directory.join(beside_name);
    // What an import that was cut off left behind.
    let _ = std::fs::remove_file(&beside);
    let mut handle = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&beside)?;
    let written = handle.write_all(bytes).and_then(|()| handle.sync_all());
    drop(handle);
    if let Err(error) = written.and_then(|()| std::fs::rename(&beside, file)) {
        let _ = std::fs::remove_file(&beside);
        return Err(error);
    }
    if let Ok(handle) = File::open(directory) {
        let _ = handle.sync_all();
    }
    Ok(())
}
