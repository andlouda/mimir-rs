//! Mimir's own file of known hosts, and the import of the known hosts of
//! the Go version into it (`docs/SPEC.md`, "Übernahme aus der Go-Version").
//!
//! The file is in the format of OpenSSH and `ssh` reads it beside the
//! user's own files, as one of its global files, which it never writes
//! (`crate::ssh::SshClient::own_known_hosts`). Only this import writes it,
//! and the user who removes an old key on the page "Known hosts"
//! ([`remove_key`]; `docs/SPEC.md`, "Seite 'Bekannte Hosts' und ein
//! geänderter Host-Schlüssel"): one name of one line, checked under the
//! same lock that the line still holds the key the user was shown.
//! Nothing of the user's `~/.ssh` is written here. The import reads the
//! user's own files of known hosts, those `ssh -G` names, to compare with
//! them ([`import_file_checked`]; finding M8).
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
//! - A line that names a host which Mimir's file or the user's files know,
//!   but not with this key (another key of any kind, a certificate
//!   authority, a line that excludes the host), is not taken and is said
//!   as a conflict: nothing that is there is overwritten, and no second
//!   key for a host is trusted unasked (findings M2, M8). Where Mimir
//!   cannot tell whether a line of those files is for a host, that is a
//!   conflict as well (finding M3); every line there that could name a
//!   host is read for this, not only those the import would take. A line
//!   whose names and key are all there already is counted as known.
//!   Hashed names are compared by computing the hash of the plain names
//!   (HMAC-SHA1, as OpenSSH does; `docs/BLOCKED.md`, "Gehashte Einträge in
//!   `known_hosts` importieren?"), so a user with `HashKnownHosts yes`
//!   sees a conflict only where there is one. A hashed name in those files
//!   that Mimir cannot read is a conflict for every host, unless the files
//!   have this very key for it (decision of 23 December 2026).

use std::collections::BTreeSet;
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use base64::Engine as _;
use mimir_proto::ssh::HostKeyFingerprint;
use mimir_proto::Response;
use sha2::{Digest, Sha256};

use crate::line_file::{self, Held};
use crate::patience::Deadline;

mod compare;
mod file;

#[cfg(test)]
use compare::pattern_matches;
pub use compare::{merge, merge_against};
use compare::{read_words, says_of_name, Says, Word};
pub use file::files_named;
#[cfg(test)]
use file::hmac_sha1;
use file::{canonical, hashed_name, hashes_to, read_line, read_name, Entry, Line, Names};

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

/// The most hosts of the file of the Go version for which `ssh -G` is asked
/// which files of known hosts it reads; a file with more is not taken over.
pub const MAX_ASKED_HOSTS: usize = 512;

/// The fewest bytes of the modulus of an RSA key that is taken (2048 bits).
const MIN_RSA_BYTES: usize = 256;

/// One import or removal at a time reads and writes Mimir's file, in this
/// program.
static WRITING: Mutex<()> = Mutex::new(());

/// Whoever reads, changes and writes Mimir's file, one after the other over
/// all windows: two that read the same text would each write back what the
/// other took out (review of `aff75f1c`, L6). `ssh` only adds lines to the
/// file, and knows nothing of this lock.
struct Writers {
    _this_run: MutexGuard<'static, ()>,
    /// The directory of the file; `None` where there is none yet, and so no
    /// file somebody else could be changing.
    directory: Option<File>,
}

impl Writers {
    fn of(own: &Path) -> Result<Self, ()> {
        let this_run = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
        let directory = match File::open(own.parent().ok_or(())?) {
            Ok(directory) => Some(directory),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(_) => return Err(()),
        };
        Ok(Self {
            _this_run: this_run,
            directory,
        })
    }

    fn alone(&self) -> Result<Option<Held<'_>>, ()> {
        let deadline = Deadline::after(crate::audit::RECORD_PATIENCE);
        self.directory
            .as_ref()
            .map(|directory| line_file::alone(directory, deadline, &mut None))
            .transpose()
            .map_err(|_| ())
    }
}

/// What an import did, counted by lines of the file of the Go version.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// The names of the lines that were taken, each once.
    pub taken: BTreeSet<String>,
    /// How many hashed lines were taken.
    pub taken_hashed: u32,
    /// How many lines Mimir's file knew already.
    pub known: u32,
    /// The names for which Mimir's file or the user's files have another
    /// key, or for which Mimir cannot tell what they have.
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
    /// The user's own files of known hosts could not be named (`ssh -G`)
    /// or read whole: without them nothing is compared, and nothing is
    /// taken over.
    #[error("your own files of known hosts could not be found or read, so nothing was taken over")]
    UsersFiles,
}

/// One key a line of a file of known hosts names, as the page "Known hosts"
/// lists it (`docs/SPEC.md`, "Seite 'Bekannte Hosts' und ein geänderter
/// Host-Schlüssel"). Read from a file: data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedKey {
    /// The line it stands in, counted from 1 as `ssh` counts.
    pub line: u32,
    /// The names as the line has them; empty for a hashed one, which says
    /// none.
    pub names: Vec<String>,
    pub kind: String,
    pub fingerprint: HostKeyFingerprint,
}

/// The fingerprint of a key in the Base64 of a line, as `ssh` prints it.
pub(crate) fn fingerprint_of(key: &str) -> Option<HostKeyFingerprint> {
    let digest = Sha256::digest(canonical(key)?);
    HostKeyFingerprint::parse(&format!("SHA256:{}", STANDARD_NO_PAD.encode(digest)))
}

/// The key of the line at `index` (from 0) with the words of its names.
/// `None` for a line that is empty, a comment, one with a marker, or one
/// whose key cannot be read.
fn listed(index: usize, line: &str) -> Option<(Vec<Word>, ListedKey)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with(['#', '@']) {
        return None;
    }
    let mut parts = line.split_ascii_whitespace();
    let (names, kind, key) = (parts.next()?, parts.next()?, parts.next()?);
    let fingerprint = fingerprint_of(key)?;
    let shown = if names.starts_with('|') {
        Vec::new()
    } else {
        names
            .split(',')
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect()
    };
    Some((
        read_words(names),
        ListedKey {
            line: u32::try_from(index + 1).ok()?,
            names: shown,
            kind: kind.to_owned(),
            fingerprint,
        },
    ))
}

/// Whether a line holds something at all.
fn says_something(line: &str) -> bool {
    let line = line.trim();
    !line.is_empty() && !line.starts_with('#')
}

/// Every key in a file of known hosts, in its order, and how many lines
/// say something Mimir reads no key from.
pub fn every_key(text: &str) -> (Vec<ListedKey>, u32) {
    let mut keys = Vec::new();
    let mut others = 0u32;
    for (index, line) in text.lines().enumerate() {
        match listed(index, line) {
            Some((_, key)) => keys.push(key),
            None if says_something(line) => others = others.saturating_add(1),
            None => {}
        }
    }
    (keys, others)
}

/// The keys a file of known hosts has for the host `ssh` looks up as
/// `name` ([`lookup_name`]), in the order of the file.
pub fn keys_for(text: &str, name: &str) -> Vec<ListedKey> {
    text.lines()
        .enumerate()
        .filter_map(|(index, line)| listed(index, line))
        .filter(|(words, _)| says_of_name(words, name) == Says::Matches)
        .map(|(_, key)| key)
        .collect()
}

/// `name` in the form `ssh` looks a host up in a file of known hosts, if it
/// can be one: `host` for port 22, else `[host]:port`, in small letters.
pub fn known_name(name: &str) -> Option<String> {
    read_name(name)
}

/// The name `ssh` looks a host up by, from what `ssh -G` prints for it: the
/// `HostKeyAlias` of the user's settings if there is one, else the host and
/// the port it connects to. `None` if the dump does not say it.
pub fn lookup_name(dump: &str) -> Option<String> {
    let value = |wanted: &str| {
        dump.lines()
            .filter_map(|line| line.split_once(' '))
            .find(|(key, _)| *key == wanted)
            .map(|(_, value)| value.trim())
    };
    if let Some(alias) = value("hostkeyalias").filter(|alias| !matches!(*alias, "" | "none")) {
        return read_name(alias);
    }
    let (host, port) = (value("hostname")?, value("port")?);
    if port == "22" {
        read_name(host)
    } else {
        read_name(&format!("[{host}]:{port}"))
    }
}

/// Why an old key was not removed from Mimir's file. Nothing in the file
/// has changed then.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum RemoveError {
    #[error("Mimir's own file of known hosts could not be read or written")]
    OwnFile,
    #[error("the line does not hold the key that was shown any more; nothing was removed")]
    NotAsShown,
    #[error("the line is for hosts by a pattern; Mimir does not change it")]
    Pattern,
    #[error("the log cannot be written, so nothing was removed")]
    NotLogged,
}

/// The text of a file of known hosts without the host `name` in the line
/// `line`, which has to hold the key `shown` for that host now. Of that
/// line only the name goes; the line goes if it names no other host. Every
/// other byte stays as it is.
pub fn without_key(
    text: &str,
    name: &str,
    line: u32,
    shown: &HostKeyFingerprint,
) -> Result<String, RemoveError> {
    let mut left = String::with_capacity(text.len());
    let mut found = false;
    for (index, raw) in text.split_inclusive('\n').enumerate() {
        if u32::try_from(index + 1) != Ok(line) {
            left.push_str(raw);
            continue;
        }
        let (words, key) = listed(index, raw).ok_or(RemoveError::NotAsShown)?;
        if says_of_name(&words, name) != Says::Matches || key.fingerprint != *shown {
            return Err(RemoveError::NotAsShown);
        }
        // Mimir writes neither patterns nor exclusions; a line with one was
        // written by hand and means more hosts than this one.
        let plain = words.iter().all(|word| match word {
            Word::Hashed { .. } => true,
            Word::Unreadable => false,
            Word::Pattern { pattern, negated } => !negated && !pattern.contains(['*', '?']),
        });
        if !plain {
            return Err(RemoveError::Pattern);
        }
        found = true;
        if let Some(rest) = without_name(raw, name) {
            left.push_str(&rest);
        }
    }
    if found {
        Ok(left)
    } else {
        Err(RemoveError::NotAsShown)
    }
}

/// A line without one of its names; `None` if it has no other.
fn without_name(raw: &str, name: &str) -> Option<String> {
    let start = raw.len() - raw.trim_start().len();
    let end = start + raw[start..].find(|c: char| c.is_ascii_whitespace())?;
    let field = &raw[start..end];
    if field.starts_with('|') {
        return None;
    }
    let others: Vec<&str> = field
        .split(',')
        .filter(|other| !other.is_empty() && !other.eq_ignore_ascii_case(name))
        .collect();
    (!others.is_empty()).then(|| format!("{}{}{}", &raw[..start], others.join(","), &raw[end..]))
}

/// Removes the key `shown` of the host `name` in the line `line` from
/// Mimir's own file `own`, and nothing else ([`without_key`]). The file is
/// read, checked and written whole in its place under the one lock of its
/// writers. `log` writes the entry of the log right before the change;
/// where it says no, nothing is removed.
pub fn remove_key(
    own: &Path,
    name: &str,
    line: u32,
    shown: &HostKeyFingerprint,
    log: impl FnOnce() -> bool,
) -> Result<(), RemoveError> {
    remove_key_told(own, name, line, shown, log, |_, _| {})
}

/// [`remove_key`], which tells `written` what the file held before and what
/// Mimir wrote into it: the very texts, never read a second time. Told
/// while no other write of Mimir's can come between.
pub(crate) fn remove_key_told(
    own: &Path,
    name: &str,
    line: u32,
    shown: &HostKeyFingerprint,
    log: impl FnOnce() -> bool,
    written: impl FnOnce(&str, &str),
) -> Result<(), RemoveError> {
    let writers = Writers::of(own).map_err(|()| RemoveError::OwnFile)?;
    let _alone = writers.alone().map_err(|()| RemoveError::OwnFile)?;
    let text = match read_text(own) {
        Ok(Some(text)) => text,
        Ok(None) => return Err(RemoveError::NotAsShown),
        Err(_) => return Err(RemoveError::OwnFile),
    };
    let left = without_key(&text, name, line, shown)?;
    if !log() {
        return Err(RemoveError::NotLogged);
    }
    crate::whole_file::write(own, left.as_bytes()).map_err(|_| RemoveError::OwnFile)?;
    written(&text, &left);
    Ok(())
}

/// The text of a file of known hosts, for looking at it: `Ok(None)` if
/// there is no file, `Err` if it cannot be read whole as text.
pub(crate) fn text_of(file: &Path) -> Result<Option<String>, ()> {
    read_text(file).map_err(|_| ())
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
    import_file_checked(old, own, |_| Some(Vec::new()))
}

/// The hosts the plain names of the file of the Go version name, with
/// their ports (22 where a name has none), each once, in small letters:
/// for whom the user's own settings are asked which files of known hosts
/// they read ([`import_file_checked`]).
pub fn hosts_in(old: &str) -> Vec<(String, u16)> {
    let mut hosts: BTreeSet<(String, u16)> = BTreeSet::new();
    for line in old.lines() {
        let Line::Entry(Entry {
            names: Names::Plain(names),
            ..
        }) = read_line(line)
        else {
            continue;
        };
        for name in names {
            let host = match name
                .strip_prefix('[')
                .and_then(|rest| rest.split_once("]:"))
            {
                Some((host, port)) => port.parse().ok().map(|port| (host.to_owned(), port)),
                None => Some((name.clone(), 22)),
            };
            hosts.extend(host);
        }
    }
    hosts.into_iter().collect()
}

/// [`import_file`], compared with the user's own files of known hosts as
/// well (finding M8): `users_files` is told the hosts of the old file
/// ([`hosts_in`]) and names the files `ssh` reads for them
/// (`userknownhostsfile`, `globalknownhostsfile` of `ssh -G`); `None` if
/// that could not be found out, or if one of them cannot be named as a
/// file ([`files_named`]). Those files are only read. If they cannot be
/// named, or one that is there cannot be read whole, nothing is taken
/// over: a line Mimir could not compare could trust a key the user has
/// replaced.
pub fn import_file_checked(
    old: &Path,
    own: &Path,
    users_files: impl FnOnce(&[(String, u16)]) -> Option<Vec<std::path::PathBuf>>,
) -> Result<Report, ImportError> {
    import_file_told(old, own, users_files, |_, _| {})
}

/// [`import_file_checked`], which tells `written` what Mimir's file held
/// before and what was written into it, as [`remove_key_told`] does.
pub(crate) fn import_file_told(
    old: &Path,
    own: &Path,
    users_files: impl FnOnce(&[(String, u16)]) -> Option<Vec<std::path::PathBuf>>,
    written: impl FnOnce(&str, &str),
) -> Result<Report, ImportError> {
    let old_text = match read_text(old) {
        Ok(Some(text)) => text,
        Ok(None) | Err(ReadFailure::Unreadable) => return Err(ImportError::NoFile),
        Err(ReadFailure::TooLarge) => return Err(ImportError::TooLarge),
        Err(ReadFailure::NotText) => return Err(ImportError::NotText),
    };
    let files = users_files(&hosts_in(&old_text)).ok_or(ImportError::UsersFiles)?;
    let mut users = Vec::new();
    let mut seen = BTreeSet::new();
    for file in files {
        // Mimir's own file is read as Mimir's below.
        if file == own || !seen.insert(file.clone()) {
            continue;
        }
        match read_text(&file) {
            Ok(Some(text)) => users.push(text),
            Ok(None) => {}
            Err(_) => return Err(ImportError::UsersFiles),
        }
    }
    let writers = Writers::of(own).map_err(|()| ImportError::OwnFile)?;
    let _alone = writers.alone().map_err(|()| ImportError::OwnFile)?;
    let own_text = match read_text(own) {
        Ok(text) => text.unwrap_or_default(),
        Err(_) => return Err(ImportError::OwnFile),
    };
    let users: Vec<&str> = users.iter().map(String::as_str).collect();
    let (added, report) = merge_against(&own_text, &users, &old_text);
    if added.is_empty() {
        return Ok(report);
    }
    let mut text = own_text.clone();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    for line in &added {
        text.push_str(line);
        text.push('\n');
    }
    crate::whole_file::write(own, text.as_bytes()).map_err(|_| ImportError::OwnFile)?;
    written(&own_text, &text);
    Ok(report)
}

#[cfg(test)]
mod tests;
