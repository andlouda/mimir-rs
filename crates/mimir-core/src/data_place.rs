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
        assert!(unusable
            .log_line()
            .starts_with("Mimir has no data directory"));
        // Only a core built directly has none.
        assert!(DataPlace::of_embedded(None).unusable().is_none());
    }

    #[test]
    fn no_directory_is_no_place_and_a_sound_one_opens() {
        assert!(matches!(
            DataPlace::of_embedded(None),
            DataPlace::NoPlace(_)
        ));
        let place = used();
        assert!(matches!(
            DataPlace::of_program(Some(place.path())),
            DataPlace::Open(_)
        ));
        assert!(DataPlace::of_program(Some(place.path()))
            .unusable()
            .is_none());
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
        let mode = std::fs::metadata(place.path())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o770);
        std::fs::set_permissions(place.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(matches!(
            DataPlace::of_program(Some(place.path())),
            DataPlace::Open(_)
        ));
    }

    /// The name and the production code of every file of every crate
    /// ([`mimir_testkit::sources`]): without comments and tests, with lines
    /// in place and the text of literals left in.
    fn production_sources() -> Vec<(String, String)> {
        use mimir_testkit::sources::{production_sources, program_crates, AtLeast};
        let crates = program_crates();
        let crates: Vec<&str> = crates.iter().map(String::as_str).collect();
        let floor = AtLeast {
            files: 200,
            bytes: 2_000_000,
        };
        production_sources(&crates, floor)
            .into_iter()
            .map(|source| (source.name, source.code))
            .collect()
    }

    /// The places in the production code where `needle` stands, blanks
    /// aside: the name of the file and how often.
    fn places_of(sources: &[(String, String)], needle: &str) -> Vec<(String, usize)> {
        sources
            .iter()
            .filter_map(|(name, code)| {
                let squeezed: String = code.split_whitespace().collect();
                let count = squeezed.matches(needle).count();
                (count > 0).then(|| (name.clone(), count))
            })
            .collect()
    }

    /// The store of a run is opened in this module and nowhere else; each
    /// door to a place has its one caller; no checker is made from an
    /// `Option` of a store; and the level of the record is not read around
    /// its seal. Read from the production code of every crate
    /// ([`production_sources`]), blanks aside, so that a call over several
    /// lines, `.map(Store::open)` or a renamed `Store` is seen as well, and
    /// a comment that names one of them is not.
    ///
    /// Fails where production code opens a store itself (as `core.rs`,
    /// `host_sessions.rs`, `pane_numbers.rs`, `profiles.rs` and the
    /// window's `main.rs` did, each with `.ok()` or `let Ok(..) else`), and
    /// where a second caller of a door appears.
    #[test]
    fn no_production_code_opens_the_store_but_here() {
        let sources = production_sources();
        let once = |name: &str| vec![(name.to_owned(), 1)];
        let own = "mimir-core/src/data_place.rs";
        let outside = |needle: &str, homes: &[&str]| -> Vec<(String, usize)> {
            places_of(&sources, needle)
                .into_iter()
                .filter(|(name, _)| !homes.contains(&name.as_str()))
                .collect()
        };
        // The store: opened here (and by itself, as `Self::open..`).
        for opener in ["Store::open", "Store>::open", "Storeas"] {
            let found = outside(opener, &[own]);
            assert!(
                found.is_empty(),
                "{opener} in {found:?}: take a `DataPlace`"
            );
        }
        // The doors: the program's in the window, the embedded core's in
        // the start of the core, and the way to `NoPlace` nowhere else.
        let program = places_of(&sources, "DataPlace::of_program(");
        assert_eq!(program, once("mimir-ui/src/main.rs"));
        let embedded = places_of(&sources, "DataPlace::of_embedded(");
        assert_eq!(embedded, once("mimir-core/src/core.rs"));
        // The fail-open constructor of the checker (SO-7), and the level of
        // the record read without its seal (SO-5), each with its home.
        for (inner, home) in [
            ("DataPlace::at(", own),
            ("Nowhere(", own),
            ("Checker::new(", "mimir-core/src/hook_server.rs"),
            ("local_level_in(", "mimir-core/src/record.rs"),
        ] {
            let found = outside(inner, &[home]);
            assert!(found.is_empty(), "{inner} in {found:?}");
        }
    }

    /// The reader itself, on this very file: what it must not see and what
    /// it must. Fails where a test item is cut at the wrong place, or a
    /// comment is read as code.
    #[test]
    fn the_reader_of_sources_reads_code_and_only_production_code() {
        // Through the same function: this very file has all of it. The
        // needles are split so that they are not found as literals here.
        let sources = production_sources();
        let own = &sources
            .iter()
            .find(|(name, _)| name == "mimir-core/src/data_place.rs")
            .expect("this file is read")
            .1;
        let squeezed: String = own.split_whitespace().collect();
        // Production code is there, with its lines in place.
        assert!(squeezed.contains(&["Store", "::open(directory)"].concat()));
        let line = own
            .lines()
            .position(|line| line.contains("pub enum DataPlace"));
        let real = include_str!("data_place.rs")
            .lines()
            .position(|line| line.contains("pub enum DataPlace"));
        assert!(line.is_some() && line == real);
        // The tests of this file are not, nor a comment. (The text of a string
        // is there: the reader of the testkit keeps it.)
        assert!(!squeezed.contains("fnused()"));
        assert!(!squeezed.contains("tempfile"));
        assert!(!squeezed.contains("Until25December"));
        // A file declared under `#[cfg(test)] mod x;` is left out by that
        // declaration, and the code behind the declaration is still read.
        let names: Vec<&str> = sources.iter().map(|(name, _)| name.as_str()).collect();
        assert!(!names.contains(&"mimir-core/src/installer/installer_tests.rs"));
        assert!(!names.contains(&"mimir-core/src/installer/data_tests.rs"));
        let installer = &sources
            .iter()
            .find(|(name, _)| name == "mimir-core/src/installer/mod.rs")
            .expect("the installer is read")
            .1;
        assert!(
            installer.contains("pub fn layout"),
            "read behind `mod x_tests;`"
        );
    }
}
