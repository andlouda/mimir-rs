//! One Mimir per instance keeps the list of open sessions and the geometry
//! of the window (`docs/SPEC.md`, "Zwei Mimir nebeneinander").
//!
//! Both are the picture of one window. Two programs that each write their
//! own picture into the same place delete each other's sessions from the
//! list, and an isolated session that is deleted there comes back without
//! its isolation. So a run takes the lock of its instance first: `flock` on
//! the file [`LOCK_FILE`] in the state directory, held until the window has
//! written its last picture. A second run finds it taken and keeps nothing
//! of the two, and takes none of the first one's sessions.
//!
//! The lock is the system's: it goes with the program, however that ends,
//! and the handle is not passed on to programs Mimir starts (`O_CLOEXEC`,
//! which the standard library sets on every file). The file is for the user
//! alone (0600), holds nothing and is never deleted: a run that removed it
//! would leave the next two on two files of the same name.
//!
//! The lock says nothing about the vault, the profiles or the settings.
//! Those are shared by several runs, each with a lock or a write of its
//! own.

use std::fs::{DirBuilder, File, OpenOptions, Permissions, TryLockError};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::time::{Duration, Instant};

/// The file in the state directory the lock is on.
pub const LOCK_FILE: &str = "run.lock";
/// How long a start waits for a run that is just ending.
pub const START_WAIT: Duration = Duration::from_secs(1);
/// How often it looks meanwhile.
const LOOK_EVERY: Duration = Duration::from_millis(20);
/// How many files under the name of the lock are tried before the start
/// says that it cannot tell.
const MOST_FILES: usize = 8;

/// The lock of an instance, held until this is dropped.
#[derive(Debug)]
pub struct RunLock {
    _file: File,
}

impl RunLock {
    /// Takes the lock in the state directory `directory` (made 0700 if it
    /// is not there), waiting at most `wait` for a run that is ending.
    /// `None` if another run holds it. An error if it cannot be told: the
    /// caller then does as if another run held it.
    ///
    /// What is locked is the file that has the name once the lock is held.
    /// Whoever removes Mimir's data (the installer) holds the lock while it
    /// deletes the directory; a run that waited for it would get the lock on
    /// a file nobody else can find, and the next run another one.
    pub fn take(directory: &Path, wait: Duration) -> io::Result<Option<Self>> {
        let until = Instant::now() + wait;
        for _ in 0..MOST_FILES {
            let file = open(directory)?;
            if !lock_by(&file, until)? {
                return Ok(None);
            }
            if has_the_name(&file, directory)? {
                return Ok(Some(Self { _file: file }));
            }
        }
        Err(io::Error::other("the lock is replaced again and again"))
    }
}

/// Opens the file of the lock, and makes it and its directory if they are
/// not there.
fn open(directory: &Path) -> io::Result<File> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)?;
    let no_link = i32::try_from(rustix::fs::OFlags::NOFOLLOW.bits())
        .map_err(|_| io::Error::from(io::ErrorKind::Unsupported))?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(no_link)
        .open(directory.join(LOCK_FILE))?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("the lock is no regular file"));
    }
    file.set_permissions(Permissions::from_mode(0o600))?;
    Ok(file)
}

/// Waits for the lock on this file, at most until `until`. `false` if
/// somebody else still holds it then.
pub(crate) fn lock_by(file: &File, until: Instant) -> io::Result<bool> {
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(true),
            Err(TryLockError::Error(error)) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(TryLockError::Error(error)) => return Err(error),
            Err(TryLockError::WouldBlock) => {
                let left = until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Ok(false);
                }
                std::thread::sleep(left.min(LOOK_EVERY));
            }
        }
    }
}

/// Whether the name of the lock still leads to this open file.
fn has_the_name(file: &File, directory: &Path) -> io::Result<bool> {
    let held = file.metadata()?;
    match std::fs::symlink_metadata(directory.join(LOCK_FILE)) {
        Ok(named) => Ok((named.dev(), named.ino()) == (held.dev(), held.ino())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}
