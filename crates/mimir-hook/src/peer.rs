//! Whether whoever listens at a socket is Mimir (finding J9 of the review
//! of 24 December 2026; `docs/SPEC.md`, "Hooks prüfen (PreToolUse)", "Wer
//! außer dem Mimir des Panes gefragt wird").
//!
//! `mimir-hook check` asks the Mimir of its pane, and beside it every
//! other Mimir of this user that listens (finding R20 of the seventh
//! review). "Every Mimir" was "every socket in a directory called like one
//! of Mimir's", and such a directory anybody of this user can make. So a
//! listener is asked only if the process that listens runs the program
//! this hook was installed beside:
//!
//! - the system says which process listens (`SO_PEERCRED`: its number and
//!   its user, as they were when it began to listen);
//! - the program of that process is opened through `/proc/<pid>/exe`,
//!   which is the file itself and not a path somebody can put another file
//!   at, and is the same file (device and number) as the `mimir` beside
//!   this hook, opened the same way.
//!
//! **What that proves, said plainly:** that the listening socket was made
//! by a process which today runs Mimir's program. It keeps a script that
//! merely binds a socket from being asked. It is no proof against a
//! process of the same user that goes out of its way: one that makes the
//! socket, hands it to a child and then becomes Mimir's program itself, or
//! one that loads its own code into a real Mimir. Nothing a process of the
//! same user can be asked for proves more; the wall against it is another
//! user, another host or a container. So what such a listener gets and can
//! do is bounded instead ([`super::check`]): never the mark of a pane, a
//! word only where it names a rule, and no more than a short wait.

use std::fs::File;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
use std::path::Path;

/// The device and the number of a file that is open: which file it is,
/// whatever its path says now.
fn identity(file: &File) -> Option<(u64, u64)> {
    let found = file.metadata().ok()?;
    found.is_file().then(|| (found.dev(), found.ino()))
}

/// Whether the process that listens at the other end of this connection
/// is one of this user that runs `program`.
pub(crate) fn runs(stream: &UnixStream, program: &Path) -> bool {
    let Ok(peer) = rustix::net::sockopt::socket_peercred(stream) else {
        return false;
    };
    if peer.uid != rustix::process::getuid() {
        return false;
    }
    let theirs = File::open(format!("/proc/{}/exe", peer.pid.as_raw_nonzero()));
    let (Ok(theirs), Ok(wanted)) = (theirs, File::open(program)) else {
        return false;
    };
    match (identity(&theirs), identity(&wanted)) {
        (Some(theirs), Some(wanted)) => theirs == wanted,
        _ => false,
    }
}
