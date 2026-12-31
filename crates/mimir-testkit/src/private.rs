//! Directories only this user can write in, whatever the umask of the run.
//!
//! Mimir refuses to keep its data, a vault or the settings of a host where
//! somebody else could write. A test that prepares such a place with
//! `tempfile::tempdir()` or `std::fs::create_dir_all` gets the mode the
//! umask leaves: 0755 with 022, but 0775 with the 002 of every login of
//! Debian 13 (and of Fedora), where each user has a group of their own.
//! Mimir then refuses the place, rightly, and the test fails for a reason
//! it is not about. So a test that hands Mimir a place that is not empty,
//! or a home, says the mode here.
//!
//! The program itself never depends on the umask: it names the mode of all
//! it makes. The checks run with both umasks, so that a test and the
//! program are held to that: 022 on the development machine, 002 on the
//! build machine.

use std::fs::{DirBuilder, Permissions};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;

/// A temporary directory with the mode 0700.
///
/// # Panics
///
/// If it cannot be made.
#[must_use]
pub fn tempdir() -> tempfile::TempDir {
    tempdir_in(&std::env::temp_dir())
}

/// The same below `base`.
///
/// # Panics
///
/// If it cannot be made.
#[must_use]
pub fn tempdir_in(base: &Path) -> tempfile::TempDir {
    let made = tempfile::Builder::new()
        .permissions(Permissions::from_mode(0o700))
        .tempdir_in(base);
    made.expect("a temporary directory")
}

/// The same in memory (`/dev/shm`) where the machine has that, else below
/// `base`. For a test that walks through very many states and is about what
/// is decided, not about the disk: Mimir brings every file it writes to the
/// disk, and a table of such a test waited twenty minutes for that on a
/// machine with a slow one. A test about files, locks or a log stays on a
/// disk ([`tempdir_in`]).
///
/// # Panics
///
/// If it cannot be made in either place.
#[must_use]
pub fn tempdir_in_memory(base: &Path) -> tempfile::TempDir {
    tempfile::Builder::new()
        .permissions(Permissions::from_mode(0o700))
        .tempdir_in("/dev/shm")
        .unwrap_or_else(|_| tempdir_in(base))
}

/// `path` and what is missing above it, each new directory with the mode
/// 0700. One that is there keeps its mode.
///
/// # Panics
///
/// If one cannot be made.
pub fn create_dir_all(path: &Path) {
    let made = DirBuilder::new().recursive(true).mode(0o700).create(path);
    made.expect("a private directory");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(path: &Path) -> u32 {
        let found = std::fs::metadata(path).expect("it is there");
        found.permissions().mode() & 0o777
    }

    #[test]
    fn nobody_else_gets_into_what_is_made_here() {
        let outer = tempdir();
        assert_eq!(mode(outer.path()), 0o700);
        assert_eq!(mode(tempdir_in(outer.path()).path()), 0o700);
        assert_eq!(mode(tempdir_in_memory(outer.path()).path()), 0o700);
        let deep = outer.path().join("one/two");
        create_dir_all(&deep);
        assert_eq!(mode(&deep), 0o700);
        assert_eq!(mode(&outer.path().join("one")), 0o700);
    }
}
