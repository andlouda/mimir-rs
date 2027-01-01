//! Who is at the other end of the socket the pane's variable names
//! (`docs/SPEC.md`, "Automodus eines Panes", "Hooks"; finding M1 of the
//! second review of auto mode, 30 December 2026).
//!
//! **Asked where a word from there lifts something:** while the hooks follow
//! auto mode ([`mimir_judge::call::HOOKS_FOLLOW_AUTO_MODE`], off), and for
//! a held call ([`proven_above`]; `docs/SPEC.md`, "Mimir fragt im eigenen
//! Fenster: halten statt fragen"): nothing is held, and so no yes is taken,
//! where the three things below do not hold.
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
pub(super) fn listener_of(stream: &UnixStream) -> Option<Process> {
    let peer = rustix::net::sockopt::socket_peercred(stream).ok()?;
    let is_mine = peer.uid == rustix::process::getuid();
    let number = u32::try_from(peer.pid.as_raw_pid()).ok()?;
    let started = started_at(number)?;
    (is_mine && number > 0).then_some(Process { number, started })
}

/// A process: its number, and when it started (clock ticks since the start of
/// the machine). A number alone is given again once its process ended: while a
/// call is held, whoever ends Mimir and gets its number would pass for it
/// (finding L6 of the review of `bd596304..f0f1eb83`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Process {
    number: u32,
    started: u64,
}

/// What stands behind the name in the line of a process in `/proc`.
fn behind_the_name(process: u32) -> Option<String> {
    use std::io::Read;
    let file = std::fs::File::open(format!("/proc/{process}/stat")).ok()?;
    let mut line = Vec::new();
    file.take(MAX_STAT).read_to_end(&mut line).ok()?;
    let line = String::from_utf8_lossy(&line);
    let (_, behind) = line.rsplit_once(')')?;
    Some(behind.to_owned())
}

/// The start of a process: the field 22 of its line, the 20th behind the name.
fn started_at(process: u32) -> Option<u64> {
    let behind = behind_the_name(process)?;
    behind.split_whitespace().nth(19)?.parse().ok()
}

/// The parent of a process, from its line in `/proc`: the second field
/// behind the name, which stands in brackets and can hold anything.
fn parent_of(process: u32) -> Option<u32> {
    let behind = behind_the_name(process)?;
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
    listener: Option<Process>,
    places: &[PathBuf],
) -> bool {
    let (named, others) = known;
    let beside: Vec<u32> = others
        .iter()
        .filter_map(|socket| Some(listener_of(&super::check::reach_at_once(socket)?)?.number))
        .collect();
    named.as_deref().is_some_and(|named| {
        can_be_the_panes_mimir(named, listener.map(|it| it.number), places, &beside)
    })
}

/// Whether the listener that answered the check at the socket of the pane is
/// the Mimir above this program, so that a call may be held for it and its
/// yes counts (`docs/SPEC.md`, "Mimir fragt im eigenen Fenster: halten statt
/// fragen", "Wer am Socket antwortet"; [`super::hold`]). `named`: that
/// socket.
///
/// **The one place that decides whether a call is held at all** (finding H1
/// of the review of `w-ask`; the owner's decision about the rest is open,
/// `docs/BLOCKED.md`). `listener`: the process the kernel named at the other
/// end of the connection to `named` (SO_PEERCRED) over which the check was
/// answered; `others`: the other sockets in the places. Gives the process a
/// yes counts from, or nothing.
///
/// Held against the listener:
///
/// 1. Its socket lies where Mimir's do, in a directory of Mimir's name.
/// 2. It is among the parents of this program: the Mimir that opened the
///    pane started its shell. No process can become a parent of one that
///    runs already, so whoever replaces the socket file, or binds it while
///    Mimir is away, does not pass.
/// 3. No other listener of the places is further up in that line.
///
/// Where this does not hold, nothing is held: the hook asks in the terminal
/// as it did before there was holding, and no yes of anybody becomes
/// "allow". That is so in a session of tmux (its server did not start under
/// Mimir), for a Mimir started inside a pane of another one, and where the
/// Mimir of the pane did not answer the check.
///
/// It is still no proof of which program the listener runs (finding K1): a
/// program that is a parent of the agent and listens in Mimir's place passes.
/// The agent cannot put one there afterwards.
pub(super) fn proven_above(
    named: &Path,
    listener: Option<Process>,
    places: &[PathBuf],
    others: &[PathBuf],
) -> Option<Process> {
    let listener = listener?;
    let mut beside = Vec::with_capacity(others.len());
    for socket in others {
        match who_listens(socket) {
            Listens::Nobody => {}
            Listens::Process(process) => beside.push(process),
            // One that cannot be told may be the one further up.
            Listens::Unknown => return None,
        }
    }
    can_lift(named, Some(listener.number), places, &beside, &parents()).then_some(listener)
}

/// Who listens at another socket in Mimir's places.
enum Listens {
    /// Certainly nobody: no such file, or a socket that refuses.
    Nobody,
    Process(u32),
    /// Somebody may, and the kernel did not say who.
    Unknown,
}

/// Asks the kernel who listens at `socket`, without waiting and without
/// sending anything: a connection that is made and let go.
fn who_listens(socket: &Path) -> Listens {
    use rustix::net::{
        connect, socket_with, AddressFamily, SocketAddrUnix, SocketFlags, SocketType,
    };
    match std::fs::symlink_metadata(socket) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Listens::Nobody,
        Err(_) => return Listens::Unknown,
        Ok(_) => {}
    }
    let Ok(address) = SocketAddrUnix::new(socket) else {
        return Listens::Unknown;
    };
    let flags = SocketFlags::CLOEXEC | SocketFlags::NONBLOCK;
    let Ok(end) = socket_with(AddressFamily::UNIX, SocketType::STREAM, flags, None) else {
        return Listens::Unknown;
    };
    match connect(&end, &address) {
        Ok(()) => listener_of(&UnixStream::from(end))
            .map_or(Listens::Unknown, |process| Listens::Process(process.number)),
        // A socket file nobody listens at any more, or one that went away
        // in this moment.
        Err(rustix::io::Errno::CONNREFUSED | rustix::io::Errno::NOENT) => Listens::Nobody,
        Err(_) => Listens::Unknown,
    }
}

/// The same with the line of the parents of this program.
fn can_lift(
    socket: &Path,
    listener: Option<u32>,
    places: &[PathBuf],
    others: &[u32],
    line: &[u32],
) -> bool {
    let Some(listener) = listener else {
        return false;
    };
    if !lies_where_mimirs_do(socket, places) {
        return false;
    }
    let place_of = |process: u32| line.iter().position(|parent| *parent == process);
    // Above this program, and nobody who listens there further up. One that
    // is not above it is nobody's Mimir here, whoever else listens.
    place_of(listener).is_some_and(|own| {
        !others
            .iter()
            .filter_map(|other| place_of(*other))
            .any(|other| other > own)
    })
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

    fn of(number: u32) -> Process {
        let started = started_at(number).expect("it runs");
        Process { number, started }
    }

    /// Finding L6 of the review of `bd596304..f0f1eb83`. The production change
    /// this fails for: a number that was given again passing for the process
    /// that had it, or another field being read for the start.
    #[test]
    fn a_process_is_its_number_and_its_start() {
        let mut later = std::process::Command::new("/bin/sleep");
        std::thread::sleep(std::time::Duration::from_millis(30));
        let mut later = later.arg("30").spawn().expect("a process");
        let (own, its) = (of(std::process::id()), of(later.id()));
        let _ = later.kill();
        let _ = later.wait();
        assert!(own.started < its.started, "{own:?} {its:?}");
        let again = Process {
            number: own.number,
            ..its
        };
        assert_ne!(own, again);
    }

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

    /// The production change this fails for: a yes for a held call counting
    /// from a socket that lies nowhere a Mimir makes one, from nobody, from a
    /// listener with another one above it, or from one that is not above
    /// this program while another one is.
    #[test]
    fn a_yes_counts_from_the_outermost_listener_in_mimirs_place() {
        let place = tempfile::tempdir().unwrap();
        let directory = place.path().join("mimir-rs");
        std::fs::create_dir(&directory).unwrap();
        let socket = directory.join("hook.sock");
        let places = [place.path().to_owned()];
        // A line of parents that is made up: 10 started this program, 20
        // started 10, 30 started 20.
        let line = [10, 20, 30];
        let can = |socket: &Path, listener, others: &[u32]| {
            can_lift(socket, listener, &places, others, &line)
        };
        // Above, and the outermost of those that listen.
        assert!(can(&socket, Some(20), &[]));
        assert!(can(&socket, Some(20), &[10]));
        assert!(!can(&socket, Some(20), &[30]));
        assert!(can(&socket, Some(30), &[10, 20]));
        // One that is not in the line changes nothing for one that is.
        assert!(can(&socket, Some(20), &[99]));
        // Not above (a session of tmux, or whoever took the socket's
        // place): never, whoever else listens (finding H1).
        assert!(!can(&socket, Some(99), &[]));
        assert!(!can(&socket, Some(99), &[98]));
        assert!(!can(&socket, Some(99), &[10]));
        // Nobody the kernel names.
        assert!(!can(&socket, None, &[]));
        // Elsewhere, or under another name.
        assert!(!can(&place.path().join("hook.sock"), Some(20), &[]));
        assert!(!can(&directory.join("other.sock"), Some(20), &[]));
        let elsewhere = tempfile::tempdir().unwrap();
        let forged = elsewhere.path().join("mimir-rs");
        std::fs::create_dir(&forged).unwrap();
        assert!(!can(&forged.join("hook.sock"), Some(20), &[]));
    }

    /// The production change this fails for: a socket somebody may listen at
    /// counting as "nobody there" for the look at who is further up, or a
    /// directory of a Mimir that is not running keeping every call from
    /// being held.
    #[test]
    fn who_listens_beside_is_told_or_not_known() {
        let place = tempfile::tempdir().unwrap();
        // No such file: certainly nobody.
        assert!(matches!(
            who_listens(&place.path().join("hook.sock")),
            Listens::Nobody
        ));
        // A socket somebody listens at: that process.
        let socket = place.path().join("a.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        assert!(matches!(who_listens(&socket), Listens::Process(own) if own == std::process::id()));
        // The file of a listener that is gone refuses: nobody.
        drop(listener);
        assert!(matches!(who_listens(&socket), Listens::Nobody));
        // At a file that is no socket nobody listens either: it refuses.
        let file = place.path().join("file");
        std::fs::write(&file, b"").unwrap();
        assert!(matches!(who_listens(&file), Listens::Nobody));
        let directory = place.path().join("mimir-rs");
        std::fs::create_dir(&directory).unwrap();
        let named = directory.join("hook.sock");
        let places = [place.path().to_owned()];
        let parent = *parents().first().expect("a parent");
        assert_eq!(
            proven_above(&named, Some(of(parent)), &places, &[]),
            Some(of(parent))
        );
        // One beside it that is no parent changes nothing.
        let beside = place.path().join("b.sock");
        let _other = UnixListener::bind(&beside).unwrap();
        assert_eq!(
            proven_above(&named, Some(of(parent)), &places, &[file, beside]),
            Some(of(parent))
        );
        assert_eq!(proven_above(&named, None, &places, &[]), None);
        // This program listens nowhere above itself.
        let own = std::process::id();
        assert_eq!(proven_above(&named, Some(of(own)), &places, &[]), None);
    }

    /// The production change this fails for: another process than the one
    /// that listens being told.
    #[test]
    fn the_kernel_says_who_listens() {
        let place = tempfile::tempdir().unwrap();
        let socket = place.path().join("hook.sock");
        let _listener = UnixListener::bind(&socket).unwrap();
        let stream = UnixStream::connect(&socket).unwrap();
        assert_eq!(listener_of(&stream), Some(of(std::process::id())));
        assert_eq!(parent_of(std::process::id()), parents().first().copied());
    }
}
