//! What the installer has to say: a code and what it is about. The
//! interface has the sentences (`install.<word>` in the locale files).

use std::io;
use std::path::Path;

use rustix::io::Errno;

use crate::closed_codes::closed_codes;

closed_codes! {
    /// Everything the installer says: why it refuses, what it noticed, and
    /// what became of a file.
    pub enum Code {
        // The places.
        /// The environment names no home, or none that is plain.
        NoHome = "no_home",
        /// A path that is not absolute and plain.
        NotPlain = "not_plain",
        /// A place outside the user's home.
        OutsideHome = "outside_home",
        IsALink = "is_a_link",
        NotADirectory = "not_a_directory",
        NotAFile = "not_a_file",
        NotYours = "not_yours",
        /// Group or others may write into a directory on the way.
        OthersMayWrite = "others_may_write",
        /// A directory on the way is another one than a moment ago.
        WayChanged = "way_changed",

        // What the system refused.
        NoSpace = "no_space",
        NotAllowed = "not_allowed",
        ReadOnly = "read_only",
        SystemError = "system_error",

        // The order and its sources.
        BadOrder = "bad_order",
        /// A file to install is not the one the order names.
        SourceChanged = "source_changed",

        // The state.
        /// Another run holds the lock.
        AnotherRun = "another_run",
        NothingInstalled = "nothing_installed",
        ManifestDamaged = "manifest_damaged",
        /// The file of an interrupted change does not have its form.
        JournalDamaged = "journal_damaged",
        /// There is a file that this installation did not make.
        ForeignFile = "foreign_file",
        /// An installed file has another content than was installed.
        ChangedSince = "changed_since",
        /// A file changes while it is being looked at.
        ChangesNow = "changes_now",
        NoPrevious = "no_previous",
        PreviousDamaged = "previous_damaged",
        /// The old state could not be put back whole.
        NotPutBack = "not_put_back",
        /// An interrupted change was taken back.
        PutBack = "put_back",
        /// What was installed was no longer whole and is not kept.
        PreviousNotKept = "previous_not_kept",

        // What became of a file.
        Fits = "fits",
        OtherContent = "other_content",
        OtherRights = "other_rights",
        Missing = "missing",
        ChangeInterrupted = "change_interrupted",
        PreviousFileDamaged = "previous_file_damaged",
        Removed = "removed",
        GoneBefore = "gone_before",
        ChangedStays = "changed_stays",

        // The data of Mimir.
        /// Whether a Mimir runs cannot be told.
        CannotTellRunning = "cannot_tell_running",
        StillRunning = "still_running",
        /// Mimir's own tmux server runs, with the programs of its panes.
        TmuxServerRuns = "tmux_server_runs",
        /// A directory below the data is on another file system.
        OtherFileSystem = "other_file_system",
        TooDeep = "too_deep",
    }
}

/// One thing the installer says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub code: Code,
    /// The path it is about, or empty.
    pub what: String,
    /// What was found, where there is something to compare.
    pub found: String,
    /// What should have been there.
    pub expected: String,
    /// The number the system gave its error, or 0.
    pub number: i32,
}

impl Message {
    pub(super) fn of(code: Code) -> Self {
        Self {
            code,
            what: String::new(),
            found: String::new(),
            expected: String::new(),
            number: 0,
        }
    }

    pub(super) fn about(code: Code, path: &Path) -> Self {
        Self {
            what: path.display().to_string(),
            ..Self::of(code)
        }
    }

    pub(super) fn compared(code: Code, path: &Path, found: &str, expected: &str) -> Self {
        Self {
            found: found.to_owned(),
            expected: expected.to_owned(),
            ..Self::about(code, path)
        }
    }

    /// What the system refused at this path. Never the words of the system:
    /// they are in one language.
    pub(super) fn system(error: &io::Error, path: &Path) -> Self {
        let number = error.raw_os_error().unwrap_or(0);
        let is = |errno: Errno| errno.raw_os_error() == number;
        let code = if is(Errno::NOSPC) || is(Errno::DQUOT) {
            Code::NoSpace
        } else if is(Errno::ACCESS) || is(Errno::PERM) {
            Code::NotAllowed
        } else if is(Errno::ROFS) {
            Code::ReadOnly
        } else {
            Code::SystemError
        };
        Self {
            number,
            ..Self::about(code, path)
        }
    }

    /// The path as one word of a shell, for a line the user can copy.
    pub fn quoted(&self) -> String {
        format!("'{}'", self.what.replace('\'', "'\\''"))
    }
}

pub(super) type Said<T> = Result<T, Message>;
