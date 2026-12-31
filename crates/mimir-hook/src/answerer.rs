//! Who is at the other end of the socket the pane's variable names
//! (`docs/SPEC.md`, "Automodus eines Panes", "Hooks"; finding M1 of the
//! second review of auto mode, 30 December 2026).
//!
//! **Asked only while the hooks follow auto mode**
//! ([`mimir_judge::call::HOOKS_FOLLOW_AUTO_MODE`], off): only then does a
//! word from there lift anything.
//!
//! The socket is named by a variable, and an agent can start another agent
//! with a variable of its choice. Nothing the kernel says about a process of
//! the same user proves what it runs (finding K1), so this is no proof
//! either. It holds three things against the listener that a real Mimir
//! passes and that a forged one has to work for:
//!
//! 1. The socket lies where Mimir's do, in a directory of Mimir's name in one
//!    of the places. A pane in a box can make none there.
//! 2. Whoever listens is among the parents of this program: the Mimir that
//!    opened the pane started its shell. In a tmux session it is not, for
//!    there the server of tmux did; then nothing is lifted.
//! 3. Nobody further up in that line listens in such a place as well: an
//!    agent that starts a second one beneath a listener of its own has the
//!    real Mimir above both.
//!
//! What gets past it: a program that leaves the line of its parents first (it
//! is then a child of the system's first process), makes a directory in the
//! place of Mimir's sockets and starts an agent beneath itself. It spares
//! that agent two questions; the hard list, every denial and every other
//! question stand.

use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

use mimir_judge::names;

/// How many parents are followed.
const MAX_LINE: usize = 64;
/// The most bytes read of what the system says of a process.
const MAX_STAT: u64 = 4096;

/// The process that listens at the other end of a connection, as the kernel
/// kept it; `None` where it does not say, and for one of another user or
/// outside of the box this program runs in.
///
/// For a process outside of a box the kernel says 0, and `rustix` has a type
/// here that has no 0 (`docs/BLOCKED.md`): to be looked at again before
/// the owner switches this on together with the box.
pub(super) fn listener_of(stream: &UnixStream) -> Option<u32> {
    let peer = rustix::net::sockopt::socket_peercred(stream).ok()?;
    let is_mine = peer.uid == rustix::process::getuid();
    let number = u32::try_from(peer.pid.as_raw_pid()).ok()?;
    (is_mine && number > 0).then_some(number)
}

/// The parent of a process, from its line in `/proc`: the second field
/// behind the name, which stands in brackets and can hold anything.
fn parent_of(process: u32) -> Option<u32> {
    use std::io::Read;
    let file = std::fs::File::open(format!("/proc/{process}/stat")).ok()?;
    let mut line = Vec::new();
    file.take(MAX_STAT).read_to_end(&mut line).ok()?;
    let line = String::from_utf8_lossy(&line);
    let (_, behind) = line.rsplit_once(')')?;
    behind.split_whitespace().nth(1)?.parse().ok()
}

/// The parents of this program, the nearest first.
fn parents() -> Vec<u32> {
    let mut line = Vec::new();
    let mut process = std::process::id();
    while let Some(parent) = parent_of(process).filter(|parent| *parent > 0) {
        if line.len() >= MAX_LINE || line.contains(&parent) {
            break;
        }
        line.push(parent);
        process = parent;
    }
    line
}

/// Whether a socket is one of Mimir's by where it lies.
fn lies_where_mimirs_do(socket: &Path, places: &[PathBuf]) -> bool {
    let Some(directory) = socket.parent() else {
        return false;
    };
    let is_named = directory
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(names::is_a_directory);
    let is_in_a_place = directory.parent().is_some_and(|place| {
        places.iter().any(|known| {
            matches!(
                (std::fs::canonicalize(place), std::fs::canonicalize(known)),
                (Ok(place), Ok(known)) if place == known
            )
        })
    });
    is_named
        && is_in_a_place
        && socket
            .file_name()
            .is_some_and(|name| name == super::check::SOCKET)
}

/// Whether the listener that answered at the socket of the pane can be its
/// Mimir. `known`: that socket, and the others in the places, which are
/// asked who listens there and nothing else.
pub(super) fn is_of_the_pane(
    known: &(Option<PathBuf>, Vec<PathBuf>),
    listener: Option<u32>,
    places: &[PathBuf],
) -> bool {
    let (named, others) = known;
    let beside: Vec<u32> = others
        .iter()
        .filter_map(|socket| listener_of(&super::check::reach_at_once(socket)?))
        .collect();
    named
        .as_deref()
        .is_some_and(|named| can_be_the_panes_mimir(named, listener, places, &beside))
}

/// The same with the listeners of the others (see the top of this file).
fn can_be_the_panes_mimir(
    socket: &Path,
    listener: Option<u32>,
    places: &[PathBuf],
    others: &[u32],
) -> bool {
    let line = parents();
    let place_of = |process: u32| line.iter().position(|parent| *parent == process);
    let Some(own) = listener.and_then(place_of) else {
        return false;
    };
    let is_below_another = others
        .iter()
        .filter_map(|other| place_of(*other))
        .any(|other| other > own);
    lies_where_mimirs_do(socket, places) && !is_below_another
}

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixListener;

    use super::*;

    /// The production change this fails for: any of the three conditions not
    /// being asked for.
    #[test]
    fn a_listener_has_to_be_above_in_mimirs_place_and_the_outermost() {
        let place = tempfile::tempdir().unwrap();
        let directory = place.path().join("mimir-rs");
        std::fs::create_dir(&directory).unwrap();
        let socket = directory.join("hook.sock");
        let places = [place.path().to_owned()];
        let line = parents();
        let parent = *line.first().expect("a parent");
        let can = |socket: &Path, listener, others: &[u32]| {
            can_be_the_panes_mimir(socket, listener, &places, others)
        };
        assert!(can(&socket, Some(parent), &[]));
        assert!(!can(&socket, None, &[]));
        // Itself is nobody's parent here, and neither is a number nobody has.
        assert!(!can(&socket, Some(std::process::id()), &[]));
        assert!(!can(&socket, Some(u32::MAX), &[]));
        // Elsewhere, or under another name.
        assert!(!can(&place.path().join("hook.sock"), Some(parent), &[]));
        assert!(!can(&directory.join("other.sock"), Some(parent), &[]));
        // Another one further up; one that is not in the line changes nothing.
        if let Some(above) = line.get(1) {
            assert!(!can(&socket, Some(parent), &[*above]));
            assert!(can(&socket, Some(*above), &[parent]));
        }
        assert!(can(&socket, Some(parent), &[u32::MAX]));
    }

    /// The production change this fails for: another process than the one
    /// that listens being told.
    #[test]
    fn the_kernel_says_who_listens() {
        let place = tempfile::tempdir().unwrap();
        let socket = place.path().join("hook.sock");
        let _listener = UnixListener::bind(&socket).unwrap();
        let stream = UnixStream::connect(&socket).unwrap();
        assert_eq!(listener_of(&stream), Some(std::process::id()));
        assert_eq!(parent_of(std::process::id()), parents().first().copied());
    }
}
