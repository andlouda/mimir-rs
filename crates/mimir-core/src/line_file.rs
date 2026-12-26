//! Adding a line to a file that several windows write to: the one way the
//! audit log ([`crate::audit`]) and the record of the agents
//! ([`crate::record`]) do it.
//!
//! - **One writer at a time**, over all programs: a lock on the directory
//!   ([`alone`]), which the system releases when a program ends, however it
//!   ends. Whoever moves, rewrites or removes a file holds it as well, so no
//!   line goes into a file that was moved away.
//! - **A line is written whole or not taken for one** ([`End::add`]): in one
//!   call, and behind a line another writer was cut off in, that one is closed
//!   first. It stays one damaged line and takes no other with it.
//! - **It is on the disk before anybody is told so:** the caller syncs the
//!   file, after the lock is gone.
//!
//! The record had none of the three until 26 December 2026: two windows could
//! lose lines while one of them rotated, and the entry after a torn line was
//! lost with it.

use std::fs::File;
use std::io::{self, Write};
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::time::Instant;

use crate::deadlines::{LOG_ENTRY_BEHIND, LOG_HELD_MEMORY};
use crate::patience::Deadline;

/// The lock on an open directory, held until this is dropped.
#[derive(Debug)]
pub(crate) struct Held<'a> {
    directory: &'a File,
}

/// For a writer: nobody else writes, rotates or reads meanwhile. Waits until
/// the others are done, at most until `deadline`.
///
/// `gave_up` is when this last waited a whole patience for nothing: another
/// program that stands still with the lock in its hands is tried then and not
/// waited for, so that many lines in a row do not stand still with it.
pub(crate) fn alone<'a>(
    directory: &'a File,
    deadline: Deadline,
    gave_up: &mut Option<Instant>,
) -> io::Result<Held<'a>> {
    let behind = gave_up.is_some_and(|at| at.elapsed() < LOG_HELD_MEMORY);
    let patience = if behind {
        deadline.at_most(LOG_ENTRY_BEHIND)
    } else {
        deadline
    };
    match patience.alone(directory) {
        Ok(()) => {
            *gave_up = None;
            Ok(Held { directory })
        }
        Err(source) => {
            if source.kind() == io::ErrorKind::TimedOut && !behind {
                *gave_up = Some(Instant::now());
            }
            Err(source)
        }
    }
}

/// For a reader: other readers may read, no writer writes or rotates.
pub(crate) fn among_readers(directory: &File, deadline: Deadline) -> io::Result<Held<'_>> {
    deadline.shared(directory)?;
    Ok(Held { directory })
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let _ = self.directory.unlock();
    }
}

/// What a new line meets at the end of a file.
#[derive(Debug, Clone, Copy)]
pub(crate) struct End {
    pub(crate) size: u64,
    /// The last line has no line break: a writer was cut off in it.
    torn: bool,
}

impl End {
    /// Of a file that is open for reading as well.
    pub(crate) fn of(file: &File) -> io::Result<Self> {
        let size = file.metadata()?.len();
        let torn = if size > 0 {
            let mut last = [0u8; 1];
            file.read_exact_at(&mut last, size.saturating_sub(1))?;
            last != *b"\n"
        } else {
            false
        };
        Ok(Self { size, torn })
    }

    /// The bytes that adding `line` adds to the file.
    pub(crate) fn needed(&self, line: &[u8]) -> u64 {
        u64::try_from(line.len())
            .unwrap_or(u64::MAX)
            .saturating_add(u64::from(self.torn))
    }

    /// Adds `line`, its line break included, to the file this is the end of,
    /// which is open for appending. A line that a writer was cut off in is
    /// closed in the same call.
    pub(crate) fn add(self, file: &File, line: &[u8]) -> io::Result<()> {
        if self.torn {
            write_whole(file, &[b"\n".as_slice(), line].concat())
        } else {
            write_whole(file, line)
        }
    }
}

/// Writes `bytes` with one call, so that the lines of two writers never
/// mix. A call that took only a part is an error: the rest is not sent
/// after it, and the next entry closes the line that was cut off.
fn write_whole(file: &File, bytes: &[u8]) -> io::Result<()> {
    let mut target = file;
    loop {
        match target.write(bytes) {
            Ok(written) if written == bytes.len() => return Ok(()),
            Ok(_) => return Err(io::ErrorKind::WriteZero.into()),
            // Nothing was written yet.
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

/// Brings the names in a directory to the disk, so that a new file or a
/// rotation is still there after a power cut. A file system that cannot do
/// this is no reason to fail a write that has happened.
pub(crate) fn sync_directory(directory: &Path) {
    if let Ok(handle) = File::open(directory) {
        let _ = handle.sync_all();
    }
}
