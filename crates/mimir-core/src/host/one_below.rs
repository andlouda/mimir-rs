//! The files of a directory of this machine ([`super::Host::list_files`])
//! and the files one directory below one
//! ([`super::Host::list_files_one_below`]): the second for the list of the
//! earlier sessions of an agent, which lie in one directory per project
//! (`docs/SPEC.md`, "Seite Sitzungen: frühere Sitzungen fortsetzen").
//!
//! The rules are the same for both: only plain names, no link
//! is followed (a directory that is a link is not entered, a file that is
//! one is not listed), only regular files, and a limit on how much is
//! looked at and how much is handed on, so that a directory tree of any
//! size and any content costs a bounded while and bounded memory.

use std::os::unix::fs::MetadataExt;
use std::path::Path;

use super::{
    below, modified_ms, not_there, plain_name, unreadable, FileInfo, HostError, MAX_LISTED_FILES,
    MAX_SEEN_ENTRIES,
};

/// A regular file one directory below a directory of a host, as
/// [`super::Host::list_files_one_below`] lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileBelow {
    /// The name of the directory the file is in: a plain name.
    pub directory: String,
    pub file: FileInfo,
}

/// The regular files with plain names in the directory at the end of a
/// path below the home; none if the path leads to no directory.
pub(super) fn list_below(home: &Path, names: &[String]) -> Result<Vec<FileInfo>, HostError> {
    let Some((directory, found)) = below(home, names)? else {
        return Ok(Vec::new());
    };
    if !found.is_dir() {
        return Ok(Vec::new());
    }
    let entries = match std::fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(failure) if not_there(&failure) => return Ok(Vec::new()),
        Err(failure) => return Err(unreadable(&failure)),
    };
    let mut files = Vec::new();
    for entry in entries.take(MAX_SEEN_ENTRIES) {
        let entry = entry.map_err(|failure| unreadable(&failure))?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !plain_name(&name) {
            continue;
        }
        // The data of the entry itself: a link is not followed. An entry
        // that went away since it was listed is left out.
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        files.push(FileInfo {
            name,
            modified_ms: modified_ms(&metadata),
            size: metadata.len(),
        });
    }
    newest_first(&mut files);
    Ok(files)
}

/// Keeps the [`MAX_LISTED_FILES`] files that were changed last, the newest
/// first (finding B5 of the audit `agents-data`): of a directory with more
/// files the ones that are left out are the oldest, never the session an
/// agent writes into right now. The order of a directory says nothing
/// about age.
pub(super) fn newest_first(files: &mut Vec<FileInfo>) {
    files.sort_by(|one, other| {
        other
            .modified_ms
            .cmp(&one.modified_ms)
            .then_with(|| one.name.cmp(&other.name))
    });
    files.truncate(MAX_LISTED_FILES);
}

/// The regular files with plain names in the directories with plain names
/// directly below the directory at the end of a path below the home, the
/// one changed last first; none if the path leads to no directory. At most
/// [`MAX_LISTED_FILES`]: the ones changed last, of all that were found
/// while no more than [`MAX_SEEN_ENTRIES`] entries were looked at in all,
/// whatever they are. The cut comes after the order (finding RS-7 of the
/// review of the earlier sessions): a tree of any size loses its oldest
/// files, never its newest.
///
/// A directory below that cannot be read, or that went away since it was
/// seen, costs only its own files. So does one that is not the directory
/// it was when it was looked at ([`same_directory`]).
pub(super) fn list_one_below(home: &Path, names: &[String]) -> Result<Vec<FileBelow>, HostError> {
    let Some((top, found)) = below(home, names)? else {
        return Ok(Vec::new());
    };
    if !found.is_dir() {
        return Ok(Vec::new());
    }
    let entries = match std::fs::read_dir(&top) {
        Ok(entries) => entries,
        Err(failure) if not_there(&failure) => return Ok(Vec::new()),
        Err(failure) => return Err(unreadable(&failure)),
    };
    let mut files = Vec::new();
    // One count for every entry looked at, in every directory.
    let mut seen = 0usize;
    for entry in entries {
        seen += 1;
        if seen > MAX_SEEN_ENTRIES {
            break;
        }
        let entry = entry.map_err(|failure| unreadable(&failure))?;
        let Ok(directory) = entry.file_name().into_string() else {
            continue;
        };
        if !plain_name(&directory) {
            continue;
        }
        // The data of the entry itself: a link is not followed, so a link
        // to a directory is no directory here.
        let Ok(looked_at) = entry.metadata() else {
            continue;
        };
        if !looked_at.is_dir() {
            continue;
        }
        let Ok(inside) = std::fs::read_dir(entry.path()) else {
            continue;
        };
        let mut of_directory = Vec::new();
        for file in inside {
            seen += 1;
            if seen > MAX_SEEN_ENTRIES {
                break;
            }
            let Ok(file) = file else {
                continue;
            };
            let Ok(name) = file.file_name().into_string() else {
                continue;
            };
            if !plain_name(&name) {
                continue;
            }
            let Ok(metadata) = file.metadata() else {
                continue;
            };
            if !metadata.is_file() {
                continue;
            }
            of_directory.push(FileBelow {
                directory: directory.clone(),
                file: FileInfo {
                    name,
                    modified_ms: modified_ms(&metadata),
                    size: metadata.len(),
                },
            });
        }
        // What was read is taken only if the name still stands for the
        // directory that was looked at.
        if same_directory(&entry.path(), &looked_at) {
            files.append(&mut of_directory);
        }
    }
    files.sort_by_key(|found| std::cmp::Reverse(found.file.modified_ms));
    files.truncate(MAX_LISTED_FILES);
    Ok(files)
}

/// Whether a path is, looked at itself and now, the very directory that
/// was looked at before its entries were read (finding RS-12): no link,
/// a directory, the same device and the same number. Between the first
/// look and the reading a process of the same user can put a link in the
/// place of a directory; what was read through it is thrown away here. A
/// swap there and back within that moment is not seen; it yields names,
/// times and sizes only, since every file is read on a way of its own
/// that looks at each name again.
fn same_directory(path: &Path, looked_at: &std::fs::Metadata) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|now| {
        now.is_dir() && (now.dev(), now.ino()) == (looked_at.dev(), looked_at.ino())
    })
}

#[cfg(test)]
#[path = "one_below_tests.rs"]
mod tests;
