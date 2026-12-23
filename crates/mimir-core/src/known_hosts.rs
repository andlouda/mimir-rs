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
use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;
use std::sync::Mutex;

use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use base64::Engine as _;
use mimir_proto::ssh::HostKeyFingerprint;
use mimir_proto::Response;
use sha2::{Digest, Sha256};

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

/// One import or removal at a time reads and writes Mimir's file.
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

/// What one word of `userknownhostsfile` or `globalknownhostsfile` names.
#[derive(Debug, Clone, PartialEq, Eq)]
enum FileWord {
    /// `/dev/null` or `none`: no file.
    NoFile,
    /// This file.
    File(std::path::PathBuf),
    /// A word Mimir cannot turn into the file `ssh` reads: a token `ssh`
    /// would still replace (`%`, `${VAR}`), the home of another user
    /// (`~user/`), `~/` without a known home, a quote, or a path that is
    /// not absolute. What `ssh` reads there cannot be compared.
    Unresolved,
}

fn file_word(word: &str, home: Option<&Path>) -> FileWord {
    if matches!(word, "/dev/null" | "none") {
        return FileWord::NoFile;
    }
    if word.contains(['%', '$', '"', '\'', '\\']) {
        return FileWord::Unresolved;
    }
    let path = match (word.strip_prefix("~/"), home) {
        (Some(below), Some(home)) => home.join(below),
        (Some(_), None) => return FileWord::Unresolved,
        // `~`, `~user/…`: not this user's home, or not a file.
        (None, _) if word.starts_with('~') => return FileWord::Unresolved,
        (None, _) => std::path::PathBuf::from(word),
    };
    if path.is_absolute() {
        FileWord::File(path)
    } else {
        FileWord::Unresolved
    }
}

/// Which files of known hosts `ssh -G` names in its dump: the words of
/// `userknownhostsfile` and `globalknownhostsfile`, `~/` below `home`.
/// `/dev/null` and `none` name no file.
///
/// `None` if the dump does not name both settings, or if one word cannot
/// be turned into the file `ssh` reads ([`FileWord::Unresolved`]): what is
/// not read cannot be compared, and a comparison that leaves out a file
/// could trust a key the user has replaced there (finding M3). The import
/// then takes nothing over.
pub fn files_named(dump: &str, home: Option<&Path>) -> Option<Vec<std::path::PathBuf>> {
    let mut files = Vec::new();
    let (mut user_named, mut global_named) = (false, false);
    for line in dump.lines() {
        let Some((key, value)) = line.split_once(' ') else {
            continue;
        };
        match key {
            "userknownhostsfile" => user_named = true,
            "globalknownhostsfile" => global_named = true,
            _ => continue,
        }
        for word in value.split_ascii_whitespace() {
            match file_word(word, home) {
                FileWord::NoFile => {}
                FileWord::File(path) => {
                    if !files.contains(&path) {
                        files.push(path);
                    }
                }
                FileWord::Unresolved => return None,
            }
        }
    }
    (user_named && global_named).then_some(files)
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
    if field.starts_with('|') {
        let (salt, hash) = hashed_name(field)?;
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

/// The salt and the hash of one hashed name (`|1|salt|hash`, 20 bytes
/// each), as OpenSSH reads it; `None` where OpenSSH cannot read it either.
fn hashed_name(field: &str) -> Option<(Vec<u8>, [u8; 20])> {
    let rest = field.strip_prefix("|1|")?;
    let (salt, hash) = rest.split_once('|')?;
    let salt = canonical(salt)?;
    let hash: [u8; 20] = canonical(hash)?.try_into().ok()?;
    (salt.len() == 20).then_some((salt, hash))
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

/// Whether the hashed name `salt`, `hash` is the plain name `name`. The
/// one place where a plain name is compared with a hashed one: `name` is
/// hashed byte for byte as it is given, in the form `ssh` looks it up
/// (small letters, `[host]:port` for a port other than 22; see
/// [`says_of_name`]). Tested against RFC 2202 and a line `ssh` wrote.
fn hashes_to(salt: &[u8], hash: &[u8; 20], name: &str) -> bool {
    hmac_sha1(salt, name.as_bytes()) == *hash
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
        .filter(|name| hashes_to(salt, hash, name))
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
    merge_against(own, &[], old)
}

/// One word of the names of a line in a file that is compared with
/// (Mimir's own or one of the user's), as `ssh` matches it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Word {
    /// A hashed name (`|1|salt|hash`).
    Hashed { salt: Vec<u8>, hash: [u8; 20] },
    /// A field that starts with `|` and that Mimir cannot read as a
    /// hashed name: bad Base64, Base64 that is not canonical, a salt or a
    /// hash that is not 20 bytes, a magic other than `|1|`. OpenSSH skips
    /// such a line as invalid (`hostkeys_foreach_file`, "bad host hash"),
    /// but Mimir cannot tell what the user meant by it, so it says
    /// [`Says::CannotTell`] of every host: no key is trusted because a
    /// line could not be read (`docs/SPEC.md`, finding M3; decision of
    /// 23 December 2026).
    Unreadable,
    /// A name or a pattern (`*`, `?`) in small letters; `negated` after
    /// a `!`. A plain name is a pattern without a wildcard.
    Pattern { pattern: String, negated: bool },
}

/// A line of a file that is compared with, read as `ssh` reads it: every
/// word of its names is kept, whatever its key is. Nothing that could
/// name a host is skipped (finding M3).
#[derive(Debug, Clone)]
struct Compared {
    words: Vec<Word>,
    /// The kind and the key, as written; `None` for a line with a marker
    /// (`@cert-authority`: a host it names is trusted by another key than
    /// any of the old file) or without a key.
    key: Option<(String, String)>,
}

/// The names field of a compared line, word by word. A field that starts
/// with `|` is one hashed name, as OpenSSH reads it.
fn read_words(field: &str) -> Vec<Word> {
    if field.starts_with('|') {
        return vec![match hashed_name(field) {
            Some((salt, hash)) => Word::Hashed { salt, hash },
            None => Word::Unreadable,
        }];
    }
    field
        .split(',')
        .filter(|word| !word.is_empty())
        .map(|word| {
            let (negated, pattern) = match word.strip_prefix('!') {
                Some(rest) => (true, rest),
                None => (false, word),
            };
            Word::Pattern {
                pattern: pattern.to_ascii_lowercase(),
                negated,
            }
        })
        .collect()
}

/// Every line of a file that is compared with, and the keys it revokes
/// (`@revoked`, whatever names they stand with). Unlike [`read_line`],
/// which takes only what is plainly an entry, this keeps every line that
/// has names: a key of a kind Mimir does not take (`ssh-dss`, short RSA,
/// a certificate), a pattern, a negation or a long line still tells that
/// the file knows a host.
fn read_compared(text: &str) -> (Vec<Compared>, BTreeSet<(String, String)>) {
    let mut lines = Vec::new();
    let mut revoked = BTreeSet::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut words = line.split_ascii_whitespace();
        let marker = if line.starts_with('@') {
            words.next()
        } else {
            None
        };
        let (names, kind, key) = (words.next(), words.next(), words.next());
        if marker == Some("@revoked") {
            if let (Some(kind), Some(key)) = (kind, key) {
                revoked.insert((kind.to_owned(), key.to_owned()));
            }
            continue;
        }
        let Some(names) = names else {
            // A marker alone names no host.
            continue;
        };
        let key = match (marker, kind, key) {
            (None, Some(kind), Some(key)) => Some((kind.to_owned(), key.to_owned())),
            _ => None,
        };
        lines.push(Compared {
            words: read_words(names),
            key,
        });
    }
    (lines, revoked)
}

/// Whether `text` matches `pattern` as OpenSSH matches a host pattern:
/// `*` any run of bytes, `?` one byte. Both in small letters. Linear in
/// steps per byte of `text` times bytes of `pattern` at most, however
/// many wildcards the pattern has.
fn pattern_matches(pattern: &[u8], text: &[u8]) -> bool {
    let (mut p, mut t) = (0, 0);
    // Where the last `*` was, and where in `text` it is tried to end.
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == b'?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == b'*' {
            star = Some((p, t));
            p += 1;
        } else if let Some((star_p, star_t)) = star {
            p = star_p + 1;
            t = star_t + 1;
            star = Some((star_p, star_t + 1));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|byte| *byte == b'*')
}

/// What one compared line says of one host of the old file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Says {
    /// The line is not for this host.
    Nothing,
    /// The line is for this host.
    Matches,
    /// The line names this host after a `!`: it is not for it.
    Excludes,
    /// Mimir cannot tell whether the line is for this host: a pattern or
    /// another salt against a hashed name of the old file, or a hashed
    /// name Mimir cannot read ([`Word::Unreadable`]). Never read as
    /// [`Says::Nothing`].
    CannotTell,
}

/// What the words of a line say of the plain name `name`.
///
/// `name` is in small letters and in the form `ssh` looks a host up in a
/// file of known hosts (`host` for port 22, `[host]:port` otherwise;
/// [`read_name`]). A hashed word matches if the HMAC-SHA1 of exactly
/// those bytes under its salt is its hash: that is what `ssh` writes with
/// `HashKnownHosts yes` and what `ssh-keygen -H` makes of a plain name
/// (OpenSSH `host_hash` over the name `put_host_port` gives; `ssh` lowers
/// the host name before it looks it up).
fn says_of_name(words: &[Word], name: &str) -> Says {
    let (mut matched, mut excluded, mut unsure) = (false, false, false);
    for word in words {
        match word {
            Word::Hashed { salt, hash } => matched |= hashes_to(salt, hash, name),
            Word::Unreadable => unsure = true,
            Word::Pattern { pattern, negated } => {
                if pattern_matches(pattern.as_bytes(), name.as_bytes()) {
                    if *negated {
                        excluded = true;
                    } else {
                        matched = true;
                    }
                }
            }
        }
    }
    if excluded {
        Says::Excludes
    } else if unsure {
        Says::CannotTell
    } else if matched {
        Says::Matches
    } else {
        Says::Nothing
    }
}

/// What the words of a line say of the hashed name `salt`, `hash` of the
/// old file, and the plain name of it, if a word says it.
fn says_of_hashed(words: &[Word], salt: &[u8], hash: &[u8; 20]) -> (Says, Option<String>) {
    let (mut matched, mut excluded, mut unsure) = (false, false, false);
    let mut plain = None;
    for word in words {
        match word {
            Word::Hashed {
                salt: theirs,
                hash: their_hash,
            } => {
                if theirs.as_slice() == salt {
                    matched |= their_hash == hash;
                } else {
                    // Another salt: the same host or another, no telling.
                    unsure = true;
                }
            }
            Word::Unreadable => unsure = true,
            Word::Pattern { pattern, negated } => {
                if pattern.contains(['*', '?']) {
                    unsure = true;
                } else if hashes_to(salt, hash, pattern) {
                    plain = Some(pattern.clone());
                    if *negated {
                        excluded = true;
                    } else {
                        matched = true;
                    }
                }
            }
        }
    }
    let says = if excluded {
        Says::Excludes
    } else if unsure {
        Says::CannotTell
    } else if matched {
        Says::Matches
    } else {
        Says::Nothing
    };
    (says, plain)
}

/// What the compared files say of one host of the old file with one key.
#[derive(Debug, Default)]
struct Verdict {
    /// A line for the host has this key.
    has_key: bool,
    /// A line for the host has another key of the same kind, or a line
    /// that excludes the host has this key.
    clash: bool,
    /// A line for the host has a key of another kind (or one Mimir cannot
    /// read), excludes it, or may be for it: the files know the host
    /// otherwise than with this key, or Mimir cannot tell.
    unsure: bool,
    /// Plain names that stand for the host (for a hashed one).
    names: BTreeSet<String>,
}

impl Verdict {
    /// Whether the line of the old file is a conflict: what the files say
    /// of the host does not plainly agree with its key (findings M2, M3).
    fn conflict(&self) -> bool {
        self.clash || (self.unsure && !self.has_key)
    }
}

fn verdict(
    there: &[Compared],
    this: &(String, String),
    says: impl Fn(&[Word]) -> (Says, Option<String>),
) -> Verdict {
    let mut verdict = Verdict::default();
    for line in there {
        let (said, name) = says(&line.words);
        if said == Says::Nothing {
            continue;
        }
        let same_key = line.key.as_ref() == Some(this);
        let same_kind = line.key.as_ref().is_some_and(|(kind, _)| *kind == this.0);
        match said {
            Says::Nothing => {}
            Says::Excludes if same_key => verdict.clash = true,
            Says::Excludes | Says::CannotTell => verdict.unsure = true,
            Says::Matches if same_key => verdict.has_key = true,
            Says::Matches if same_kind => verdict.clash = true,
            Says::Matches => verdict.unsure = true,
        }
        verdict.names.extend(name);
    }
    verdict
}

/// [`merge`], and against the user's own files of known hosts as well
/// (`users`, their texts; finding M8): a line the user's files know with
/// the same key is counted as known, one whose key they revoke is a
/// conflict and is not taken. Only Mimir's file gets lines; the user's
/// are only read.
///
/// Against what is there before the import (Mimir's file and the user's),
/// a line is a conflict unless every one of its hosts is either unknown
/// there or known with this key (finding M2: a host known only with a key
/// of another kind may have been set up anew, and its old key would be
/// trusted again). Every line there that could name a host is compared
/// ([`read_compared`]); where Mimir cannot tell whether a line is for a
/// host (a pattern against a hashed name, two hashed names with other
/// salts), that is a conflict too (finding M3). Among the lines of the old
/// file itself, only another key of the same kind is a conflict: a host
/// has keys of several kinds.
pub fn merge_against(own: &str, users: &[&str], old: &str) -> (Vec<String>, Report) {
    let (mut there, mut revoked) = read_compared(own);
    for text in users {
        let (lines, keys) = read_compared(text);
        there.extend(lines);
        revoked.extend(keys);
    }
    let mut taken_now: Vec<Entry> = Vec::new();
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
        let this = (entry.kind.clone(), entry.key.clone());
        let mut covered = BTreeSet::new();
        let mut covered_hidden = false;
        let mut conflicting = BTreeSet::new();
        let mut conflict_hidden = false;
        // A key the user's files revoke is never trusted again here.
        if revoked.contains(&this) {
            match &entry.names {
                Names::Plain(names) => conflicting.extend(names.iter().cloned()),
                Names::Hashed { .. } => conflict_hidden = true,
            }
        }
        match &entry.names {
            Names::Plain(names) => {
                for name in names {
                    let said = verdict(&there, &this, |words| (says_of_name(words, name), None));
                    if said.conflict() {
                        conflicting.insert(name.clone());
                    } else if said.has_key {
                        covered.insert(name.clone());
                    }
                }
            }
            Names::Hashed { salt, hash, .. } => {
                let said = verdict(&there, &this, |words| says_of_hashed(words, salt, hash));
                if said.conflict() {
                    if said.names.is_empty() {
                        conflict_hidden = true;
                    } else {
                        conflicting.extend(said.names);
                    }
                } else if said.has_key {
                    covered_hidden = true;
                }
            }
        }
        // The lines taken from the old file in this import.
        for known in taken_now.iter().filter(|known| known.kind == entry.kind) {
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
        taken_now.push(entry);
    }
    (added, report)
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
fn fingerprint_of(key: &str) -> Option<HostKeyFingerprint> {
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
    let _writing = WRITING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let text = match read_text(own) {
        Ok(Some(text)) => text,
        Ok(None) => return Err(RemoveError::NotAsShown),
        Err(_) => return Err(RemoveError::OwnFile),
    };
    let left = without_key(&text, name, line, shown)?;
    if !log() {
        return Err(RemoveError::NotLogged);
    }
    write_whole(own, left.as_bytes()).map_err(|_| RemoveError::OwnFile)?;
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
    let _writing = WRITING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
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
    write_whole(own, text.as_bytes()).map_err(|_| ImportError::OwnFile)?;
    written(&own_text, &text);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// An Ed25519 host key in the form of a file of known hosts, made of
    /// 32 bytes of `byte` (no key of anybody's).
    fn ed25519(byte: u8) -> String {
        let mut blob = Vec::new();
        blob.extend_from_slice(&11u32.to_be_bytes());
        blob.extend_from_slice(b"ssh-ed25519");
        blob.extend_from_slice(&32u32.to_be_bytes());
        blob.extend_from_slice(&[byte; 32]);
        STANDARD.encode(blob)
    }

    #[test]
    fn a_key_the_users_own_file_has_replaced_is_a_conflict_and_not_taken() {
        // The Go version knew the old key; the user's own file has the new
        // one since the host was rotated. Taking the old one into Mimir's
        // file, which `ssh` reads beside the user's, would let a host with
        // the old key in again (finding M8).
        let old = format!("build.example ssh-ed25519 {}\n", ed25519(1));
        let users = format!("build.example ssh-ed25519 {}\n", ed25519(2));
        let (added, report) = merge_against("", &[&users], &old);
        assert!(added.is_empty(), "{added:?}");
        assert_eq!(
            report.conflicts,
            BTreeSet::from(["build.example".to_owned()])
        );
        // Compared with Mimir's file alone, as before, it would be taken.
        let (added, _) = merge("", &old);
        assert_eq!(added.len(), 1);
    }

    #[test]
    fn a_key_the_users_own_file_knows_already_is_not_written_again() {
        let line = format!("build.example ssh-ed25519 {}\n", ed25519(3));
        let (added, report) = merge_against("", &[&line], &line);
        assert!(added.is_empty());
        assert_eq!(report.known, 1);
        assert!(report.conflicts.is_empty());
    }

    #[test]
    fn a_key_the_users_own_file_revokes_is_a_conflict() {
        let old = format!("build.example ssh-ed25519 {}\n", ed25519(4));
        let users = format!("@revoked * ssh-ed25519 {}\n", ed25519(4));
        let (added, report) = merge_against("", &[&users], &old);
        assert!(added.is_empty());
        assert_eq!(
            report.conflicts,
            BTreeSet::from(["build.example".to_owned()])
        );
    }

    #[test]
    fn a_key_for_another_host_or_port_in_the_users_file_is_no_conflict() {
        let old = format!(
            "build.example ssh-ed25519 {}\n[build.example]:2222 ssh-ed25519 {}\n",
            ed25519(5),
            ed25519(6)
        );
        // Another host, and the same host under another port.
        let users = format!(
            "other.example ssh-ed25519 {}\n[build.example]:2200 ssh-ed25519 {}\n",
            ed25519(7),
            ed25519(8)
        );
        let (added, report) = merge_against("", &[&users], &old);
        assert_eq!(added.len(), 2, "{report:?}");
        assert!(report.conflicts.is_empty());
    }

    #[test]
    fn the_hosts_of_the_old_file_are_named_with_their_ports() {
        let old = format!(
            "a.example,[b.example]:2222 ssh-ed25519 {}\nA.example ssh-ed25519 {}\n",
            ed25519(9),
            ed25519(9)
        );
        assert_eq!(
            hosts_in(&old),
            [("a.example".to_owned(), 22), ("b.example".to_owned(), 2222)]
        );
    }

    #[test]
    fn the_files_ssh_g_names_are_read_and_dev_null_is_none() {
        let dump = "user dev\n\
                    userknownhostsfile ~/.ssh/known_hosts /dev/null\n\
                    globalknownhostsfile /etc/ssh/ssh_known_hosts none\n";
        let home = Path::new("/home/dev");
        assert_eq!(
            files_named(dump, Some(home)),
            Some(vec![
                std::path::PathBuf::from("/home/dev/.ssh/known_hosts"),
                std::path::PathBuf::from("/etc/ssh/ssh_known_hosts"),
            ])
        );
        // Without a home the file below it cannot be named: nothing is
        // compared (it was left out before, and the rest compared).
        assert_eq!(files_named(dump, None), None);
    }

    #[test]
    fn a_file_word_that_cannot_be_named_as_a_file_names_no_files_at_all() {
        // Before finding M3 each of these words was left out and the other
        // files were returned, as if `ssh` read nothing there; the import
        // then compared with too few files and took the old key.
        let home = Path::new("/home/dev");
        for word in [
            "/srv/k/%h",
            "%d/.ssh/known_hosts",
            "${HOME}/.ssh/known_hosts",
            "$HOME/.ssh/known_hosts",
            "~other/.ssh/known_hosts",
            "~",
            "relative/known_hosts",
            "\"/srv/k/with space\"",
        ] {
            let dump = format!(
                "userknownhostsfile ~/.ssh/known_hosts {word}\n\
                 globalknownhostsfile /etc/ssh/ssh_known_hosts\n"
            );
            assert_eq!(files_named(&dump, Some(home)), None, "{word}");
        }
        // A dump that does not name both settings does not say what `ssh`
        // reads.
        assert_eq!(
            files_named("userknownhostsfile ~/.ssh/known_hosts\n", Some(home)),
            None
        );
        assert_eq!(
            files_named(
                "globalknownhostsfile /etc/ssh/ssh_known_hosts\n",
                Some(home)
            ),
            None
        );
        // Settings that name no file at all name no file, and that is known.
        assert_eq!(
            files_named(
                "userknownhostsfile /dev/null\nglobalknownhostsfile none\n",
                Some(home)
            ),
            Some(Vec::new())
        );
    }

    /// An ECDSA host key on nistp256 made of `byte` (no key of anybody's).
    fn ecdsa(byte: u8) -> String {
        let mut point = vec![4u8];
        point.extend_from_slice(&[byte; 64]);
        let mut blob = Vec::new();
        let parts: [&[u8]; 3] = [b"ecdsa-sha2-nistp256", b"nistp256", point.as_slice()];
        for part in parts {
            blob.extend_from_slice(&u32::try_from(part.len()).unwrap().to_be_bytes());
            blob.extend_from_slice(part);
        }
        STANDARD.encode(blob)
    }

    /// A key blob of a kind Mimir does not take: DSA, or RSA with 1024
    /// bits (no key of anybody's).
    fn untaken(kind: &str) -> String {
        let parts: Vec<Vec<u8>> = match kind {
            "ssh-dss" => vec![
                b"ssh-dss".to_vec(),
                vec![0x81; 129],
                vec![0x82; 21],
                vec![0x83; 129],
                vec![0x84; 129],
            ],
            _ => vec![b"ssh-rsa".to_vec(), vec![1, 0, 1], vec![0xc5; 128]],
        };
        let mut blob = Vec::new();
        for part in parts {
            blob.extend_from_slice(&u32::try_from(part.len()).unwrap().to_be_bytes());
            blob.extend_from_slice(&part);
        }
        STANDARD.encode(blob)
    }

    /// A name hashed as `ssh-keygen -H` does, under a salt of `salt`.
    fn hashed(name: &str, salt: u8) -> String {
        let salt = [salt; 20];
        format!(
            "|1|{}|{}",
            STANDARD.encode(salt),
            STANDARD.encode(hmac_sha1(&salt, name.as_bytes()))
        )
    }

    /// Asserts that the old line is a conflict for `build.example` against
    /// these users' files and is not taken.
    fn conflicts_with(users: &str, old: &str) {
        let (added, report) = merge_against("", &[users], old);
        assert!(added.is_empty(), "{users}\n{added:?}");
        assert_eq!(
            report.conflicts,
            BTreeSet::from(["build.example".to_owned()]),
            "{users}"
        );
    }

    #[test]
    fn a_host_the_users_file_knows_only_with_a_key_of_another_kind_is_a_conflict() {
        // Finding M2: the host was set up anew with an Ed25519 key and the
        // user's file has only that; the Go version still knew its old
        // ECDSA key. Before, only keys of the same kind were compared, so
        // the old ECDSA key was taken and `ssh` trusted it again.
        let old = format!("build.example ecdsa-sha2-nistp256 {}\n", ecdsa(20));
        let users = format!("build.example ssh-ed25519 {}\n", ed25519(21));
        conflicts_with(&users, &old);
        // The same in Mimir's own file.
        let (added, report) = merge(&users, &old);
        assert!(added.is_empty());
        assert_eq!(report.conflicts.len(), 1);
    }

    #[test]
    fn a_host_the_users_file_knows_with_this_key_and_others_is_known() {
        // Keys of other kinds beside this one are no conflict: a host has
        // several. (Passes on the old code too; it guards against the M2
        // fix taking too much away.)
        let users = format!(
            "build.example ssh-ed25519 {}\nbuild.example ecdsa-sha2-nistp256 {}\n",
            ed25519(22),
            ecdsa(23)
        );
        let old = format!("build.example ssh-ed25519 {}\n", ed25519(22));
        let (added, report) = merge_against("", &[&users], &old);
        assert!(added.is_empty());
        assert_eq!(report.known, 1);
        assert!(report.conflicts.is_empty());
        // A host new to every file comes with all its kinds.
        let old = format!(
            "new.example ssh-ed25519 {}\nnew.example ecdsa-sha2-nistp256 {}\n",
            ed25519(24),
            ecdsa(25)
        );
        let (added, report) = merge_against("", &[&users], &old);
        assert_eq!(added.len(), 2, "{report:?}");
    }

    #[test]
    fn a_line_mixing_a_plain_name_with_a_pattern_is_compared_by_its_names() {
        // Finding M3: the whole line was skipped because one word is a
        // pattern, so the user's new key for `build.example` was not seen.
        let old = format!("build.example ssh-ed25519 {}\n", ed25519(26));
        let users = format!("build.example,*.other ssh-ed25519 {}\n", ed25519(27));
        conflicts_with(&users, &old);
    }

    #[test]
    fn a_pattern_line_for_the_host_with_another_key_is_a_conflict() {
        // Finding M3: a pattern line was skipped, so a key the user trusts
        // for `*.example` was never compared.
        let old = format!("build.example ssh-ed25519 {}\n", ed25519(28));
        let users = format!("*.example ssh-ed25519 {}\n", ed25519(29));
        conflicts_with(&users, &old);
        let users = format!("build.exampl? ssh-ed25519 {}\n", ed25519(29));
        conflicts_with(&users, &old);
        // A pattern that is not for this host says nothing of it.
        let users = format!("*.other ssh-ed25519 {}\n", ed25519(29));
        let (added, report) = merge_against("", &[&users], &old);
        assert_eq!(added.len(), 1, "{report:?}");
    }

    #[test]
    fn a_line_that_excludes_the_host_is_a_conflict() {
        // The user's file says this key is not for `build.example`. Before,
        // the line was skipped (`!`) and the key taken for that very host.
        let old = format!("build.example ssh-ed25519 {}\n", ed25519(30));
        let users = format!("*.example,!build.example ssh-ed25519 {}\n", ed25519(30));
        conflicts_with(&users, &old);
        // Excluded from a line with another key: the user keeps the host
        // apart, and Mimir cannot tell why.
        let users = format!("*.example,!build.example ssh-ed25519 {}\n", ed25519(31));
        conflicts_with(&users, &old);
    }

    #[test]
    fn a_line_with_a_key_mimir_does_not_take_still_knows_the_host() {
        // Finding M3: a line of the user's with a DSA or a short RSA key
        // was skipped as unusable, as if the user's file did not know the
        // host at all.
        let old = format!("build.example ssh-ed25519 {}\n", ed25519(32));
        for kind in ["ssh-dss", "ssh-rsa"] {
            let users = format!("build.example {kind} {}\n", untaken(kind));
            conflicts_with(&users, &old);
        }
        // A line longer than the import reads of the old file.
        let users = format!(
            "build.example ssh-ed25519 {} {}\n",
            ed25519(33),
            "c".repeat(MAX_LINE)
        );
        conflicts_with(&users, &old);
        // A certificate authority for the host.
        let users = format!("@cert-authority *.example ssh-ed25519 {}\n", ed25519(34));
        conflicts_with(&users, &old);
    }

    #[test]
    fn a_hashed_line_mimir_cannot_compare_is_a_conflict() {
        // A hashed line of the old file against a hashed line of the
        // user's with another salt: the same host or not, Mimir cannot
        // tell. Before, it was taken.
        let old = format!(
            "{} ssh-ed25519 {}\n",
            hashed("build.example", 35),
            ed25519(36)
        );
        let users = format!(
            "{} ssh-ed25519 {}\n",
            hashed("build.example", 37),
            ed25519(38)
        );
        let (added, report) = merge_against("", &[&users], &old);
        assert!(added.is_empty());
        assert_eq!(report.conflicts_hashed, 1);
        // Against a pattern, likewise.
        let users = format!("*.example ssh-ed25519 {}\n", ed25519(38));
        let (added, report) = merge_against("", &[&users], &old);
        assert!(added.is_empty());
        assert_eq!(report.conflicts_hashed, 1);
        // With this very line there as well, it is known: taking over
        // again stays harmless.
        let users = format!(
            "{} ssh-ed25519 {}\n{}",
            hashed("build.example", 35),
            ed25519(36),
            users
        );
        let (added, report) = merge_against("", &[&users], &old);
        assert!(added.is_empty());
        assert_eq!(report.known, 1, "{report:?}");
    }

    /// Bytes from hex digits, for the published vectors below.
    fn hex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn hmac_sha1_gives_the_digests_of_rfc_2202() {
        // RFC 2202, section 3, test cases 1, 2, 3, 6 and 7 (the same
        // vectors stand in PyCryptodome, `SelfTest/Hash/test_HMAC.py`).
        // Cases 6 and 7 have a key longer than a block, which is hashed
        // first. Every other test of hashed names here makes its hashes
        // with this same function; these anchor it to the standard.
        let long_key = [0xaa; 80];
        let cases: [(&[u8], &[u8], &str); 5] = [
            (
                &[0x0b; 20],
                b"Hi There",
                "b617318655057264e28bc0b6fb378c8ef146be00",
            ),
            (
                b"Jefe",
                b"what do ya want for nothing?",
                "effcdf6ae5eb2fa2d27416d5f184df9c259a7c79",
            ),
            (
                &[0xaa; 20],
                &[0xdd; 50],
                "125d7342b9ac11cd91a39af48aa17b4f63f175d3",
            ),
            (
                &long_key,
                b"Test Using Larger Than Block-Size Key - Hash Key First",
                "aa4ae5e15272d00e95705637ce8a3b55ed402112",
            ),
            (
                &long_key,
                b"Test Using Larger Than Block-Size Key and Larger Than One Block-Size Data",
                "e8e99d0f45237d786d6bbaa7965c7808bbff1a91",
            ),
        ];
        for (key, data, digest) in cases {
            assert_eq!(hmac_sha1(key, data).to_vec(), hex(digest), "{digest}");
        }
    }

    /// `example.com` (port 22) hashed as `ssh` writes it with
    /// `HashKnownHosts yes`, and the key it stands with: a line from the
    /// tests of russh 0.66.2 (`src/keys/known_hosts.rs`,
    /// `test_check_known_hosts`, which checks it with HMAC-SHA1 under its
    /// default feature `hash-sha1`). Published test data, nobody's host.
    const HASHED_EXAMPLE_COM: &str = "|1|O33ESRMWPVkMYIwJ1Uw+n877jTo=|nuuC5vEqXlEZ/8BXQR7m619W6Ak=";
    const EXAMPLE_COM_KEY: &str =
        "AAAAC3NzaC1lZDI1NTE5AAAAILIG2T/B0l0gaqj3puu510tu9N1OkQ4znY3LYuEm5zCF"; // gitleaks:allow (test dummy, not a key)

    /// `[example.com]:2222` hashed as `ssh-keygen -H` hashes it.
    /// Made by the lead with `ssh-keygen -H` (OpenSSH 9.2p1, Debian 12) from
    /// a file holding `[example.com]:2222 ssh-ed25519 AAAA…` with the key
    /// above, 23 December 2026: the first field of the line it wrote. No
    /// published vector for a name with a port was found offline.
    const HASHED_EXAMPLE_COM_2222: &str =
        "|1|FDJepJiarO1aRCDvcMYPGEZrXZc=|cHOrKF/AKYZ9Mo0HIwAq7usLlZM=";

    #[test]
    fn a_name_hashed_by_ssh_is_that_name_in_small_letters_and_nothing_else() {
        let (salt, hash) = hashed_name(HASHED_EXAMPLE_COM).expect("a hashed name OpenSSH reads");
        assert!(hashes_to(&salt, &hash, "example.com"));
        // `ssh` looks up small letters and `[host]:port` for another port.
        for other in [
            "Example.com",
            "example.com.",
            "[example.com]:22",
            "[example.com]:2222",
        ] {
            assert!(!hashes_to(&salt, &hash, other), "{other}");
        }
    }

    #[test]
    fn a_users_file_of_only_hashed_lines_is_compared_by_its_hashes() {
        // `HashKnownHosts yes` (Debian sets it for every user): the user's
        // file has no plain name at all.
        let users = format!("{HASHED_EXAMPLE_COM} ssh-ed25519 {EXAMPLE_COM_KEY}\n");
        // The key the user's file has for the host: known, not written
        // again, no conflict. Capitals in the old file are the same host.
        for name in ["example.com", "Example.COM"] {
            let old = format!("{name} ssh-ed25519 {EXAMPLE_COM_KEY}\n");
            let (added, report) = merge_against("", &[&users], &old);
            assert!(added.is_empty(), "{added:?}");
            assert_eq!(report.known, 1, "{name}: {report:?}");
            assert!(report.conflicts.is_empty(), "{name}: {report:?}");
        }
        // Another key for the host, of the same kind or another: a
        // conflict, not taken.
        for key in [
            format!("ssh-ed25519 {}", ed25519(40)),
            format!("ecdsa-sha2-nistp256 {}", ecdsa(41)),
        ] {
            let old = format!("example.com {key}\n");
            let (added, report) = merge_against("", &[&users], &old);
            assert!(added.is_empty(), "{added:?}");
            assert_eq!(
                report.conflicts,
                BTreeSet::from(["example.com".to_owned()]),
                "{key}"
            );
        }
        // Another host, and the same host on another port: the hashed line
        // says nothing of them.
        let old = format!(
            "other.example ssh-ed25519 {}\n[example.com]:2222 ssh-ed25519 {}\n",
            ed25519(42),
            ed25519(43)
        );
        let (added, report) = merge_against("", &[&users], &old);
        assert_eq!(added.len(), 2, "{report:?}");
        assert!(report.conflicts.is_empty(), "{report:?}");
        // The same hashed line in the old file is known; with a plain line
        // of another key in the user's file it is a conflict named by it.
        let old = format!("{HASHED_EXAMPLE_COM} ssh-ed25519 {EXAMPLE_COM_KEY}\n");
        let (added, report) = merge_against("", &[&users], &old);
        assert!(added.is_empty());
        assert_eq!(report.known, 1, "{report:?}");
        let plain = format!("example.com ssh-ed25519 {}\n", ed25519(44));
        let (added, report) = merge_against("", &[&plain], &old);
        assert!(added.is_empty());
        assert_eq!(report.conflicts, BTreeSet::from(["example.com".to_owned()]));
    }

    #[test]
    fn a_hashed_line_for_a_host_and_port_is_that_name_only() {
        // Made with the function RFC 2202 anchors, over the name as `ssh`
        // looks it up for port 2222.
        let users = format!(
            "{} ssh-ed25519 {}\n",
            hashed("[build.example]:2222", 45),
            ed25519(46)
        );
        let old = format!("[build.example]:2222 ssh-ed25519 {}\n", ed25519(47));
        let (added, report) = merge_against("", &[&users], &old);
        assert!(added.is_empty());
        assert_eq!(
            report.conflicts,
            BTreeSet::from(["[build.example]:2222".to_owned()])
        );
        let old = format!("[build.example]:2222 ssh-ed25519 {}\n", ed25519(46));
        let (_, report) = merge_against("", &[&users], &old);
        assert_eq!(report.known, 1, "{report:?}");
        // Port 22 and another port are other names.
        let old = format!(
            "build.example ssh-ed25519 {}\n[build.example]:2200 ssh-ed25519 {}\n",
            ed25519(47),
            ed25519(48)
        );
        let (added, report) = merge_against("", &[&users], &old);
        assert_eq!(added.len(), 2, "{report:?}");
    }

    #[test]
    fn a_name_with_a_port_hashed_by_ssh_keygen_is_that_name_and_port() {
        let (salt, hash) =
            hashed_name(HASHED_EXAMPLE_COM_2222).expect("a hashed name as ssh-keygen writes it");
        assert!(hashes_to(&salt, &hash, "[example.com]:2222"));
        for other in ["example.com", "example.com:2222", "[example.com]:22"] {
            assert!(!hashes_to(&salt, &hash, other), "{other}");
        }
        let users = format!("{HASHED_EXAMPLE_COM_2222} ssh-ed25519 {EXAMPLE_COM_KEY}\n");
        let old = format!("[example.com]:2222 ssh-ed25519 {}\n", ed25519(49));
        let (added, report) = merge_against("", &[&users], &old);
        assert!(added.is_empty());
        assert_eq!(
            report.conflicts,
            BTreeSet::from(["[example.com]:2222".to_owned()])
        );
    }

    #[test]
    fn a_hashed_name_mimir_cannot_read_in_the_users_file_is_a_conflict() {
        // Before, such a line named no host (as `ssh`, which skips it as a
        // bad host hash), and the old key was taken beside it, although
        // Mimir could not tell for which host the user had written it.
        let old = format!("build.example ssh-ed25519 {}\n", ed25519(50));
        let salt = STANDARD.encode([51u8; 20]);
        let hash = STANDARD.encode([52u8; 20]);
        let short = STANDARD.encode([53u8; 19]);
        let unpadded = salt.trim_end_matches('=').to_owned();
        let unreadable = [
            format!("|1|{short}|{hash}"),
            format!("|1|{salt}|{short}"),
            format!("|1|not*base64|{hash}"),
            format!("|1|{unpadded}|{hash}"),
            format!("|2|{salt}|{hash}"),
            format!("|1|{salt}"),
        ];
        for names in &unreadable {
            let users = format!("{names} ssh-ed25519 {}\n", ed25519(54));
            conflicts_with(&users, &old);
        }
        // A hashed line of the old file against it, likewise.
        let old_hashed = format!(
            "{} ssh-ed25519 {}\n",
            hashed("build.example", 55),
            ed25519(50)
        );
        let users = format!("{} ssh-ed25519 {}\n", unreadable[0], ed25519(54));
        let (added, report) = merge_against("", &[&users], &old_hashed);
        assert!(added.is_empty());
        assert_eq!(report.conflicts_hashed, 1, "{report:?}");
        // With this very key for the host in the files, the line is known:
        // a broken line hides no key that is there.
        let users = format!(
            "{} ssh-ed25519 {}\nbuild.example ssh-ed25519 {}\n",
            unreadable[0],
            ed25519(54),
            ed25519(50)
        );
        let (added, report) = merge_against("", &[&users], &old);
        assert!(added.is_empty());
        assert_eq!(report.known, 1, "{report:?}");
        assert!(report.conflicts.is_empty(), "{report:?}");
    }

    #[test]
    fn patterns_match_as_openssh_matches_them() {
        let matches =
            |pattern: &str, text: &str| pattern_matches(pattern.as_bytes(), text.as_bytes());
        assert!(matches("*", "build.example"));
        assert!(matches("*.example", "build.example"));
        assert!(matches("b?ild.*", "build.example"));
        assert!(matches("[build.example]:*", "[build.example]:2222"));
        assert!(matches("build.example", "build.example"));
        assert!(!matches("build.example", "build.example.org"));
        assert!(!matches("*.example", "build.example.org"));
        assert!(!matches("?", ""));
        assert!(matches("**", ""));
        // Many wildcards do not take long.
        let pattern = "*a".repeat(2000);
        assert!(!matches(&pattern, &"b".repeat(253)));
    }

    #[test]
    fn an_import_compares_with_the_users_files_and_writes_only_mimirs() {
        let base = tempfile::tempdir().unwrap();
        let old = base.path().join("go_known_hosts");
        let own = base.path().join("mimir").join("known_hosts");
        let users = base.path().join("users_known_hosts");
        std::fs::write(
            &old,
            format!(
                "build.example ssh-ed25519 {}\nnew.example ssh-ed25519 {}\n",
                ed25519(10),
                ed25519(11)
            ),
        )
        .unwrap();
        let users_text = format!("build.example ssh-ed25519 {}\n", ed25519(12));
        std::fs::write(&users, &users_text).unwrap();
        let mut asked = Vec::new();
        let report = import_file_checked(&old, &own, |hosts| {
            asked = hosts.to_vec();
            Some(vec![users.clone(), base.path().join("not-there")])
        })
        .expect("imported");
        assert_eq!(
            asked,
            [
                ("build.example".to_owned(), 22),
                ("new.example".to_owned(), 22)
            ]
        );
        assert_eq!(
            report.conflicts,
            BTreeSet::from(["build.example".to_owned()])
        );
        assert_eq!(report.taken, BTreeSet::from(["new.example".to_owned()]));
        let written = std::fs::read_to_string(&own).unwrap();
        assert!(written.contains("new.example"), "{written}");
        assert!(!written.contains("build.example"), "{written}");
        // The user's file is only read.
        assert_eq!(std::fs::read_to_string(&users).unwrap(), users_text);
    }

    #[test]
    fn without_the_users_files_nothing_is_taken_over() {
        let base = tempfile::tempdir().unwrap();
        let old = base.path().join("go_known_hosts");
        let own = base.path().join("known_hosts");
        std::fs::write(&old, format!("a.example ssh-ed25519 {}\n", ed25519(13))).unwrap();
        // `ssh -G` could not be asked.
        assert_eq!(
            import_file_checked(&old, &own, |_| None),
            Err(ImportError::UsersFiles)
        );
        // A file that is there and cannot be read whole: a directory.
        let unreadable = base.path().join("a-directory");
        std::fs::create_dir(&unreadable).unwrap();
        assert_eq!(
            import_file_checked(&old, &own, |_| Some(vec![unreadable.clone()])),
            Err(ImportError::UsersFiles)
        );
        assert!(!own.exists());
    }
}
