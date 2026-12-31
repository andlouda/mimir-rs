//! The hand in the box (`docs/SPEC.md`, "Die Hand in der Box"): who sent a
//! message is true for whoever receives it inside.
//!
//! The outer process makes every call that sends itself ([`crate::calls`]),
//! so the kernel says of every message that the outer process sent it, and
//! that one has no number where the box counts: a receiver that asks who
//! sent (`SO_PASSCRED`) heard 0. Only a process inside the box that has a
//! right over it may name another sender than itself (`unix(7)`,
//! `SCM_CREDENTIALS`). So a thread of the first process inside, which keeps
//! that one right ([`crate::walls::enter`]), sends the messages that go over
//! a socket of this machine, and names who asked.
//!
//! **The hand judges nothing and reads nothing of a program.** The outer
//! process judges as before and hands on its own copies: the second
//! descriptor of the socket, the bytes, the descriptors that travel with
//! them, and the name where there is one ([`Job`]). The number of the sender
//! is the kernel's word about the process that asked ([`Hand::number_of`]).
//!
//! **Nothing in the box reaches the hand.** It is a thread of process 1,
//! which gets no signal from inside that it does not handle, and into which
//! nobody without its right looks. It was begun before the filter was put
//! over the thread that starts the program, starts nothing itself, holds
//! every signal back, and hears only the outer process, over a pair of
//! sockets nobody else has.
//!
//! **Where the hand is gone, the outer process sends** as it did before there
//! was one ([`Handed::NotTaken`]): the receiver hears 0 again, and nothing
//! passes the judgement.

use std::io::{self, IoSlice, IoSliceMut};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::{mpsc, Mutex, MutexGuard};
use std::time::Duration;

use rustix::io::{Errno, FdFlags};
use rustix::net::sockopt::{set_socket_timeout, Timeout};
use rustix::net::{
    recvmsg, sendmsg, sendmsg_addr, socketpair, AddressFamily, RecvAncillaryBuffer,
    RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer, SendAncillaryMessage, SendFlags,
    SocketAddrUnix, SocketFlags, SocketType, UCred,
};
use rustix::process::Pid;
use rustix::thread::{CapabilitySet, CapabilitySets};

use crate::members::said_in;
use crate::message::{LONGEST_MESSAGE, MOST_CARRIED};
use crate::sys;

/// The variable in which the first process inside finds the number of the
/// descriptor it hears the outer process through. Its program never sees it.
pub(crate) const HANDED: &str = "MIMIR_BOX_HAND";
/// How long the outer process waits for the hand to take a message, and for
/// its answer. Nothing the hand does waits for anybody: it takes longer only
/// on a machine that has come to a standstill.
const WITHIN: Duration = Duration::from_secs(5);
/// How long what stands before a message is, and the answer to one.
const HEAD: usize = 20;
const ANSWER: usize = 12;
/// The longest name that is no file (`struct sockaddr_un`, without the byte 0
/// it begins with).
const LONGEST_NAME: usize = 107;
/// The line in which the system says which number a process has in each
/// process namespace it is seen from (`proc_pid_status(5)`).
const NUMBERS: &str = "NStgid:";

/// One message for the hand: the copies the outer process judged.
pub(crate) struct Job<'a> {
    /// The second descriptor of the socket of the program.
    pub(crate) socket: BorrowedFd<'a>,
    pub(crate) bytes: &'a [u8],
    pub(crate) flags: i32,
    /// The address the message goes to, as the kernel reads one, where it
    /// names one.
    pub(crate) to: Option<&'a [u8]>,
    /// The descriptors that travel with it.
    pub(crate) carried: &'a [OwnedFd],
    /// Who sends, by the number it has in the box ([`Hand::number_of`]).
    pub(crate) sender: u32,
    /// Whether whoever asked still waits for this call. Asked once more
    /// right before the message is given: a message may have waited for the
    /// one before it, and the number of its sender names that process only
    /// for as long as it waits.
    pub(crate) still_asked: &'a dyn Fn() -> bool,
}

/// What came of a message that was given to the hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Handed {
    /// Whoever asked is gone: nothing was sent, and nobody is to send it.
    Gone,
    /// The hand made the call, and this is how it went. Also "timed out"
    /// where it had all of the message and said nothing: it may have gone,
    /// so it is not sent a second time.
    Went(Result<usize, i32>),
    /// The hand does not have the message and never will: there is none, it
    /// is gone, or the message is not one for it. Whoever asked sends it.
    NotTaken,
}

/// What stands before a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Head {
    pub(crate) sender: u32,
    pub(crate) flags: i32,
    /// How many bytes follow.
    pub(crate) length: usize,
    /// How long the name is, where the message has one.
    pub(crate) name: Option<usize>,
    /// How many descriptors travel with it.
    pub(crate) carried: usize,
}

impl Head {
    /// As it is written. `None` for one that is not within the bounds
    /// [`Head::read`] holds.
    pub(crate) fn bytes(&self) -> Option<[u8; HEAD]> {
        let mut bytes = [0_u8; HEAD];
        bytes[..4].copy_from_slice(&self.sender.to_ne_bytes());
        bytes[4..8].copy_from_slice(&self.flags.to_ne_bytes());
        bytes[8..12].copy_from_slice(&u32::try_from(self.length).ok()?.to_ne_bytes());
        let name = u16::try_from(self.name.unwrap_or(0)).ok()?;
        bytes[12..14].copy_from_slice(&name.to_ne_bytes());
        bytes[14] = u8::from(self.name.is_some());
        bytes[16..].copy_from_slice(&u32::try_from(self.carried).ok()?.to_ne_bytes());
        // Only what would be read again is written.
        Self::read(&bytes).map(|_| bytes)
    }

    /// As it is read, with every bound held: nothing is reserved or read for
    /// a number that is out of them.
    pub(crate) fn read(bytes: &[u8; HEAD]) -> Option<Self> {
        let number = |at: usize| {
            let four = [bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]];
            u32::from_ne_bytes(four)
        };
        let sender = number(0);
        let flags = i32::from_ne_bytes(number(4).to_ne_bytes());
        let length = usize::try_from(number(8)).ok()?;
        let named = usize::from(u16::from_ne_bytes([bytes[12], bytes[13]]));
        let name = match bytes[14] {
            0 if named == 0 => None,
            1 => Some(named),
            _ => return None,
        };
        let carried = usize::try_from(number(16)).ok()?;
        let is_within = sender != 0
            && bytes[15] == 0
            && length <= LONGEST_MESSAGE
            && named <= LONGEST_NAME
            && carried <= MOST_CARRIED;
        is_within.then_some(Self {
            sender,
            flags,
            length,
            name,
            carried,
        })
    }
}

/// The name that is no file which an address says; `None` for every other
/// address.
pub(crate) fn name_in(address: &[u8]) -> Option<&[u8]> {
    let family = u16::from_ne_bytes([*address.first()?, *address.get(1)?]);
    let is_no_file = i32::from(family) == libc::AF_UNIX && address.get(2) == Some(&0);
    is_no_file.then(|| &address[3..])
}

/// At which place the line of numbers of a process says the number it has in
/// the box, by the line of the first process inside: where that one says 1.
pub(crate) fn level_in(status_of_first: &str) -> Option<usize> {
    let numbers: Vec<&str> = said_in(status_of_first, NUMBERS)?
        .split_whitespace()
        .collect();
    (numbers.last() == Some(&"1")).then(|| numbers.len() - 1)
}

/// The number a process has in the box, by its line of numbers.
pub(crate) fn number_in(status: &str, level: usize) -> Option<u32> {
    let number = said_in(status, NUMBERS)?.split_whitespace().nth(level)?;
    number.parse().ok().filter(|number| *number != 0)
}

/// A pair of sockets for the outer process and the hand: the end the outer
/// process keeps, which gives up after a while ([`WITHIN`]), and the end of
/// the first process inside.
pub(crate) fn pair() -> io::Result<(OwnedFd, OwnedFd)> {
    let (ours, theirs) = socketpair(
        AddressFamily::UNIX,
        SocketType::STREAM,
        SocketFlags::CLOEXEC,
        None,
    )?;
    set_socket_timeout(&ours, Timeout::Recv, Some(WITHIN))?;
    set_socket_timeout(&ours, Timeout::Send, Some(WITHIN))?;
    Ok((ours, theirs))
}

/// The end of the hand the outer process holds.
pub(crate) struct Hand {
    /// `None` once it is gone. Held for one message and its answer: the
    /// messages of a box go through it one after the other.
    channel: Mutex<Option<OwnedFd>>,
    /// Where the line of numbers of a process says its number in the box.
    level: usize,
}

impl Hand {
    /// No hand: the outer process sends everything itself.
    pub(crate) fn nobody() -> Self {
        Self {
            channel: Mutex::new(None),
            level: 0,
        }
    }

    /// The hand at the other end of `channel`, in a box whose numbers stand
    /// at this place of a line of numbers.
    pub(crate) fn at_level(channel: OwnedFd, level: usize) -> Self {
        Self {
            channel: Mutex::new(Some(channel)),
            level,
        }
    }

    /// The hand of the box whose first process runs under this number here,
    /// asked while that one stands still. Where the system does not say at
    /// which place the numbers of the box stand, there is no hand.
    pub(crate) fn of(first: u32, channel: OwnedFd) -> Self {
        let status = std::fs::read_to_string(format!("/proc/{first}/status")).ok();
        let level = status.as_deref().and_then(level_in);
        level.map_or_else(Self::nobody, |level| Self::at_level(channel, level))
    }

    /// The channel, which is gone for good where a thread broke off while it
    /// held it: nobody knows how far a message had got.
    fn held(&self) -> MutexGuard<'_, Option<OwnedFd>> {
        match self.channel.lock() {
            Ok(held) => held,
            Err(broken) => {
                let mut held = broken.into_inner();
                *held = None;
                held
            }
        }
    }

    /// The number this process has in the box, by the word of the kernel;
    /// `None` where there is no hand to tell it to, or nobody says.
    ///
    /// The caller asks afterwards whether the call still waits: then the
    /// number was that of who asked, and not of somebody who got its number
    /// here since.
    pub(crate) fn number_of(&self, process: u32) -> Option<u32> {
        if self.held().is_none() {
            return None;
        }
        let status = std::fs::read_to_string(format!("/proc/{process}/status")).ok()?;
        number_in(&status, self.level)
    }

    /// Has the hand send one message.
    pub(crate) fn send(&self, job: &Job<'_>) -> Handed {
        let name = match job.to {
            None => None,
            Some(address) => match name_in(address) {
                Some(name) => Some(name),
                // To a file: the outer process sends through the file it
                // holds, and the hand opens no path.
                None => return Handed::NotTaken,
            },
        };
        let head = Head {
            sender: job.sender,
            flags: job.flags,
            length: job.bytes.len(),
            name: name.map(<[u8]>::len),
            carried: job.carried.len(),
        };
        let Some(head) = head.bytes() else {
            return Handed::NotTaken;
        };
        let mut held = self.held();
        let Some(channel) = held.as_ref() else {
            return Handed::NotTaken;
        };
        if !(job.still_asked)() {
            return Handed::Gone;
        }
        if give(channel, &head, name.unwrap_or_default(), job).is_err() {
            // The hand has not all of it, and with its end closed it never
            // will: it sends nothing of which a part is missing.
            *held = None;
            return Handed::NotTaken;
        }
        match hear(channel) {
            Ok(answer) => Handed::Went(answer),
            Err(_) => {
                *held = None;
                Handed::Went(Err(libc::ETIMEDOUT))
            }
        }
    }
}

/// Writes one message to the hand: its head with the socket, the name, the
/// descriptors that travel with it behind one byte, and the bytes.
fn give(channel: &OwnedFd, head: &[u8; HEAD], name: &[u8], job: &Job<'_>) -> io::Result<()> {
    send_with(channel, head, &[job.socket])?;
    send_all(channel, name)?;
    if !job.carried.is_empty() {
        let carried: Vec<BorrowedFd<'_>> = job.carried.iter().map(AsFd::as_fd).collect();
        send_with(channel, &[1], &carried)?;
    }
    send_all(channel, job.bytes)
}

/// Reads the answer to one message.
fn hear(channel: &OwnedFd) -> io::Result<Result<usize, i32>> {
    let mut answer = [0_u8; ANSWER];
    // No descriptor comes with an answer; one that did is closed here.
    drop(receive(channel, &mut answer)?);
    let error = i32::from_ne_bytes([answer[0], answer[1], answer[2], answer[3]]);
    let mut went = [0_u8; 8];
    went.copy_from_slice(&answer[4..]);
    Ok(if error == 0 {
        usize::try_from(u64::from_ne_bytes(went)).map_err(|_| libc::EIO)
    } else {
        Err(error)
    })
}

/// Writes these few bytes at once, with these descriptors beside them. Never
/// raises the signal for a closed connection: the error says it.
fn send_with(channel: &OwnedFd, bytes: &[u8], with: &[BorrowedFd<'_>]) -> io::Result<()> {
    let mut space = [MaybeUninit::<u8>::uninit(); rustix::cmsg_space!(ScmRights(MOST_CARRIED))];
    let mut beside = SendAncillaryBuffer::new(&mut space);
    if !beside.push(SendAncillaryMessage::ScmRights(with)) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    loop {
        match sendmsg(
            channel,
            &[IoSlice::new(bytes)],
            &mut beside,
            SendFlags::NOSIGNAL,
        ) {
            Ok(went) if went == bytes.len() => return Ok(()),
            Ok(_) => return Err(io::ErrorKind::WriteZero.into()),
            Err(Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
    }
}

/// Writes all of these bytes.
fn send_all(channel: &OwnedFd, mut bytes: &[u8]) -> io::Result<()> {
    while !bytes.is_empty() {
        match rustix::net::send(channel, bytes, SendFlags::NOSIGNAL) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(went) => bytes = &bytes[went.min(bytes.len())..],
            Err(Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

/// Reads exactly as many bytes as `into` has room for, and takes the
/// descriptors that came with them, each closed on `exec`.
fn receive(channel: &OwnedFd, into: &mut [u8]) -> io::Result<Vec<OwnedFd>> {
    let mut with = Vec::new();
    let mut filled = 0;
    while filled < into.len() {
        let mut space = [MaybeUninit::<u8>::uninit(); rustix::cmsg_space!(ScmRights(MOST_CARRIED))];
        let mut beside = RecvAncillaryBuffer::new(&mut space);
        let got = recvmsg(
            channel,
            &mut [IoSliceMut::new(&mut into[filled..])],
            &mut beside,
            RecvFlags::CMSG_CLOEXEC,
        );
        let got = match got {
            Ok(got) => got,
            Err(Errno::INTR) => continue,
            Err(error) => return Err(error.into()),
        };
        if got.bytes == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        filled += got.bytes;
        for message in beside.drain() {
            if let RecvAncillaryMessage::ScmRights(descriptors) = message {
                with.extend(descriptors);
            }
        }
    }
    Ok(with)
}

// ---------------------------------------------------------------------------
// Inside the box.
// ---------------------------------------------------------------------------

/// What the first process inside does before it puts the filter over itself:
/// it begins the hand, where it was started with one, and then gives up every
/// right in the thread that calls, which is the one that starts the program.
/// An error where a right is left there: then nothing is started.
pub(crate) fn begin_inside() -> io::Result<()> {
    if let Some(handed) = std::env::var_os(HANDED) {
        let number = handed.to_str().and_then(|word| word.parse::<i32>().ok());
        let number = number.ok_or_else(|| io::Error::other("the hand of the box has no number"))?;
        let channel = sys::started_with(number)?;
        // The program never has it.
        rustix::io::fcntl_setfd(&channel, FdFlags::CLOEXEC)?;
        let (tell, told) = mpsc::channel();
        std::thread::Builder::new()
            .name("hand".to_owned())
            .spawn(move || {
                // Every signal is the first thread's to read. And without
                // the right the kernel would refuse every message: better no
                // hand, and the outer process sends.
                let is_ready = sys::hold_back_everything().is_ok() && has_the_right();
                let _ = tell.send(is_ready);
                if is_ready {
                    serve(&channel);
                }
            })?;
        // It holds its signals back before anything goes on here. Whether it
        // serves is the outer process's to find out: an end that is closed
        // takes nothing.
        let _ = told.recv();
    }
    keep_no_right()
}

/// Whether the thread that calls may name another sender than itself.
fn has_the_right() -> bool {
    rustix::thread::capabilities(None)
        .is_ok_and(|sets| sets.effective.contains(CapabilitySet::SYS_ADMIN))
}

/// Gives up every right of the thread that calls, also what it would hand on
/// over an `exec`, and sees that none is left. The kernel gives none back.
fn keep_no_right() -> io::Result<()> {
    let none = CapabilitySets {
        effective: CapabilitySet::empty(),
        permitted: CapabilitySet::empty(),
        inheritable: CapabilitySet::empty(),
    };
    rustix::thread::clear_ambient_capability_set()?;
    rustix::thread::set_capabilities(None, none)?;
    let left = rustix::thread::capabilities(None)?;
    let handed_on = rustix::thread::capability_is_in_ambient_set(CapabilitySet::SYS_ADMIN)?;
    if left != none || handed_on {
        return Err(io::Error::other("the first process inside kept a right"));
    }
    Ok(())
}

/// One message as the hand took it.
struct Order {
    socket: OwnedFd,
    sender: u32,
    flags: i32,
    /// How many bytes of the room it was read into are its own.
    length: usize,
    name: Option<Vec<u8>>,
    carried: Vec<OwnedFd>,
}

/// The hand: takes one message after the other and sends each, until the
/// outer process is gone or says something that is no message.
pub(crate) fn serve(channel: &OwnedFd) {
    let mut bytes = vec![0_u8; LONGEST_MESSAGE];
    while let Ok(order) = take(channel, &mut bytes) {
        let answer = order.send(&bytes[..order.length]);
        if tell(channel, answer).is_err() {
            return;
        }
    }
}

/// Reads one message whole. Nothing is sent of one that is not.
fn take(channel: &OwnedFd, bytes: &mut [u8]) -> io::Result<Order> {
    let wrong = || io::Error::from(io::ErrorKind::InvalidData);
    let mut head = [0_u8; HEAD];
    let mut with = receive(channel, &mut head)?;
    let head = Head::read(&head).filter(|head| head.length <= bytes.len());
    let head = head.ok_or_else(wrong)?;
    // The socket, and nothing else.
    let (Some(socket), true) = (with.pop(), with.is_empty()) else {
        return Err(wrong());
    };
    let mut name = vec![0_u8; head.name.unwrap_or(0)];
    if !receive(channel, &mut name)?.is_empty() {
        return Err(wrong());
    }
    let carried = if head.carried > 0 {
        receive(channel, &mut [0_u8; 1])?
    } else {
        Vec::new()
    };
    if carried.len() != head.carried {
        return Err(wrong());
    }
    if !receive(channel, &mut bytes[..head.length])?.is_empty() {
        return Err(wrong());
    }
    Ok(Order {
        socket,
        sender: head.sender,
        flags: head.flags,
        length: head.length,
        name: head.name.map(|_| name),
        carried,
    })
}

impl Order {
    /// Makes the call, which never waits, with the sender it was told and
    /// the user and group of this process: a box has no others.
    fn send(&self, bytes: &[u8]) -> Result<usize, i32> {
        let sender = i32::try_from(self.sender).ok().and_then(Pid::from_raw);
        let who = UCred {
            pid: sender.ok_or(libc::EINVAL)?,
            uid: rustix::process::geteuid(),
            gid: rustix::process::getegid(),
        };
        let carried: Vec<BorrowedFd<'_>> = self.carried.iter().map(AsFd::as_fd).collect();
        let mut space = [MaybeUninit::<u8>::uninit();
            rustix::cmsg_space!(ScmRights(MOST_CARRIED), ScmCredentials(1))];
        let mut beside = SendAncillaryBuffer::new(&mut space);
        let has_room = (carried.is_empty()
            || beside.push(SendAncillaryMessage::ScmRights(&carried)))
            && beside.push(SendAncillaryMessage::ScmCredentials(who));
        if !has_room {
            return Err(libc::EINVAL);
        }
        // The flags are the outer process's, bit for bit.
        let flags = SendFlags::from_bits_retain(u32::from_ne_bytes(self.flags.to_ne_bytes()))
            | SendFlags::NOSIGNAL
            | SendFlags::DONTWAIT;
        let parts = [IoSlice::new(bytes)];
        let went = match &self.name {
            None => sendmsg(&self.socket, &parts, &mut beside, flags),
            Some(name) => SocketAddrUnix::new_abstract_name(name)
                .and_then(|to| sendmsg_addr(&self.socket, &to, &parts, &mut beside, flags)),
        };
        went.map_err(Errno::raw_os_error)
    }
}

/// Writes the answer to one message: the error, or how many bytes went.
fn tell(channel: &OwnedFd, answer: Result<usize, i32>) -> io::Result<()> {
    let (error, went) = match answer {
        Ok(went) => (0, u64::try_from(went).unwrap_or(u64::MAX)),
        // An error has a number that is not 0.
        Err(0) => (libc::EIO, 0),
        Err(error) => (error, 0),
    };
    let mut said = [0_u8; ANSWER];
    said[..4].copy_from_slice(&error.to_ne_bytes());
    said[4..].copy_from_slice(&went.to_ne_bytes());
    send_all(channel, &said)
}

#[cfg(test)]
#[path = "hand_tests.rs"]
mod tests;
