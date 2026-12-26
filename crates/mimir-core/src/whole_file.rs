//! The one way Mimir writes a file whole: into a new file beside it, then
//! over it, so that the file is always the old one or the new one and never
//! half of either (`docs/SPEC.md`, "Zwei Mimir nebeneinander").
//!
//! The file beside has a random name that no other write has, in this
//! program or in another. With one fixed name (`geometry.json.new`, as it
//! was until 23 December 2026) two Mimir that wrote at the same moment wrote
//! into the same file, and the one that renamed first put the half of the
//! other in the place of the file. A name made from a process number or the
//! clock can be met twice, too: across containers that share a directory,
//! and after a restart.
//!
//! What a run that was killed in the middle left beside a file is never
//! read, and removed at a later start ([`sweep`]). A test (`tests/whole_file.rs`) keeps every other `rename` in the
//! sources on a list, so that no second way of writing a file comes back.

use std::fs::{DirBuilder, File, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The ending of a file beside its target while it is written.
pub const BESIDE_ENDING: &str = ".new";

/// How old a file beside its target has to be before it is a leftover: far
/// longer than any write takes, so that one another Mimir is writing right
/// now is never taken from it.
pub const LEFTOVER_AGE: Duration = Duration::from_secs(60 * 60);
/// Characters of the random part of such a name.
const TOKEN_LENGTH: usize = 32;

/// A name beside `file` that nobody else has: its own name, a dot, 128
/// random bits as hex and [`BESIDE_ENDING`]. Fails if the system gives no
/// random bytes; nothing predictable takes their place.
pub fn beside(file: &Path) -> io::Result<PathBuf> {
    let mut random = [0_u8; 16];
    File::open("/dev/urandom")?.read_exact(&mut random)?;
    let token: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
    let mut name = file.as_os_str().to_owned();
    name.push(format!(".{token}{BESIDE_ENDING}"));
    Ok(PathBuf::from(name))
}

/// Puts `bytes` in the place of `file`, for its owner alone (0600), and
/// brings both the bytes and the name to the disk. The directory of the
/// file is made (0700) if it is not there. If anything fails before the new
/// file has its name, the file is what it was, and nothing is left beside
/// it.
///
/// An error can also mean that the file has its new content and that the
/// system would not promise to keep it over a power cut: then the caller must
/// not call it kept either. A file system that has no such promise to give is
/// no error.
pub fn write(file: &Path, bytes: &[u8]) -> io::Result<()> {
    crate::writing::file(|| write_uncounted(file, bytes))
}

fn write_uncounted(file: &Path, bytes: &[u8]) -> io::Result<()> {
    let directory = file
        .parent()
        .filter(|directory| !directory.as_os_str().is_empty())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the file has no directory"))?;
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)?;
    // The one fixed name of before: nothing writes there any more, and what
    // is there (left by an earlier version, or a link somebody put there) is
    // removed, never followed.
    let mut fixed = file.as_os_str().to_owned();
    fixed.push(BESIDE_ENDING);
    let _ = std::fs::remove_file(PathBuf::from(fixed));

    let beside = beside(file)?;
    let written = write_new(&beside, bytes).and_then(|()| std::fs::rename(&beside, file));
    if written.is_err() {
        let _ = std::fs::remove_file(&beside);
    }
    written?;
    kept_name(File::open(directory).and_then(|directory| directory.sync_all()))
}

/// What the system said to keeping the names of a directory. That it cannot
/// do this here at all is no failure; anything else is one (finding R28 of
/// the seventh review: every failure was dropped).
fn kept_name(said: io::Result<()>) -> io::Result<()> {
    match said {
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::InvalidInput | io::ErrorKind::Unsupported
            ) =>
        {
            Ok(())
        }
        said => said,
    }
}

/// Whether this is a name only [`beside`] makes.
fn is_beside(name: &str) -> bool {
    let Some((file, token)) = name
        .strip_suffix(BESIDE_ENDING)
        .and_then(|rest| rest.rsplit_once('.'))
    else {
        return false;
    };
    !file.is_empty()
        && token.len() == TOKEN_LENGTH
        && token
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// Removes what writes that broke off left in `root` and in the directories
/// directly in it, once it is older than `age`, and says how many. Only
/// regular files with a name [`beside`] makes; no link is followed. For
/// directories of Mimir's own alone. What cannot be looked at or removed
/// stays for the next time.
pub fn sweep(root: &Path, age: Duration) -> usize {
    let mut removed = 0;
    let mut waiting = vec![(root.to_owned(), true)];
    while let Some((directory, goes_deeper)) = waiting.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            // Of the entry itself: a link is neither.
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() && goes_deeper {
                waiting.push((entry.path(), false));
            }
            let is_leftover = kind.is_file()
                && entry.file_name().to_str().is_some_and(is_beside)
                && entry
                    .metadata()
                    .and_then(|metadata| metadata.modified())
                    .is_ok_and(|then| then.elapsed().is_ok_and(|passed| passed >= age));
            if is_leftover && std::fs::remove_file(entry.path()).is_ok() {
                removed += 1;
            }
        }
    }
    removed
}

/// Writes a new file for its owner alone and brings it to the disk. Fails
/// if there is anything of this name already, a link too.
fn write_new(file: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut made = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(file)?;
    // The mode above is held back by the umask; this one is not.
    made.set_permissions(Permissions::from_mode(0o600))?;
    made.write_all(bytes)?;
    made.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fails if a failure of the disk is dropped, or if a file system that
    /// cannot keep names makes every write fail.
    #[test]
    fn a_name_the_disk_does_not_keep_is_an_error_and_one_it_cannot_keep_is_none() {
        let failed = |kind: io::ErrorKind| kept_name(Err(kind.into()));
        assert!(kept_name(Ok(())).is_ok());
        assert!(failed(io::ErrorKind::InvalidInput).is_ok());
        assert!(failed(io::ErrorKind::Unsupported).is_ok());
        for kind in [io::ErrorKind::StorageFull, io::ErrorKind::Other] {
            assert!(failed(kind).is_err(), "{kind:?}");
        }
    }
}
