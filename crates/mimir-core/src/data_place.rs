//! The place of the entries of a run, said once at its start: there is
//! none, there is one that cannot be used, or it is open.
//!
//! Until 25 December 2026 a data directory that did not open was taken for
//! "no data directory" (finding SF-1 of the audit of what Mimir writes to
//! this machine): every reader that needed a store first found none, and
//! with it nothing of what makes Mimir stricter: the user's own dangerous
//! patterns, the highest level of a pane, the isolation the entries and
//! their seals keep. One byte appended to the file `device`, or a
//! `chmod g+w` of the directory, by any process of the user's, switched
//! all of that off without a word.
//!
//! So the two are told apart, by a type and not by a convention:
//!
//! - [`DataPlace::NoPlace`]: the run was started without a place for its
//!   data (tests, an environment without a home). Nothing was ever kept,
//!   so nothing strict can be missing.
//! - [`DataPlace::Unusable`]: there is a place and it does not open. What
//!   it keeps cannot be read, and everything strict is in doubt: every
//!   command asks, every pane has the lowest level and counts as isolated,
//!   no rule and no switch gives a right, and the window says so for as
//!   long as it stands, with the reason and what mends it.
//! - [`DataPlace::Open`]: the store.
//!
//! The store of a run is opened in this module and nowhere else, and each
//! of the two programs that need a place has one door to it:
//!
//! - [`DataPlace::of_program`] for the program the user starts. It never
//!   answers `NoPlace`: an environment that names no data directory (no
//!   absolute `HOME`, no `XDG_DATA_HOME`) is an unusable place like any
//!   other (finding SO-3 of the review of 25 December 2026). Whoever
//!   controls the line that starts Mimir could else take every strict
//!   thing away by taking `HOME` away, while the tmux sessions of the real
//!   data are attached all the same.
//! - [`DataPlace::of_embedded`] for a core that is built directly, as
//!   tests and embedders do: without a directory it has no place.
//!
//! `NoPlace` cannot be made anywhere else: it holds a [`Nowhere`], which
//! only this module makes. A test below reads every production source and
//! holds each door to its one caller. No function here turns a place into
//! an `Option` of a store: whoever is handed a place says what it does
//! with each of the three.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::store::{Store, StoreError};

/// The place of the entries of a run. Cheap to copy: every part of the run
/// is handed the same one.
#[derive(Debug, Clone)]
pub enum DataPlace {
    /// The run has no place for its data: a core built directly, without a
    /// data directory ([`DataPlace::of_embedded`]). Never the program.
    NoPlace(Nowhere),
    /// It has one, or should have one, and it cannot be used.
    Unusable(Unusable),
    /// The store, open.
    Open(Arc<Store>),
}

/// What `NoPlace` holds: nothing, and nobody outside this module makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nowhere(());

/// A data directory that did not open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unusable {
    /// The directory that was to be opened, as the run was given it.
    pub directory: PathBuf,
    /// What stands in the way, as far as it can be told apart: the window
    /// says for each what mends it.
    pub damage: Damage,
    /// Why, in the words of the store: they name a path and never anything
    /// that is in a file.
    pub reason: String,
}

/// What kept a data directory from opening.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Damage {
    /// The directory itself is refused: others could write in it and it is
    /// not empty, it is another user's, a link, no directory, or it cannot
    /// be made or looked at.
    Directory,
    /// The file with the id of this device does not hold one, or cannot be
    /// read or made.
    Device,
    /// Anything else (the system gave no random bytes for a new id).
    Other,
    /// The environment of the program names no data directory at all.
    NoDirectory,
}

impl DataPlace {
    /// The place of the program the user starts, from the data directory
    /// its environment names. Open, or unusable with why; never `NoPlace`.
    pub fn of_program(directory: Option<&Path>) -> Self {
        match directory {
            Some(directory) => Self::at(directory),
            None => Self::Unusable(Unusable {
                directory: PathBuf::new(),
                damage: Damage::NoDirectory,
                reason: "the environment names no home (HOME or XDG_DATA_HOME as an absolute \
                         path), so there is no data directory"
                    .to_owned(),
            }),
        }
    }

    /// The place of a core that is built directly (tests, embedders): the
    /// store in `directory`, or no place where none is given. The only way
    /// to `NoPlace`, and the core's start is its only caller in production
    /// code.
    pub fn of_embedded(directory: Option<&Path>) -> Self {
        match directory {
            Some(directory) => Self::at(directory),
            None => Self::NoPlace(Nowhere(())),
        }
    }

    /// Opens the store in `directory`, or says why the place cannot be
    /// used. The one caller of [`Store::open`] in the program.
    fn at(directory: &Path) -> Self {
        match Store::open(directory) {
            Ok(store) => Self::Open(Arc::new(store)),
            Err(failure) => Self::Unusable(Unusable::of(directory, &failure)),
        }
    }

    /// Why the place cannot be used, if that is how it stands.
    pub fn unusable(&self) -> Option<&Unusable> {
        match self {
            Self::Unusable(unusable) => Some(unusable),
            Self::NoPlace(_) | Self::Open(_) => None,
        }
    }
}

impl Unusable {
    fn of(directory: &Path, failure: &StoreError) -> Self {
        // The store names its paths below the absolute directory.
        let own = std::path::absolute(directory).unwrap_or_else(|_| directory.to_owned());
        let device = Store::device_file(&own);
        let about = |path: &Path| {
            if path == device {
                Damage::Device
            } else {
                Damage::Directory
            }
        };
        let damage = match failure {
            StoreError::Io { path, .. } | StoreError::Damaged { path, .. } => about(path),
            StoreError::InvalidValue { .. }
            | StoreError::InvalidKind
            | StoreError::InvalidId
            | StoreError::Random => Damage::Other,
        };
        Self {
            directory: directory.to_owned(),
            damage,
            reason: failure.to_string(),
        }
    }

    /// The file with the id of the device in this directory.
    pub fn device_file(&self) -> PathBuf {
        Store::device_file(&self.directory)
    }

    /// One line for a log: the path and the reason, nothing of any file.
    pub fn log_line(&self) -> String {
        let named = match self.damage {
            Damage::NoDirectory => "Mimir has no data directory".to_owned(),
            Damage::Directory | Damage::Device | Damage::Other => format!(
                "the data directory {} cannot be used",
                self.directory.display()
            ),
        };
        format!(
            "{named} ({}): every command asks, every pane is at the lowest level and kept from AI \
             clients, no kept rule or switch counts",
            self.reason
        )
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// A directory with a store in it that opened once.
    fn used() -> tempfile::TempDir {
        let place = tempfile::tempdir().unwrap();
        let store = Store::open(place.path()).unwrap();
        assert_eq!(store.device().len(), 32);
        place
    }

    /// Finding SO-3: the program without a data directory was `NoPlace`,
    /// with nothing strict and no word. Fails where `of_program` answers
    /// anything but `Unusable` for `None`.
    #[test]
    fn the_program_without_a_data_directory_has_an_unusable_place() {
        let DataPlace::Unusable(unusable) = DataPlace::of_program(None) else {
            panic!("the program never has `no place`");
        };
        assert_eq!(unusable.damage, Damage::NoDirectory);
        assert!(unusable.log_line().starts_with("Mimir has no data directory"));
        // Only a core built directly has none.
        assert!(DataPlace::of_embedded(None).unusable().is_none());
    }

    #[test]
    fn no_directory_is_no_place_and_a_sound_one_opens() {
        assert!(matches!(DataPlace::of_embedded(None), DataPlace::NoPlace(_)));
        let place = used();
        assert!(matches!(
            DataPlace::of_program(Some(place.path())),
            DataPlace::Open(_)
        ));
        assert!(DataPlace::of_program(Some(place.path())).unusable().is_none());
    }

    /// SF-1, as it really happens: one byte appended to `device`. Fails
    /// where `DataPlace::at` maps a store that does not open to `NoPlace`
    /// (revert the `Err` arm of `at` to `Self::NoPlace`).
    #[test]
    fn a_device_file_with_one_byte_more_is_unusable_and_says_which_file() {
        let place = used();
        let device = place.path().join("device");
        let mut bytes = std::fs::read(&device).unwrap();
        bytes.push(b'\n');
        std::fs::write(&device, &bytes).unwrap();
        let DataPlace::Unusable(unusable) = DataPlace::of_program(Some(place.path())) else {
            panic!("a damaged device file is not `no place` and does not open");
        };
        assert_eq!(unusable.damage, Damage::Device);
        assert_eq!(unusable.directory, place.path());
        assert_eq!(unusable.device_file(), device);
        assert!(unusable.reason.contains("device"), "{}", unusable.reason);
        // Left as it was: the next start refuses it as well.
        assert_eq!(std::fs::read(&device).unwrap(), bytes);
        assert!(unusable.log_line().contains(&unusable.reason));
    }

    /// SF-1, the other way it really happens: `chmod g+w` of the data
    /// directory. Fails the same way as the test above.
    #[test]
    fn a_group_writable_directory_with_entries_is_unusable() {
        let place = used();
        std::fs::set_permissions(place.path(), std::fs::Permissions::from_mode(0o770)).unwrap();
        let DataPlace::Unusable(unusable) = DataPlace::of_program(Some(place.path())) else {
            panic!("a directory others can write in is not `no place` and does not open");
        };
        assert_eq!(unusable.damage, Damage::Directory);
        // Refused, not closed: what is in it may be somebody else's.
        let mode = std::fs::metadata(place.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o770);
        std::fs::set_permissions(place.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(matches!(
            DataPlace::of_program(Some(place.path())),
            DataPlace::Open(_)
        ));
    }

    /// The store of a run is opened in this module and nowhere else, and
    /// nothing drops why it did not open. Read from the sources of every
    /// crate, directories below `src` included.
    ///
    /// Fails where production code calls `Store::open` (as `core.rs`,
    /// `host_sessions.rs`, `pane_numbers.rs`, `profiles.rs` and the
    /// window's `main.rs` did, each with `.ok()` or `let Ok(..) else`), or
    /// opens a place and makes an `Option` of it in one step.
    #[test]
    fn no_production_code_opens_the_store_but_here() {
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut stack: Vec<PathBuf> = std::fs::read_dir(&crates)
            .unwrap()
            .map(|entry| entry.unwrap().path().join("src"))
            .filter(|source| source.is_dir())
            .collect();
        assert!(stack.len() >= 5, "the crates were found: {}", stack.len());
        let mut seen = 0;
        while let Some(directory) = stack.pop() {
            for entry in std::fs::read_dir(&directory).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                if path.extension().is_none_or(|ending| ending != "rs") {
                    continue;
                }
                seen += 1;
                // The store itself, and this module, name the function.
                let own = path.ends_with("mimir-core/src/store.rs")
                    || path.ends_with("mimir-core/src/data_place.rs");
                // A file of tests alone.
                let name = path.file_name().and_then(|name| name.to_str()).unwrap();
                if own || name.ends_with("_tests.rs") || name == "tests.rs" {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                let mut in_tests = false;
                let mut for_tests = false;
                let mut before = "";
                for (number, line) in text.lines().enumerate() {
                    // From the module of tests on: it stands at the end of
                    // its file. A single item for tests in the middle of a
                    // file opens nothing.
                    let word = line.trim();
                    if word == "#[cfg(test)]" {
                        for_tests = true;
                    } else if !word.starts_with("#[") {
                        in_tests |= for_tests && word.starts_with("mod ");
                        for_tests = false;
                    }
                    let opens = opens_store(line);
                    assert!(
                        in_tests || !opens,
                        "{}:{} opens the store itself; take a `DataPlace`",
                        path.display(),
                        number + 1
                    );
                    // Among tests too, the mistake itself is barred: an
                    // opening whose failure is dropped, on its line or the
                    // next, also that of a place.
                    let here = (opens || opens_place(line)) && line.contains(".ok()");
                    let below = (opens_store(before) || opens_place(before))
                        && word.starts_with(".ok()");
                    assert!(
                        !here && !below,
                        "{}:{} drops why the store did not open",
                        path.display(),
                        number + 1
                    );
                    before = line;
                }
            }
        }
        assert!(seen > 50, "the sources were read: {seen}");
    }

    fn opens_store(line: &str) -> bool {
        line.contains("Store::open(") || line.contains("Store::open_with_clock(")
    }

    fn opens_place(line: &str) -> bool {
        line.contains("DataPlace::at(")
    }
}
