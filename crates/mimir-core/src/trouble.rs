//! What the system said when Mimir could not write, read or lock something of
//! its own: the kind of the error and its number, and nothing else. It goes up
//! to the window and into the log, so there is no room in it for a text.

use std::io::{self, ErrorKind};
use std::path::PathBuf;

use crate::store::StoreError;

/// An error of the system without its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Trouble {
    pub kind: ErrorKind,
    /// The number the system gave it (`errno`), if it was the system.
    pub os_error: Option<i32>,
}

impl From<&io::Error> for Trouble {
    fn from(error: &io::Error) -> Self {
        Self {
            kind: error.kind(),
            os_error: error.raw_os_error(),
        }
    }
}

/// The kinds the log has a word for. Any other one is [`OTHER`], with its
/// number.
const KINDS: [(ErrorKind, &str); 10] = [
    (ErrorKind::NotFound, "not_found"),
    (ErrorKind::PermissionDenied, "permission_denied"),
    (ErrorKind::TimedOut, "timed_out"),
    (ErrorKind::StorageFull, "storage_full"),
    (ErrorKind::QuotaExceeded, "quota_exceeded"),
    (ErrorKind::ReadOnlyFilesystem, "read_only_filesystem"),
    (ErrorKind::NotADirectory, "not_a_directory"),
    (ErrorKind::IsADirectory, "is_a_directory"),
    (ErrorKind::Unsupported, "unsupported"),
    (ErrorKind::WriteZero, "write_zero"),
];
const OTHER: &str = "other";

impl Trouble {
    /// Nothing failed but the patience: somebody else holds a lock.
    pub fn is_held(self) -> bool {
        self.kind == ErrorKind::TimedOut
    }

    /// The word of its kind in the log.
    pub fn word(self) -> &'static str {
        let known = KINDS.iter().find(|(kind, _)| *kind == self.kind);
        known.map_or(OTHER, |(_, word)| word)
    }

    /// Whether the log takes this for the word of a kind.
    pub(crate) fn is_word(word: &str) -> bool {
        word == OTHER || KINDS.iter().any(|(_, known)| *known == word)
    }

    /// As the system words it.
    pub fn text(self) -> String {
        match self.os_error {
            Some(number) => io::Error::from_raw_os_error(number).to_string(),
            None => io::Error::from(self.kind).to_string(),
        }
    }
}

/// Where a write of the store failed and what the system said. The directory
/// alone: the name of a file is the id of an entry.
pub(crate) fn of_store(error: &StoreError) -> (Option<PathBuf>, Option<Trouble>) {
    let (path, trouble) = match error {
        StoreError::Io { path, source } => (path, Some(Trouble::from(source))),
        StoreError::Damaged { path, .. } | StoreError::InvalidValue { path, .. } => (path, None),
        StoreError::InvalidKind | StoreError::InvalidId | StoreError::Random => {
            return (None, None)
        }
    };
    (path.parent().map(ToOwned::to_owned), trouble)
}
