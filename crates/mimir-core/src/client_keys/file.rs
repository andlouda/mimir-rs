//! The file with the key of a client, which Mimir writes itself
//! (`docs/SPEC.md`, "Schlüssel je KI-Client"): the key passes through no
//! terminal and no clipboard on its way to `mimir mcp`. One file for each
//! client, named by its id, in a directory of this user's alone. What is
//! there already is never written over and never followed.

use std::fs::{DirBuilder, File};
use std::io::{self, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _};
use std::path::{Path, PathBuf};

use rustix::fs::{AtFlags, Mode, OFlags};

use super::ClientKey;
use crate::audit::is_profile_id;

/// What the directory is called, beside the settings of the instance.
pub const KEY_DIRECTORY: &str = "client-keys";

fn name_of(client: &str) -> io::Result<String> {
    if is_profile_id(client) {
        Ok(format!("{client}.key"))
    } else {
        Err(io::ErrorKind::InvalidInput.into())
    }
}

/// The file with the key of this client, if one is there.
pub fn key_file_of(directory: &Path, client: &str) -> Option<PathBuf> {
    let file = directory.join(name_of(client).ok()?);
    let is_there = std::fs::symlink_metadata(&file).is_ok_and(|found| found.is_file());
    is_there.then_some(file)
}

/// The directory itself, opened without following a link, and only if it is
/// this user's and closed to everybody else.
fn open_directory(directory: &Path) -> io::Result<File> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let handle = File::from(rustix::fs::open(directory, flags, Mode::empty())?);
    let about = handle.metadata()?;
    if about.uid() != crate::own_user() || about.mode() & 0o077 != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(handle)
}

/// Writes the key into a new file and says where. An error leaves nothing of
/// it behind; a file, link or anything else of that name is one.
pub(crate) fn write_key_file(
    directory: &Path,
    client: &str,
    key: &ClientKey,
) -> io::Result<PathBuf> {
    crate::writing::file(|| {
        let name = name_of(client)?;
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(directory)?;
        let handle = open_directory(directory)?;
        let flags = OFlags::WRONLY
            | OFlags::CREATE
            | OFlags::EXCL
            | OFlags::NOFOLLOW
            | OFlags::CLOEXEC;
        let mode = Mode::RUSR | Mode::WUSR;
        let mut file = File::from(rustix::fs::openat(&handle, name.as_str(), flags, mode)?);
        let written = file
            .write_all(key.reveal().as_bytes())
            .and_then(|()| file.write_all(b"\n"))
            .and_then(|()| file.sync_all());
        if let Err(error) = written {
            let _ = rustix::fs::unlinkat(&handle, name.as_str(), AtFlags::empty());
            return Err(error);
        }
        // A file system that keeps no names of a directory is no failure.
        let _ = handle.sync_all();
        Ok(directory.join(name))
    })
}

/// Takes the file of a client away, if there is one. A link goes itself, not
/// what it leads to.
pub(crate) fn remove_key_file(directory: &Path, client: &str) {
    if let (Ok(name), Ok(handle)) = (name_of(client), open_directory(directory)) {
        let _ = rustix::fs::unlinkat(&handle, name.as_str(), AtFlags::empty());
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;
    use crate::client_keys::from_file;

    const ONE: &str = "aa11aa11aa11aa11aa11aa11aa11aa11";
    const TWO: &str = "bb11bb11bb11bb11bb11bb11bb11bb11";

    /// Finding M1: a second client changed the file of the first. Fails if
    /// two share one, or if the file is open to others.
    #[test]
    fn every_client_has_a_file_of_its_own_that_mimir_mcp_can_use() {
        let place = tempfile::tempdir().unwrap();
        let directory = place.path().join("deep").join(KEY_DIRECTORY);
        let (one, two) = (ClientKey::make().unwrap(), ClientKey::make().unwrap());
        let first = write_key_file(&directory, ONE, &one).unwrap();
        let second = write_key_file(&directory, TWO, &two).unwrap();
        assert_eq!(from_file(&first), Ok(one));
        assert_eq!(from_file(&second), Ok(two));
        assert_eq!(key_file_of(&directory, ONE), Some(first));
        remove_key_file(&directory, ONE);
        assert_eq!(key_file_of(&directory, ONE), None);
        assert_eq!(key_file_of(&directory, TWO), Some(second));
    }

    /// Fails if a file that is there is written over, or a link followed.
    #[test]
    fn nothing_that_is_there_is_written_over() {
        let place = tempfile::tempdir().unwrap();
        let directory = place.path().join(KEY_DIRECTORY);
        let key = ClientKey::make().unwrap();
        let file = write_key_file(&directory, ONE, &key).unwrap();
        assert!(write_key_file(&directory, ONE, &ClientKey::make().unwrap()).is_err());
        assert_eq!(from_file(&file), Ok(key.clone()));
        let elsewhere = place.path().join("elsewhere");
        std::os::unix::fs::symlink(&elsewhere, directory.join(format!("{TWO}.key"))).unwrap();
        assert!(write_key_file(&directory, TWO, &key).is_err());
        assert!(!elsewhere.exists());
        assert!(write_key_file(&directory, "../x", &key).is_err());
    }

    #[test]
    fn a_directory_others_can_enter_or_a_link_gets_no_key() {
        let place = tempfile::tempdir().unwrap();
        let key = ClientKey::make().unwrap();
        let open = place.path().join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(write_key_file(&open, ONE, &key).is_err());
        assert_eq!(std::fs::read_dir(&open).unwrap().count(), 0);
        let closed = place.path().join("closed");
        std::fs::create_dir(&closed).unwrap();
        std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o700)).unwrap();
        let link = place.path().join("link");
        std::os::unix::fs::symlink(&closed, &link).unwrap();
        assert!(write_key_file(&link, ONE, &key).is_err());
    }
}
