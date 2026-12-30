//! The core's own log: what Mimir itself records about the vault, the
//! seals, the record of the agents and the keyring (`docs/SPEC.md`, "Das
//! Protokoll des Kerns"; finding T4 of the audit of 25 December 2026).
//!
//! These lines used to share the log of the hook events. That log is opened
//! with the socket of the hooks: a run that could not bind it had no log for
//! a wrong master password. So the core has a log of its own, in a directory
//! of its own ([`LOG_DIRECTORY`] below the audit directory), opened without
//! any socket.
//!
//! - **What needs its line first** asks for [`SecurityLog::log`] and is
//!   refused without it, as before.
//! - **What has happened already** goes through [`SecurityLog::after`]. A
//!   line that cannot be written waits in memory, at most [`MOST_WAITING`]
//!   of them, and is written with the next line, once a minute and at the
//!   end ([`SecurityLog::catch_up`]). What does not fit is lost. Both are
//!   counted ([`SecurityLog::state`]), and the window says so. One the log
//!   never takes, for its form, is replaced by a line that says that one is
//!   missing ([`crate::audit::CORE_LINES_LOST`]).
//! - **What another log was owed** and could not write (the second entry of a
//!   call or of a change, [`crate::audit::AuditSink::missing`]) is counted
//!   here as lost, for every log of the run ([`SecurityLog::counts_for`]).
//! - **Across runs** the count is kept in [`UNWRITTEN_FILE`]; the next run
//!   that opens the log writes a line about it and removes the file.
//!
//! **Order of the locks.** `writing` before `waiting`, and the lock of the
//! log ([`crate::turns`], the last of the three) under `writing` alone.
//! Nothing here asks the vault or the record for anything. Like every line of
//! a log, none is written in a change of a secret.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};

use tokio::sync::watch;

use crate::audit::{AuditEntry, AuditError, AuditLog, AuditSink};

/// The directory below the audit directory that holds the core's own log.
pub const LOG_DIRECTORY: &str = "core";
/// The most lines that wait in memory for a log that cannot be written.
pub const MOST_WAITING: usize = 256;
/// The file below the audit directory that says how many lines were not
/// written so far: their number and a line break.
pub const UNWRITTEN_FILE: &str = "core-unwritten";
/// The most bytes that file has: a number.
const MAX_UNWRITTEN_FILE: u64 = 32;

/// Where a log says how many entries it was owed and could not write
/// ([`SecurityLog::counts_for`]).
#[derive(Debug)]
pub(crate) struct Missing(Weak<Inner>);

impl Missing {
    /// Counts them and tells the window. `false` if the core's own log is
    /// gone. It may wait for the disk; nobody calls it with a lock of a log.
    pub(crate) fn count(&self, entries: u64) -> bool {
        let Some(inner) = self.0.upgrade() else {
            return false;
        };
        let log = SecurityLog { inner };
        log.inner.lost.fetch_add(entries, Ordering::SeqCst);
        let _one_writer = locked(&log.inner.writing);
        log.count();
        true
    }
}

/// One line that waits.
#[derive(Clone)]
enum Line {
    Entry(AuditEntry),
    /// Entries of the record of an earlier run that were never recorded.
    NeverKept {
        time: u64,
        count: Option<u64>,
    },
}

impl Line {
    fn write(&self, log: &AuditLog) -> Result<(), AuditError> {
        match self {
            Line::Entry(entry) if AuditLog::takes(entry) => log.record(entry),
            Line::Entry(entry) => log.core_lines_lost(entry.time, 1),
            Line::NeverKept { time, count } => log.record_never_kept(*time, *count),
        }
    }
}

/// The core's own log. Cheap to clone; every clone is the same log.
#[derive(Clone)]
pub struct SecurityLog {
    inner: Arc<Inner>,
}

struct Inner {
    /// The directory of all logs, below which this one has its own. `None`
    /// for options that name none: the lines then go where the hook events
    /// go ([`SecurityLog::or_beside`]).
    audit: Option<PathBuf>,
    /// Set once it could be opened.
    log: OnceLock<Arc<AuditLog>>,
    /// Lines about something that has happened and that could not be written
    /// yet, the oldest first. Held only to put lines in or take them out.
    waiting: Mutex<VecDeque<Line>>,
    /// One writer at a time, so that the lines keep their order. Held while
    /// the disk is written, and while the log is opened.
    writing: Mutex<()>,
    /// Lines that did not fit among those that wait, and those another log
    /// could not write.
    lost: AtomicU64,
    /// Lines an earlier run did not write, until the log says so.
    earlier: AtomicU64,
    /// What [`UNWRITTEN_FILE`] says now.
    noted: AtomicU64,
    /// How many are not written: those that wait and those that are lost.
    unwritten: watch::Sender<u64>,
}

/// How the core's own log stands in this run, for the window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SecurityLogState {
    /// The directory of all logs, if the options named one.
    pub audit: Option<PathBuf>,
    /// How many lines wait in memory to be written.
    pub waiting: u64,
    /// How many lines are lost in this run.
    pub lost: u64,
}

impl Default for SecurityLog {
    /// Options that name no log of the core's own.
    fn default() -> Self {
        Self::of(None, None)
    }
}

impl std::fmt::Debug for SecurityLog {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SecurityLog")
            .field("state", &self.state())
            .finish()
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SecurityLog {
    fn of(audit: Option<PathBuf>, log: Option<Arc<AuditLog>>) -> Self {
        let opened = OnceLock::new();
        if let Some(log) = log {
            let _ = opened.set(log);
        }
        let earlier = audit.as_deref().map_or(0, |audit| {
            left_by_the_run_before(&audit.join(UNWRITTEN_FILE))
        });
        let own = Self {
            inner: Arc::new(Inner {
                audit,
                log: opened,
                waiting: Mutex::new(VecDeque::new()),
                writing: Mutex::new(()),
                lost: AtomicU64::new(0),
                earlier: AtomicU64::new(earlier),
                noted: AtomicU64::new(earlier),
                unwritten: watch::Sender::new(0),
            }),
        };
        if let Some(log) = own.log() {
            own.counts_for(&log);
        }
        own
    }

    /// From now on what `log` is owed and cannot write is counted here.
    pub fn counts_for(&self, log: &AuditLog) {
        log.missing_go_to(Missing(Arc::downgrade(&self.inner)));
    }

    /// The core's own log below `audit_directory`. Never fails: one that
    /// cannot be opened counts what it cannot write, and is tried again.
    pub fn open(audit_directory: &Path) -> Self {
        let log = Self::of(Some(audit_directory.to_owned()), None);
        log.catch_up();
        log
    }

    /// This log where the options named one. Otherwise the lines go into
    /// `beside`, the log of the hook events, if there is one.
    pub(crate) fn or_beside(&self, beside: Option<Arc<AuditLog>>) -> Self {
        if self.inner.audit.is_some() {
            self.clone()
        } else {
            Self::of(None, beside)
        }
    }

    /// The log itself, if it is open. Never waits: one that could not be
    /// opened is tried again with the next line and once a minute, away from
    /// whoever asks here.
    pub fn log(&self) -> Option<Arc<AuditLog>> {
        self.inner.log.get().cloned()
    }

    /// How it stands.
    pub fn state(&self) -> SecurityLogState {
        SecurityLogState {
            audit: self.inner.audit.clone(),
            waiting: length(&locked(&self.inner.waiting)),
            lost: self.inner.lost.load(Ordering::SeqCst),
        }
    }

    /// Hears whenever the number of lines that are not written changes.
    pub fn watch_unwritten(&self) -> watch::Receiver<u64> {
        self.inner.unwritten.subscribe()
    }

    /// Writes an entry about something that has happened already. One that
    /// cannot be written waits, or is lost, and is counted either way. It
    /// waits for the disk: not for the core's own task.
    pub(crate) fn after(&self, entry: AuditEntry) {
        self.after_line(Line::Entry(entry));
    }

    /// The same for the line about entries of the record that an earlier run
    /// never recorded: how many, `None` where nobody can tell.
    pub(crate) fn never_kept(&self, time: u64, count: Option<u64>) {
        self.after_line(Line::NeverKept { time, count });
    }

    fn after_line(&self, line: Line) {
        {
            let mut waiting = locked(&self.inner.waiting);
            if waiting.len() < MOST_WAITING {
                waiting.push_back(line);
            } else {
                self.inner.lost.fetch_add(1, Ordering::SeqCst);
            }
        }
        self.catch_up();
    }

    /// Opens the log if it is not open, says what an earlier run could not
    /// write, and writes the lines that wait, in their order and with their
    /// own times. Stops at the first that cannot be written.
    pub(crate) fn catch_up(&self) {
        let _one_writer = locked(&self.inner.writing);
        if let Some(log) = self.opened() {
            let earlier = self.inner.earlier.load(Ordering::SeqCst);
            let now = crate::hook_server::now_ms();
            if earlier == 0 || log.core_lines_lost(now, earlier).is_ok() {
                self.inner.earlier.store(0, Ordering::SeqCst);
                self.write_waiting(&log);
            }
        }
        self.count();
    }

    /// A line whose form the log does not take is never written, and must not
    /// hold up those behind it: in its place the log says that one is missing
    /// (finding M1 of the review of `9e941716`). Where that cannot be written
    /// either it is the disk, and all of them wait in their order.
    fn write_waiting(&self, log: &AuditLog) {
        loop {
            // Copied, not taken: it leaves the row once it is written.
            let Some(line) = locked(&self.inner.waiting).front().cloned() else {
                return;
            };
            if line.write(log).is_err() {
                return;
            }
            locked(&self.inner.waiting).pop_front();
        }
    }

    /// The log, opened now if it was not. Called with `writing` held.
    fn opened(&self) -> Option<Arc<AuditLog>> {
        if let Some(log) = self.inner.log.get() {
            return Some(Arc::clone(log));
        }
        let audit = self.inner.audit.as_deref()?;
        let log = Arc::new(AuditLog::open(&audit.join(LOG_DIRECTORY)).ok()?);
        // It has counted nothing yet, so nothing is counted here now, with
        // `writing` held.
        self.counts_for(&log);
        let _ = self.inner.log.set(Arc::clone(&log));
        Some(log)
    }

    /// Tells whoever listens how much is not written, and keeps the number
    /// for the next run. Called with `writing` held.
    fn count(&self) {
        let state = self.state();
        let lines = state.waiting.saturating_add(state.lost);
        self.inner.unwritten.send_if_modified(|before| {
            let changed = *before != lines;
            *before = lines;
            changed
        });
        let Some(audit) = self.inner.audit.as_deref() else {
            return;
        };
        let lines = lines.saturating_add(self.inner.earlier.load(Ordering::SeqCst));
        if self.inner.noted.load(Ordering::SeqCst) == lines {
            return;
        }
        // Tried again with the next line where it fails: where the log cannot
        // be written this often cannot be either.
        let file = audit.join(UNWRITTEN_FILE);
        let noted = if lines == 0 {
            std::fs::remove_file(&file)
        } else {
            crate::whole_file::write(&file, format!("{lines}\n").as_bytes())
        };
        if noted.is_ok() {
            self.inner.noted.store(lines, Ordering::SeqCst);
        }
    }
}

fn length(waiting: &VecDeque<Line>) -> u64 {
    u64::try_from(waiting.len()).unwrap_or(u64::MAX)
}

/// How many lines an earlier run left unwritten, if it said so. A note that
/// is none says nothing.
fn left_by_the_run_before(file: &Path) -> u64 {
    // A small regular file or nothing: never a link.
    let is_note = std::fs::symlink_metadata(file)
        .is_ok_and(|kind| kind.is_file() && kind.len() <= MAX_UNWRITTEN_FILE);
    if !is_note {
        return 0;
    }
    std::fs::read_to_string(file)
        .ok()
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(0)
}

#[cfg(test)]
#[path = "security_log_tests.rs"]
mod tests;
