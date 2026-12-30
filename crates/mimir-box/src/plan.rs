//! What a box is built of ([`Plan`]), and what of it the guard has to know
//! once the walls stand ([`Laid`]).

use std::io;
use std::os::fd::OwnedFd;
use std::path::PathBuf;

use rustix::fs::{Mode, OFlags};

use crate::walls::{identity, look_at};

/// Something of a place that is let in where the rest is not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LetIn {
    /// Its name from the place downwards, also over several directories. One
    /// that is not there, that is a link or that cannot be reached is passed
    /// over: then it is not there inside.
    pub name: PathBuf,
    /// Nothing in it can be made, replaced or removed. A socket still takes
    /// connections.
    pub read_only: bool,
}

/// A shared directory the box has for itself: an empty one, made in the same
/// place outside, and removed at the end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Own {
    pub path: PathBuf,
    pub let_in: Vec<LetIn>,
}

/// A place that is not to be seen inside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hide {
    /// A directory, a file or a socket. One that is not there is passed over.
    pub path: PathBuf,
    pub let_in: Vec<LetIn>,
    /// The empty directory that lies over it can be written into: it is the
    /// box's own, small, and gone with it.
    pub writable: bool,
    /// Links that are made in the empty directory: the name there, and what
    /// it names. Only for a directory. A link is followed inside the box, so
    /// it leads to nothing the box does not show.
    pub links: Vec<(PathBuf, PathBuf)>,
}

impl Hide {
    /// All of it.
    pub fn whole(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            let_in: Vec::new(),
            writable: false,
            links: Vec::new(),
        }
    }
}

/// Names a program outside may listen at and be reached, wherever its socket
/// lies: counted is the name the socket was **bound** to, which the kernel
/// keeps, and never the name it is found under (`crate::files`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    /// A whole path.
    pub name: PathBuf,
    /// Every name in the same directory that begins like this one.
    pub begins: bool,
}

/// What a box is built of, in the order it is done. Every path is whole.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Plan {
    pub own: Vec<Own>,
    /// Directories that cannot be moved away, the outer ones first.
    pub hold: Vec<PathBuf>,
    /// Files and directories nothing in the box changes.
    pub read_only: Vec<PathBuf>,
    pub hide: Vec<Hide>,
    /// Names at which a program may be listening that is not let in. Each is
    /// covered where a socket is there now, after everything above; one that
    /// lies in what is covered already is gone with it.
    pub sockets: Vec<PathBuf>,
    /// Who may be reached outside by the name it listens at.
    pub by_name: Vec<Named>,
    /// Directories that are let in for the sockets in them: whoever listens
    /// there now is reached, also a service that was started again. In every
    /// other directory that is let in a socket counts only by [`Plan::by_name`]
    /// (finding L4: what a service puts there later was let in with it).
    pub answers: Vec<PathBuf>,
}

/// What the walls have laid that the guard asks about, taken once they stand
/// and before anything runs inside.
#[derive(Default)]
pub(crate) struct Laid {
    /// What was let in, held as the box shows it, and whether a socket that
    /// lies in it is let in with it: only in a directory for that
    /// ([`Plan::answers`]) in which nothing can be made or replaced from
    /// inside.
    pub(crate) let_in: Vec<(OwnedFd, bool)>,
    /// The directories that are the box's own to write in, each on a mount of
    /// its own, and which directory it is.
    pub(crate) own: Vec<(PathBuf, (u64, u64))>,
}

/// The same while the walls are being laid.
#[derive(Default)]
pub(crate) struct Laying {
    /// Where something was let in, which file it is, and whether it is
    /// closed.
    pub(crate) let_in: Vec<(PathBuf, (u64, u64), bool)>,
    own: Vec<(PathBuf, (u64, u64))>,
}

impl Laying {
    /// Keeps that the box has this directory for itself, right after it was
    /// mounted.
    pub(crate) fn note_own(&mut self, path: &std::path::Path) -> io::Result<()> {
        if let Some(own) = look_at(path)? {
            self.own.push((path.to_owned(), identity(&own)?));
        }
        Ok(())
    }

    /// Opens what was let in as it is seen now. What another cover lies on by
    /// now is not let in. `answers` as in [`Plan::answers`].
    pub(crate) fn finished(self, answers: &[PathBuf]) -> io::Result<Laid> {
        let flags = OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mut let_in = Vec::new();
        for (path, which, closed) in self.let_in {
            let Ok(seen) = rustix::fs::open(&path, flags, Mode::empty()) else {
                continue;
            };
            if identity(&seen)? == which {
                let counts = closed && answers.iter().any(|one| path.starts_with(one));
                let_in.push((seen, counts));
            }
        }
        Ok(Laid {
            let_in,
            own: self.own,
        })
    }
}
