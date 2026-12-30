//! Where programs of the machine listen, by the names their sockets have now
//! (`docs/SPEC.md`, "Wer lauscht").
//!
//! The system lists the name a socket was **bound** to, and keeps it when
//! the file is renamed, linked or removed (finding H1 of the review of
//! `w-box3`). `ssh` binds its control socket to a made-up name and links it to
//! the real one, so the list alone misses the very case it was meant for. A
//! socket is a file, so it is looked for as one as well: where the names of
//! the list lie, beside those that lead to nothing, and in `~/.ssh`.
//!
//! That is a search with bounds and no proof, and a second line: what a
//! program in a box reaches is judged by the guard, by the socket itself and
//! never by a name (`mimir_box`, `files`). So the search covers what it finds
//! and stops nothing. Until the guard was there a bound, a closed directory
//! or a second name nobody found made no box; any program of the user could
//! bring that about and keep every pane from opening.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::io::{self, ErrorKind};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use mimir_box::{Refused, Step};

use crate::who_writes::can_change;

/// Where the system lists every socket of the machine with its name.
const LISTING: &str = "/proc/net/unix";
/// How that list begins.
const HEAD: &[u8] = b"Num";
/// How many directories deep is looked, from where a name leads to nothing.
const MOST_DEEP: usize = 3;
/// And in the directories that are always looked through.
const DEEP_IN_ALWAYS: usize = 2;

/// How far the search goes.
#[derive(Debug, Clone, Copy)]
pub(super) struct Limits {
    pub(super) entries: usize,
    pub(super) patience: Duration,
    /// How many names are given back. Each is a mount in the box, of which a
    /// machine makes no endless number.
    pub(super) names: usize,
}

/// Less than a box that is tried may take as a whole.
pub(super) const LIMITS: Limits = Limits {
    entries: 100_000,
    patience: Duration::from_secs(2),
    names: 1024,
};

/// What the search is told of the box.
pub(super) struct Question<'q> {
    /// Directories that are looked through whatever is listed.
    pub(super) always: &'q [PathBuf],
    /// Whether the box shows what lies at a path: nothing is looked for where
    /// it does not.
    pub(super) is_shown: &'q dyn Fn(&Path) -> bool,
}

/// The names at which programs of the machine may be listening right now:
/// those the system lists, and every socket the search finds. Those that are
/// let in are among them. An error only where the system does not say which
/// sockets there are.
pub(super) fn of_the_machine(question: &Question<'_>) -> Result<Vec<PathBuf>, Refused> {
    let unread = |error: io::Error| Refused {
        step: Step::Search,
        error,
        path: Some(PathBuf::from(LISTING)),
    };
    let listing = std::fs::read(LISTING).map_err(unread)?;
    found(&listing, question, LIMITS).map_err(unread)
}

/// The same for this listing and these limits.
pub(super) fn found(
    listing: &[u8],
    question: &Question<'_>,
    limits: Limits,
) -> io::Result<Vec<PathBuf>> {
    let mut search = Search {
        question,
        limits,
        until: Instant::now() + limits.patience,
        entries: 0,
        done: HashMap::new(),
        found: Vec::new(),
    };
    let mut names: Vec<PathBuf> = Vec::new();
    for name in names_of_sockets(listing)? {
        if search.is_at_its_end() {
            // Still a name to cover, only not one to look around for.
            names.push(name);
            continue;
        }
        let name = without_links_above(name);
        for (directory, deep) in places_of(&name) {
            search.below(&directory, deep);
        }
        names.push(name);
    }
    for directory in question.always {
        if let Ok(whole) = std::fs::canonicalize(directory) {
            search.below(&whole, DEEP_IN_ALWAYS);
        }
    }
    // What was found first: it is there.
    let mut seen = HashSet::new();
    let mut all: Vec<PathBuf> = names;
    all.extend(search.found);
    all.retain(|name| (question.is_shown)(name) && seen.insert(name.clone()));
    all.truncate(limits.names);
    Ok(all)
}

/// The names in the list of the system: the eighth field of a line, to its
/// end. A socket without a name has none, one whose name is in no directory
/// (it begins with `@`) cannot be covered, and of one that is not whole
/// nobody can say where it lies: those are left out, and `docs/SPEC.md` says
/// so.
///
/// Read as bytes, because the kernel writes a name as it is (findings M4 and
/// L4). A line that is none of the kernel's own is the rest of a name with a
/// line break in it. An error where the list does not read.
pub(super) fn names_of_sockets(listing: &[u8]) -> io::Result<Vec<PathBuf>> {
    let unread = || io::Error::new(ErrorKind::InvalidData, "the list of sockets does not read");
    let listing = listing.strip_suffix(b"\n").unwrap_or(listing);
    let mut lines = listing.split(|byte| *byte == b'\n');
    if !lines.next().is_some_and(|head| head.starts_with(HEAD)) {
        return Err(unread());
    }
    let mut all: Vec<Vec<u8>> = Vec::new();
    for line in lines {
        if let Some(name) = name_in(line) {
            all.push(name.to_vec());
            continue;
        }
        // Nothing to go on with: a socket without a name has no line break.
        let before = all.last_mut().filter(|name| !name.is_empty());
        let before = before.ok_or_else(unread)?;
        before.push(b'\n');
        before.extend_from_slice(line);
    }
    // A program can have very many: each is looked at once.
    let mut seen = HashSet::new();
    Ok(all
        .into_iter()
        .map(|name| PathBuf::from(OsString::from_vec(name)))
        .filter(|name| name.is_absolute() && seen.insert(name.clone()))
        .collect())
}

/// The name in a line as the kernel writes it, empty for a socket without
/// one. `None` for a line that does not begin with the seven numbers.
fn name_in(line: &[u8]) -> Option<&[u8]> {
    let mut rest = line;
    for field in 0..7 {
        // More than one blank may stand before a number, none before the
        // first.
        let blanks = rest.iter().position(|byte| *byte != b' ')?;
        if field == 0 && blanks != 0 {
            return None;
        }
        rest = &rest[blanks..];
        let end = rest.iter().position(|byte| *byte == b' ');
        let (word, behind) = rest.split_at(end.unwrap_or(rest.len()));
        let number = if field == 0 {
            word.strip_suffix(b":")?
        } else {
            word
        };
        if number.is_empty() || !number.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        rest = behind;
    }
    Some(rest.strip_prefix(b" ").unwrap_or(rest))
}

/// A name with the links in its directories resolved; the last part stays as
/// it is, also where it is a link. As it was where its directory is gone.
fn without_links_above(name: PathBuf) -> PathBuf {
    let directory = name
        .parent()
        .and_then(|directory| std::fs::canonicalize(directory).ok());
    match (directory, name.file_name()) {
        (Some(directory), Some(file)) => directory.join(file),
        _ => name,
    }
}

/// Where to look for the socket of a listed name, and how many directories
/// deep. Where the name leads to it, in its directory, for further links.
/// Where it does not, the file or a directory above it may have been renamed:
/// then beside it as well, if this user could have done that.
fn places_of(name: &Path) -> Vec<(PathBuf, usize)> {
    let Some(directory) = name.parent() else {
        return Vec::new();
    };
    let is_there = std::fs::symlink_metadata(name)
        .is_ok_and(|about| about.file_type().is_socket());
    if is_there {
        return vec![(directory.to_owned(), 1)];
    }
    let nearest = directory
        .ancestors()
        .enumerate()
        .find_map(|(missing, above)| {
            let whole = std::fs::canonicalize(above).ok()?;
            whole.is_dir().then_some((missing, whole))
        });
    let Some((missing, nearest)) = nearest else {
        return Vec::new();
    };
    if missing > 0 {
        let deep = (missing + 1).min(MOST_DEEP);
        let places = can_change(&nearest).then_some((nearest, deep));
        return places.into_iter().collect();
    }
    // The directory is there, and may be another one than the socket was
    // bound in.
    let above = nearest.parent().filter(|above| can_change(above));
    let beside = above.map(|above| (above.to_owned(), 2));
    std::iter::once((nearest, 1)).chain(beside).collect()
}

/// A walk through directories that finds sockets, whatever they are called.
struct Search<'s> {
    question: &'s Question<'s>,
    limits: Limits,
    until: Instant,
    /// How many entries were looked at.
    entries: usize,
    /// How deep each directory was looked through already.
    done: HashMap<(u64, u64), usize>,
    found: Vec<PathBuf>,
}

impl Search<'_> {
    /// Looks through `top` and, for `deep` above 1, the directories in it.
    /// No link is followed. Not on another file system: nothing is renamed
    /// across two. What cannot be looked at is passed over, and at a bound the
    /// search has what it has.
    fn below(&mut self, top: &Path, deep: usize) {
        let mut device = None;
        let mut left = vec![(top.to_owned(), deep)];
        while let Some((directory, deep)) = left.pop() {
            if !(self.question.is_shown)(&directory) {
                continue;
            }
            let Ok(about) = std::fs::symlink_metadata(&directory) else {
                continue;
            };
            let this = (about.dev(), about.ino());
            if !about.is_dir()
                || *device.get_or_insert(this.0) != this.0
                || self.done.get(&this).is_some_and(|done| *done >= deep)
            {
                continue;
            }
            self.done.insert(this, deep);
            let Ok(entries) = std::fs::read_dir(&directory) else {
                continue;
            };
            for entry in entries.flatten() {
                if self.is_at_its_end() {
                    return;
                }
                self.entries += 1;
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_socket() {
                    self.found.push(entry.path());
                } else if deep > 1 && kind.is_dir() {
                    left.push((entry.path(), deep - 1));
                }
            }
        }
    }

    /// Whether it has looked at as much, or for as long, as it may.
    fn is_at_its_end(&self) -> bool {
        self.entries >= self.limits.entries || Instant::now() > self.until
    }
}

#[cfg(test)]
#[path = "listeners_tests.rs"]
mod tests;
