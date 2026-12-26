//! Whether the end of a log was taken away while nobody looked
//! (`docs/SPEC.md`, "Das Ende der Protokolle"; survey of 26 December 2026,
//! S1 7).
//!
//! A log is a file of the user's: any program of theirs can cut the last
//! lines off, and what is left reads as a whole log. With a vault Mimir keeps
//! there, once a minute while it is open, what stood last in the audit log and
//! the log of hooks, and how many lines the sealed files of the record had.
//! At every opening it looks whether that is still there, and if not, the log
//! says so itself (`vault_log_cut`, `vault_record_cut`).
//!
//! What this does not see: lines of the last minute before the vault locked or
//! Mimir ended, and what is written while it is locked; a line changed or
//! taken out in the middle; a file of the record that is gone altogether, for
//! age and the user's own word take files as well. And without a vault there
//! is no place that another program could not change with the log.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::audit::{AuditLog, LogEnd};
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
/// Of how many files of the record the lines are kept, the newest.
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

    /// These ends with what stands in the logs now.
    fn renewed(mut self, logs: &[(&str, &AuditLog)], record: Option<&RecordStore>) -> Self {
        self.v = VERSION;
        for (name, log) in logs {
            if let Ok(Some(end)) = log.end() {
                self.logs.insert((*name).to_owned(), end);
            }
        }
        if let Some(record) = record {
            self.record
                .retain(|name, _| record.sealed_lines(name).is_some());
            self.record.extend(record.written_lines());
            while self.record.len() > MAX_FILES {
                // Which of them is older is not known; any one gives way.
                self.record.pop_first();
            }
        }
        self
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
    let kept = match vault.get(ENDS_NAME) {
        Ok(None) => return Vec::new(),
        Ok(Some(bytes)) => Ends::read(&bytes),
        Err(_) => None,
    };
    // What is kept and does not read vouches for nothing.
    let Some(kept) = kept else {
        return if vault.is_open() {
            vec![LOG_CUT]
        } else {
            Vec::new()
        };
    };
    let mut words = Vec::new();
    let is_cut = |(name, log): &(&str, &AuditLog)| {
        let end = kept.logs.get(*name);
        end.is_some_and(|end| matches!(log.still_has(end), Ok(false)))
    };
    if logs.iter().any(is_cut) {
        words.push(LOG_CUT);
    }
    let shorter = |record: &RecordStore| {
        kept.record
            .iter()
            .any(|(name, lines)| record.sealed_lines(name).is_some_and(|now| now < *lines))
    };
    if record.is_some_and(shorter) {
        words.push(RECORD_CUT);
    }
    words
}

/// Keeps the ends as they are now. Nothing while the vault is not open, and
/// nothing is written where nothing changed.
pub fn keep(vault: &dyn SealVault, logs: &[(&str, &AuditLog)], record: Option<&RecordStore>) {
    if !vault.is_open() {
        return;
    }
    let bytes_of = |ends: &Ends| serde_json::to_vec(ends).ok().map(Zeroizing::new);
    let kept = vault.change(ENDS_NAME, &mut |before| {
        let before = before.and_then(Ends::read);
        let now = before.clone().unwrap_or_default().renewed(logs, record);
        (before.as_ref() != Some(&now))
            .then(|| bytes_of(&now))
            .flatten()
    });
    // One that does not read is written over: it was told at the opening.
    if kept.is_err() && vault.is_open() {
        if let Some(bytes) = bytes_of(&Ends::default().renewed(logs, record)) {
            let _ = vault.put(ENDS_NAME, &bytes);
        }
    }
}
