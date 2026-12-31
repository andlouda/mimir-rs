//! Gives a socket of a program its name in the file system in the program's
//! place (`docs/SPEC.md`, "Die Wache am Ort des Zugriffs", "Wo ein Programm
//! lauscht").
//!
//! `bind` is asked about because of the names that are no files. What the
//! guard was asked about it never lets through afterwards, for the program
//! could have changed the address since; so it makes this kind of name as
//! well. The kernel keeps the name exactly as it was written, and
//! `getsockname` and whoever connects are told it: it is therefore given
//! word for word, by a thread that stands where the one that asked stands:
//! with its root, its working directory and its mask for new files, and
//! without the rights the outer process has.

use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

use rustix::fs::{Mode, OFlags};
use rustix::thread::{CapabilitySet, CapabilitySets};

use crate::members::{said_in, said_of};
use crate::sys;
use crate::walls::identity;

/// Where a thread stands.
pub(crate) struct Stand {
    root: OwnedFd,
    directory: OwnedFd,
    /// What it takes away from the rights of a new file.
    mask: Mode,
}

impl Stand {
    /// Of the thread with this number. Whether it is still that thread is the
    /// caller's to ask, afterwards.
    pub(crate) fn of(thread: u32) -> io::Result<Self> {
        let status = std::fs::read_to_string(format!("/proc/{thread}/status"))?;
        let mask = mask_in(&status).ok_or(io::ErrorKind::InvalidData)?;
        let open = |what: &str| {
            let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC;
            rustix::fs::open(format!("/proc/{thread}/{what}"), flags, Mode::empty())
        };
        Ok(Self {
            root: open("root")?,
            directory: open("cwd")?,
            mask,
        })
    }

    /// Gives the socket this name from there. On a thread of its own, which
    /// ends with it: where it stood nobody stands afterwards.
    pub(crate) fn name(&self, socket: BorrowedFd<'_>, address: &[u8]) -> io::Result<()> {
        std::thread::scope(|scope| {
            let names = std::thread::Builder::new()
                .name("guard names".to_owned())
                .spawn_scoped(scope, || {
                    self.stand_there()?;
                    sys::name(socket, address)
                })?;
            names
                .join()
                .unwrap_or_else(|_| Err(io::Error::from_raw_os_error(libc::EACCES)))
        })
    }

    /// Puts the calling thread there, for good.
    fn stand_there(&self) -> io::Result<()> {
        sys::leave_the_place()?;
        // Where the root is the one of this process there is nothing to
        // change, and no right needed for it.
        if !is_the_same(&self.root, &own_root()?)? {
            rustix::process::fchdir(&self.root)?;
            rustix::process::chroot(".")?;
        }
        rustix::process::fchdir(&self.directory)?;
        rustix::process::umask(self.mask);
        // What this process may do beyond the program (write into a directory
        // it has closed, say) is not done for it. These are the rights of
        // this thread alone.
        let has = rustix::thread::capabilities(None)?;
        rustix::thread::set_capabilities(
            None,
            CapabilitySets {
                effective: CapabilitySet::empty(),
                ..has
            },
        )?;
        Ok(())
    }
}

fn own_root() -> io::Result<OwnedFd> {
    let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC;
    Ok(rustix::fs::open("/", flags, Mode::empty())?)
}

/// Whether two directories are the same one on the same mount.
fn is_the_same(one: &OwnedFd, other: &OwnedFd) -> io::Result<bool> {
    let mount = |of: &OwnedFd| said_of(of.as_fd(), "mnt_id:");
    Ok(identity(one)? == identity(other)? && mount(one).is_some() && mount(one) == mount(other))
}

/// The mask in what the system says of a thread (`Umask`, in octal).
fn mask_in(status: &str) -> Option<Mode> {
    let mask = u32::from_str_radix(said_in(status, "Umask:")?, 8).ok()?;
    Mode::from_bits(mask)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// Fails if the mask is read in another base, or a word that is none
    /// counts as "take nothing away".
    #[test]
    fn the_mask_of_a_thread_is_read_in_octal() {
        let read = |line: &str| mask_in(&format!("Name:\tx\n{line}\nState:\tR\n"));
        assert_eq!(read("Umask:\t0022"), Some(Mode::WGRP | Mode::WOTH));
        assert_eq!(read("Umask:\t0000"), Some(Mode::empty()));
        assert_eq!(read("Umask:\t0088"), None);
        assert_eq!(read("Other:\t0022"), None);
    }

    /// Fails if a socket gets another name than the one that was written, if
    /// it is made elsewhere than where the thread stands, or if this process
    /// stands elsewhere afterwards.
    #[test]
    fn a_name_is_given_word_for_word_from_where_the_thread_stands() {
        let name = format!("mimir-names-{}.sock", std::process::id());
        let before = std::env::current_dir().expect("a directory");
        let there = std::env::temp_dir().canonicalize().expect("a directory");
        let mut stand = Stand::of(std::process::id()).expect("this process");
        stand.directory = rustix::fs::open(&there, OFlags::PATH, Mode::empty()).expect("opened");
        stand.mask = Mode::from_bits_truncate(0o077);
        let mut address = (libc::AF_UNIX as u16).to_ne_bytes().to_vec();
        address.extend(name.as_bytes());
        address.push(0);
        let _ = std::fs::remove_file(there.join(&name));
        let socket = sys::new_socket(libc::AF_UNIX, libc::SOCK_STREAM).expect("a socket");
        stand.name(socket.as_fd(), &address).expect("named");
        let made = std::fs::symlink_metadata(there.join(&name)).expect("it is there");
        let _ = std::fs::remove_file(there.join(&name));
        assert_eq!(made.permissions().mode() & 0o077, 0);
        assert_eq!(sys::own_name(socket.as_fd()).expect("a name"), address);
        assert_eq!(std::env::current_dir().expect("a directory"), before);
        // A second name for one that has one is the kernel's to refuse.
        let again = stand.name(socket.as_fd(), &address).expect_err("refused");
        assert_eq!(again.raw_os_error(), Some(libc::EINVAL));
    }
}
