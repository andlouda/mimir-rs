//! Opening a file to read it, where its name is one anybody of the user's
//! could have put something else under: only a regular file, and never
//! waiting.
//!
//! Looking first and opening then is not enough (review of the patch, S10):
//! a pipe put there between the look and the open keeps `open` waiting for
//! a writer for good, and with it a thread of the pool that reads files.
//! Here the file is opened without waiting (`O_NONBLOCK`; for a regular
//! file that changes nothing), and what was opened is asked what it is.
//!
//! Since 25 December 2026 (finding SF-6 of the audit of what Mimir writes
//! to this machine) the store reads every entry this way, and so do the
//! readers of the markers and of the window's old files: looked at through
//! the open file, never by name first, and never more bytes than the
//! reader takes ([`read`]). The window's files may be reached through a
//! link the user made (a settings file kept elsewhere), so those readers
//! follow one; an entry of the store never is a link.

use std::fs::File;
use std::io::{self, Read as _};
use std::path::Path;

use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;

/// Why a path was not opened although something is there.
pub const NOT_REGULAR: &str = "it is no regular file";

/// Why a file gave no bytes ([`read`]).
#[derive(Debug)]
pub enum Unread {
    /// What the system said, or [`NOT_REGULAR`]; `NotFound` where nothing
    /// is there.
    Io(io::Error),
    /// The open file holds this many bytes, more than the reader takes.
    TooLarge(u64),
    /// It grew past what the reader takes while it was read.
    Grew,
}

/// The bytes of the regular file at this path, at most `limit` of them.
/// The size is asked of the open file, not of the name, so that what is
/// measured is what is read; a file that grows meanwhile is cut off and
/// refused.
pub fn read(path: &Path, limit: u64, follow: bool) -> Result<Vec<u8>, Unread> {
    let file = open(path, follow).map_err(Unread::Io)?;
    let size = file.metadata().map_err(Unread::Io)?.len();
    if size > limit {
        return Err(Unread::TooLarge(size));
    }
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(Unread::Io)?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > limit {
        return Err(Unread::Grew);
    }
    Ok(bytes)
}

/// Whether [`open`] failed because something is there that is no regular
/// file to read: a link that may not be followed, a pipe, a device, a
/// socket or a directory.
pub fn is_not_regular(error: &io::Error) -> bool {
    let number = error.raw_os_error();
    let said = error
        .get_ref()
        .is_some_and(|inner| inner.to_string() == NOT_REGULAR);
    said || number == Some(Errno::LOOP.raw_os_error())
        || number == Some(Errno::NXIO.raw_os_error())
}

/// The regular file at this path, open for reading. A link is followed only
/// if `follow`. A pipe, a device, a socket or a directory is an error and is
/// never waited for; a terminal there never becomes this process's own.
pub fn open(path: &Path, follow: bool) -> io::Result<File> {
    let mut flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    if !follow {
        flags |= OFlags::NOFOLLOW;
    }
    let file = File::from(rustix::fs::open(path, flags, Mode::empty())?);
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, NOT_REGULAR));
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    /// Opens in a thread of its own, and gives up on it where it waits.
    fn opened_in_time(path: &Path, follow: bool) -> Option<io::Result<File>> {
        let (done, heard) = mpsc::channel();
        let path = path.to_owned();
        std::thread::spawn(move || {
            let _ = done.send(open(&path, follow));
        });
        heard.recv_timeout(Duration::from_secs(10)).ok()
    }

    /// Review of the patch, S10. Fails where the file is opened in the
    /// usual way: without a writer, opening a pipe never returns.
    #[test]
    fn a_pipe_in_the_place_of_a_file_is_refused_and_never_waited_for() {
        let place = tempfile::tempdir().unwrap();
        let pipe = place.path().join("pipe");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.is_ok_and(|made| made.success()), "no mkfifo here");
        for follow in [true, false] {
            let opened = opened_in_time(&pipe, follow).expect("it waited for a writer");
            let failure = opened.expect_err("a pipe is no file");
            assert_eq!(failure.to_string(), NOT_REGULAR);
        }
        // Through a link as well.
        let link = place.path().join("link");
        std::os::unix::fs::symlink(&pipe, &link).unwrap();
        let opened = opened_in_time(&link, true).expect("it waited for a writer");
        assert!(opened.is_err());
    }

    /// Finding SF-6: readers measured a name and then opened it. Fails
    /// where `read` takes more than its limit, or tells a link, a
    /// directory or a pipe from "no regular file" in another way.
    #[test]
    fn reading_is_bounded_by_the_open_file_and_says_what_is_no_file() {
        let place = tempfile::tempdir().unwrap();
        let file = place.path().join("file");
        std::fs::write(&file, "12345").unwrap();
        assert_eq!(read(&file, 5, false).unwrap(), b"12345");
        assert!(matches!(read(&file, 4, false), Err(Unread::TooLarge(5))));
        let missing = read(&place.path().join("none"), 5, false);
        assert!(
            matches!(missing, Err(Unread::Io(error)) if error.kind() == io::ErrorKind::NotFound)
        );
        let link = place.path().join("link");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert_eq!(read(&link, 5, true).unwrap(), b"12345");
        let pipe = place.path().join("pipe");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.is_ok_and(|made| made.success()), "no mkfifo here");
        for (path, follow) in [(&link, false), (&pipe, false), (&pipe, true)] {
            let refused = read(path, 5, follow);
            assert!(
                matches!(&refused, Err(Unread::Io(error)) if is_not_regular(error)),
                "{path:?}: {refused:?}"
            );
        }
        let directory = read(place.path(), 5, true);
        assert!(matches!(&directory, Err(Unread::Io(error)) if is_not_regular(error)));
        // Another failure of the system is not "no regular file".
        assert!(!is_not_regular(&io::ErrorKind::PermissionDenied.into()));
    }

    #[test]
    fn a_regular_file_is_read_and_a_link_only_where_it_may_be_followed() {
        let place = tempfile::tempdir().unwrap();
        let file = place.path().join("file");
        std::fs::write(&file, "text").unwrap();
        let read = |path: &Path, follow| {
            let mut text = String::new();
            open(path, follow)?.read_to_string(&mut text)?;
            Ok::<_, io::Error>(text)
        };
        assert_eq!(read(&file, true).unwrap(), "text");
        assert_eq!(read(&file, false).unwrap(), "text");
        let link = place.path().join("link");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert_eq!(read(&link, true).unwrap(), "text");
        assert!(read(&link, false).is_err());
        assert!(read(place.path(), true).is_err(), "a directory");
        let missing = read(&place.path().join("none"), true).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
    }
}
