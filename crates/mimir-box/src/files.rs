//! Sockets with a name in the file system (`docs/SPEC.md`, "Die Wache am Ort
//! des Zugriffs"): which of them a program in the box may reach.
//!
//! **No name decides.** Every directory above a name can be renamed and any
//! socket of the user's can get a second name, from inside the box as well
//! (finding H2 of the review of 30 December 2026). So a name is opened once,
//! as the program sees it, and everything after that is asked of the file
//! that is held:
//!
//! 1. It is a socket that was let in: the very file that was let in when the
//!    box was made, or one that lies now in a directory that was let in for
//!    the sockets in it and in which no program in a box can make anything
//!    ([`crate::plan::Plan::answers`]).
//! 2. It lies on a mount that is the box's own (its `/tmp`, its `/dev/shm`,
//!    its directory of the login): the kernel neither renames nor links a
//!    file from one mount to another, so a program of this box made it.
//! 3. Otherwise the outer process connects a socket **of its own** to it and
//!    asks the kernel who is there (finding H1: the socket of the program was
//!    connected first and judged afterwards, and it could write in between).
//!    A process of the box; or a listener that was bound to one of the names
//!    that are allowed by name ([`Named`]). The name a socket was bound to
//!    is the kernel's to keep: it does not change with the file.
//!
//! A socket is bound to its file once and for all, so what was found out
//! about a file holds for as long as the file is held.

use std::collections::VecDeque;
use std::io;
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use rustix::fs::{FileType, Mode, OFlags, ResolveFlags};

use crate::members::{said_of, Members};
use crate::plan::{Laid, Named};
use crate::reach::Verdict;
use crate::sys;
use crate::walls::identity;

/// How deep a directory that was let in is looked through for a socket, and
/// how many entries at most.
const DEPTH: usize = 3;
const MOST_ENTRIES: usize = 4096;
/// How many sockets are held of which it is known that a program of the box
/// may reach them.
const MOST_KNOWN: usize = 64;
/// What is opened to be looked at and not to be read.
const ONLY_LOOK: OFlags = OFlags::PATH.union(OFlags::CLOEXEC);

/// Something that was let in, held since the box was made.
struct Held {
    file: OwnedFd,
    which: (u64, u64),
    kind: FileType,
    /// A directory whose sockets are let in with it, and in which nothing
    /// can be made or replaced from inside a box.
    answers: bool,
}

/// What the guard knows of the files of its box.
pub(crate) struct Files {
    let_in: Vec<Held>,
    /// The mounts that are the box's own, as the system numbers them.
    own: Vec<String>,
    by_name: Vec<Named>,
    /// The sockets that were asked about already and may be reached. Held,
    /// so that no other file gets their number.
    known: Mutex<VecDeque<Known>>,
}

/// A socket that may be reached, held, and its device and number.
type Known = (Arc<OwnedFd>, (u64, u64));

impl Files {
    /// Of the box whose first process runs under this number here, before it
    /// has started anything. `laid` is what the walls have laid.
    pub(crate) fn of(first: u32, laid: Laid, by_name: Vec<Named>) -> io::Result<Self> {
        let root = root_of(first)?;
        let mut own = Vec::new();
        for (path, which) in &laid.own {
            // As the box sees it: its mounts are a copy with numbers of their
            // own. One that is not found is not the box's: stricter.
            let Ok(place) = open_in(&root, path.strip_prefix("/").unwrap_or(path)) else {
                continue;
            };
            if identity(&place)? == *which {
                own.extend(said_of(place.as_fd(), "mnt_id:"));
            }
        }
        let let_in = laid
            .let_in
            .into_iter()
            .map(|(file, answers)| {
                Ok(Held {
                    which: identity(&file)?,
                    kind: kind_of(&file)?,
                    file,
                    answers,
                })
            })
            .collect::<io::Result<_>>()?;
        Ok(Self {
            let_in,
            own,
            by_name,
            known: Mutex::default(),
        })
    }

    /// Judges a name in the file system. `asker` is the thread that named it,
    /// `kind` that of its socket; `connects` is false for a call that sends.
    pub(crate) fn judge(
        &self,
        name: &Path,
        kind: i32,
        asker: u32,
        connects: bool,
        members: &Members,
    ) -> Verdict {
        let seen = open_as_seen(name, asker).and_then(|opened| {
            let which = identity(&opened)?;
            Ok((kind_of(&opened)?, which, opened))
        });
        let (what, which, opened) = match seen {
            Ok(seen) => seen,
            Err(error) => return Verdict::No(error.raw_os_error().unwrap_or(libc::EACCES)),
        };
        if what != FileType::Socket {
            return Verdict::No(libc::ECONNREFUSED);
        }
        let file = Arc::new(opened);
        if self.lets_in(which) {
            return Verdict::Through { file, let_in: true };
        }
        let through = Verdict::Through {
            file: Arc::clone(&file),
            let_in: false,
        };
        let mount = said_of(file.as_fd(), "mnt_id:");
        if mount.is_some_and(|mount| self.own.contains(&mount)) || self.knows(which) {
            return through;
        }
        // Only a connection says who listens, so only for what makes one.
        if !connects || !matches!(kind, libc::SOCK_STREAM | libc::SOCK_SEQPACKET) {
            return Verdict::No(libc::EACCES);
        }
        match self.asked(&file, kind, members) {
            Ok(true) => {
                self.keep(file, which);
                through
            }
            Ok(false) => Verdict::No(libc::EACCES),
            // The line of those that wait there is full.
            Err(error) if error.raw_os_error() == Some(libc::EAGAIN) => Verdict::Later,
            Err(error) => Verdict::No(error.raw_os_error().unwrap_or(libc::EACCES)),
        }
    }

    /// Connects a socket of this process's own through the file and asks who
    /// is there. Whoever listens sees a connection that ends without a byte;
    /// the socket of the program was not touched.
    fn asked(&self, file: &OwnedFd, kind: i32, members: &Members) -> io::Result<bool> {
        let own = sys::new_socket(libc::AF_UNIX, kind)?;
        sys::connect_to(own.as_fd(), &address_through(file))?;
        if members.listen_at(own.as_fd()) {
            return Ok(true);
        }
        let name = sys::others_name(own.as_fd())?;
        Ok(self.by_name.iter().any(|allowed| is_named(&name, allowed)))
    }

    fn knows(&self, which: (u64, u64)) -> bool {
        let known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        known.iter().any(|(_, one)| *one == which)
    }

    fn keep(&self, file: Arc<OwnedFd>, which: (u64, u64)) {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        if known.len() >= MOST_KNOWN {
            known.pop_front();
        }
        known.push_back((file, which));
    }

    /// Whether this is one of the sockets that were let in. In a directory
    /// they are looked for now, beneath the one that is held: a service that
    /// was started again has a new file there.
    fn lets_in(&self, which: (u64, u64)) -> bool {
        let mut left = MOST_ENTRIES;
        self.let_in.iter().any(|held| {
            held.which == which
                || (held.kind == FileType::Directory
                    && held.answers
                    && lies_below(&held.file, which, DEPTH, &mut left))
        })
    }
}

/// Whether this file lies in the directory that is held, or in one of those
/// in it. No link is followed.
fn lies_below(directory: &OwnedFd, which: (u64, u64), deeper: usize, left: &mut usize) -> bool {
    let Ok(entries) = std::fs::read_dir(format!("/proc/self/fd/{}", directory.as_raw_fd())) else {
        return false;
    };
    for entry in entries.flatten() {
        if *left == 0 {
            return false;
        }
        *left -= 1;
        let flags = ONLY_LOOK | OFlags::NOFOLLOW;
        let Ok(one) = rustix::fs::openat(directory, entry.file_name(), flags, Mode::empty()) else {
            continue;
        };
        if identity(&one).is_ok_and(|this| this == which) {
            return true;
        }
        let goes_on = deeper > 1 && kind_of(&one).is_ok_and(|kind| kind == FileType::Directory);
        if goes_on && lies_below(&one, which, deeper - 1, left) {
            return true;
        }
    }
    false
}

/// Whether the name a socket was bound to, as the kernel gives it (two bytes
/// for the kind, the path, and maybe a byte 0), is this allowed one. Compared
/// sign by sign: another way to write the same place is another name.
pub(crate) fn is_named(address: &[u8], allowed: &Named) -> bool {
    let path = address.get(2..).unwrap_or_default();
    let path = path.split(|byte| *byte == 0).next().unwrap_or_default();
    let wanted = allowed.name.as_os_str().as_bytes();
    let Some(rest) = path.strip_prefix(wanted) else {
        return false;
    };
    // A name that is no file begins with a byte 0: nothing is left of it.
    !path.is_empty() && (rest.is_empty() || (allowed.begins && !rest.contains(&b'/')))
}

fn kind_of(file: &OwnedFd) -> io::Result<FileType> {
    Ok(FileType::from_raw_mode(rustix::fs::fstat(file)?.st_mode))
}

/// The root directory as a process or a thread has it.
fn root_of(process: u32) -> io::Result<OwnedFd> {
    let root = format!("/proc/{process}/root");
    let opened = rustix::fs::open(root, ONLY_LOOK | OFlags::DIRECTORY, Mode::empty())?;
    Ok(opened)
}

/// Opens what is below a root, with that as the root for every link on the
/// way. No link of `/proc` that leads into another process is followed.
fn open_in(root: &OwnedFd, below: &Path) -> io::Result<OwnedFd> {
    let within = ResolveFlags::IN_ROOT | ResolveFlags::NO_MAGICLINKS;
    Ok(rustix::fs::openat2(
        root,
        below,
        ONLY_LOOK,
        Mode::empty(),
        within,
    )?)
}

/// Opens a name as the thread that named it sees it, without reading what
/// is there: from its root for a whole name, from where it stands for
/// another.
fn open_as_seen(name: &Path, asker: u32) -> io::Result<OwnedFd> {
    match name.strip_prefix("/") {
        Ok(below) if below.as_os_str().is_empty() => root_of(asker),
        Ok(below) => open_in(&root_of(asker)?, below),
        Err(_) => {
            // A link on the way that names a whole path begins at the root of
            // this process, which has the same walls. Where the asker has
            // made itself another root it may find another file or none; the
            // one that is found is the one that is judged.
            let from = format!("/proc/{asker}/cwd");
            let from = rustix::fs::open(from, ONLY_LOOK | OFlags::DIRECTORY, Mode::empty())?;
            let beneath = ResolveFlags::NO_MAGICLINKS;
            Ok(rustix::fs::openat2(
                &from,
                name,
                ONLY_LOOK,
                Mode::empty(),
                beneath,
            )?)
        }
    }
}

/// The address that leads to exactly the file that is held open.
pub(crate) fn address_through(file: &OwnedFd) -> Vec<u8> {
    let mut address = (libc::AF_UNIX as u16).to_ne_bytes().to_vec();
    address.extend(format!("/proc/self/fd/{}", file.as_raw_fd()).bytes());
    address.push(0);
    address
}

#[cfg(test)]
#[path = "files_tests.rs"]
mod tests;
