//! What the runs of Mimir on one data directory know of each other
//! (`docs/SPEC.md`, "Isolation: was über ein Terminal hinaus gilt", "Seit
//! wann die Einträge vollständig sind"; findings M2 and M3 of the review of
//! 28 December 2026). Three things, all in the folder of the entries, none of
//! them an entry and none with anything in it but a time:
//!
//! - **One turn for all runs** ([`Turn`]): the lock of `run.lock`. Whoever
//!   changes the entry that says since when the record is whole reads it,
//!   changes it and writes it in this turn. It is waited for at most
//!   [`PATIENCE`], and never on the task of the core. Who does not get it
//!   may take the word away that the record is whole, and never give it.
//! - **A file for each run** ([`OpenRun`]): there from the start of the run
//!   until everything it noted is on the disk and it ends, and locked for as
//!   long as the run lives. One that nobody holds is of a run that ended
//!   without a word. It is there from the start and not from the first
//!   isolation, because that is noted on the task of the core, which writes
//!   nothing: a stop right behind it must not be missed.
//! - **When the record began last** ([`Turn::began`]), beside the entry that
//!   says so, which a run may have taken away: a run that took it away gives
//!   it back only if nobody began the record anew meanwhile. That time never
//!   goes back.
//!
//! Plain files, like the entries: they tell a loss, not whoever wants to hide
//! one.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use super::known::Known;
use super::pane_records::KIND;
use crate::run_lock::RunLock;
use crate::store::Store;

/// How long somebody waits for the turn of all runs.
const PATIENCE: Duration = Duration::from_secs(2);
/// The file that says when the record began last.
const BEGAN_FILE: &str = "began";
/// What the name of the file of a run begins and ends with.
const RUN_PREFIX: &str = "run-";
const RUN_ENDING: &str = ".open";
/// What it ends with once the run has ended in order and could not write
/// everything: a file can be renamed on a disk that is full.
const OWES_ENDING: &str = ".owes";
/// The most bytes read of a time.
const MAX_TIME_BYTES: u64 = 32;

/// The folder of the entries.
fn folder_of(store: &Store) -> PathBuf {
    store.directory().join(KIND)
}

/// Opens a file for the user alone, without following a link and without
/// waiting for the other end of a pipe somebody put there.
fn open_private(options: &mut OpenOptions, file: &Path) -> io::Result<File> {
    let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
    let flags = i32::try_from(flags.bits())
        .map_err(|_| io::Error::from(io::ErrorKind::Unsupported))?;
    options.mode(0o600).custom_flags(flags).open(file)
}

/// Brings what was made or removed in a directory to the disk. A file system
/// that cannot do this is no reason to fail.
fn sync_folder(folder: &Path) {
    if let Ok(folder) = File::open(folder) {
        let _ = folder.sync_all();
    }
}

fn began_in(folder: &Path) -> io::Result<Option<u64>> {
    let file = match open_private(OpenOptions::new().read(true), &folder.join(BEGAN_FILE)) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut text = String::new();
    file.take(MAX_TIME_BYTES).read_to_string(&mut text)?;
    text.trim()
        .parse::<u64>()
        .map(Some)
        .map_err(|_| io::Error::from(io::ErrorKind::InvalidData))
}

/// Always the old time or the new one, never half of either.
fn begins_in(folder: &Path, known_since_ms: u64) -> bool {
    let text = format!("{known_since_ms}\n");
    crate::whole_file::write(&folder.join(BEGAN_FILE), text.as_bytes()).is_ok()
}

/// [`Turn::began`] for whoever only reads.
pub(super) fn began_of(store: &Store) -> io::Result<Option<u64>> {
    began_in(&folder_of(store))
}

/// Whether this time stays although the entry that names it is taken away:
/// it is written down if it is not. One that does not read stays as it is,
/// and nobody begins the record over it.
pub(super) fn keeps_the_time(store: &Store, known_since_ms: u64) -> bool {
    match began_of(store) {
        Ok(Some(began)) if began >= known_since_ms => true,
        Ok(_) => begins_in(&folder_of(store), known_since_ms),
        Err(_) => true,
    }
}

/// The turn of all runs at the record, until it is dropped. Never taken
/// twice by one thread.
pub(super) struct Turn {
    folder: PathBuf,
    _lock: RunLock,
}

/// The other runs on this directory.
pub(super) struct Others {
    /// One of them lives.
    pub(super) alive: bool,
    /// The files of those that ended and left something unsaid.
    pub(super) dead: Vec<PathBuf>,
    /// One of these ended without a word; the others in order, but could not
    /// write everything.
    pub(super) without_a_word: bool,
}

impl Turn {
    /// `None` where it does not come in time, or cannot be had at all.
    /// Makes the folder of the entries. Blocking.
    pub(super) fn take(store: &Store) -> Option<Self> {
        crate::turns::taking("the turn of all runs at the record of the isolated panes");
        let folder = folder_of(store);
        let lock = RunLock::take(&folder, PATIENCE).ok()??;
        Some(Self {
            folder,
            _lock: lock,
        })
    }

    /// When the record began last, as far as a run wrote that down: `None`
    /// where none did, an error where it does not read.
    pub(super) fn began(&self) -> io::Result<Option<u64>> {
        began_in(&self.folder)
    }

    /// Writes that down. To be done before the entry itself is written.
    pub(super) fn begins(&self, known_since_ms: u64) -> bool {
        begins_in(&self.folder, known_since_ms)
    }

    /// Whether nobody began the record anew since it was whole from this
    /// time on. `false` where that does not read.
    pub(super) fn is_still_of(&self, known_since_ms: u64) -> bool {
        self.began()
            .is_ok_and(|began| began.is_none_or(|began| began <= known_since_ms))
    }

    /// Looks for the files of other runs: before this run has its own. What
    /// cannot be told counts as a run that ended without a word.
    pub(super) fn others(&self) -> Others {
        let mut others = Others {
            alive: false,
            dead: Vec::new(),
            without_a_word: false,
        };
        let Ok(found) = std::fs::read_dir(&self.folder) else {
            others.without_a_word = true;
            return others;
        };
        for item in found {
            let Ok(item) = item else {
                others.without_a_word = true;
                continue;
            };
            let name = item.file_name();
            let name = name.to_str().filter(|name| name.starts_with(RUN_PREFIX));
            let is_open = name.is_some_and(|name| name.ends_with(RUN_ENDING));
            let owes = name.is_some_and(|name| name.ends_with(OWES_ENDING));
            if !(is_open || owes) {
                continue;
            }
            match item.file_type() {
                Ok(kind) if kind.is_file() => {}
                // None of Mimir's.
                Ok(_) => continue,
                Err(_) => {
                    others.without_a_word = true;
                    continue;
                }
            }
            let path = item.path();
            let held = match open_private(OpenOptions::new().read(true), &path) {
                Ok(file) => matches!(file.try_lock(), Err(TryLockError::WouldBlock)),
                Err(_) => false,
            };
            if held {
                others.alive = true;
            } else if std::fs::symlink_metadata(&path).is_ok() {
                // Looked at behind the lock: a run that ends in order removes
                // its file before it lets go of it.
                others.dead.push(path);
                others.without_a_word |= is_open;
            }
        }
        others
    }

    /// The record has begun anew for them, so nothing is owed to them any
    /// more.
    pub(super) fn forgets(&self, dead: &[PathBuf]) {
        for file in dead {
            let _ = std::fs::remove_file(file);
        }
        sync_folder(&self.folder);
    }
}

/// The file of this run, held.
struct OpenRun {
    path: PathBuf,
    /// Its lock goes with the program, however that ends.
    _file: File,
}

impl OpenRun {
    /// Makes it, holds it and brings it to the disk. In the turn of all runs:
    /// a start of another run must not find it before it is held.
    fn begin(turn: &Turn) -> Option<Self> {
        #[cfg(test)]
        if tests::NO_RUN_FILE.get() {
            return None;
        }
        let id = Store::new_id().ok()?;
        let path = turn.folder.join(format!("{RUN_PREFIX}{id}{RUN_ENDING}"));
        let made = crate::writing::file(|| {
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            let file = open_private(&mut options, &path)?;
            let is_held = file.try_lock().is_ok();
            if !is_held || file.sync_all().is_err() {
                let _ = std::fs::remove_file(&path);
                return Err(io::Error::other("the file of the run is not held"));
            }
            Ok(file)
        });
        let file = made.ok()?;
        sync_folder(&turn.folder);
        Some(Self { path, _file: file })
    }

    /// Removes it, and lets go of it only then ([`Turn::others`]).
    fn end(self) {
        let _ = std::fs::remove_file(&self.path);
        if let Some(folder) = self.path.parent() {
            sync_folder(folder);
        }
    }

    /// Leaves it for the next start, with the word that the run ended in
    /// order. Where it cannot be renamed it stays as that of a run that ended
    /// without a word.
    fn end_owing(self) {
        let owing = self.path.with_extension(&OWES_ENDING[1..]);
        let _ = crate::writing::file(|| std::fs::rename(&self.path, &owing));
        if let Some(folder) = self.path.parent() {
            sync_folder(folder);
        }
    }
}

enum Mark {
    /// It could not be made yet.
    Missing,
    Open(OpenRun),
    /// The run ended in order.
    Over,
}

/// That this run has the record open. Dropped with the last handle of the
/// record: a core that goes without its end in order but owes nothing leaves
/// no loss behind either.
pub(super) struct RunMark {
    known: Arc<Mutex<Known>>,
    mark: Mutex<Mark>,
}

impl RunMark {
    pub(super) fn new(known: Arc<Mutex<Known>>) -> Self {
        Self {
            known,
            mark: Mutex::new(Mark::Missing),
        }
    }

    fn mark(&self) -> MutexGuard<'_, Mark> {
        self.mark.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the next start will know of this run if it ends without a
    /// word. Tries again to see to that, with the turn of all runs alone.
    /// Writes to the disk.
    pub(super) fn is_open(&self, turn: Option<&Turn>) -> bool {
        let mut mark = self.mark();
        if let (Mark::Missing, Some(turn)) = (&*mark, turn) {
            if let Some(run) = OpenRun::begin(turn) {
                *mark = Mark::Open(run);
            }
        }
        !matches!(*mark, Mark::Missing)
    }

    fn owes(&self) -> bool {
        let known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        known.owes_the_disk()
    }

    fn over(&self) -> Option<OpenRun> {
        match std::mem::replace(&mut *self.mark(), Mark::Over) {
            Mark::Open(run) => Some(run),
            Mark::Missing | Mark::Over => None,
        }
    }

    /// The run ends in order, after everything was written that could be.
    /// Where something could not, its file stays and says so.
    pub(super) fn ends_in_order(&self) {
        let owes = self.owes();
        if let Some(run) = self.over() {
            if owes {
                run.end_owing();
            } else {
                run.end();
            }
        }
    }

    /// The program is killed: nothing of it does anything any more, and the
    /// system lets go of its locks.
    #[cfg(test)]
    pub(super) fn is_killed(&self) {
        *self.mark() = Mark::Over;
    }
}

impl Drop for RunMark {
    fn drop(&mut self) {
        // Else the file stays as it is: nobody ended this run.
        if !self.owes() {
            if let Some(run) = self.over() {
                run.end();
            }
        }
    }
}

#[cfg(test)]
#[path = "all_runs_tests.rs"]
mod tests;
