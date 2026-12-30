//! Which processes and which sockets are of this box, by the word of the
//! kernel (`docs/SPEC.md`, "Die Wache am Ort des Zugriffs"). Asked in the
//! outer process, whose `/proc` is that of the machine.
//!
//! A process is of the box where it stands in the process namespace of the
//! box, or in one that a process of the box made below it (a sandbox inside
//! the box). Whatever cannot be told is not of the box.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::path::Path;

use crate::sys;

/// The most processes that are walked up from one in a namespace of its own.
/// The first process of such a namespace takes in whoever loses its parent,
/// so the way out of one is as long as its forks are deep.
const MOST_ABOVE: usize = 256;

/// The processes of the box.
pub(crate) struct Members {
    /// The process namespace of the box, as the system names it.
    space: OsString,
}

impl Members {
    /// Of the box whose first process runs under this number here.
    pub(crate) fn of(first: u32) -> io::Result<Self> {
        let space = std::fs::read_link(format!("/proc/{first}/ns/pid"))?.into_os_string();
        Ok(Self { space })
    }

    /// Of a box no process stands in, for the tests of what is refused.
    #[cfg(test)]
    pub(crate) fn nobody() -> Self {
        Self {
            space: OsString::from("pid:[1]"),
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

    /// The sockets the processes of the box hold, by their numbers.
    pub(crate) fn sockets(&self) -> io::Result<HashSet<u64>> {
        let mut held = HashSet::new();
        for process in std::fs::read_dir("/proc")? {
            let process = process?.path();
            let number = process
                .file_name()
                .and_then(OsStr::to_str)
                .and_then(|name| name.parse::<u32>().ok());
            if number.is_some_and(|number| self.has(number)) {
                sockets_of(&process, &mut held);
            }
        }
        Ok(held)
    }
}

/// Adds the sockets of the process with this directory in `/proc`. One that
/// has ended holds nothing.
fn sockets_of(process: &Path, held: &mut HashSet<u64>) {
    let Ok(open) = std::fs::read_dir(process.join("fd")) else {
        return;
    };
    for one in open.flatten() {
        let Ok(what) = std::fs::read_link(one.path()) else {
            continue;
        };
        let number = what
            .to_str()
            .and_then(|what| what.strip_prefix("socket:["))
            .and_then(|what| what.strip_suffix(']'))
            .and_then(|number| number.parse().ok());
        held.extend(number);
    }
}

/// What the system says of a descriptor of this process behind this word
/// (`/proc/self/fdinfo`).
pub(crate) fn said_of(descriptor: BorrowedFd<'_>, word: &str) -> Option<String> {
    let about = format!("/proc/self/fdinfo/{}", descriptor.as_raw_fd());
    let about = std::fs::read_to_string(about).ok()?;
    let said = about.lines().find_map(|line| line.strip_prefix(word))?;
    Some(said.trim().to_owned())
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
        assert!(another.sockets().expect("the processes").is_empty());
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
