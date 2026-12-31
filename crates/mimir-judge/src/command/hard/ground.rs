//! Where a command of a pane in auto mode stands, and what one of its paths
//! names from there (`docs/SPEC.md`, "Automodus eines Panes", "Wo ein
//! Befehl steht").

use super::super::own_directory::{
    directory_is_protected, holds_a_home, is_user_directory_itself, written_out,
};
use super::super::place::{at_home, normal, Place};

/// The place of a command, and whether "below the directory" may be built
/// on it.
#[derive(Debug, Clone, Copy, Default)]
pub struct Ground<'a> {
    /// The directory and the homes as they were told. They make the
    /// judgment stricter wherever they are known.
    pub place: Place<'a>,
    /// The system itself said the directory (not the program in the pane),
    /// and the pane has not left the directory it began in. Without this
    /// nothing is below anything.
    pub sure: bool,
}

/// The directories of the system: the first part of a path below the root.
const SYSTEM: [&str; 16] = [
    "bin", "boot", "dev", "etc", "lib", "lib32", "lib64", "libx32", "opt", "proc", "root", "run",
    "sbin", "sys", "usr", "var",
];

/// Whether a path is the root or lies in a directory of the system, or can
/// by a wildcard at its beginning. `/var/tmp` is none. `path` is
/// [`normal`].
pub(super) fn is_system(path: &str) -> bool {
    let Some(rest) = path.strip_prefix('/') else {
        return false;
    };
    let first = rest.split('/').next().unwrap_or_default();
    first.is_empty()
        || first.contains(['*', '?', '['])
        || (SYSTEM.contains(&first) && !is_scratch(path))
}

/// Whether a path lies below one of the two directories everybody writes
/// into: known wherever a command stands.
pub(super) fn is_scratch(path: &str) -> bool {
    ["/tmp/", "/var/tmp/"].iter().any(|scratch| {
        path.strip_prefix(scratch)
            .is_some_and(|rest| !rest.is_empty())
    })
}

impl Ground<'_> {
    /// The directory "below" is counted from, with the home written as `~`:
    /// `None` where it is not known for sure, and where it is a home or
    /// above one, a directory of the user's data, one of Mimir's or of SSH,
    /// or one of the system. Without a home nobody can say that it is none.
    pub(super) fn floor(&self) -> Option<String> {
        let homes = self.place.homes;
        if !self.sure || homes.is_empty() {
            return None;
        }
        let directory = self.place.directory.filter(|path| path.starts_with('/'))?;
        let directory = normal(&at_home(directory, homes));
        let is_none = holds_a_home(&directory, homes)
            || is_user_directory_itself(&directory)
            || directory_is_protected(&directory)
            || is_system(&directory);
        (!is_none).then_some(directory)
    }
}

/// What one written path of a command names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Target {
    /// Below the floor, by its path from there.
    Below(String),
    /// The floor itself.
    Floor,
    /// Another place, written out from the root or a home.
    Elsewhere(String),
    /// Relative, and there is no floor.
    Loose,
    /// It is not written out: a variable, a substitution, a brace, a
    /// backslash, a wildcard that can climb.
    Unwritten,
}

/// What a word names: one target for each word its braces stand for.
pub(super) fn targets(word: &str, floor: Option<&str>, homes: &[&str]) -> Vec<Target> {
    match written_out(word) {
        Some(written) => written
            .iter()
            .map(|path| target(path, floor, homes))
            .collect(),
        None => vec![Target::Unwritten],
    }
}

/// Whether a part of a path is a wildcard that a shell can take for `..`.
fn climbs_by_wildcard(name: &str) -> bool {
    name.starts_with('.') && name.contains(['*', '?', '['])
}

/// [`targets`] for a path without braces.
fn target(path: &str, floor: Option<&str>, homes: &[&str]) -> Target {
    let unread = |character: char| {
        matches!(character, '$' | '`' | '{' | '}' | '\\') || character.is_control()
    };
    if path.is_empty()
        || path.chars().any(unread)
        || path.starts_with("~+")
        || path.starts_with("~-")
        || path.split('/').any(climbs_by_wildcard)
    {
        return Target::Unwritten;
    }
    let path = at_home(path, homes);
    let full = if path.starts_with(['/', '~']) {
        normal(&path)
    } else {
        match floor {
            Some(floor) => normal(&format!("{floor}/{path}")),
            None => return Target::Loose,
        }
    };
    // Above a home nothing is known (`~/..`).
    if full.split('/').any(|name| name == "..") {
        return Target::Unwritten;
    }
    let Some(floor) = floor else {
        return Target::Elsewhere(full);
    };
    if full == floor {
        return Target::Floor;
    }
    match full
        .strip_prefix(floor)
        .and_then(|rest| rest.strip_prefix('/'))
    {
        Some(below) => Target::Below(below.to_owned()),
        None => Target::Elsewhere(full),
    }
}
