//! Every `unsafe` of Mimir, in one file (`docs/BLOCKED.md`, "Laufzeit eines
//! Panes: Entscheidungen beim Bau"). Each block says why it is sound, and
//! what leaves this file is safe to call.
//!
//! Three things need it: leaving the namespaces of the process that started
//! us, doing something in a child between `fork` and `exec`, and reading
//! signals from a file descriptor instead of in a handler.

#![allow(unsafe_code)]

use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command};

use rustix::io::{Errno, FdFlags};
use rustix::process::Signal;
use rustix::thread::UnshareFlags;

/// Leaves the user, mount, process and IPC namespace of whoever started this
/// process. The process itself keeps its number outside; its next child is
/// the first process of the new process namespace. System V shared memory,
/// semaphores and message queues are the box's own from here on.
///
/// The kernel refuses it (`EINVAL`) to a process with more than one thread.
pub(crate) fn leave_the_namespaces() -> io::Result<()> {
    let flags =
        UnshareFlags::NEWUSER | UnshareFlags::NEWNS | UnshareFlags::NEWPID | UnshareFlags::NEWIPC;
    // SAFETY: the function is `unsafe` because of `UnshareFlags::FILES`,
    // which would give one thread a table of descriptors of its own. That
    // flag is not among these.
    unsafe { rustix::thread::unshare_unsafe(flags) }?;
    Ok(())
}

/// Gives this process a copy of the mounts it sees, which it can change
/// alone. A system call and nothing else.
pub(crate) fn leave_the_mounts() -> Result<(), Errno> {
    // SAFETY: as above: `UnshareFlags::FILES` is not among the flags.
    unsafe { rustix::thread::unshare_unsafe(UnshareFlags::NEWNS) }
}

/// Marks every open descriptor but the standard three as closed on `exec`:
/// what whoever started us left open does not get into the box.
pub(crate) fn hand_on_no_descriptor() -> io::Result<()> {
    let mut open = Vec::new();
    for entry in std::fs::read_dir("/proc/self/fd")? {
        let name = entry?.file_name();
        if let Some(number) = name.to_str().and_then(|name| name.parse::<i32>().ok()) {
            open.push(number);
        }
    }
    for number in open.into_iter().filter(|number| *number > 2) {
        // SAFETY: the number is not -1, and the borrow ends with this
        // statement. The descriptor may be closed already (the one the
        // directory was read through is): the call then says `EBADF`, and
        // nothing was touched, because this process has one thread and
        // nobody opens another one under the number in between.
        let descriptor = unsafe { BorrowedFd::borrow_raw(number) };
        match rustix::io::fcntl_setfd(descriptor, FdFlags::CLOEXEC) {
            Ok(()) | Err(Errno::BADF) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

/// Starts `command`, with `before` done in the child just before it becomes
/// the program.
///
/// `before` may make system calls and nothing else: no lock, no allocation.
/// Both callers are in this crate, and both run in a process with one
/// thread, where a child of `fork` could do more; it is kept to that all the
/// same.
fn start_with(
    command: &mut Command,
    before: impl FnMut() -> io::Result<()> + Send + Sync + 'static,
) -> io::Result<Child> {
    // SAFETY: between `fork` and `exec` only what is safe in a signal
    // handler may run if other threads could hold a lock. There is no other
    // thread in this process (`leave_the_namespaces` would have failed, and
    // the first process inside starts none), and `before` only makes system
    // calls. It owns or copies what it uses, so nothing it refers to is gone.
    unsafe { command.pre_exec(before) };
    command.spawn()
}

/// Starts the first process inside the box. `enter` is done in it before it
/// becomes the program: there it still has the rights over the new
/// namespaces, and afterwards no more.
pub(crate) fn start_first(
    command: &mut Command,
    enter: fn() -> Result<(), (u8, Errno)>,
    told: OwnedFd,
) -> io::Result<Child> {
    start_with(command, move || {
        enter().map_err(|(step, error)| {
            // Which step it was: the error alone goes to the parent by
            // itself. One byte into an empty pipe does not wait.
            let _ = rustix::io::write(&told, &[step]);
            io::Error::from(error)
        })
    })
}

/// Starts the program of the pane: in a session of its own, with its
/// standard input as the controlling terminal, and with no signal held back.
/// `heard` are answered as from the start: whoever started Mimir may have had
/// them ignored (a script does, for what it puts into the background), which a
/// program inherits, and `Ctrl-C` would do nothing in it.
pub(crate) fn start_on_its_terminal(
    command: &mut Command,
    heard: &'static [Signal],
) -> io::Result<Child> {
    start_with(command, move || {
        for signal in heard {
            // SAFETY: only a system call, and no handler is set: it puts back
            // what the kernel does with the signal by itself.
            if unsafe { libc::signal(signal.as_raw(), libc::SIG_DFL) } == libc::SIG_ERR {
                return Err(io::Error::last_os_error());
            }
        }
        rustix::process::setsid()?;
        // SAFETY: descriptor 0 is open here: `Command` has put the standard
        // input of the child there before this runs. The borrow ends with
        // the call.
        let terminal = unsafe { BorrowedFd::borrow_raw(0) };
        rustix::process::ioctl_tiocsctty(terminal)?;
        hold_back(&[], libc::SIG_SETMASK)
    })
}

/// Signals that are read from a descriptor and call no handler.
pub(crate) struct Signals(OwnedFd);

impl Signals {
    /// Holds these signals back for this process and gives the descriptor
    /// they are read from. A child inherits that they are held back;
    /// [`start_on_its_terminal`] undoes it.
    pub(crate) fn instead_of_handlers(which: &[Signal]) -> io::Result<Self> {
        hold_back(which, libc::SIG_BLOCK)?;
        let set = set_of(which);
        // SAFETY: `set` is a set that was made whole by `set_of` and lives
        // through the call; -1 asks for a new descriptor.
        let descriptor =
            unsafe { libc::signalfd(-1, &set, libc::SFD_CLOEXEC | libc::SFD_NONBLOCK) };
        if descriptor < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the kernel just made this descriptor for us, and nobody
        // else knows it.
        Ok(Self(unsafe { OwnedFd::from_raw_fd(descriptor) }))
    }

    /// The number of the next signal that has come, if one has.
    pub(crate) fn next(&self) -> io::Result<Option<i32>> {
        // The kernel writes whole records of this size; the number of the
        // signal is the first field of one.
        let mut record = [0_u8; std::mem::size_of::<libc::signalfd_siginfo>()];
        loop {
            match rustix::io::read(&self.0, &mut record) {
                Ok(read) if read == record.len() => {
                    let number = [record[0], record[1], record[2], record[3]];
                    return Ok(i32::try_from(u32::from_ne_bytes(number)).ok());
                }
                Ok(_) | Err(Errno::AGAIN) => return Ok(None),
                Err(Errno::INTR) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
}

impl AsFd for Signals {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

/// A set of these signals.
fn set_of(which: &[Signal]) -> libc::sigset_t {
    let mut set = MaybeUninit::<libc::sigset_t>::uninit();
    // SAFETY: `sigemptyset` writes the whole set and cannot fail with a
    // valid pointer; `sigaddset` changes a set that is whole by then, and
    // refuses a number that is no signal without touching anything.
    unsafe {
        libc::sigemptyset(set.as_mut_ptr());
        for signal in which {
            libc::sigaddset(set.as_mut_ptr(), signal.as_raw());
        }
        set.assume_init()
    }
}

/// Changes which signals are held back. Only system calls, so it may run
/// between `fork` and `exec`.
fn hold_back(which: &[Signal], how: libc::c_int) -> io::Result<()> {
    let set = set_of(which);
    // SAFETY: `set` is whole and lives through the call; the old set is not
    // asked for. This process has one thread, for which `sigprocmask` is
    // defined.
    if unsafe { libc::sigprocmask(how, &set, std::ptr::null_mut()) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}
