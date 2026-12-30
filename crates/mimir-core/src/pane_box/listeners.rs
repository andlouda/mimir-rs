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
//! That is a search with bounds and no proof. At a bound no box is made,
//! never a thinner one; what the search cannot find is said in `docs/SPEC.md`
//! and on the page Settings.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::io::{self, ErrorKind};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use mimir_box::{Refused, Step};
use rustix::fs::Access;
use rustix::io::Errno;

use crate::who_writes::{can_change, is_open_to_the_user};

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
}

/// Less than a box that is tried may take as a whole.
pub(super) const LIMITS: Limits = Limits {
    entries: 100_000,
    patience: Duration::from_secs(2),
};

/// What the search is told of the box.
pub(super) struct Question<'q> {
    /// Directories that are looked through whatever is listed.
    pub(super) always: &'q [PathBuf],
    /// Whether the box shows what lies at a path: nothing is looked for where
    /// it does not.
    pub(super) is_shown: &'q dyn Fn(&Path) -> bool,
    /// Whether a socket of this name may be reached.
    pub(super) is_let_in: &'q dyn Fn(&Path) -> bool,
}

/// Every name at which a program of the machine may be listening right now:
/// those the system lists, and every socket the search finds. Those that are
/// let in are among them.
pub(super) fn of_the_machine(question: &Question<'_>) -> Result<Vec<PathBuf>, Refused> {
    let listing =
        std::fs::read(LISTING).map_err(|error| unsearched(Path::new(LISTING), error))?;
    found(&listing, question, LIMITS)
}

/// The same for this listing and these limits.
pub(super) fn found(
    listing: &[u8],
    question: &Question<'_>,
    limits: Limits,
) -> Result<Vec<PathBuf>, Refused> {
    let mut names: Vec<PathBuf> = Vec::new();
    let mut search = Search {
        question,
        limits,
        until: Instant::now() + limits.patience,
        entries: 0,
        done: HashMap::new(),
        found: Vec::new(),
    };
    let listed =
        names_of_sockets(listing).map_err(|error| unsearched(Path::new(LISTING), error))?;
    for name in listed {
        let name = without_links_above(name);
        for (directory, deep) in places_of(&name) {
            search.below(&directory, deep)?;
        }
        if !names.contains(&name) {
            names.push(name);
        }
    }
    for directory in question.always {
        match std::fs::canonicalize(directory) {
            Ok(whole) => search.below(&whole, DEEP_IN_ALWAYS)?,
            Err(error) if is_gone(&error) => {}
            Err(error) => return Err(unsearched(directory, error)),
        }
    }
    for name in search.found {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    every_name_is_known(&names, question)?;
    Ok(names)
}

/// That this place could not be looked through.
fn unsearched(path: &Path, error: io::Error) -> Refused {
    Refused {
        step: Step::Search,
        error,
        path: Some(path.to_owned()),
    }
}

/// Whether an error says that there is nothing (any more).
fn is_gone(error: &io::Error) -> bool {
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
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
    let mut names: Vec<PathBuf> = Vec::new();
    for name in all {
        let name = PathBuf::from(OsString::from_vec(name));
        if name.is_absolute() && !names.contains(&name) {
            names.push(name);
        }
    }
    Ok(names)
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
    /// across two.
    fn below(&mut self, top: &Path, deep: usize) -> Result<(), Refused> {
        let mut device = None;
        let mut left = vec![(top.to_owned(), deep)];
        while let Some((directory, deep)) = left.pop() {
            if !(self.question.is_shown)(&directory) {
                continue;
            }
            let about = match std::fs::symlink_metadata(&directory) {
                Ok(about) => about,
                Err(error) => {
                    let above = directory.parent().unwrap_or(&directory);
                    passed_over(above, &directory, error)?;
                    continue;
                }
            };
            let this = (about.dev(), about.ino());
            if !about.is_dir()
                || *device.get_or_insert(this.0) != this.0
                || self.done.get(&this).is_some_and(|done| *done >= deep)
            {
                continue;
            }
            self.done.insert(this, deep);
            let entries = match std::fs::read_dir(&directory) {
                Ok(entries) => entries,
                Err(error) => {
                    passed_over(&directory, &directory, error)?;
                    continue;
                }
            };
            for entry in entries {
                let entry = entry.map_err(|error| unsearched(&directory, error))?;
                self.count(&directory)?;
                let path = entry.path();
                let kind = match entry.file_type() {
                    Ok(kind) => kind,
                    Err(error) => {
                        passed_over(&directory, &path, error)?;
                        continue;
                    }
                };
                if kind.is_socket() {
                    if !self.found.contains(&path) {
                        self.found.push(path);
                    }
                } else if deep > 1 && kind.is_dir() {
                    left.push((path, deep - 1));
                }
            }
        }
        Ok(())
    }

    /// One entry more. An error at the bound: whatever lies behind it would
    /// be reached from the box.
    fn count(&mut self, directory: &Path) -> Result<(), Refused> {
        self.entries += 1;
        if self.entries > self.limits.entries {
            let why = io::Error::other("too much lies there to look through for sockets");
            return Err(unsearched(directory, why));
        }
        if Instant::now() > self.until {
            let why = io::Error::other("looking for sockets took too long");
            return Err(unsearched(directory, why));
        }
        Ok(())
    }
}

/// What to do about a place that cannot be looked at. Passed over where it is
/// gone, where its file system answers nobody any more, and where somebody
/// else's directory `closed` keeps this user out. Not where the user could
/// open that directory again, also from inside a box.
fn passed_over(closed: &Path, place: &Path, error: io::Error) -> Result<(), Refused> {
    let answers_nobody = error.raw_os_error() == Some(Errno::NOTCONN.raw_os_error());
    let is_closed = error.kind() == ErrorKind::PermissionDenied;
    if is_gone(&error) || answers_nobody || (is_closed && !can_change(closed)) {
        Ok(())
    } else {
        Err(unsearched(place, error))
    }
}

/// A socket that has more than one name, and those that are known.
struct Linked {
    links: u64,
    /// By directory and name in it: one name over two mounts is one.
    names: HashSet<((u64, u64), OsString)>,
    path: PathBuf,
}

/// Whether of every socket that is not let in, and that the user could
/// connect to, each name is among these. The file system counts them; it does
/// not say where they are, so one that is missing makes no box.
fn every_name_is_known(names: &[PathBuf], question: &Question<'_>) -> Result<(), Refused> {
    let mut linked: HashMap<(u64, u64), Linked> = HashMap::new();
    for name in names {
        if !(question.is_shown)(name) || (question.is_let_in)(name) {
            continue;
        }
        // One that is gone by now, or behind a closed directory: whoever
        // covers it looks at it again.
        let Ok(about) = std::fs::symlink_metadata(name) else {
            continue;
        };
        let counts = about.file_type().is_socket()
            && about.nlink() > 1
            && is_open_to_the_user(name, Access::WRITE_OK);
        let directory = name.parent().and_then(|above| above.metadata().ok());
        let (true, Some(directory), Some(file)) = (counts, directory, name.file_name()) else {
            continue;
        };
        let one = linked
            .entry((about.dev(), about.ino()))
            .or_insert_with(|| Linked {
                links: about.nlink(),
                names: HashSet::new(),
                path: name.clone(),
            });
        one.names
            .insert(((directory.dev(), directory.ino()), file.to_owned()));
    }
    let unknown = linked
        .into_values()
        .find(|one| u64::try_from(one.names.len()).unwrap_or(u64::MAX) < one.links);
    match unknown {
        Some(one) => Err(Refused {
            step: Step::Linked,
            error: io::Error::other("it has another name that was not found"),
            path: Some(one.path),
        }),
        None => Ok(()),
    }
}

#[cfg(test)]
#[path = "listeners_tests.rs"]
mod tests;
