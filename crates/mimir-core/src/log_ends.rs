//! Whether the end of a log was taken away while nobody looked
//! (`docs/SPEC.md`, "Das Ende der Protokolle"; survey of 26 December 2026,
//! S1 7).
//!
//! A log is a file of the user's: any program of theirs can cut the last
//! lines off, or delete it, and what is left reads as a whole log. With a
//! vault Mimir keeps there, at every opening, once a minute while it is open
//! and at the end, what stood last in the audit log, the log of hooks and the
//! core's own log, and how many lines the sealed files of the record had. Each
//! time it looks first whether what it kept before is still there, and if not,
//! the log says so itself (`vault_log_cut`, `vault_record_cut`), before anything new is kept.
//!
//! A file of the record this run wrote to is held against what it wrote and
//! not only against the last look, so new lines behind a gap do not hide it
//! (review of `aff75f1c`, M1). What cannot be looked at now (away, held by
//! another program, not readable) is not said to be cut, and what was kept of
//! it stays.
//!
//! What this does not see: lines of a log that came after the last look and
//! were gone before the next one, so up to a minute, and what is written there
//! while the vault is locked; a line changed or taken out in the middle; as
//! many lines of anything in the place of those that are gone from a file of
//! the record; one that is gone altogether, for age and the user's own word
//! take files as well. And without a vault there is no place that another
//! program could not change with the log.
//!
//! The files are read before the turn of the vault is taken, never in it
//! ([`crate::turns`]).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::audit::{AuditLog, AuditOpenError, AuditSink, LogEnd};
use crate::record::{RecordError, RecordStore};
use crate::seal::{NoLook, SealVault};

/// The secret of the vault that keeps the ends.
pub const ENDS_NAME: &str = "mimir-log-ends";
/// The word of the log for a log whose end is gone; one of
/// [`crate::audit::VAULT_ACTIONS`].
pub const LOG_CUT: &str = "vault_log_cut";
/// The same for a file of the record.
pub const RECORD_CUT: &str = "vault_record_cut";
/// How often the ends are kept while the vault is open.
pub(crate) const KEEP_EVERY: std::time::Duration = std::time::Duration::from_secs(60);
/// Of how many files of the record the lines are kept: those this run writes
/// to, then any others.
const MAX_FILES: usize = 256;
const VERSION: u32 = 1;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ends {
    v: u32,
    logs: BTreeMap<String, LogEnd>,
    /// How many lines each sealed file of the record had, by its name.
    record: BTreeMap<String, u64>,
}

impl Ends {
    fn read(bytes: &[u8]) -> Option<Self> {
        serde_json::from_slice::<Self>(bytes)
            .ok()
            .filter(|ends| ends.v == VERSION)
    }

    fn bytes(&self) -> Option<Zeroizing<Vec<u8>>> {
        serde_json::to_vec(self).ok().map(Zeroizing::new)
    }
}

/// What the logs end with now, beside what is kept of them.
struct Look {
    /// What is to be kept from here on.
    now: Ends,
    /// The words for what is gone.
    gone: Vec<&'static str>,
    /// How many lines are missing in which files of this run, all in all: told
    /// with [`RECORD_CUT`], and then never again.
    gaps: Vec<(String, u64)>,
}

/// Looks at the logs. What they end with is read first and asked after what
/// was kept then: what is cut off in between is missing at the next look.
/// `unasked` are the logs nobody could look into now.
fn look_at(
    kept: Ends,
    logs: &[(&str, &AuditLog)],
    unasked: &[&str],
    record: Option<&RecordStore>,
) -> Look {
    let mut now = Ends {
        v: VERSION,
        ..Ends::default()
    };
    let mut gone = Vec::new();
    // A log something is kept of and that is not there is gone.
    let mut log_cut = false;
    for (name, before) in &kept.logs {
        if unasked.contains(&name.as_str()) {
            now.logs.insert(name.clone(), before.clone());
        } else {
            log_cut |= !logs.iter().any(|(there, _)| there == name);
        }
    }
    for (name, log) in logs {
        let end = log.end();
        let before = kept.logs.get(*name);
        let still = before.map(|before| log.still_has(before));
        log_cut |= matches!(still, Some(Ok(false)));
        let next = match (still, end) {
            // It cannot be told now: what is kept stays, for the next look.
            (Some(Err(_)), _) | (_, Err(_)) => before.cloned(),
            (_, Ok(end)) => end,
        };
        if let Some(next) = next {
            now.logs.insert((*name).to_owned(), next);
        }
    }
    if log_cut {
        gone.push(LOG_CUT);
    }
    let mut gaps = Vec::new();
    if let Some(record) = record {
        let written: BTreeMap<String, (u64, u64)> = record
            .written_lines()
            .into_iter()
            .map(|(name, lines, told)| (name, (lines, told)))
            .collect();
        // Files of earlier runs, and those that are away or do not read now.
        let (mut others, mut away) = (BTreeMap::new(), BTreeMap::new());
        let mut own = BTreeMap::new();
        let mut shorter = false;
        // What this run wrote, not what was there at the last look: lines
        // that came since fill no gap.
        for (name, (lines, told)) in &written {
            let expected = lines.saturating_sub(*told);
            match lines_of(record, name, expected) {
                Ok(Some(there)) => {
                    if there < expected {
                        gaps.push((name.clone(), lines - there));
                    }
                    own.insert(name.clone(), there);
                }
                Ok(None) | Err(_) => {
                    away.insert(name.clone(), expected);
                }
            }
        }
        for (name, before) in kept.record {
            if written.contains_key(&name) || record.has_removed(&name) {
                continue;
            }
            match lines_of(record, &name, before) {
                Ok(Some(lines)) => {
                    shorter |= lines < before;
                    others.insert(name, lines);
                }
                Ok(None) | Err(_) => {
                    away.insert(name, before);
                }
            }
        }
        // Those this run writes to stay before any other one, and those that
        // are there before those that are not.
        for (name, lines) in own.into_iter().chain(others).chain(away) {
            if now.record.len() < MAX_FILES {
                now.record.insert(name, lines);
            }
        }
        if shorter || !gaps.is_empty() {
            gone.push(RECORD_CUT);
        }
    }
    Look { now, gone, gaps }
}

/// How many lines a file of the record has; `None` if it is gone. One that is
/// removed is emptied first: one with too few is looked at again.
fn lines_of(record: &RecordStore, name: &str, before: u64) -> Result<Option<u64>, RecordError> {
    match record.sealed_lines(name)? {
        Some(lines) if lines < before => {
            std::thread::sleep(REMOVED_WITHIN);
            record.sealed_lines(name)
        }
        seen => Ok(seen),
    }
}

const REMOVED_WITHIN: std::time::Duration = std::time::Duration::from_millis(100);

/// What the vault keeps.
enum Kept {
    Nothing,
    Ends(Ends),
    /// Something that does not read: it vouches for nothing.
    Unreadable,
    /// Another program holds the vault: nothing can be asked now.
    Busy,
}

fn kept_in(vault: &dyn SealVault) -> Kept {
    match vault.look(ENDS_NAME) {
        Ok(None) => Kept::Nothing,
        Ok(Some(bytes)) => Ends::read(&bytes).map_or(Kept::Unreadable, Kept::Ends),
        Err(NoLook::Busy) => Kept::Busy,
        Err(NoLook::Unreadable) => Kept::Unreadable,
    }
}

/// Which logs do not have the end any more that the vault keeps of them: the
/// words for it. Nothing where the vault keeps none yet or is not open.
pub fn missing(
    vault: &dyn SealVault,
    logs: &[(&str, &AuditLog)],
    record: Option<&RecordStore>,
) -> Vec<&'static str> {
    if !vault.is_open() {
        return Vec::new();
    }
    match kept_in(vault) {
        Kept::Nothing => look_at(Ends::default(), logs, &[], record).gone,
        Kept::Ends(kept) => look_at(kept, logs, &[], record).gone,
        Kept::Unreadable if vault.is_open() => vec![LOG_CUT],
        Kept::Unreadable | Kept::Busy => Vec::new(),
    }
}

/// Looks whether the logs still have what the vault keeps of them, says to
/// `tell` what is gone, and keeps what they end with now. Where `tell` could
/// not pass it on (`false`), the vault keeps what it had, so that the next
/// look finds it again. Nothing while the vault is not open, and nothing is
/// written where nothing changed.
pub fn keep(
    vault: &dyn SealVault,
    logs: &[(&str, &AuditLog)],
    record: Option<&RecordStore>,
    tell: &mut dyn FnMut(&'static str) -> bool,
) {
    keep_but(vault, logs, &[], record, tell);
}

fn keep_but(
    vault: &dyn SealVault,
    logs: &[(&str, &AuditLog)],
    unasked: &[&str],
    record: Option<&RecordStore>,
    tell: &mut dyn FnMut(&'static str) -> bool,
) {
    // Again where another window kept something meanwhile.
    for _ in 0..3 {
        if !vault.is_open() {
            return;
        }
        let kept = kept_in(vault);
        let (before, look) = match kept {
            Kept::Busy => return,
            Kept::Nothing => (None, look_at(Ends::default(), logs, unasked, record)),
            Kept::Ends(kept) => (Some(kept.clone()), look_at(kept, logs, unasked, record)),
            Kept::Unreadable => {
                // Locked meanwhile: it says nothing about the logs.
                if !vault.is_open() || !tell(LOG_CUT) {
                    return;
                }
                let now = look_at(Ends::default(), logs, unasked, record).now;
                if let Some(bytes) = now.bytes() {
                    let _ = vault.put(ENDS_NAME, &bytes);
                }
                return;
            }
        };
        if !look.gone.iter().all(|word| tell(word)) {
            return;
        }
        for (name, gap) in &look.gaps {
            if let Some(record) = record {
                record.gap_told(name, *gap);
            }
        }
        let Some(bytes) = look.now.bytes() else {
            return;
        };
        let mut overtaken = false;
        let _ = vault.change(ENDS_NAME, &mut |there| {
            overtaken = there.and_then(Ends::read) != before;
            (!overtaken && before.as_ref() != Some(&look.now)).then(|| bytes.clone())
        });
        if !overtaken {
            return;
        }
    }
}

/// The same for the logs of a run: the one the core writes its own lines into
/// (`told`: its own log, or that of the hooks for a core that has none),
/// which is told what is gone, the audit log it lies in, and the other one
/// beside it.
pub fn look(vault: &dyn SealVault, record: Option<&RecordStore>, told: Option<&AuditLog>) {
    let Some(told) = told else {
        return;
    };
    let own = told
        .directory()
        .file_name()
        .is_some_and(|name| name == crate::security_log::LOG_DIRECTORY);
    let (name, beside) = if own { (CORE, HOOKS) } else { (HOOKS, CORE) };
    let mut unasked = Vec::new();
    let mut others = Vec::new();
    if let Some(audit) = told.directory().parent() {
        for (name, directory) in [(AUDIT, audit.to_owned()), (beside, audit.join(beside))] {
            // One that is gone, or something else in its place, is missing
            // below, and the vault knows that there was one ([`look_at`]).
            // One nobody can look into now is neither.
            match AuditLog::open_there(&directory) {
                Ok(Some(log)) => others.push((name, log)),
                Err(AuditOpenError::Io { .. }) => unasked.push(name),
                Ok(None) | Err(AuditOpenError::Refused { .. }) => {}
            }
        }
    }
    let mut logs = vec![(name, told)];
    logs.extend(others.iter().map(|(name, log)| (*name, log)));
    keep_but(vault, &logs, &unasked, record, &mut |word| {
        told.record(&crate::vault_lock::vault_entry(word)).is_ok()
    });
}

/// Once a minute ([`KEEP_EVERY`]): the counts of what the record could not
/// keep go beside it, with a vault or without; and while the vault is open
/// the logs are looked at.
pub fn each_minute(
    vault: Option<&dyn SealVault>,
    record: Option<&RecordStore>,
    told: Option<&AuditLog>,
) {
    if let Some(record) = record {
        record.keep_counts();
    }
    if let Some(vault) = vault.filter(|vault| vault.is_open()) {
        look(vault, record, told);
    }
}

/// The names of the logs, which are those of their directories.
const HOOKS: &str = crate::hook_server::LOG_DIRECTORY;
const CORE: &str = crate::security_log::LOG_DIRECTORY;
const AUDIT: &str = "audit";
