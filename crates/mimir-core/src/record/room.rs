//! The budget and the room of the store ([`super::budget`] holds the
//! rules; here they meet the files): whether a line fits into the hour of
//! its pane, which older sealed files of a pane go when a new one is
//! begun, and the one place every file passes before a size pushes it out
//! ([`RecordStore::tell_drop`]).
//!
//! The order is always the same, so that a failure keeps what is there:
//! count the entries of the file, tell the log of hooks, and only then
//! remove it. A file that cannot be counted, and one the log could not be
//! told of, stays; the line that needed its room is counted and not
//! stored.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::budget::{self, DropLog, Limited};
use super::kept_notes;
use super::{plain, regular_file, remove, RecordStore, Stream, Turn};
use crate::line_file;
use crate::patience::Deadline;

/// How many lines a file of the record has: `Some(0)` for none at its
/// place, `None` if it cannot be read (anything but a regular file of this
/// user, or an error while reading).
pub(super) fn lines_in(path: &Path) -> Option<u64> {
    if regular_file(path).ok()?.is_none() {
        return Some(0);
    }
    let mut file = File::open(path).ok()?;
    let mut block = [0u8; 64 * 1024];
    let mut lines = 0u64;
    loop {
        let read = file.read(&mut block).ok()?;
        if read == 0 {
            return Some(lines);
        }
        lines += block[..read].iter().filter(|byte| **byte == b'\n').count() as u64;
    }
}

/// The pane a sealed file of this run belongs to, as the store wrote it;
/// `None` for a file of an earlier run, which only its key tells.
fn pane_of_this_run(turn: &Turn, path: &Path) -> Option<u64> {
    turn.writing.iter().find_map(|(stream, writing)| {
        let Stream::Pane { pane, .. } = stream else {
            return None;
        };
        let theirs = writing.path == path || writing.earlier.iter().any(|earlier| earlier == path);
        theirs.then_some(*pane)
    })
}

impl RecordStore {
    /// Gives the store the place where it says what a size pushes out,
    /// before it goes ([`super::AuditDrops`] for the log of hooks). With
    /// one, nothing goes that could not be told there. A store without
    /// one (a test) keeps its sizes and notes what went in memory only.
    pub fn with_drop_log(mut self, log: Arc<dyn DropLog>) -> Self {
        self.drop_log = Some(log);
        self
    }

    /// What the limits did since the start of this run: per pane, the
    /// lines counted and not stored, and the entries a size pushed out.
    pub fn limited(&self) -> Vec<Limited> {
        self.turn().notes.list()
    }

    /// Takes up the notes an earlier run kept beside the record
    /// ([`kept_notes`]): what the limits did is not forgotten with a
    /// restart.
    pub fn with_kept_notes(self) -> Self {
        let kept = kept_notes::load(&self.directory);
        let earlier = budget::sum_of(kept.into_iter().map(|limited| limited.note));
        {
            let mut turn = self.turn();
            turn.earlier = earlier;
            turn.notes_there = earlier;
            turn.keeps_notes = true;
        }
        self
    }

    /// What the limits did in earlier runs, of all panes together, as it
    /// was kept beside the record: which pane cannot be told, the numbers
    /// of the panes start anew with every run.
    pub fn earlier(&self) -> budget::PaneNote {
        self.turn().earlier
    }

    /// How many lines the sealed files this run writes to have, by their
    /// names ([`crate::log_ends`]).
    pub(crate) fn written_lines(&self) -> Vec<(String, u64)> {
        let turn = self.turn();
        let name = |path: &Path| Some(path.file_name()?.to_str()?.to_owned());
        turn.writing
            .iter()
            .filter(|(stream, _)| **stream != super::Stream::Isolation)
            .filter_map(|(_, writing)| Some((name(&writing.path)?, writing.next)))
            .collect()
    }

    /// How many lines a sealed file of the record has now; `None` if there is
    /// none of this name.
    pub(crate) fn sealed_lines(&self, name: &str) -> Option<u64> {
        let path = self.directory.join(super::SEALED).join(name);
        if Path::new(name).components().count() != 1 {
            return None;
        }
        super::regular_file(&path).ok().flatten()?;
        let bytes = std::fs::read(&path).ok()?;
        let lines = bytes.iter().filter(|byte| **byte == b'\n').count();
        Some(lines as u64)
    }

    /// Where the notes are kept, if this store keeps them.
    pub fn notes_file(&self) -> Option<PathBuf> {
        let keeps = self.turn().keeps_notes;
        keeps.then(|| kept_notes::place(&self.directory))
    }

    /// Adds what the limits did in this run to the notes beside the record:
    /// what is not in them yet, to what stands there now, for another window
    /// adds its own. A failure keeps it in memory for the next time.
    ///
    /// The lock is the one on the directory the notes lie in, not the one on
    /// the record: that one may be held here already, or be what failed.
    pub(super) fn keep_notes(&self, turn: &mut Turn) {
        if !turn.keeps_notes {
            return;
        }
        let place = kept_notes::place(&self.directory);
        let Some(Ok(beside)) = place.parent().map(std::fs::File::open) else {
            return;
        };
        let deadline = Deadline::after(crate::audit::RECORD_PATIENCE);
        let Ok(_alone) = line_file::alone(&beside, deadline, &mut turn.notes_gave_up) else {
            return;
        };
        // Notes that are gone or do not read are written again from what
        // this run knows of them.
        let there = match kept_notes::load(&self.directory) {
            kept if kept.is_empty() => turn.notes_there,
            kept => budget::sum_of(kept.into_iter().map(|limited| limited.note)),
        };
        let own = turn.notes.sum();
        let note = budget::sum_of([there, own.beyond(&turn.notes_told)]);
        if kept_notes::save(&self.directory, &[Limited { pane: None, note }]) {
            turn.notes_there = note;
            turn.notes_told = own;
        }
    }

    /// Whether `bytes` more on disk fit into the hour of this pane. A line
    /// that does not fit is counted, and the caller does not store it.
    /// `own` for an entry of Mimir's own making (a verdict of its checking
    /// hook): it has a budget of its own, which the lines of the host
    /// cannot spend ([`budget::OWN_SHARE`]).
    pub(super) fn charged(
        &self,
        turn: &mut Turn,
        pane: u64,
        bytes: u64,
        now_ms: u64,
        own: bool,
    ) -> bool {
        let file_bytes = self.limits.file_bytes;
        let fits = if own {
            // Filling again by the minute: it cannot be spent for an
            // hour at the start of the hour.
            let most = budget::own_hour_bytes(file_bytes);
            turn.own_budget.take(pane, bytes, now_ms, most)
        } else {
            turn.budget
                .take(pane, bytes, now_ms, budget::hour_bytes(file_bytes))
        };
        // The first line of a pane that is not stored in an hour is
        // written down beside the record, so that a restart does not
        // forget that the hour has a gap.
        if !fits && turn.notes.counted(pane, now_ms) {
            self.keep_notes(turn);
        }
        fits
    }

    /// Says that `entries` entries of `pane` are pushed out by a size now:
    /// to the log of the run first, then to the notes. `false` if the log
    /// could not be told: then the caller removes nothing. An empty file
    /// has nothing to tell.
    pub(super) fn tell_drop(
        &self,
        turn: &mut Turn,
        pane: Option<u64>,
        entries: u64,
        now_ms: u64,
    ) -> bool {
        if entries == 0 {
            return true;
        }
        let told = self
            .drop_log
            .as_ref()
            .is_none_or(|log| log.dropped(pane, entries, now_ms));
        if told {
            turn.notes.pushed_out(pane, entries, now_ms);
            self.keep_notes(turn);
        }
        told
    }

    /// Tells that the file at `path` (plain or sealed) is pushed out by the
    /// size of the whole record. `false` if it cannot be counted or told:
    /// then it stays.
    pub(super) fn tell_file(&self, turn: &mut Turn, path: &Path, now_ms: u64) -> bool {
        let plain = path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(plain::parse);
        let (pane, entries) = match plain {
            Some((pane, _)) => (Some(pane), lines_in(path)),
            // The first line of a sealed file says whose it is, and is no
            // entry.
            None => (
                pane_of_this_run(turn, path),
                lines_in(path).map(|lines| lines.saturating_sub(1)),
            ),
        };
        match entries {
            Some(entries) => self.tell_drop(turn, pane, entries, now_ms),
            None => false,
        }
    }

    /// Before a stream of a pane begins a new sealed file: the oldest
    /// files of this run go, as far as the older ones would hold more than
    /// a pane keeps, each one told first. `false` if one could not be
    /// counted, told or removed: then no new file is begun, and the line
    /// that needed it is counted and not stored. The seals of isolated
    /// panes never make room.
    pub(super) fn make_room(&self, turn: &mut Turn, stream: &Stream, now_ms: u64) -> bool {
        let Stream::Pane { pane, .. } = stream else {
            return true;
        };
        let Some(writing) = turn.writing.get(stream) else {
            return true;
        };
        // The oldest first; the file that was written to until now is the
        // newest of the older ones.
        let files: Vec<PathBuf> = writing
            .earlier
            .iter()
            .cloned()
            .chain([writing.path.clone()])
            .collect();
        let sizes: Vec<u64> = files
            .iter()
            .map(|path| {
                regular_file(path)
                    .ok()
                    .flatten()
                    .map_or(0, |seen| seen.len())
            })
            .collect();
        let keep = budget::kept_at_rotation(self.limits.file_bytes);
        for path in files.iter().take(budget::to_drop(&sizes, keep)) {
            let gone = self.tell_file(turn, path, now_ms) && remove(path).is_ok();
            if !gone {
                turn.notes.counted(*pane, now_ms);
                return false;
            }
            turn.last_written.remove(path);
            if let Some(writing) = turn.writing.get_mut(stream) {
                writing.earlier.retain(|earlier| earlier != path);
            }
        }
        true
    }
}
