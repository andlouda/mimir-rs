//! The lines of a known_hosts file: names, keys, hashed names.

use super::*;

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
pub(super) enum Names {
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
pub(super) struct Entry {
    pub(super) names: Names,
    pub(super) kind: String,
    /// The key as it is in the line (canonical Base64).
    pub(super) key: String,
}

impl Entry {
    /// The line that is written: the checked parts and nothing else.
    pub(super) fn line(&self) -> String {
        let names = match &self.names {
            Names::Plain(names) => names.join(","),
            Names::Hashed { text, .. } => text.clone(),
        };
        format!("{names} {} {}", self.kind, self.key)
    }
}

/// What a line of a file of known hosts is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Line {
    /// Empty, or a comment.
    Nothing,
    /// A line with a marker.
    Marker,
    /// Something that is not taken.
    Unusable,
    Entry(Entry),
}

pub(super) fn read_line(line: &str) -> Line {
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
pub(super) fn hashed_name(field: &str) -> Option<(Vec<u8>, [u8; 20])> {
    let rest = field.strip_prefix("|1|")?;
    let (salt, hash) = rest.split_once('|')?;
    let salt = canonical(salt)?;
    let hash: [u8; 20] = canonical(hash)?.try_into().ok()?;
    (salt.len() == 20).then_some((salt, hash))
}

/// One plain name: `host` or `[host]:port`, in small letters.
pub(super) fn read_name(name: &str) -> Option<String> {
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
pub(super) fn canonical(text: &str) -> Option<Vec<u8>> {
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
pub(super) fn hmac_sha1(key: &[u8], message: &[u8]) -> [u8; 20] {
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
pub(super) fn hashes_to(salt: &[u8], hash: &[u8; 20], name: &str) -> bool {
    hmac_sha1(salt, name.as_bytes()) == *hash
}
