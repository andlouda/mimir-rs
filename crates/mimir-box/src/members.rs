//! Which processes and which sockets are of this box, by the word of the
//! kernel (`docs/SPEC.md`, "Die Wache am Ort des Zugriffs"). Asked in the
//! outer process, whose `/proc` is that of the machine.
//!
//! A process is of the box where it stands in the process namespace of the
//! box, or in one that a process of the box made below it (a sandbox inside
//! the box). Whatever cannot be told is not of the box.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use rustix::fs::FileType;

use crate::sys;

/// The most processes that are walked up from one in a namespace of its own.
/// The first process of such a namespace takes in whoever loses its parent,
/// so the way out of one is as long as its forks are deep.
const MOST_ABOVE: usize = 256;
/// Of how many sockets it is noted where they were found.
const MOST_NOTED: usize = 256;

/// The processes of the box.
pub(crate) struct Members {
    /// The process namespace of the box, as the system names it.
    space: OsString,
    /// Where a socket was found last: the process, and its number there.
    seen: Mutex<HashMap<u64, (u32, i32)>>,
}

impl Members {
    /// Of the box whose first process runs under this number here.
    pub(crate) fn of(first: u32) -> io::Result<Self> {
        let space = std::fs::read_link(format!("/proc/{first}/ns/pid"))?.into_os_string();
        Ok(Self {
            space,
            seen: Mutex::default(),
        })
    }

    /// Of a box no process stands in, for the tests of what is refused.
    #[cfg(test)]
    pub(crate) fn nobody() -> Self {
        Self {
            space: OsString::from("pid:[1]"),
            seen: Mutex::default(),
        }
    }

    /// Whether the process with this number is one of the box.
    ///
    /// The outer process may look into the processes of its box and into no
    /// other (`user_namespaces(7)`): one that is not of the box fails at the
    /// first question. A parent never started after its child: where it seems
    /// so, the number was given again between two looks.
    pub(crate) fn has(&self, process: u32) -> bool {
        let mut at = process;
        let mut younger = u64::MAX;
        for _ in 0..MOST_ABOVE {
            let Ok(space) = std::fs::read_link(format!("/proc/{at}/ns/pid")) else {
                return false;
            };
            let Some((parent, started)) = parent_and_start(at) else {
                return false;
            };
            if started > younger {
                return false;
            }
            if space.as_os_str() == self.space {
                return true;
            }
            if parent <= 1 {
                return false;
            }
            younger = started;
            at = parent;
        }
        false
    }

    /// Whether who listens where this socket is connected is a process of the
    /// box that still runs: the kernel hands out a handle on the process that
    /// began to listen, which stays that process whatever happens to its
    /// number. A kernel without that (before 6.5), or a process that is gone,
    /// says no.
    pub(crate) fn listen_at(&self, connected: BorrowedFd<'_>) -> bool {
        let Ok(handle) = sys::listener_of(connected) else {
            return false;
        };
        let number = said_of(handle.as_fd(), "Pid:").and_then(|number| number.parse::<u32>().ok());
        let Some(number) = number.filter(|number| *number != 0) else {
            return false;
        };
        // Asked last: the number named this process all the while.
        self.has(number) && sys::reach(handle.as_fd(), 0)
    }

    /// A second descriptor of the socket with this number, where a process of
    /// the box has it open; `None` where none does.
    ///
    /// The processes of the box are walked for it once. Where it was found is
    /// noted and looked at first the next time: not believed, but taken from
    /// there again and compared, so that a note that is out of date finds
    /// nothing and never the wrong one.
    pub(crate) fn take(&self, socket: u64) -> Option<OwnedFd> {
        let noted = self.seen().get(&socket).copied();
        if let Some((process, number)) = noted {
            if let Some(taken) = self.take_from(process, number, socket) {
                return Some(taken);
            }
            self.seen().remove(&socket);
        }
        for entry in std::fs::read_dir("/proc").ok()?.flatten() {
            let name = entry.file_name();
            let Some(process) = name.to_str().and_then(|name| name.parse().ok()) else {
                continue;
            };
            if !self.has(process) {
                continue;
            }
            let Some(number) = number_of(&entry.path(), socket) else {
                continue;
            };
            if let Some(taken) = self.take_from(process, number, socket) {
                let mut seen = self.seen();
                if seen.len() >= MOST_NOTED {
                    seen.clear();
                }
                seen.insert(socket, (process, number));
                return Some(taken);
            }
        }
        None
    }

    /// What a process of the box has open under this number, if it is this
    /// socket.
    fn take_from(&self, process: u32, number: i32, socket: u64) -> Option<OwnedFd> {
        // The handle first: it stays this process, whatever happens to its
        // number while it is looked at.
        let handle = sys::handle_of(process).ok()?;
        if !self.has(process) || !sys::reach(handle.as_fd(), 0) {
            return None;
        }
        let taken = sys::descriptor_of(handle.as_fd(), number).ok()?;
        (number_of_socket(taken.as_fd()) == Some(socket)).then_some(taken)
    }

    fn seen(&self) -> MutexGuard<'_, HashMap<u64, (u32, i32)>> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Under which number the process with this directory in `/proc` has the
/// socket open. One that has ended has nothing open.
fn number_of(process: &Path, socket: u64) -> Option<i32> {
    let wanted = format!("socket:[{socket}]");
    let open = std::fs::read_dir(process.join("fd")).ok()?;
    let mut open = open.flatten();
    open.find_map(|one| {
        let what = std::fs::read_link(one.path()).ok()?;
        if what.as_os_str() != wanted.as_str() {
            return None;
        }
        one.file_name().to_str()?.parse().ok()
    })
}

/// The number of a socket, as the lists of the system have it. `None` for
/// what is no socket.
pub(crate) fn number_of_socket(socket: BorrowedFd<'_>) -> Option<u64> {
    let about = rustix::fs::fstat(socket).ok()?;
    let is_one = FileType::from_raw_mode(about.st_mode) == FileType::Socket;
    is_one.then_some(about.st_ino)
}

/// What stands behind this word in what the system says line by line.
pub(crate) fn said_in<'a>(status: &'a str, word: &str) -> Option<&'a str> {
    Some(
        status
            .lines()
            .find_map(|line| line.strip_prefix(word))?
            .trim(),
    )
}

/// What the system says of a descriptor of this process behind this word
/// (`/proc/self/fdinfo`).
pub(crate) fn said_of(descriptor: BorrowedFd<'_>, word: &str) -> Option<String> {
    let about = format!("/proc/self/fdinfo/{}", descriptor.as_raw_fd());
    let about = std::fs::read_to_string(about).ok()?;
    said_in(&about, word).map(str::to_owned)
}

/// The parent of a process and when it started.
fn parent_and_start(process: u32) -> Option<(u32, u64)> {
    let line = std::fs::read(format!("/proc/{process}/stat")).ok()?;
    parent_and_start_in(&String::from_utf8_lossy(&line))
}

/// The same, read from a line of `stat`: fields 4 and 22. The name of the
/// program, field 2, stands in brackets and may hold anything; the state
/// behind it is field 3.
pub(crate) fn parent_and_start_in(line: &str) -> Option<(u32, u64)> {
    let mut behind = line.rsplit_once(')')?.1.split_whitespace();
    let parent = behind.nth(4 - 3)?.parse().ok()?;
    let started = behind.nth(22 - 5)?.parse().ok()?;
    Some((parent, started))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fails if a field is counted wrongly, or if a program's name can write
    /// a line of its own.
    #[test]
    fn the_parent_and_the_start_are_read_behind_a_name_that_may_hold_anything() {
        let rest = "S 7 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 777 20 21";
        for name in ["sh", "a) S 9 (b", ") ("] {
            let line = format!("40 ({name}) {rest}");
            assert_eq!(parent_and_start_in(&line), Some((7, 777)), "{name}");
        }
        assert_eq!(parent_and_start_in("40 (sh) S 7 2 3"), None);
        assert_eq!(parent_and_start_in("40 sh S"), None);
    }

    /// Fails if a process counts as one of a box it does not stand in: this
    /// one stands in the namespace of the machine, and so does its parent.
    #[test]
    fn a_process_of_the_machine_is_of_no_box() {
        let me = std::process::id();
        let mine = Members::of(me).expect("this process");
        assert!(mine.has(me));
        let another = Members::nobody();
        assert!(!another.has(me));
        assert!(!another.has(u32::MAX));
    }

    /// Fails if a socket is not found where a process of the box has it open,
    /// if a note of where it was is believed after it was closed and another
    /// one has its number there, or if a socket counts that only a process
    /// outside has open.
    #[test]
    fn a_socket_is_taken_from_whoever_of_the_box_has_it_open_now() {
        use std::os::unix::net::UnixStream;
        let mine = Members::of(std::process::id()).expect("this process");
        let (socket, _other) = UnixStream::pair().expect("a pair");
        let number = number_of_socket(socket.as_fd()).expect("a socket");
        for _ in 0..2 {
            let taken = mine.take(number).expect("it is open here");
            assert_eq!(number_of_socket(taken.as_fd()), Some(number));
        }
        assert!(Members::nobody().take(number).is_none());
        // A note that is wrong finds nothing by itself.
        let (another, _end) = UnixStream::pair().expect("a pair");
        let place = (std::process::id(), another.as_raw_fd());
        mine.seen().insert(number, place);
        let taken = mine.take(number).expect("found again");
        assert_eq!(number_of_socket(taken.as_fd()), Some(number));
        drop((taken, socket));
        assert!(mine.take(number).is_none());
    }

    /// Fails if a word of what the system says of a descriptor is read
    /// wrongly: by it the guard knows which mount a file lies on.
    #[test]
    fn what_the_system_says_of_a_descriptor_is_read_by_its_word() {
        let file = std::fs::File::open("/").expect("the root");
        let mount = said_of(file.as_fd(), "mnt_id:").expect("a mount");
        assert!(mount.parse::<u64>().is_ok(), "{mount}");
        assert_eq!(said_of(file.as_fd(), "Pid:"), None);
    }
}
