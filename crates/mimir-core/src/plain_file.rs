//! Opening a file to read it, where its name is one anybody of the user's
//! could have put something else under: only a regular file, and never
//! waiting.
//!
//! Looking first and opening then is not enough (review of the patch, S10):
//! a pipe put there between the look and the open keeps `open` waiting for
//! a writer for good, and with it a thread of the pool that reads files.
//! Here the file is opened without waiting (`O_NONBLOCK`; for a regular
//! file that changes nothing), and what was opened is asked what it is.

use std::fs::File;
use std::io;
use std::path::Path;

use rustix::fs::{Mode, OFlags};

/// Why a path was not opened although something is there.
pub(crate) const NOT_REGULAR: &str = "it is no regular file";

/// The regular file at this path, open for reading. A link is followed only
/// if `follow`. A pipe, a device, a socket or a directory is an error and is
/// never waited for; a terminal there never becomes this process's own.
pub(crate) fn open(path: &Path, follow: bool) -> io::Result<File> {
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
