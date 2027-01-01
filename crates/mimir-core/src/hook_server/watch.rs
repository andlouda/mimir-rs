//! Whether the hooks of this machine still find the socket of the core.
//!
//! The hooks go by the path in the environment of their pane. Whoever moves
//! the socket away, removes it or closes its directory, and any program of the
//! user can, leaves every hook to its own rules: the checking hook asks, and
//! the core hears neither of that nor of the dialog (finding M3 d of the
//! review of `43d38de9..c481c9e0`). So before an Enter of a client goes to an
//! agent the core looks at the path itself.

use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};

/// What a name stands for: device and number, and for the socket when it was
/// last changed. Moving a file away and back leaves it the same file with
/// another time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    socket: (u64, u64),
    changed: (i64, i64),
    /// Device, number and mode of its directory.
    directory: (u64, u64, u32),
}

impl Seen {
    fn at(path: &Path) -> Option<Self> {
        let socket = std::fs::symlink_metadata(path).ok()?;
        let directory = std::fs::metadata(path.parent()?).ok()?;
        socket.file_type().is_socket().then(|| Self {
            socket: (socket.dev(), socket.ino()),
            changed: (socket.ctime(), socket.ctime_nsec()),
            directory: (directory.dev(), directory.ino(), directory.mode()),
        })
    }
}

/// The socket of the hooks as it was bound, and as it was seen last.
#[derive(Debug)]
pub(crate) struct SocketWatch {
    path: PathBuf,
    bound: Option<Seen>,
    last: Option<Seen>,
}

impl SocketWatch {
    /// Of a socket that has just been bound here.
    pub(crate) fn of(path: &Path) -> Self {
        let bound = Seen::at(path);
        Self {
            path: path.to_owned(),
            bound,
            last: bound,
        }
    }

    /// Whether the hooks do not find the socket now, or may not have found
    /// it at some moment since the last look.
    pub(crate) fn was_elsewhere(&mut self) -> bool {
        let now = Seen::at(&self.path);
        let is_as_before = now.is_some() && now == self.last;
        self.last = now;
        let stands = match (now, self.bound) {
            (Some(now), Some(bound)) => {
                now.socket == bound.socket && now.directory == bound.directory
            }
            _ => false,
        };
        !(is_as_before && stands)
    }
}

#[cfg(test)]
mod tests {
    use std::fs::{rename, set_permissions, Permissions};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;

    use super::*;

    /// The production change this fails for: a socket that is moved away,
    /// replaced, or was away for a moment passing for the one the hooks find;
    /// or one nobody touched never doing so again.
    #[test]
    fn a_socket_that_is_or_was_elsewhere_is_seen() {
        let place = tempfile::tempdir().unwrap();
        let (path, aside) = (place.path().join("hook.sock"), place.path().join("x"));
        let _bound = UnixListener::bind(&path).unwrap();
        let mut watch = SocketWatch::of(&path);
        assert!(!watch.was_elsewhere());
        std::fs::write(place.path().join("beside"), "").unwrap();
        let _caller = std::os::unix::net::UnixStream::connect(&path).unwrap();
        assert!(!watch.was_elsewhere(), "what goes on beside it is nothing");

        rename(&path, &aside).unwrap();
        assert!(watch.was_elsewhere(), "moved away");
        assert!(watch.was_elsewhere(), "and still");
        let other = UnixListener::bind(&path).unwrap();
        assert!(watch.was_elsewhere(), "another one in its place");
        assert!(watch.was_elsewhere(), "however long it stands there");
        drop(other);
        std::fs::remove_file(&path).unwrap();
        rename(&aside, &path).unwrap();
        assert!(watch.was_elsewhere(), "back, and it was away");
        assert!(!watch.was_elsewhere(), "told once");

        std::thread::sleep(std::time::Duration::from_millis(20));
        rename(&path, &aside).unwrap();
        rename(&aside, &path).unwrap();
        assert!(watch.was_elsewhere(), "away and back between two looks");
        assert!(!watch.was_elsewhere());

        set_permissions(place.path(), Permissions::from_mode(0o600)).unwrap();
        assert!(watch.was_elsewhere(), "its directory lets nobody in");
        set_permissions(place.path(), Permissions::from_mode(0o700)).unwrap();
    }
}
