//! The directory a box has in the place of `/tmp` is removed by its outer
//! process. One that was killed leaves it behind with whatever the program had
//! there, and a later start of Mimir removes it (finding N7).
//!
//! Whether the box is still there is told by a lock: the outer process holds
//! one on its directory for as long as it lives, and the kernel lets go of it
//! with the process, however that ends. A program in the box can lock the
//! directory too: then it stays, and nothing else happens.

use std::fs::File;
use std::io;
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rustix::fs::{FlockOperation, Mode, OFlags};

use crate::walls::FRESH;

/// Marks the directory `name` in `shared` as one of a box that is there, for
/// as long as what is given back is held. An error where somebody holds it,
/// and where the name is a link or no directory.
pub(crate) fn hold(shared: impl AsFd, name: &str) -> io::Result<OwnedFd> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let directory = rustix::fs::openat(shared, name, flags, Mode::empty())?;
    rustix::fs::flock(&directory, FlockOperation::NonBlockingLockExclusive)?;
    Ok(directory)
}

/// Whether a directory is called as one of a box: the word and 16 digits.
fn is_of_a_box(name: &str) -> bool {
    name.strip_prefix(FRESH).is_some_and(|random| {
        random.len() == 16 && random.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

/// Removes from a shared directory (`/tmp`) what boxes of this user left there
/// that are gone. Only what nobody has changed for `older_than`: a box that is
/// just being made has its directory a moment before the lock on it. No link
/// is followed, and what cannot be removed stays.
pub fn remove_left_in(shared: &Path, older_than: Duration) -> io::Result<()> {
    let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC;
    let opened = rustix::fs::open(shared, flags, Mode::empty())?;
    let user = rustix::process::geteuid().as_raw();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?;
    for entry in std::fs::read_dir(shared)?.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str().filter(|name| is_of_a_box(name)) else {
            continue;
        };
        let Ok(held) = hold(&opened, name).map(File::from) else {
            continue;
        };
        let Ok(about) = held.metadata() else {
            continue;
        };
        // When its entry was last changed: nobody can set that time.
        let changed = Duration::from_secs(u64::try_from(about.ctime()).unwrap_or(0));
        if about.uid() == user && now.saturating_sub(changed) >= older_than {
            let place = format!("/proc/self/fd/{}/{name}", opened.as_raw_fd());
            let _ = std::fs::remove_dir_all(place);
        }
    }
    Ok(())
}
