//! Whether the end of a log was taken away while nobody looked
//! (`docs/SPEC.md`, "Das Ende der Protokolle"; survey of 26 December 2026,
//! S1 7).
//!
//! A log is a file of the user's: any program of theirs can cut the last
//! lines off, or delete it, and what is left reads as a whole log. With a
//! vault Mimir keeps there, at every opening, once a minute while it is open
//! and at the end, what stood last in the audit log and the log of hooks, and
//! how many lines the sealed files of the record had. Each time it looks first
//! whether what it kept before is still there, and if not, the log says so
//! itself (`vault_log_cut`, `vault_record_cut`), before anything new is kept.
//!
//! What this does not see: lines that came after the last look and were gone
//! before the next one, so up to a minute, and what is written while the vault
//! is locked; a line changed or taken out in the middle; a file of the record
//! that is gone altogether, for age and the user's own word take files as
//! well. And without a vault there is no place that another program could not
//! change with the log.
//!
//! The files are read before the turn of the vault is taken, never in it
//! ([`crate::turns`]).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::audit::{AuditLog, AuditSink, LogEnd};
use crate::record::RecordStore;
use crate::seal::SealVault;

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
}

/// Looks at the logs. What they end with is read first and asked after what
/// was kept then: what is cut off in between is missing at the next look.
fn look_at(kept: Ends, logs: &[(&str, &AuditLog)], record: Option<&RecordStore>) -> Look {
    let mut now = Ends {
        v: VERSION,
        ..Ends::default()
    };
    let mut gone = Vec::new();
    // A log something is kept of and that is not there is gone.
    let mut log_cut = kept
        .logs
        .keys()
        .any(|name| !logs.iter().any(|(there, _)| there == name));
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
    if let Some(record) = record {
        let written: BTreeMap<String, u64> = record.written_lines().into_iter().collect();
        let mut others = BTreeMap::new();
        let mut shorter = false;
        for (name, before) in &kept.record {
            let Some(lines) = lines_of(record, name, *before) else {
                continue;
            };
            shorter |= lines < *before;
            if !written.contains_key(name) {
                others.insert(name.clone(), lines);
            }
        }
        for (name, lines) in written {
            // What is there, not what this run wrote: told once, a gap is
            // not told again.
            if let Some(there) = record.sealed_lines(&name) {
                now.record.insert(name, lines.min(there));
            }
        }
        // Those this run writes to stay before any other one.
        let room = MAX_FILES.saturating_sub(now.record.len());
        now.record.extend(others.into_iter().take(room));
        if shorter {
            gone.push(RECORD_CUT);
        }
    }
    Look { now, gone }
}

/// How many lines a file of the record has; `None` if it is gone. One that is
/// removed is emptied first: one with too few is looked at again.
fn lines_of(record: &RecordStore, name: &str, before: u64) -> Option<u64> {
    let lines = record.sealed_lines(name)?;
    if lines >= before {
        return Some(lines);
    }
    std::thread::sleep(REMOVED_WITHIN);
    record.sealed_lines(name)
}

const REMOVED_WITHIN: std::time::Duration = std::time::Duration::from_millis(100);

/// What the vault keeps.
enum Kept {
    Nothing,
    Ends(Ends),
    /// Something that does not read: it vouches for nothing.
    Unreadable,
}

fn kept_in(vault: &dyn SealVault) -> Kept {
    match vault.get(ENDS_NAME) {
        Ok(None) => Kept::Nothing,
        Ok(Some(bytes)) => Ends::read(&bytes).map_or(Kept::Unreadable, Kept::Ends),
        Err(_) => Kept::Unreadable,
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
        Kept::Nothing => Vec::new(),
        Kept::Ends(kept) => look_at(kept, logs, record).gone,
        Kept::Unreadable if vault.is_open() => vec![LOG_CUT],
        Kept::Unreadable => Vec::new(),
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
    // Again where another window kept something meanwhile.
    for _ in 0..3 {
        if !vault.is_open() {
            return;
        }
        let kept = kept_in(vault);
        let (before, look) = match kept {
            Kept::Nothing => (None, look_at(Ends::default(), logs, record)),
            Kept::Ends(kept) => (Some(kept.clone()), look_at(kept, logs, record)),
            Kept::Unreadable => {
                // Locked meanwhile: it says nothing about the logs.
                if !vault.is_open() || !tell(LOG_CUT) {
                    return;
                }
                let now = look_at(Ends::default(), logs, record).now;
                if let Some(bytes) = now.bytes() {
                    let _ = vault.put(ENDS_NAME, &bytes);
                }
                return;
            }
        };
        if !look.gone.iter().all(|word| tell(word)) {
            return;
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

/// The same for the logs of a run: the log of hooks, which is told what is
/// gone, and the audit log it lies in.
pub fn look(vault: &dyn SealVault, record: Option<&RecordStore>, hooks: Option<&AuditLog>) {
    let Some(hooks) = hooks else {
        return;
    };
    let audit = hooks.directory().parent().and_then(|parent| {
        // Nothing is made or closed to others where there never was one. One
        // that was deleted is not left out: the vault keeps its end.
        let there = parent.join(crate::audit::CURRENT_FILE).is_file();
        let known = || matches!(kept_in(vault), Kept::Ends(kept) if kept.logs.contains_key(AUDIT));
        (there || known())
            .then(|| AuditLog::open(parent).ok())
            .flatten()
    });
    let mut logs = vec![(HOOKS, hooks)];
    logs.extend(audit.as_ref().map(|audit| (AUDIT, audit)));
    keep(vault, &logs, record, &mut |word| {
        hooks.record(&crate::vault_lock::vault_entry(word)).is_ok()
    });
}

const HOOKS: &str = "hooks";
const AUDIT: &str = "audit";
