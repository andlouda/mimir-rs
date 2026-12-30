//! That entries wait for the vault is noted on the disk, so that a run which
//! ends before the vault is opened does not lose them without a word
//! (`docs/SPEC.md`, "Ein Vermerk sagt, dass etwas wartet").
//!
//! Until the vault is first opened in a run nothing can be sealed, and what an
//! agent did is never written open. So the entries wait in memory, and beside
//! them stands one small file for each run, `<record>/waiting/<32 hex>`:
//!
//! ```text
//! v1 00000001766160000000 00000000000000000042
//! ```
//!
//! When the first of them came (milliseconds since the Unix epoch), and how
//! many wait or did not fit into the memory. No host, no pane, no command, no
//! text. It is written with the first entry, then at most once in
//! [`WRITE_EVERY`], once a minute and at the end, and removed once the entries
//! are sealed.
//!
//! The run holds a lock on its file (`flock`, which the system lets go of
//! however the run ends). A file nobody holds is one of a run that is over:
//! those entries were never recorded, and the run that finds it says so.
//!
//! **Nobody vouches for the file.** One that was forged can only say that
//! something is missing; one that does not read says that too, and that nobody
//! knows how much. Whoever deletes it takes the number and never an entry.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{self, Read};
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::{private_directory, record_seal, RecordStore, Stream, Turn};
use crate::line_file;
use crate::patience::Deadline;

/// The directory of these files in the one of the record.
pub const DIRECTORY: &str = "waiting";
/// How often the file is written at most while entries come.
pub const WRITE_EVERY: Duration = Duration::from_secs(1);
/// The bytes a file has, always.
const LENGTH: usize = 45;
/// The most files a run looks at; the next run looks at the rest.
const MOST_FILES: usize = 64;
/// A larger number is none that a run could have written.
const MOST_ENTRIES: u64 = 1_000_000_000_000;

/// What waits: how many entries, and when the first of them came.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Waits {
    entries: u64,
    since: u64,
}

fn encode(waits: Waits) -> String {
    let entries = waits.entries.min(MOST_ENTRIES);
    format!("v1 {:020} {entries:020}\n", waits.since)
}

/// What the file says, if it is one a run could have written by `now_ms`.
fn decode(bytes: &[u8], now_ms: u64) -> Option<Waits> {
    if bytes.len() != LENGTH {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?.strip_suffix('\n')?;
    let (since, entries) = text.strip_prefix("v1 ")?.split_once(' ')?;
    let number = |digits: &str| {
        let plain = digits.len() == 20 && digits.bytes().all(|byte| byte.is_ascii_digit());
        plain.then(|| digits.parse::<u64>().ok()).flatten()
    };
    let (since, entries) = (number(since)?, number(entries)?);
    // A clock that was set back a little is no forgery.
    let latest = now_ms.saturating_add(super::budget::DAY_MS);
    ((1..=MOST_ENTRIES).contains(&entries) && since <= latest).then_some(Waits { entries, since })
}

/// The file of this run, once something waited in it.
pub(super) struct Note {
    directory: PathBuf,
    /// Open, and locked for as long as this run lives.
    file: Option<(PathBuf, File)>,
    said: Option<Waits>,
    /// When it was last to be written.
    tried: Option<Instant>,
    gave_up: Option<Instant>,
}

impl Note {
    fn of(record: &Path) -> Self {
        Self {
            directory: record.join(DIRECTORY),
            file: None,
            said: None,
            tried: None,
            gave_up: None,
        }
    }

    fn is_due(&self) -> bool {
        self.tried
            .is_none_or(|tried| tried.elapsed() >= WRITE_EVERY)
    }

    /// Has the disk say this, or nothing where nothing waits. `false` if that
    /// failed; what it said before may still stand there.
    fn say(&mut self, waits: Option<Waits>) -> bool {
        if self.said == waits && (waits.is_some() || self.file.is_none()) {
            return true;
        }
        self.tried = Some(Instant::now());
        let done = match waits {
            Some(waits) => self.write(waits).is_ok(),
            None => self.remove(),
        };
        if done {
            self.said = waits;
        }
        done
    }

    fn write(&mut self, waits: Waits) -> io::Result<()> {
        let text = encode(waits);
        if let Some((_, file)) = &self.file {
            return put(file, &text);
        }
        private_directory(&self.directory, true).map_err(io::Error::other)?;
        // Whoever looks for files nobody holds waits until this one is held.
        let beside = File::open(&self.directory)?;
        let deadline = Deadline::after(crate::audit::RECORD_PATIENCE);
        let _alone = line_file::alone(&beside, deadline, &mut self.gave_up)?;
        let id = record_seal::new_file_id().map_err(io::Error::other)?;
        let path = self.directory.join(record_seal::file_stem(&id));
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        file.try_lock().map_err(io::Error::from)?;
        let written = put(&file, &text);
        line_file::sync_directory(&self.directory);
        self.file = Some((path, file));
        written
    }

    fn remove(&mut self) -> bool {
        let Some((path, _)) = &self.file else {
            return true;
        };
        let gone = match std::fs::remove_file(path) {
            Ok(()) => true,
            Err(error) => error.kind() == io::ErrorKind::NotFound,
        };
        if gone {
            self.file = None;
        }
        gone
    }
}

/// Always as many bytes, at the same place: one write takes the place of the
/// last.
fn put(file: &File, text: &str) -> io::Result<()> {
    crate::writing::file(|| {
        file.write_all_at(text.as_bytes(), 0)?;
        file.sync_data()
    })
}

/// Entries of earlier runs that were never recorded, because the vault was not
/// opened in them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NeverKept {
    /// How many at least. Zero if no file said a number.
    pub entries: u64,
    /// When the first of them came.
    pub since: Option<u64>,
    /// A file did not read: how many more there were is not known.
    pub unread: bool,
}

impl NeverKept {
    /// The number for the log: none where nobody can tell.
    pub(crate) fn count(&self) -> Option<u64> {
        (self.entries > 0).then_some(self.entries)
    }
}

/// The files of runs that are over, held by this one until they are removed,
/// and what they say.
#[derive(Default)]
pub(super) struct Left {
    files: Vec<(PathBuf, Option<File>)>,
    says: Option<NeverKept>,
}

impl Left {
    /// Looks for them. Where the directory cannot be looked at now, the next
    /// run does.
    fn find(record: &Path, now_ms: u64) -> Self {
        let directory = record.join(DIRECTORY);
        let mut left = Self::default();
        let Ok(beside) = File::open(&directory) else {
            return left;
        };
        let deadline = Deadline::after(crate::deadlines::LOG_ENTRY_BEHIND);
        let Ok(_alone) = line_file::alone(&beside, deadline, &mut None) else {
            return left;
        };
        let Ok(listed) = std::fs::read_dir(&directory) else {
            return left;
        };
        for entry in listed.flatten() {
            let name = entry.file_name();
            let is_ours = name
                .to_str()
                .is_some_and(|name| record_seal::file_id(name).is_some());
            if !is_ours || entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                continue;
            }
            if left.files.len() >= MOST_FILES {
                break;
            }
            left.take(entry.path(), now_ms);
        }
        left
    }

    fn take(&mut self, path: PathBuf, now_ms: u64) {
        // Never a link, and nothing that would keep this waiting.
        let file = crate::plain_file::open(&path, false).ok();
        if let Some(file) = &file {
            // A run that lives holds its own.
            if matches!(file.try_lock(), Err(TryLockError::WouldBlock)) {
                return;
            }
        }
        let waits = file.as_ref().and_then(|file| {
            let mut bytes = Vec::new();
            let most = u64::try_from(LENGTH).unwrap_or(u64::MAX) + 1;
            file.take(most).read_to_end(&mut bytes).ok()?;
            decode(&bytes, now_ms)
        });
        let says = self.says.get_or_insert(NeverKept {
            entries: 0,
            since: None,
            unread: false,
        });
        match waits {
            Some(waits) => {
                says.entries = says.entries.saturating_add(waits.entries);
                says.since = Some(
                    says.since
                        .map_or(waits.since, |since| since.min(waits.since)),
                );
            }
            None => says.unread = true,
        }
        self.files.push((path, file));
    }
}

impl Turn {
    /// What is recorded nowhere yet: the entries that wait for a key and those
    /// that found no room in memory.
    fn unrecorded(&self) -> Option<Waits> {
        let mut times = self
            .waiting
            .iter()
            .filter(|line| line.stream != Stream::Isolation)
            .map(|line| line.time);
        let first = times.next();
        let waiting = u64::try_from(times.count()).unwrap_or(u64::MAX);
        let waiting = waiting.saturating_add(u64::from(first.is_some()));
        let entries = waiting.saturating_add(self.lost);
        let since = match (first, self.lost_since) {
            (Some(first), Some(lost)) => first.min(lost),
            (first, lost) => first.or(lost).unwrap_or(0),
        };
        (entries > 0).then_some(Waits { entries, since })
    }
}

impl RecordStore {
    /// Has the store note on the disk while entries wait for the vault, and
    /// takes up what earlier runs left there ([`RecordStore::never_kept`]).
    pub fn with_waiting_note(self) -> Self {
        let left = Left::find(&self.directory, crate::record_clock::now_ms());
        {
            let mut turn = self.turn();
            turn.waiting_note = Some(Note::of(&self.directory));
            turn.left = left;
        }
        self
    }

    /// What earlier runs never recorded, as this one found it at its start.
    pub fn never_kept(&self) -> Option<NeverKept> {
        self.turn().left.says
    }

    /// The log has it: the files go, and the next run does not say it again.
    /// One that cannot be removed is said once more then.
    pub fn never_kept_is_logged(&self) {
        let files = std::mem::take(&mut self.turn().left.files);
        for (path, _held) in files {
            let _ = std::fs::remove_file(&path);
        }
    }

    /// Notes what waits, if this store keeps such a file and the disk does not
    /// say it already; with `soon` only where it is due. `false` if the disk
    /// does not say it afterwards.
    pub(super) fn note_waiting(&self, turn: &mut Turn, soon: bool) -> bool {
        let due = |note: &Note| !soon || note.is_due();
        if !turn.waiting_note.as_ref().is_some_and(due) {
            return false;
        }
        let waits = turn.unrecorded();
        turn.waiting_note
            .as_mut()
            .is_some_and(|note| note.say(waits))
    }

    /// The run ends with entries that wait: the file is left behind with their
    /// number. `false` if it could not be written, and then they have to be
    /// counted elsewhere.
    pub(super) fn leave_note(&self, turn: &mut Turn) -> bool {
        let noted = self.note_waiting(turn, false);
        if noted {
            // Nothing of this run changes it any more.
            turn.waiting_note = None;
        }
        noted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_766_160_000_000;

    /// Numbers from a file nobody vouches for. Fails if one that no run can
    /// have written is taken into a sum, or if `decode` reads another form.
    #[test]
    fn a_note_is_read_in_its_one_form_and_within_its_bounds() {
        let waits = Waits {
            entries: 42,
            since: NOW,
        };
        let text = encode(waits);
        assert_eq!(text.len(), LENGTH);
        assert_eq!(decode(text.as_bytes(), NOW), Some(waits));
        let of = |entries, since| encode(Waits { entries, since });
        // Never more than a run could have counted.
        let most = decode(of(u64::MAX, NOW).as_bytes(), NOW).unwrap();
        assert_eq!(most.entries, MOST_ENTRIES);
        for other in [
            String::new(),
            of(0, NOW),
            of(1, NOW + 2 * super::super::budget::DAY_MS),
            text.replace("v1", "v2"),
            text.replace('4', "-"),
            text.replace('4', "+"),
            format!("{text}\n"),
            format!("v1 {NOW:020} {:020}\n", u64::MAX),
        ] {
            assert_eq!(decode(other.as_bytes(), NOW), None, "{other:?}");
        }
    }
}
