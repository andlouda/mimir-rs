//! The files of the plain record of one pane (a run without a vault):
//!
//! ```text
//! pane-<n>.jsonl      the file that is written to
//! pane-<n>.1.jsonl    the one before it
//! pane-<n>.2.jsonl    the one before that, and so on
//! ```
//!
//! When the file that is written to is full it becomes `.1`, and every
//! older one moves up by one. The oldest go only when the older files hold
//! more bytes than a pane keeps ([`budget::kept_at_rotation`]), never by
//! their number, and only once the log of hooks was told
//! ([`RecordStore::tell_drop`]): before finding M5 a pane had two files
//! and the older one went with every full file, so whoever wrote the
//! lines decided what fell out.

use std::cmp::Reverse;
use std::path::{Path, PathBuf};

use mimir_proto::RecordEntry;

use super::{
    add_line, budget, open_append, private_directory, regular_file, remove, room, RecordError,
    RecordStore, Turn,
};

/// The name of a file of a pane: generation 0 is written to, a higher one
/// is older.
pub(super) fn name(pane: u64, generation: u32) -> String {
    match generation {
        0 => format!("pane-{pane}.jsonl"),
        older => format!("pane-{pane}.{older}.jsonl"),
    }
}

/// The pane and the generation a name of a plain file says; `None` for
/// every other name.
pub(super) fn parse(name: &str) -> Option<(u64, u32)> {
    let rest = name.strip_prefix("pane-")?.strip_suffix(".jsonl")?;
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    match rest.split_once('.') {
        None if digits(rest) => Some((rest.parse().ok()?, 0)),
        Some((pane, generation)) if digits(pane) && digits(generation) => {
            let generation: u32 = generation.parse().ok()?;
            (generation > 0).then_some((pane.parse().ok()?, generation))
        }
        _ => None,
    }
}

/// The pane and the generation of the file at a path.
fn of_path(path: &Path) -> Option<(u64, u32)> {
    parse(path.file_name()?.to_str()?)
}

/// Sorts files so that an older file of a pane stands before a newer one.
pub(super) fn oldest_first(files: &mut [PathBuf]) {
    files.sort_by_key(|path| Reverse(of_path(path).map_or(0, |(_, generation)| generation)));
}

/// The plain files of one pane in one directory with their generation and
/// size, the file that is written to first and the oldest last. Anything
/// with such a name that is no regular file of this user is an error:
/// never followed, never moved.
fn files_of(directory: &Path, pane: u64) -> Result<Vec<(u32, PathBuf, u64)>, RecordError> {
    let listing = std::fs::read_dir(directory).map_err(|source| RecordError::Io {
        path: directory.to_owned(),
        source,
    })?;
    let mut files = Vec::new();
    for item in listing.flatten() {
        let name = item.file_name();
        let Some((of, generation)) = name.to_str().and_then(parse) else {
            continue;
        };
        if of != pane {
            continue;
        }
        let path = item.path();
        if let Some(seen) = regular_file(&path)? {
            files.push((generation, path, seen.len()));
        }
    }
    files.sort();
    Ok(files)
}

/// The plain files of a pane in the directories of all hosts, the oldest
/// first. What is no regular file is left out.
pub(super) fn pane_files(directories: &[PathBuf], pane: u64) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for directory in directories {
        let Ok(listing) = std::fs::read_dir(directory) else {
            continue;
        };
        let mut files: Vec<PathBuf> = listing
            .flatten()
            .map(|item| item.path())
            .filter(|path| of_path(path).is_some_and(|(of, _)| of == pane))
            .filter(|path| regular_file(path).ok().flatten().is_some())
            .collect();
        files.sort();
        oldest_first(&mut files);
        found.extend(files);
    }
    found
}

/// Writes the line of an entry into the plain file of its pane. `false`
/// if the file is full and room for a new one could not be made, because
/// the log of hooks could not be told what goes: then the line is counted
/// and nothing is written.
pub(super) fn append(
    store: &RecordStore,
    turn: &mut Turn,
    entry: &RecordEntry,
    line: &[u8],
    now_ms: u64,
) -> Result<bool, RecordError> {
    crate::writing::file(|| append_uncounted(store, turn, entry, line, now_ms))
}

/// [`append`] without telling the end of the program that it writes.
fn append_uncounted(
    store: &RecordStore,
    turn: &mut Turn,
    entry: &RecordEntry,
    line: &[u8],
    now_ms: u64,
) -> Result<bool, RecordError> {
    let directory = store.host_directory(entry.profile.as_deref())?;
    private_directory(&directory, true)?;
    let path = directory.join(name(entry.pane, 0));
    let size = match regular_file(&path)? {
        Some(seen) => seen.len(),
        None => 0,
    };
    if size > 0
        && size + line.len() as u64 > store.limits.file_bytes
        && !rotate(store, turn, &directory, entry.pane, now_ms)?
    {
        turn.notes.counted(entry.pane, now_ms);
        return Ok(false);
    }
    let file = open_append(&path)?;
    add_line(&file, &path, line)?;
    if size == 0 {
        crate::line_file::sync_directory(&directory);
    }
    turn.unsynced.insert(path, file);
    Ok(true)
}

/// Makes the file that is written to the newest of the older ones. Before
/// that the oldest go, as far as the older ones would hold more than a
/// pane keeps, each one told to the log of hooks first. `false`, and
/// nothing is moved, if one of them could not be told.
fn rotate(
    store: &RecordStore,
    turn: &mut Turn,
    directory: &Path,
    pane: u64,
    now_ms: u64,
) -> Result<bool, RecordError> {
    let mut files = files_of(directory, pane)?;
    // The oldest first, as the rule counts them.
    let sizes: Vec<u64> = files.iter().rev().map(|(_, _, size)| *size).collect();
    let keep = budget::kept_at_rotation(store.limits.file_bytes);
    for _ in 0..budget::to_drop(&sizes, keep) {
        // Never the file that is written to: it is the newest there is.
        let Some((generation, path, _)) = files.last() else {
            break;
        };
        if *generation == 0 {
            break;
        }
        let told = match room::lines_in(path) {
            Some(entries) => store.tell_drop(turn, Some(pane), entries, now_ms),
            None => false,
        };
        if !told {
            return Ok(false);
        }
        remove(path)?;
        files.pop();
    }
    // The oldest first, so that every name is free when it is taken.
    for (generation, path, _) in files.iter().rev() {
        let next = generation
            .checked_add(1)
            .ok_or(RecordError::Invalid("too many files of a pane"))?;
        std::fs::rename(path, directory.join(name(pane, next))).map_err(|source| {
            RecordError::Io {
                path: path.clone(),
                source,
            }
        })?;
    }
    crate::line_file::sync_directory(directory);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Fails if `parse` took a name that `name` does not make (a generation
    // 0 written out, a sign, a blank), or lost one that it makes.
    #[test]
    fn the_names_of_the_files_of_a_pane_are_read_strictly() {
        assert_eq!(name(7, 0), "pane-7.jsonl");
        assert_eq!(name(7, 3), "pane-7.3.jsonl");
        for (pane, generation) in [(0, 0), (7, 0), (7, 1), (7, 12), (u64::MAX, u32::MAX)] {
            assert_eq!(parse(&name(pane, generation)), Some((pane, generation)));
        }
        for other in [
            "pane-.jsonl",
            "pane-7.0.jsonl",
            "pane-7..jsonl",
            "pane-7.1.2.jsonl",
            "pane-+7.jsonl",
            "pane-7.-1.jsonl",
            "pane-7 .jsonl",
            "pane-7.jsonl.new",
            "pane-7",
            "pane-99999999999999999999999.jsonl",
            "xpane-7.jsonl",
        ] {
            assert_eq!(parse(other), None, "{other}");
        }
    }

    // Fails without `Reverse` in `oldest_first` (the newest would be read
    // first, and entries of the same moment would change places).
    #[test]
    fn older_files_stand_before_newer_ones() {
        let mut files: Vec<PathBuf> = ["pane-1.jsonl", "pane-1.2.jsonl", "pane-1.1.jsonl"]
            .iter()
            .map(|name| Path::new("/r/local").join(name))
            .collect();
        oldest_first(&mut files);
        let names: Vec<&str> = files
            .iter()
            .filter_map(|path| path.file_name()?.to_str())
            .collect();
        assert_eq!(names, ["pane-1.2.jsonl", "pane-1.1.jsonl", "pane-1.jsonl"]);
    }
}
