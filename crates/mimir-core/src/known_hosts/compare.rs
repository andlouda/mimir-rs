//! Two entries, or two files, compared and merged.

use super::*;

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
pub(super) enum Word {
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
pub(super) fn read_words(field: &str) -> Vec<Word> {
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
pub(super) fn pattern_matches(pattern: &[u8], text: &[u8]) -> bool {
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
pub(super) enum Says {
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
pub(super) fn says_of_name(words: &[Word], name: &str) -> Says {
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
