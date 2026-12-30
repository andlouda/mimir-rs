//! Why an entry is not in the log: how far it got, where the log is and what
//! the system said. Whoever needs an entry before something goes on is refused
//! either way; the cause is for the user, who has to be told what to do.

use std::path::{Path, PathBuf};

use super::AuditOpenError;
use crate::trouble::Trouble;

/// How far an entry got that was not written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LogStep {
    /// The log takes no such line, or whoever keeps it did not say why.
    Line,
    /// Other threads of this run were before it until its time was over.
    Turn,
    /// The log of this run was in use until its time was over.
    InUse,
    /// The lock over all programs, or the file itself.
    File,
}

/// Why an entry could not be written.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the audit log cannot be written")]
pub struct AuditError {
    pub step: LogStep,
    /// The directory of the log.
    pub place: Option<PathBuf>,
    pub trouble: Option<Trouble>,
}

/// A refusal with nothing more to say about it: a line of a form the log does
/// not take, and the answer of a sink that is no log on the disk.
#[allow(non_upper_case_globals)]
pub const AuditError: AuditError = AuditError {
    step: LogStep::Line,
    place: None,
    trouble: None,
};

impl AuditError {
    /// The log in this directory did not take a line at this step.
    pub(super) fn at(step: LogStep, directory: &Path, why: &AuditOpenError) -> Self {
        let trouble = match why {
            AuditOpenError::Io { source, .. } => Some(Trouble::from(source)),
            AuditOpenError::Refused { .. } => None,
        };
        Self {
            step,
            place: Some(directory.to_owned()),
            trouble,
        }
    }
}
