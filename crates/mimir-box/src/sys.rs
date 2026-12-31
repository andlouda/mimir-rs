//! Every `unsafe` of Mimir, in one file (`docs/BLOCKED.md`, "Laufzeit eines
//! Panes: Entscheidungen beim Bau"). Each block says why it is sound, and
//! what leaves this file is safe to call.
//!
//! Four things need it: leaving the namespaces of the process that started
//! us, doing something in a child between `fork` and `exec`, reading signals
//! from a file descriptor instead of in a handler, and the guard at the point
//! of reach (`crate::guard`): a filter over system calls, and doing such a
//! call in the place of whoever made it.

#![allow(unsafe_code)]

use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command};
use std::time::Duration;

use rustix::io::{Errno, FdFlags};
use rustix::process::Signal;
use rustix::thread::UnshareFlags;

/// Leaves the user, mount and IPC namespace of whoever started this process.
/// System V shared memory, semaphores and message queues are the box's own from
/// here on. The process namespace is left later ([`leave_the_numbers`]).
///
/// The kernel refuses it (`EINVAL`) to a process with more than one thread.
pub(crate) fn leave_the_namespaces() -> io::Result<()> {
    let flags = UnshareFlags::NEWUSER | UnshareFlags::NEWNS | UnshareFlags::NEWIPC;
    // SAFETY: the function is `unsafe` because of `UnshareFlags::FILES`,
    // which would give one thread a table of descriptors of its own. That
    // flag is not among these.
    unsafe { rustix::thread::unshare_unsafe(flags) }?;
    Ok(())
}

/// Leaves the process namespace: this process keeps its number outside, and the
/// next child of this thread is the first process of the new one.
///
/// It holds for the thread that calls, and that thread can begin no other one
/// afterwards: the kernel refuses a thread whose children would belong to
/// another process namespace than itself (`EINVAL`, `clone(2)`). So a thread
/// that is to begin more of them (`crate::guard::Stem`) is there before this.
pub(crate) fn leave_the_numbers() -> io::Result<()> {
    // SAFETY: as above: `UnshareFlags::FILES` is not among the flags.
    unsafe { rustix::thread::unshare_unsafe(UnshareFlags::NEWPID) }?;
    Ok(())
}

/// Gives this process a copy of the mounts it sees, which it can change
/// alone. A system call and nothing else.
pub(crate) fn leave_the_mounts() -> Result<(), Errno> {
    // SAFETY: as above: `UnshareFlags::FILES` is not among the flags.
    unsafe { rustix::thread::unshare_unsafe(UnshareFlags::NEWNS) }
}

/// Gives the thread that calls a root, a working directory and a mask for new
/// files of its own (`CLONE_FS`), which no other thread of this process has
/// with it any more. Allowed in a process with more than one thread.
pub(crate) fn leave_the_place() -> io::Result<()> {
    // SAFETY: as above: `UnshareFlags::FILES` is not among the flags.
    unsafe { rustix::thread::unshare_unsafe(UnshareFlags::FS) }?;
    Ok(())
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
/// Both callers are in this crate. The outer process has a second thread by
/// then, which waits for something to do (`crate::guard::Stem`).
fn start_with(
    command: &mut Command,
    before: impl FnMut() -> io::Result<()> + Send + Sync + 'static,
) -> io::Result<Child> {
    // SAFETY: between `fork` and `exec` only what is safe in a signal
    // handler may run where other threads could hold a lock, and `before`
    // makes system calls and nothing else. It owns or copies what it uses, so nothing it refers to is gone.
    unsafe { command.pre_exec(before) };
    command.spawn()
}

/// Starts the first process inside the box. `enter` is done in it before it
/// becomes the program: there it still has the rights over the new
/// namespaces, and afterwards only the one `enter` keeps for its hand
/// (`crate::walls::enter`, `crate::hand`).
///
/// `kept` stay open in it under their numbers: the two ends through which it
/// hands the guard over (`crate::guard`), and the end through which its hand
/// hears the outer process (`crate::hand`). Everything else this process has
/// open is closed there.
pub(crate) fn start_first(
    command: &mut Command,
    enter: fn() -> Result<(), (u8, Errno)>,
    told: OwnedFd,
    kept: Vec<OwnedFd>,
) -> io::Result<Child> {
    start_with(command, move || {
        for one in &kept {
            // Only a system call.
            rustix::io::fcntl_setfd(one, FdFlags::empty())?;
        }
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
    // asked for. The outer process has one thread here, for which
    // `sigprocmask` is defined. The first process inside has its hand beside
    // the thread that calls (`crate::hand`): there the call changes the
    // calling thread alone, as on every Linux (`sigprocmask(2)`, "C
    // library/kernel differences"), and the hand holds every signal back
    // itself.
    if unsafe { libc::sigprocmask(how, &set, std::ptr::null_mut()) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Holds every signal back for the thread that calls, and for no other: the
/// hand of a box (`crate::hand`) takes none, so that each one is read by the
/// first thread of its process.
pub(crate) fn hold_back_everything() -> io::Result<()> {
    let mut set = MaybeUninit::<libc::sigset_t>::uninit();
    // SAFETY: `sigfillset` writes the whole set and cannot fail with a valid
    // pointer; the set is whole by the second call and lives through it, and
    // the old one is not asked for. `pthread_sigmask` changes the calling
    // thread alone.
    let failed = unsafe {
        libc::sigfillset(set.as_mut_ptr());
        libc::pthread_sigmask(libc::SIG_SETMASK, set.as_ptr(), std::ptr::null_mut())
    };
    if failed == 0 {
        Ok(())
    } else {
        // It returns the number of the error, and sets none.
        Err(io::Error::from_raw_os_error(failed))
    }
}

// ---------------------------------------------------------------------------
// The guard at the point of reach (`crate::guard`): a filter over a few system
// calls that asks the outer process, and what the outer process needs to do
// such a call in the place of whoever made it.
// ---------------------------------------------------------------------------

/// One line of a filter, as the kernel reads it (`struct sock_filter`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Rule {
    pub(crate) code: u16,
    pub(crate) then: u8,
    pub(crate) or: u8,
    pub(crate) value: u32,
}

/// A filter, as the kernel takes it (`struct sock_fprog`).
#[repr(C)]
struct Rules {
    count: libc::c_ushort,
    first: *const Rule,
}

/// A system call somebody in the box waits with (`struct seccomp_notif`, 80
/// bytes): who, which call, and its six arguments as numbers. What an
/// argument points to is not in here.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Asked {
    pub(crate) id: u64,
    /// The thread, by its number where the outer process stands; 0 where it
    /// is not to be seen from there.
    pub(crate) thread: u32,
    pub(crate) flags: u32,
    pub(crate) call: i32,
    pub(crate) machine: u32,
    pub(crate) at: u64,
    pub(crate) arguments: [u64; 6],
}

/// The answer to one (`struct seccomp_notif_resp`).
#[repr(C)]
struct Answer {
    id: u64,
    value: i64,
    error: i32,
    flags: u32,
}

// `_IOWR('!', 0, struct seccomp_notif)`, `_IOWR('!', 1, struct
// seccomp_notif_resp)` and `_IOW('!', 2, __u64)`, which are macros in C. The
// way the numbers are put together is the same on every machine Mimir is
// built for (`asm-generic/ioctl.h`).
const TAKE_ONE: u64 = 0xC050_2100;
const ANSWER_ONE: u64 = 0xC018_2101;
const STILL_THERE: u64 = 0x4008_2102;
const _: () = assert!(std::mem::size_of::<Asked>() == 0x50);
const _: () = assert!(std::mem::size_of::<Answer>() == 0x18);

fn checked(result: libc::c_long) -> io::Result<libc::c_long> {
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

fn checked_int(result: libc::c_int) -> io::Result<libc::c_int> {
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

fn checked_size(result: libc::ssize_t) -> io::Result<usize> {
    usize::try_from(result).map_err(|_| io::Error::last_os_error())
}

/// The descriptor the kernel just gave under this number.
fn owned(number: libc::c_long) -> io::Result<OwnedFd> {
    let number = i32::try_from(number).map_err(|_| io::ErrorKind::InvalidData)?;
    // SAFETY: every caller hands on what a system call returned as a new
    // descriptor, which nobody else knows.
    Ok(unsafe { OwnedFd::from_raw_fd(number) })
}

/// Puts this filter over the thread that calls, and over everything it
/// starts from here on, for good. Gives the descriptor through which whoever
/// holds it is asked about the calls the filter stops.
///
/// The thread must have given up gaining rights (`no_new_privs`), which
/// [`crate::walls::enter`] has done. A kernel before 5.19 refuses: it could
/// not keep a call from being asked about twice (`WAIT_KILLABLE_RECV`).
pub(crate) fn put_filter(rules: &[Rule]) -> io::Result<OwnedFd> {
    const SET_FILTER: libc::c_uint = 1;
    const NEW_LISTENER: libc::c_ulong = 1 << 3;
    const WAIT_KILLABLE_RECV: libc::c_ulong = 1 << 5;
    let count = libc::c_ushort::try_from(rules.len()).map_err(|_| io::ErrorKind::InvalidInput)?;
    let program = Rules {
        count,
        first: rules.as_ptr(),
    };
    // SAFETY: `program` and the rules it points to live through the call, and
    // the kernel copies them. `Rule` has the layout of `struct sock_filter`
    // and `Rules` that of `struct sock_fprog` (`repr(C)`).
    let listener = unsafe {
        libc::syscall(
            libc::SYS_seccomp,
            SET_FILTER,
            NEW_LISTENER | WAIT_KILLABLE_RECV,
            std::ptr::addr_of!(program),
        )
    };
    owned(checked(listener)?)
}

/// The descriptor this process was started with under this number. Asked
/// once for each number, by the first process inside, which got the numbers
/// from whoever started it.
pub(crate) fn started_with(number: i32) -> io::Result<OwnedFd> {
    if number < 3 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    // SAFETY: the number is not -1. Whether it is open is asked by the first
    // use; the caller takes each number once, so no second owner closes it.
    let borrowed = unsafe { BorrowedFd::borrow_raw(number) };
    rustix::io::fcntl_getfd(borrowed)?;
    // SAFETY: open, as just seen, and owned by nobody in this process: it
    // came in with `exec` and no code has taken it.
    Ok(unsafe { OwnedFd::from_raw_fd(number) })
}

/// Waits for the next call somebody in the box is stopped at.
pub(crate) fn next_asked(listener: BorrowedFd<'_>) -> io::Result<Asked> {
    // The kernel refuses a record that is not all zeros.
    let mut asked = Asked::default();
    // SAFETY: `asked` is as large as the request number says and lives
    // through the call.
    checked_int(unsafe {
        libc::ioctl(
            listener.as_raw_fd(),
            TAKE_ONE as libc::Ioctl,
            std::ptr::addr_of_mut!(asked),
        )
    })?;
    Ok(asked)
}

/// Whether the call still waits: whoever made it has not been killed, and
/// its number has not gone to another process.
pub(crate) fn still_asked(listener: BorrowedFd<'_>, id: u64) -> bool {
    // SAFETY: the kernel reads eight bytes, which `id` is.
    unsafe {
        libc::ioctl(
            listener.as_raw_fd(),
            STILL_THERE as libc::Ioctl,
            std::ptr::addr_of!(id),
        ) == 0
    }
}

/// Ends the call for whoever made it: with this value, or with this error.
/// The kernel does not run the call itself.
pub(crate) fn answer(
    listener: BorrowedFd<'_>,
    id: u64,
    result: Result<i64, i32>,
) -> io::Result<()> {
    let answer = match result {
        Ok(value) => Answer {
            id,
            value,
            error: 0,
            flags: 0,
        },
        Err(error) => Answer {
            id,
            value: 0,
            error: -error.abs(),
            flags: 0,
        },
    };
    // SAFETY: `answer` is as large as the request number says and lives
    // through the call.
    checked_int(unsafe {
        libc::ioctl(
            listener.as_raw_fd(),
            ANSWER_ONE as libc::Ioctl,
            std::ptr::addr_of!(answer),
        )
    })?;
    Ok(())
}

/// A handle on a process that stays the same process, whatever happens to
/// its number.
pub(crate) fn handle_of(process: u32) -> io::Result<OwnedFd> {
    let process = libc::pid_t::try_from(process).map_err(|_| io::ErrorKind::InvalidInput)?;
    // SAFETY: a system call with two numbers.
    owned(checked(unsafe {
        libc::syscall(libc::SYS_pidfd_open, process, 0)
    })?)
}

/// A second descriptor for what that process has open under `number`. Needs
/// the right to look into the process, which the outer process has over
/// everything in its box.
pub(crate) fn descriptor_of(handle: BorrowedFd<'_>, number: i32) -> io::Result<OwnedFd> {
    // SAFETY: a system call with three numbers.
    owned(checked(unsafe {
        libc::syscall(libc::SYS_pidfd_getfd, handle.as_raw_fd(), number, 0)
    })?)
}

/// Whether the process behind the handle still runs. With `signal`, sends it
/// that as well.
pub(crate) fn reach(handle: BorrowedFd<'_>, signal: i32) -> bool {
    let nothing = std::ptr::null::<libc::siginfo_t>();
    // SAFETY: a system call with numbers and a null pointer, which asks for
    // the ordinary record of a signal.
    unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            handle.as_raw_fd(),
            signal,
            nothing,
            0,
        ) == 0
    }
}

/// Reads these stretches of the memory of a thread, one behind the other,
/// all or nothing.
pub(crate) fn read_from(thread: u32, stretches: &[(u64, usize)]) -> io::Result<Vec<u8>> {
    let thread = libc::pid_t::try_from(thread).map_err(|_| io::ErrorKind::InvalidInput)?;
    let whole = stretches
        .iter()
        .try_fold(0_usize, |sum, (_, length)| sum.checked_add(*length))
        .ok_or(io::ErrorKind::InvalidInput)?;
    let mut read = vec![0_u8; whole];
    if whole == 0 {
        return Ok(read);
    }
    let theirs: Vec<libc::iovec> = stretches
        .iter()
        .map(|(at, length)| libc::iovec {
            // Never used as a pointer in this process.
            iov_base: *at as usize as *mut libc::c_void,
            iov_len: *length,
        })
        .collect();
    let ours = libc::iovec {
        iov_base: read.as_mut_ptr().cast(),
        iov_len: whole,
    };
    // SAFETY: `ours` names `read`, which is `whole` bytes and lives through
    // the call; `theirs` are addresses in the other process, which the kernel
    // checks there and never follows here.
    let got = checked_size(unsafe {
        libc::process_vm_readv(
            thread,
            &ours,
            1,
            theirs.as_ptr(),
            theirs.len() as libc::c_ulong,
            0,
        )
    })?;
    if got == whole {
        Ok(read)
    } else {
        Err(io::Error::from_raw_os_error(libc::EFAULT))
    }
}

/// Writes these bytes into the memory of a thread, all or nothing.
pub(crate) fn write_to(thread: u32, at: u64, bytes: &[u8]) -> io::Result<()> {
    let thread = libc::pid_t::try_from(thread).map_err(|_| io::ErrorKind::InvalidInput)?;
    let ours = libc::iovec {
        // Only read through.
        iov_base: bytes.as_ptr().cast_mut().cast(),
        iov_len: bytes.len(),
    };
    let theirs = libc::iovec {
        iov_base: at as usize as *mut libc::c_void,
        iov_len: bytes.len(),
    };
    // SAFETY: `ours` names `bytes`, which is only read; `theirs` is an
    // address in the other process, checked there by the kernel.
    let put = checked_size(unsafe { libc::process_vm_writev(thread, &ours, 1, &theirs, 1, 0) })?;
    if put == bytes.len() {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(libc::EFAULT))
    }
}

/// The length of an address, for the kernel.
fn length_of(address: &[u8]) -> io::Result<libc::socklen_t> {
    libc::socklen_t::try_from(address.len()).map_err(|_| io::ErrorKind::InvalidInput.into())
}

/// Connects a socket to the address in these bytes, which the kernel reads
/// as it reads any address.
pub(crate) fn connect_to(socket: BorrowedFd<'_>, address: &[u8]) -> io::Result<()> {
    let length = length_of(address)?;
    // SAFETY: the kernel copies `length` bytes from `address`, which lives
    // through the call, and reads them itself; nothing here uses them as a
    // typed address.
    checked_int(unsafe { libc::connect(socket.as_raw_fd(), address.as_ptr().cast(), length) })?;
    Ok(())
}

/// Gives a socket the name in these bytes.
pub(crate) fn name(socket: BorrowedFd<'_>, address: &[u8]) -> io::Result<()> {
    let length = length_of(address)?;
    // SAFETY: as in `connect_to`.
    checked_int(unsafe { libc::bind(socket.as_raw_fd(), address.as_ptr().cast(), length) })?;
    Ok(())
}

/// The name of a socket as the kernel keeps it, with the two bytes of its
/// kind in front: no more than those two where it has none.
pub(crate) fn own_name(socket: BorrowedFd<'_>) -> io::Result<Vec<u8>> {
    let mut name = [0_u8; std::mem::size_of::<libc::sockaddr_storage>()];
    let mut length = name.len() as libc::socklen_t;
    // SAFETY: the kernel writes at most `length` bytes into `name`, which is
    // that large, and says in `length` how long the name is.
    checked_int(unsafe {
        libc::getsockname(socket.as_raw_fd(), name.as_mut_ptr().cast(), &mut length)
    })?;
    Ok(name[..(length as usize).min(name.len())].to_vec())
}

/// The name of the socket at the other end, in the same form: of one that is
/// connected to a listener, the name that listener was bound to, whatever has
/// happened to its file since.
pub(crate) fn others_name(socket: BorrowedFd<'_>) -> io::Result<Vec<u8>> {
    let mut name = [0_u8; std::mem::size_of::<libc::sockaddr_storage>()];
    let mut length = name.len() as libc::socklen_t;
    // SAFETY: as in `own_name`.
    checked_int(unsafe {
        libc::getpeername(socket.as_raw_fd(), name.as_mut_ptr().cast(), &mut length)
    })?;
    Ok(name[..(length as usize).min(name.len())].to_vec())
}

/// What the system keeps for a socket under this option (`getsockopt`), as
/// the bytes it writes. An error where it has fewer than `N`.
fn option_of<const N: usize>(
    socket: BorrowedFd<'_>,
    level: i32,
    which: i32,
) -> io::Result<[u8; N]> {
    let mut value = [0_u8; N];
    let mut length = N as libc::socklen_t;
    // SAFETY: the kernel writes at most `length` bytes into `value`, which is
    // that large. It copies bytes, so it asks for no alignment.
    checked_int(unsafe {
        libc::getsockopt(
            socket.as_raw_fd(),
            level,
            which,
            value.as_mut_ptr().cast(),
            &mut length,
        )
    })?;
    if length as usize == N {
        Ok(value)
    } else {
        Err(io::ErrorKind::InvalidData.into())
    }
}

/// A number the system keeps for a socket.
pub(crate) fn number_of(socket: BorrowedFd<'_>, level: i32, which: i32) -> io::Result<i32> {
    option_of(socket, level, which).map(i32::from_ne_bytes)
}

/// Which network namespace a socket belongs to (`SO_NETNS_COOKIE`, Linux
/// 5.14): a number no two namespaces share. A socket keeps the one it was
/// made in, wherever it is handed.
pub(crate) fn network_of(socket: BorrowedFd<'_>) -> io::Result<u64> {
    const NETWORK: i32 = 71;
    option_of(socket, libc::SOL_SOCKET, NETWORK).map(u64::from_ne_bytes)
}

/// How long a call that sends or connects may wait on this socket
/// (`SO_SNDTIMEO`); `None` for as long as it takes.
pub(crate) fn patience_of(socket: BorrowedFd<'_>) -> io::Result<Option<Duration>> {
    // Seconds and millionths, a word of 64 bits each on every machine the
    // filter is written for.
    let kept: [u8; 16] = option_of(socket, libc::SOL_SOCKET, libc::SO_SNDTIMEO)?;
    let word = |at: usize| i64::from_ne_bytes(kept[at..at + 8].try_into().unwrap_or_default());
    let seconds = u64::try_from(word(0)).unwrap_or(0);
    let millionths = u64::try_from(word(8)).unwrap_or(0);
    let patience = Duration::from_secs(seconds).saturating_add(Duration::from_micros(millionths));
    Ok((!patience.is_zero()).then_some(patience))
}

/// A handle on the process that began to listen where this socket is
/// connected to (`SO_PEERPIDFD`, Linux 6.5). An error where the kernel has
/// no such thing or the process is gone.
pub(crate) fn listener_of(socket: BorrowedFd<'_>) -> io::Result<OwnedFd> {
    const PEER_HANDLE: i32 = 77;
    owned(libc::c_long::from(number_of(
        socket,
        libc::SOL_SOCKET,
        PEER_HANDLE,
    )?))
}

/// A socket of this process's own, which never waits.
pub(crate) fn new_socket(domain: i32, kind: i32) -> io::Result<OwnedFd> {
    let kind = kind | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK;
    // SAFETY: a system call with three numbers.
    owned(libc::c_long::from(checked_int(unsafe {
        libc::socket(domain, kind, 0)
    })?))
}

/// Sends these bytes through a socket, to `address` where there is one, with
/// what goes beside them (`control`, as the kernel reads it). Never raises
/// the signal for a closed connection in this process: the error says it.
pub(crate) fn send(
    socket: BorrowedFd<'_>,
    bytes: &[u8],
    flags: i32,
    address: Option<&[u8]>,
    control: &[u8],
) -> io::Result<usize> {
    let mut part = libc::iovec {
        // Only read through.
        iov_base: bytes.as_ptr().cast_mut().cast(),
        iov_len: bytes.len(),
    };
    // SAFETY: a record of numbers and pointers for which all zeros is a
    // valid value, filled in below.
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    if let Some(address) = address {
        message.msg_name = address.as_ptr().cast_mut().cast();
        message.msg_namelen = length_of(address)?;
    }
    message.msg_iov = &mut part;
    message.msg_iovlen = 1;
    if !control.is_empty() {
        message.msg_control = control.as_ptr().cast_mut().cast();
        message.msg_controllen = control.len() as _;
    }
    // SAFETY: everything `message` points to lives through the call and is
    // only read by the kernel.
    checked_size(unsafe { libc::sendmsg(socket.as_raw_fd(), &message, flags | libc::MSG_NOSIGNAL) })
}

/// Asks the kernel one question over this protocol of `AF_NETLINK`; the answer
/// is read from what is given back ([`hear`]).
pub(crate) fn ask_the_kernel(protocol: i32, question: &[u8]) -> io::Result<OwnedFd> {
    // SAFETY: a system call with three numbers.
    let socket = owned(libc::c_long::from(checked_int(unsafe {
        libc::socket(
            libc::AF_NETLINK,
            libc::SOCK_RAW | libc::SOCK_CLOEXEC,
            protocol,
        )
    })?))?;
    // SAFETY: the kernel reads `question`, which lives through the call.
    checked_size(unsafe {
        libc::send(
            socket.as_raw_fd(),
            question.as_ptr().cast(),
            question.len(),
            0,
        )
    })?;
    Ok(socket)
}

/// Reads the next piece of an answer of the kernel.
pub(crate) fn hear(socket: BorrowedFd<'_>, answer: &mut [u8]) -> io::Result<usize> {
    // SAFETY: the kernel writes at most as many bytes as `answer` has.
    checked_size(unsafe {
        libc::recv(
            socket.as_raw_fd(),
            answer.as_mut_ptr().cast(),
            answer.len(),
            0,
        )
    })
}
