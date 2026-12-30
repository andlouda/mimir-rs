//! One call the outer process makes in the place of a program in the box
//! (`docs/SPEC.md`, "Die Wache am Ort des Zugriffs"): what it says is copied
//! once ([`Call::read`]), and then it is judged and made with the copy
//! ([`Call::attempt`]).
//!
//! **Nothing here waits.** A call that would wait comes back as
//! [`Outcome::Waits`] and is tried again when there is a reason to; where it
//! names an address, that is judged again each time. The switch of the
//! socket that says whether the program waits is the program's, and shared
//! with it: a message is sent with a flag of its own, and for a connection
//! the switch is set for that one system call.
//!
//! **What a program says is hostile.** Lengths and counts are bounded before
//! anything is reserved for them, and no sum of them can run over.

use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rustix::event::{poll, PollFd, PollFlags, Timespec};
use rustix::fs::OFlags;

use crate::files::address_through;
use crate::reach::{self, About, Around, Verdict};
use crate::sys::{self, Asked};

/// The most bytes of one call that are sent on. A stream is told that fewer
/// went; a message that is longer than this is refused.
const MOST_BYTES: usize = 1 << 20;
/// The most a call carries beside its bytes.
const MOST_BESIDE: usize = 64 << 10;
/// The most descriptors that go with a message, as the kernel has it.
const MOST_CARRIED: usize = 253;
/// The most parts one message is made of, as the kernel has it.
const MOST_PARTS: usize = 1024;
/// The longest address there is.
const LONGEST_ADDRESS: usize = 128;
/// How long the record of a message is (`struct msghdr` on a machine with
/// words of 64 bits).
const MESSAGE: usize = 56;
/// How long a connection to a port of this machine may be on its way. The
/// kernel answers within the call; it says nothing only where the line of
/// the listener is full, and asks again after a second. By then the listener
/// can be another one: so it is taken back long before that, and tried anew
/// after a while.
const ARRIVES_WITHIN: Duration = Duration::from_millis(30);
const A_WHILE: Duration = Duration::from_millis(100);
/// How long until a call is tried again of which nobody says when it can go
/// on: a listener whose line was full, a receiver that has room for others.
const A_MOMENT: Duration = Duration::from_millis(20);
/// How often a name is thought up for a socket before it is given up.
const NAMES_TRIED: usize = 8;
/// The signals by which somebody ends a program or a call that takes too
/// long: `HUP`, `INT`, `QUIT`, `ALRM` and `TERM`.
const ENDS_A_CALL: [i32; 5] = [
    libc::SIGHUP,
    libc::SIGINT,
    libc::SIGQUIT,
    libc::SIGALRM,
    libc::SIGTERM,
];

/// A call whose words were copied.
pub(crate) struct Call {
    pub(crate) id: u64,
    /// The thread that made it, which waits for the answer.
    thread: u32,
    process: u32,
    /// The process, for the signal a closed connection has.
    handle: OwnedFd,
    socket: OwnedFd,
    about: About,
    /// Whether the program waits on this socket.
    waits: bool,
    /// Until when, where it said so.
    until: Option<Instant>,
    what: What,
}

enum What {
    Connect {
        address: Vec<u8>,
        /// The connection is on its way: what is left is to hear how it went.
        on_its_way: bool,
    },
    Send(Sent),
}

/// What a call that sends carries.
#[derive(Default)]
struct Sent {
    bytes: Vec<u8>,
    /// How many of them have gone.
    gone: usize,
    flags: i32,
    address: Option<Vec<u8>>,
    beside: Vec<u8>,
    /// The descriptors that go with the message, until it is sent.
    carried: Vec<OwnedFd>,
    /// Where the number of bytes is written for a call that sends several
    /// messages; it then answers with the number of messages.
    counted_at: Option<u64>,
}

/// What came of a try.
pub(crate) enum Outcome {
    /// The call is over with this.
    Done(Result<i64, i32>),
    /// Whoever made it is gone.
    Gone,
    Waits(Box<Call>, Reason),
}

/// When a call that waits is tried again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reason {
    /// When its socket can take something, or has ended.
    Socket,
    /// After this time.
    Time(Duration),
}

impl Call {
    /// Copies what the call says, once. `None`: whoever made it is gone, or
    /// it was a call for nothing, which is answered already.
    pub(crate) fn read(listener: BorrowedFd<'_>, asked: &Asked) -> Result<Option<Self>, i32> {
        if asked.thread == 0 {
            return Err(libc::EACCES);
        }
        let thread = asked.thread;
        let process = reach::process_of(thread).ok_or(libc::EACCES)?;
        let handle = sys::handle_of(process).map_err(errno)?;
        // The kernel takes it as a number of 32 bits, whatever is above.
        let number = asked.arguments[0] as i32;
        // Not every failure is a wrong number: this process can be out of
        // descriptors itself (finding L7).
        let socket = sys::descriptor_of(handle.as_fd(), number).map_err(errno)?;
        let about = About::of(socket.as_fd()).map_err(|_| libc::ENOTSOCK)?;
        let arguments = asked.arguments;
        let what = if asked.call as libc::c_long == libc::SYS_connect {
            let address = address_at(thread, arguments[1], arguments[2])?.ok_or(libc::EFAULT)?;
            What::Connect {
                address,
                on_its_way: false,
            }
        } else if asked.call as libc::c_long == libc::SYS_sendto {
            let length = usize::try_from(arguments[2]).map_err(|_| libc::EINVAL)?;
            let mut sent = Sent::default();
            sent.take_bytes(thread, &[(arguments[1], length)], about.kind)?;
            sent.flags = arguments[3] as i32;
            sent.address = address_at(thread, arguments[4], arguments[5])?;
            What::Send(sent)
        } else {
            let several = asked.call as libc::c_long == libc::SYS_sendmmsg;
            if several && arguments[2] as u32 == 0 {
                let _ = sys::answer(listener, asked.id, Ok(0));
                return Ok(None);
            }
            let mut sent = Sent::of_a_message(thread, handle.as_fd(), arguments[1], about.kind)?;
            sent.flags = arguments[if several { 3 } else { 2 }] as i32;
            if several {
                let counted_at = arguments[1].checked_add(MESSAGE as u64);
                sent.counted_at = Some(counted_at.ok_or(libc::EFAULT)?);
            }
            What::Send(sent)
        };
        // Everything was read from who asked, and not from somebody who got
        // its number since.
        if !sys::still_asked(listener, asked.id) {
            return Ok(None);
        }
        let waits = rustix::fs::fcntl_getfl(&socket)
            .map_or(true, |flags| !flags.contains(OFlags::NONBLOCK));
        let patience = sys::patience_of(socket.as_fd()).unwrap_or(None);
        Ok(Some(Self {
            id: asked.id,
            thread,
            process,
            handle,
            socket,
            about,
            waits,
            until: patience.and_then(|patience| Instant::now().checked_add(patience)),
            what,
        }))
    }

    /// Whether it leads to a file, which has to be opened to be judged and
    /// may lie where nothing answers.
    pub(crate) fn names_a_file(&self) -> bool {
        let address = match &self.what {
            What::Connect { address, .. } => Some(address),
            What::Send(sent) => sent.address.as_ref(),
        };
        address.is_some_and(|address| reach::names_a_file(&self.about, address))
    }

    pub(crate) fn socket(&self) -> BorrowedFd<'_> {
        self.socket.as_fd()
    }

    /// Until when the program waits, where it said so.
    pub(crate) fn until(&self) -> Option<Instant> {
        self.until
    }

    /// Whether a signal has come that ends the call. The kernel holds every
    /// signal back that is not deadly until the call was answered.
    pub(crate) fn is_interrupted(&self) -> bool {
        std::fs::read_to_string(format!("/proc/{}/status", self.thread))
            .is_ok_and(|status| ends_a_call(&status))
    }

    /// The answer to a call that is given up while it waits: what has gone of
    /// a stream, or this error.
    pub(crate) fn given_up(self, error: i32) -> Result<i64, i32> {
        match &self.what {
            What::Send(sent) if sent.gone > 0 => self.sent_so_far(sent),
            _ => Err(error),
        }
    }

    /// The answer to one whose time is over ([`Call::until`]).
    pub(crate) fn out_of_time(self) -> Result<i64, i32> {
        // `socket(7)`, SO_SNDTIMEO.
        let error = match self.what {
            What::Connect { .. } => libc::EINPROGRESS,
            What::Send(_) => libc::EAGAIN,
        };
        self.given_up(error)
    }

    /// Judges it and makes it, as far as that goes without waiting.
    pub(crate) fn attempt(mut self, listener: BorrowedFd<'_>, around: &Around) -> Outcome {
        let is_on_its_way = matches!(&self.what, What::Connect { on_its_way: true, .. });
        if is_on_its_way {
            return self.hear_how_it_went();
        }
        let (address, connects) = match &self.what {
            What::Connect { address, .. } => (Some(address), true),
            What::Send(sent) => (sent.address.as_ref(), false),
        };
        let verdict = address.map_or(Verdict::Go, |address| {
            reach::judge(&self.about, address, self.thread, connects, around)
        });
        // A path was opened as the thread sees it: it was still that thread.
        if !sys::still_asked(listener, self.id) {
            return Outcome::Gone;
        }
        // Held until the call was made: the address leads through it.
        let mut through: Option<Arc<OwnedFd>> = None;
        let mut at_once = false;
        match verdict {
            Verdict::Go => {}
            Verdict::Here => at_once = true,
            Verdict::Through { file, let_in } => {
                if connects && let_in {
                    if let Err(error) = vouch(self.socket(), std::process::id(), self.process) {
                        return Outcome::Done(Err(error));
                    }
                }
                through = Some(file);
            }
            Verdict::Lost => return Outcome::Done(self.lost()),
            Verdict::Later if self.waits => {
                return Outcome::Waits(Box::new(self), Reason::Time(A_MOMENT))
            }
            Verdict::Later => return Outcome::Done(Err(libc::EAGAIN)),
            Verdict::No(error) => return Outcome::Done(self.given_up(error)),
        }
        let through = through.map(|file| (address_through(&file), file));
        let address = through.as_ref().map(|(address, _)| address.as_slice());
        if connects {
            self.connect(address, at_once)
        } else {
            let made = self.send(address);
            match made {
                Some(answer) => Outcome::Done(answer),
                None => {
                    // A receiver that is full says nothing through the socket
                    // of whoever sends to its address.
                    let reason = if self.names_somebody() {
                        Reason::Time(A_MOMENT)
                    } else {
                        Reason::Socket
                    };
                    Outcome::Waits(Box::new(self), reason)
                }
            }
        }
    }

    fn names_somebody(&self) -> bool {
        matches!(&self.what, What::Send(sent) if sent.address.is_some())
    }

    /// Connects, to `instead` where the address leads through a file.
    fn connect(mut self, instead: Option<&[u8]>, at_once: bool) -> Outcome {
        let What::Connect {
            address,
            on_its_way,
        } = &mut self.what
        else {
            return Outcome::Done(Err(libc::EACCES));
        };
        let address = instead.unwrap_or(address.as_slice());
        let connected = without_waiting(&self.socket, self.waits, || {
            sys::connect_to(self.socket.as_fd(), address)
        });
        let error = match connected {
            Ok(()) => return Outcome::Done(Ok(0)),
            Err(error) => errno(error),
        };
        match error {
            libc::EINPROGRESS if at_once => {
                if can_go_on(self.socket.as_fd(), ARRIVES_WITHIN) {
                    return self.hear_how_it_went();
                }
                // Taken back: no kind of address takes a connection away.
                let nowhere = [0_u8; 16];
                let _ = sys::connect_to(self.socket.as_fd(), &nowhere);
                if self.waits {
                    Outcome::Waits(Box::new(self), Reason::Time(A_WHILE))
                } else {
                    Outcome::Done(Err(libc::ECONNREFUSED))
                }
            }
            // Begun by this call, or by one before it that was interrupted.
            libc::EINPROGRESS | libc::EALREADY if self.waits && !at_once => {
                *on_its_way = true;
                Outcome::Waits(Box::new(self), Reason::Socket)
            }
            // The line of the listener is full.
            libc::EAGAIN if self.waits && self.about.domain == libc::AF_UNIX => {
                Outcome::Waits(Box::new(self), Reason::Time(A_MOMENT))
            }
            error => Outcome::Done(Err(error)),
        }
    }

    /// Of a connection that was on its way.
    fn hear_how_it_went(self) -> Outcome {
        if !can_go_on(self.socket.as_fd(), Duration::ZERO) {
            return Outcome::Waits(Box::new(self), Reason::Socket);
        }
        let went = sys::number_of(self.socket.as_fd(), libc::SOL_SOCKET, libc::SO_ERROR);
        Outcome::Done(match went {
            Ok(0) => Ok(0),
            Ok(error) => Err(error),
            Err(error) => Err(errno(error)),
        })
    }

    /// Sends what is left, to `instead` where the address leads through a
    /// file. `None` where it has to wait.
    fn send(&mut self, instead: Option<&[u8]>) -> Option<Result<i64, i32>> {
        let is_a_stream = self.about.kind == libc::SOCK_STREAM;
        let What::Send(sent) = &mut self.what else {
            return Some(Err(libc::EACCES));
        };
        if sent.flags & libc::MSG_FASTOPEN != 0 {
            // It would connect as well, and may be put off (`CONNECT_LATER`
            // of the filter). A program that asks for it does without.
            return Some(Err(libc::EOPNOTSUPP));
        }
        let waits = self.waits && sent.flags & libc::MSG_DONTWAIT == 0;
        // The bytes are read before the call returns, never later (finding
        // L4): the option that asks for it does not exist in a box, and
        // without it the flag says nothing.
        let flags = (sent.flags | libc::MSG_DONTWAIT) & !libc::MSG_ZEROCOPY;
        loop {
            let address = instead.or(sent.address.as_deref());
            let left = &sent.bytes[sent.gone..];
            match sys::send(self.socket.as_fd(), left, flags, address, &sent.beside) {
                Ok(went) => {
                    sent.gone += went;
                    // What goes beside the bytes has gone with the first.
                    sent.beside.clear();
                    sent.carried.clear();
                    let is_all = sent.gone >= sent.bytes.len() || went == 0;
                    if is_all || !is_a_stream || !waits {
                        break;
                    }
                }
                Err(error) => match errno(error) {
                    libc::EINTR => {}
                    libc::EAGAIN if waits => return None,
                    _ if sent.gone > 0 => break,
                    error => {
                        if error == libc::EPIPE && sent.flags & libc::MSG_NOSIGNAL == 0 {
                            // The signal the program would have got.
                            sys::reach(self.handle.as_fd(), libc::SIGPIPE);
                        }
                        return Some(Err(error));
                    }
                },
            }
        }
        match &self.what {
            What::Send(sent) => Some(self.sent_so_far(sent)),
            What::Connect { .. } => None,
        }
    }

    /// The answer to a message nobody was there to take.
    fn lost(mut self) -> Result<i64, i32> {
        if let What::Send(sent) = &mut self.what {
            sent.gone = sent.bytes.len();
        }
        match &self.what {
            What::Send(sent) => self.sent_so_far(sent),
            What::Connect { .. } => Err(libc::ECONNREFUSED),
        }
    }

    /// The answer to a call of which this much has gone.
    fn sent_so_far(&self, sent: &Sent) -> Result<i64, i32> {
        let Some(counted_at) = sent.counted_at else {
            return i64::try_from(sent.gone).map_err(|_| libc::EIO);
        };
        let count = u32::try_from(sent.gone).unwrap_or(u32::MAX).to_ne_bytes();
        sys::write_to(self.thread, counted_at, &count).map_err(errno)?;
        Ok(1)
    }
}

/// Copies an address. `None` where the call names none.
fn address_at(thread: u32, at: u64, length: u64) -> Result<Option<Vec<u8>>, i32> {
    // The kernel takes the length as a number of 32 bits.
    let length = length as u32 as usize;
    if at == 0 || length == 0 {
        return Ok(None);
    }
    if !(2..=LONGEST_ADDRESS).contains(&length) {
        return Err(libc::EINVAL);
    }
    read(thread, at, length).map(Some)
}

fn read(thread: u32, at: u64, length: usize) -> Result<Vec<u8>, i32> {
    sys::read_from(thread, &[(at, length)]).map_err(errno)
}

/// Does `work`, a system call that would wait, with the switch of the socket
/// set that keeps it from that, and puts the switch back where the program
/// had it (`waits`). Any other switch the program changes meanwhile stays.
fn without_waiting(
    socket: &OwnedFd,
    waits: bool,
    work: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    if !waits {
        return work();
    }
    let flags = rustix::fs::fcntl_getfl(socket)?;
    rustix::fs::fcntl_setfl(socket, flags | OFlags::NONBLOCK)?;
    let done = work();
    let flags = rustix::fs::fcntl_getfl(socket)?;
    rustix::fs::fcntl_setfl(socket, flags & !OFlags::NONBLOCK)?;
    done
}

/// Whether a socket can take something, or has ended, within this time.
fn can_go_on(socket: BorrowedFd<'_>, within: Duration) -> bool {
    let until = Instant::now() + within;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        let wait = Timespec {
            tv_sec: i64::try_from(left.as_secs()).unwrap_or(0),
            tv_nsec: i64::from(left.subsec_nanos()),
        };
        let mut on = [PollFd::from_borrowed_fd(socket, PollFlags::OUT)];
        match poll(&mut on, Some(&wait)) {
            Ok(ready) => return ready > 0,
            Err(rustix::io::Errno::INTR) if !left.is_zero() => {}
            Err(_) => return false,
        }
    }
}

/// Gives a socket that is about to be connected to something Mimir let in a
/// name that says which process connects: the outer process makes the
/// connection, so the other end would see only that (`mimir_core::lineage`,
/// "vouched"). A socket that has another name already is not connected there:
/// a program could have written a name itself that says somebody else.
pub(crate) fn vouch(socket: BorrowedFd<'_>, outer: u32, process: u32) -> Result<(), i32> {
    let has = sys::own_name(socket).map_err(errno)?;
    if has.len() > 2 {
        // The name it got here before, for a connection that did not come
        // about then: a program tries again with the same socket. It says the
        // truth, whoever wrote it.
        let truth = reach::Vouched::For { outer, process };
        let is_ours = has[2] == 0 && reach::vouched_by(&has[3..]) == truth;
        return if is_ours { Ok(()) } else { Err(libc::EACCES) };
    }
    for _ in 0..NAMES_TRIED {
        let mut secret = [0_u8; 8];
        let all = rustix::rand::getrandom(&mut secret, rustix::rand::GetRandomFlags::empty());
        if all != Ok(secret.len()) {
            return Err(libc::EACCES);
        }
        let name = reach::vouching_name(outer, process, u64::from_ne_bytes(secret));
        match sys::name(socket, &name) {
            Ok(()) => return Ok(()),
            Err(error) if error.raw_os_error() == Some(libc::EADDRINUSE) => {}
            Err(_) => return Err(libc::EACCES),
        }
    }
    Err(libc::EACCES)
}

impl Sent {
    /// Reads a record of a message (`struct msghdr`) and what it points to.
    fn of_a_message(
        thread: u32,
        handle: BorrowedFd<'_>,
        at: u64,
        kind: i32,
    ) -> Result<Self, i32> {
        let record = read(thread, at, MESSAGE)?;
        let word = |at: usize| word_at(&record, at).ok_or(libc::EFAULT);
        let parts = usize::try_from(word(24)?).map_err(|_| libc::EMSGSIZE)?;
        if parts > MOST_PARTS {
            return Err(libc::EMSGSIZE);
        }
        let listed = read(thread, word(16)?, parts * 16)?;
        let mut stretches = Vec::with_capacity(parts);
        for part in listed.chunks_exact(16) {
            let at = word_at(part, 0).ok_or(libc::EFAULT)?;
            let length = word_at(part, 8).ok_or(libc::EFAULT)?;
            stretches.push((at, usize::try_from(length).map_err(|_| libc::EINVAL)?));
        }
        let mut sent = Self::default();
        sent.take_bytes(thread, &stretches, kind)?;
        let beside = usize::try_from(word(40)?).map_err(|_| libc::ENOBUFS)?;
        if beside > MOST_BESIDE {
            return Err(libc::ENOBUFS);
        }
        if word(32)? != 0 && beside > 0 {
            sent.beside = read(thread, word(32)?, beside)?;
            sent.carry(handle)?;
        }
        sent.address = address_at(thread, word(0)?, word(8)?)?;
        Ok(sent)
    }

    /// Reads the bytes. Of a stream only the first [`MOST_BYTES`]: the
    /// program is told how many went and sends the rest. A message cannot be
    /// cut.
    fn take_bytes(&mut self, thread: u32, stretches: &[(u64, usize)], kind: i32) -> Result<(), i32> {
        let mut left = MOST_BYTES;
        let mut taken = Vec::new();
        for (at, length) in stretches {
            if *length > left && kind != libc::SOCK_STREAM {
                return Err(libc::EMSGSIZE);
            }
            let length = (*length).min(left);
            left -= length;
            if length > 0 {
                taken.push((*at, length));
            }
        }
        self.bytes = sys::read_from(thread, &taken).map_err(errno)?;
        Ok(())
    }

    /// Descriptors that go with a message are numbers of the program. Each
    /// is taken from it, and its number here is written in its place.
    ///
    /// The records are read as the kernel reads them (`CMSG_NXTHDR`): what is
    /// behind the last whole one is nothing. Every length is one the program
    /// wrote (finding L2: a sum of two of them ran over).
    fn carry(&mut self, handle: BorrowedFd<'_>) -> Result<(), i32> {
        // `struct cmsghdr`: a length of 8 bytes, the level, the kind, then
        // what it carries; each begins at a multiple of 8.
        const HEAD: usize = 16;
        let mut at = 0_usize;
        while let Some(length) = word_at(&self.beside, at) {
            if self.beside.len() - at < HEAD {
                break;
            }
            let length = usize::try_from(length).map_err(|_| libc::EINVAL)?;
            let end = at.checked_add(length).ok_or(libc::EINVAL)?;
            if length < HEAD || end > self.beside.len() {
                return Err(libc::EINVAL);
            }
            let carries = number_at(&self.beside, at + 8) == Some(libc::SOL_SOCKET)
                && number_at(&self.beside, at + 12) == Some(libc::SCM_RIGHTS);
            let mut one = at + HEAD;
            while carries && one + 4 <= end {
                if self.carried.len() == MOST_CARRIED {
                    return Err(libc::EINVAL);
                }
                let theirs = number_at(&self.beside, one).ok_or(libc::EINVAL)?;
                let ours = sys::descriptor_of(handle, theirs).map_err(errno)?;
                self.beside[one..one + 4].copy_from_slice(&ours.as_raw_fd().to_ne_bytes());
                self.carried.push(ours);
                one += 4;
            }
            // `end` is no more than what was read, so this cannot run over.
            at = end.next_multiple_of(8);
        }
        Ok(())
    }
}

/// The eight bytes from here on, as a number.
fn word_at(bytes: &[u8], from: usize) -> Option<u64> {
    let word = bytes.get(from..from.checked_add(8)?)?;
    Some(u64::from_ne_bytes(word.try_into().ok()?))
}

/// The four bytes from here on, as a number.
fn number_at(bytes: &[u8], from: usize) -> Option<i32> {
    let number = bytes.get(from..from.checked_add(4)?)?;
    Some(i32::from_ne_bytes(number.try_into().ok()?))
}

/// Whether what the system says of a thread (`/proc/<thread>/status`) has one
/// of the signals in it that end a call ([`ENDS_A_CALL`]): come, for the
/// thread or its process, and not held back by it.
pub(crate) fn ends_a_call(status: &str) -> bool {
    let set = |word: &str| {
        let line = status.lines().find_map(|line| line.strip_prefix(word))?;
        u64::from_str_radix(line.trim(), 16).ok()
    };
    let (Some(its), Some(shared), Some(held_back)) =
        (set("SigPnd:"), set("ShdPnd:"), set("SigBlk:"))
    else {
        return false;
    };
    let ends = ENDS_A_CALL
        .iter()
        .fold(0_u64, |all, signal| all | (1 << (signal - 1)));
    (its | shared) & !held_back & ends != 0
}

/// The number the system has for an error; "not allowed" where it has none.
pub(crate) fn errno(error: io::Error) -> i32 {
    error.raw_os_error().unwrap_or(libc::EACCES)
}

#[cfg(test)]
#[path = "calls_tests.rs"]
mod tests;
