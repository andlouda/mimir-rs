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
//! read. A test (`tests/whole_file.rs`) keeps every other `rename` in the
//! sources on a list, so that no second way of writing a file comes back.

use std::fs::{DirBuilder, File, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// The ending of a file beside its target while it is written.
pub const BESIDE_ENDING: &str = ".new";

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
/// file is made (0700) if it is not there. If anything fails the file is
/// what it was, and nothing is left beside it.
pub fn write(file: &Path, bytes: &[u8]) -> io::Result<()> {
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
    // A directory that cannot be told to keep the name is no reason to call
    // a write failed that has happened.
    if let Ok(directory) = File::open(directory) {
        let _ = directory.sync_all();
    }
    Ok(())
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
