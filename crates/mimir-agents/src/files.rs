//! The one place in this crate that touches the file system.
//!
//! Everything else here works on names and bytes that the caller hands
//! over, so that the same code serves the local machine and an SSH host.
//! [`read_current_session`] is for a caller that has the directory of a
//! project on the local disk: it lists that directory, takes the current
//! session and reads its end.
//!
//! The directory is always given by the caller. Nothing here has a default
//! path, looks at the environment or knows where a home directory is.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::claude::{current_session, is_session_name, SessionFile};
use crate::state::Ending;
use crate::transcript::{read_bytes, Transcript, MAX_READ_BYTES};

/// The most entries of a directory that one listing looks at. The directory
/// of a project has one file per session; this only keeps a listing from
/// going on without end.
const MAX_LISTED: usize = 100_000;
/// How much of the end of a file is read: one byte more than is looked at,
/// so that the reader sees that the file is longer and counts the cut.
const END_BYTES: u64 = MAX_READ_BYTES as u64 + 1;

/// Why a directory or a file could not be read. The message names the
/// path, never what is in a file.
#[derive(Debug, thiserror::Error)]
pub enum FilesError {
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

/// The current session of a directory, as read from the disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrentSession {
    /// The file, as the listing gave it.
    pub file: SessionFile,
    /// What was read of its end.
    pub transcript: Transcript,
    /// How it ends, for [`crate::state::state`].
    pub ending: Ending,
}

/// Reads the current session in `directory`, the directory of one project
/// of Claude Code: lists it, takes the session file that was changed last
/// ([`current_session`]) and reads at most the last [`MAX_READ_BYTES`] of
/// it. `None` if there is no such directory or no session in it.
///
/// Only regular files are listed and opened: not a directory, not a link,
/// and nothing that could keep the reader waiting.
pub fn read_current_session(directory: &Path) -> Result<Option<CurrentSession>, FilesError> {
    let Some(files) = list(directory)? else {
        return Ok(None);
    };
    let Some(file) = current_session(&files) else {
        return Ok(None);
    };
    let path = directory.join(&file.name);
    let Some(bytes) = read_end(&path)? else {
        return Ok(None);
    };
    let (transcript, ending) = read_bytes(&bytes);
    Ok(Some(CurrentSession {
        file: file.clone(),
        transcript,
        ending,
    }))
}

fn failed(path: &Path, source: io::Error) -> FilesError {
    FilesError::Io {
        path: path.to_owned(),
        source,
    }
}

/// The regular files in `directory` that have the name of a session. `None`
/// if there is no such directory.
fn list(directory: &Path) -> Result<Option<Vec<SessionFile>>, FilesError> {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(failed(directory, error)),
    };
    let mut files = Vec::new();
    for entry in entries.take(MAX_LISTED) {
        let entry = entry.map_err(|error| failed(directory, error))?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !is_session_name(&name) {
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
        let modified_ms = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |since| {
                u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
            });
        files.push(SessionFile {
            name,
            modified_ms,
            size: metadata.len(),
        });
    }
    Ok(Some(files))
}

/// The last [`END_BYTES`] of a regular file. `None` if the file went away
/// or is no regular file any more.
fn read_end(path: &Path) -> Result<Option<Vec<u8>>, FilesError> {
    // Looked at before it is opened, and without following a link: opening
    // a pipe would wait for someone to write into it.
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => return Ok(None),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(failed(path, error)),
    }
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(failed(path, error)),
    };
    // What was opened, in case the name stands for something else by now.
    let opened = file.metadata().map_err(|error| failed(path, error))?;
    if !opened.is_file() {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(opened.len().saturating_sub(END_BYTES)))
        .map_err(|error| failed(path, error))?;
    // The file may grow while it is read.
    let mut bytes = Vec::new();
    file.take(END_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|error| failed(path, error))?;
    Ok(Some(bytes))
}
