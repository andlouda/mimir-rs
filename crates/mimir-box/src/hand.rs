//! The hand of a box (`docs/SPEC.md`, "Die Hand in der Box"): who sent a
//! message is true for whoever receives it inside.
//!
//! The outer process makes every call that sends itself ([`crate::calls`]),
//! so the kernel says of every message that the outer process sent it, and
//! that one has no number where the box counts: a receiver that asks who
//! sent (`SO_PASSCRED`) heard 0. Only a process inside the box that has a
//! right over it (`CAP_SYS_ADMIN`) may name another sender than itself
//! (`unix(7)`, `SCM_CREDENTIALS`). So a small process of its own, the second
//! one of the box, sends the messages that go over a socket of this machine,
//! and names who asked. It has that right and no other.
//!
//! **The hand judges nothing and reads nothing of a program.** The outer
//! process judges as before and hands on its own copies: the second
//! descriptor of the socket, the bytes, and the name where there is one
//! ([`Job`]). The number of the sender is the kernel's word about the process
//! that asked ([`Hand::number_of`]). A descriptor that travels with a message
//! never comes here ([`crate::calls`], `Call::send`).
//!
//! **What the box can do to it.** It cannot look into it: the hand has a
//! right the programs lack, and is not dumpable ([`stand_ready`]). It can
//! end it, stop it, or take its descriptors away (`prlimit`): it is a process
//! of the same user. Then the outer process sends as it did before there was
//! a hand ([`Handed::NotTaken`]): the receiver hears 0 again, and nothing
//! passes the judgement.
//!
//! **No message twice, and none lost without a word.** A message goes in two
//! steps. The outer process shows what comes and gives the socket, and the
//! hand says whether it has it; then come the word to go on and the bytes.
//! Before the last byte is written the hand has certainly sent nothing. After
//! it, without an answer, nobody knows ([`Handed::Unknown`]).

use std::ffi::OsString;
use std::io::{self, IoSlice, IoSliceMut};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use rustix::event::{poll, PollFd, PollFlags};
use rustix::io::{Errno, FdFlags};
use rustix::net::sockopt::{set_socket_timeout, Timeout};
use rustix::net::{
    recvmsg, sendmsg, sendmsg_addr, socketpair, AddressFamily, RecvAncillaryBuffer,
    RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer, SendAncillaryMessage, SendFlags,
    SocketAddrUnix, SocketFlags, SocketType, UCred,
};
use rustix::pipe::PipeFlags;
use rustix::process::{DumpableBehavior, Gid, Pid, Uid};
use rustix::thread::{CapabilitySet, CapabilitySets};

use crate::guard::{timespec, Stem};
use crate::members::said_in;
use crate::message::LONGEST_MESSAGE;
use crate::{filter, sys, walls};

/// The variable in which the hand finds the number of the descriptor it hears
/// the outer process through. It is the only one it is started with.
const HANDED: &str = "MIMIR_BOX_HAND";
/// How long the outer process waits for the hand to take something, and for
/// each of its words. Nothing the hand does waits for anybody else: it takes
/// longer only where it was stopped, or on a machine at a standstill.
const WITHIN: Duration = Duration::from_secs(5);
/// How long is waited for the end of a hand that was ended.
const ENDS_WITHIN: Duration = Duration::from_secs(2);
/// How many calls may stand at the hand at once. The threads that judge are
/// shared with every other call of the box: some are always left for those.
const MOST_AT_THE_HAND: usize = 8;
/// How long until a call comes back that found no place there.
pub(crate) const A_TURN: Duration = Duration::from_millis(2);
/// How long what stands before a message is, where the name begins in it, and
/// how long a word of the hand is.
const HEAD: usize = 128;
const NAME_AT: usize = 20;
const WORD: usize = 12;
/// The longest name that is no file (`struct sockaddr_un`, without the byte 0
/// it begins with).
const LONGEST_NAME: usize = 107;
/// What the outer process says once the hand has the socket: that the bytes
/// follow, or that the message is taken back.
const GO: u8 = 1;
const TAKEN_BACK: u8 = 0;
/// The line in which the system says which number a process has in each
/// process namespace it is seen from (`proc_pid_status(5)`).
const NUMBERS: &str = "NStgid:";

/// One message for the hand: the copies the outer process judged.
pub(crate) struct Job<'a> {
    /// The second descriptor of the socket of the program. It stays open
    /// here until the hand has closed its own: so the hand is never the last
    /// to close one, and clears away nothing that still lies in it.
    pub(crate) socket: BorrowedFd<'a>,
    pub(crate) bytes: &'a [u8],
    pub(crate) flags: i32,
    /// The address the message goes to, as the kernel reads one, where it
    /// names one.
    pub(crate) to: Option<&'a [u8]>,
    /// Who sends, by the number it has in the box ([`Hand::number_of`]).
    pub(crate) sender: u32,
    /// Whether whoever asked still waits for this call. Asked once more
    /// right before the word to go on: a message may have waited for the one
    /// before it, and the number of its sender names that process only for as
    /// long as it waits.
    pub(crate) still_asked: &'a dyn Fn() -> bool,
}

/// What came of a message that was given to the hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Handed {
    /// Whoever asked is gone: nothing was sent, and nobody is to send it.
    Gone,
    /// The hand made the call, and this is how it went.
    Went(Result<usize, i32>),
    /// The hand had all of the message and its answer never came: it may have
    /// gone, so it is not sent a second time.
    Unknown,
    /// The hand has not sent it and never will: there is none, it is gone, or
    /// the message is not one for it. Whoever asked sends it.
    NotTaken,
    /// Others stand before it: to be asked again in a moment.
    Busy,
}

/// What stands before a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Head<'a> {
    pub(crate) sender: u32,
    pub(crate) flags: i32,
    /// How many bytes follow.
    pub(crate) length: usize,
    /// The name it goes to, where the message has one.
    pub(crate) name: Option<&'a [u8]>,
}

impl<'a> Head<'a> {
    /// As it is written. `None` for one that is not within the bounds
    /// [`Head::read`] holds.
    pub(crate) fn bytes(&self) -> Option<[u8; HEAD]> {
        let name = self.name.unwrap_or_default();
        if self.sender == 0 || self.length > LONGEST_MESSAGE || name.len() > LONGEST_NAME {
            return None;
        }
        let mut bytes = [0_u8; HEAD];
        bytes[..4].copy_from_slice(&self.sender.to_ne_bytes());
        bytes[4..8].copy_from_slice(&self.flags.to_ne_bytes());
        bytes[8..12].copy_from_slice(&u32::try_from(self.length).ok()?.to_ne_bytes());
        bytes[12] = u8::try_from(name.len()).ok()?;
        bytes[13] = u8::from(self.name.is_some());
        bytes[NAME_AT..NAME_AT + name.len()].copy_from_slice(name);
        Some(bytes)
    }

    /// As it is read, with every bound held: nothing is read for a number
    /// that is out of them.
    pub(crate) fn read(bytes: &'a [u8; HEAD]) -> Option<Self> {
        let number = |at: usize| {
            let four = [bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]];
            u32::from_ne_bytes(four)
        };
        let sender = number(0);
        let flags = i32::from_ne_bytes(number(4).to_ne_bytes());
        let length = usize::try_from(number(8)).ok()?;
        let named = usize::from(bytes[12]);
        if sender == 0 || length > LONGEST_MESSAGE || named > LONGEST_NAME {
            return None;
        }
        let name = match bytes[13] {
            0 if named == 0 => None,
            1 => Some(&bytes[NAME_AT..NAME_AT + named]),
            _ => return None,
        };
        let is_free = |part: &[u8]| part.iter().all(|byte| *byte == 0);
        let is_whole = is_free(&bytes[14..NAME_AT]) && is_free(&bytes[NAME_AT + named..]);
        is_whole.then_some(Self {
            sender,
            flags,
            length,
            name,
        })
    }
}

/// A word of the hand: how a call went, or that it has nothing to make one
/// with (`None`).
pub(crate) type Word = Option<Result<usize, i32>>;
/// It is there, or has what it needs.
const READY: Word = Some(Ok(0));

/// A word as it is written: the error, 0 for none and -1 for "not taken",
/// and how many bytes went.
pub(crate) fn written(word: Word) -> [u8; WORD] {
    let (error, went) = match word {
        None => (-1, 0),
        Some(Ok(went)) => (0, u64::try_from(went).unwrap_or(u64::MAX)),
        // An error has a number above 0.
        Some(Err(error)) => (if error > 0 { error } else { libc::EIO }, 0),
    };
    let mut bytes = [0_u8; WORD];
    bytes[..4].copy_from_slice(&error.to_ne_bytes());
    bytes[4..].copy_from_slice(&went.to_ne_bytes());
    bytes
}

/// A word as it is read. An error for one the hand does not say.
pub(crate) fn read_word(bytes: &[u8; WORD]) -> io::Result<Word> {
    let error = i32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let mut went = [0_u8; 8];
    went.copy_from_slice(&bytes[4..]);
    let went = usize::try_from(u64::from_ne_bytes(went)).ok();
    match (error, went) {
        (0, Some(went)) if went <= LONGEST_MESSAGE => Ok(Some(Ok(went))),
        (-1, Some(0)) => Ok(None),
        (1.., Some(0)) => Ok(Some(Err(error))),
        _ => Err(io::ErrorKind::InvalidData.into()),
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
/// process keeps, which gives up after a while ([`WITHIN`]), and the other.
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

// ---------------------------------------------------------------------------
// In the outer process.
// ---------------------------------------------------------------------------

/// The process of the hand, a child of the outer process.
///
/// Its end is collected by a thread that does nothing else. It has to be: the
/// first process inside has not ended for whoever waits for it before every
/// other process of the box is gone, and one that nobody collects is not
/// (`zap_pid_ns_processes` in the kernel).
pub(crate) struct Process(OwnedFd);

impl Process {
    /// `waits` is the thread that collects it.
    pub(crate) fn of(mut child: Child, waits: Stem) -> io::Result<Self> {
        // Before anybody can collect it: so the handle is on this process.
        let handle = match sys::handle_of(child.id()) {
            Ok(handle) => handle,
            Err(error) => {
                child.kill()?;
                child.wait()?;
                return Err(error);
            }
        };
        let collected = waits.give(Box::new(move || {
            let _ = child.wait();
        }));
        if let Err(collects) = collected {
            sys::reach(handle.as_fd(), libc::SIGKILL);
            collects();
            return Err(io::Error::other("nobody would collect the hand"));
        }
        Ok(Self(handle))
    }

    /// Ends it, and says whether it has ended. It begins no other call from
    /// here on in any case, also where it was stopped (`SIGSTOP`).
    pub(crate) fn end(&self) -> bool {
        sys::reach(self.0.as_fd(), libc::SIGKILL);
        let until = Instant::now() + ENDS_WITHIN;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            // A handle can be read from once its process has ended
            // (`pidfd_open(2)`).
            let mut on = [PollFd::new(&self.0, PollFlags::IN)];
            match poll(&mut on, Some(&timespec(left))) {
                Ok(ready) => return ready > 0,
                Err(Errno::INTR) if !left.is_zero() => {}
                Err(_) => return false,
            }
        }
    }
}

/// What the outer process holds of a hand that is there.
struct Held {
    channel: OwnedFd,
    /// `None` in the tests, where a thread is the hand.
    process: Option<Process>,
}

/// The hand, as the outer process knows it.
pub(crate) struct Hand {
    /// `None` once it is gone. Held for one message and its answer: the
    /// messages of a box go through it one after the other.
    held: Mutex<Option<Held>>,
    /// Whether there is none, or none any more: known without waiting.
    is_gone: AtomicBool,
    /// How many calls stand at it.
    at_it: AtomicUsize,
    /// Where the line of numbers of a process says its number in the box.
    level: usize,
}

/// A place at the hand, for as long as this value is there.
struct Turn<'a>(&'a AtomicUsize);

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Hand {
    fn with(held: Option<Held>, level: usize) -> Self {
        Self {
            is_gone: AtomicBool::new(held.is_none()),
            held: Mutex::new(held),
            at_it: AtomicUsize::new(0),
            level,
        }
    }

    /// No hand: the outer process sends everything itself.
    pub(crate) fn nobody() -> Self {
        Self::with(None, 0)
    }

    /// Whoever serves at the other end of `channel`, for processes whose
    /// numbers stand at this place of a line of numbers.
    pub(crate) fn at_level(channel: OwnedFd, process: Option<Process>, level: usize) -> Self {
        Self::with(Some(Held { channel, process }), level)
    }

    /// Starts the hand of the box whose first process runs under the number
    /// `first` here and stands still: nothing else runs in the box yet.
    /// `words` make this program one that is started inside
    /// ([`crate::Job::first`]).
    ///
    /// Called by the thread that has left the numbers and has started the
    /// first process: its next child is the second process of the box.
    ///
    /// Where no hand comes about there is none, and the box is what it was
    /// before there were any. An error only where one was started and cannot
    /// be held, or is not ready and does not end: nothing may run beside a
    /// process with a right over the box that has not closed itself off.
    pub(crate) fn begin(words: &[OsString], first: u32, waits: Stem) -> io::Result<Self> {
        let status = std::fs::read_to_string(format!("/proc/{first}/status")).ok();
        // Where the system does not say at which place the numbers of the
        // box stand, nobody could be named.
        let Some(level) = status.as_deref().and_then(level_in) else {
            return Ok(Self::nobody());
        };
        let Ok((ours, theirs)) = pair() else {
            return Ok(Self::nobody());
        };
        let Ok(child) = start(words, theirs) else {
            return Ok(Self::nobody());
        };
        // From here on a process is there: whatever goes wrong with keeping
        // hold of it ends the box before it begins.
        let process = Process::of(child, waits)?;
        if matches!(hear(&ours), Ok(word) if word == READY) {
            return Ok(Self::at_level(ours, Some(process), level));
        }
        if process.end() {
            Ok(Self::nobody())
        } else {
            Err(io::Error::other("the hand of the box does not end"))
        }
    }

    /// What is held of it. It is gone for good where a thread broke off
    /// meanwhile: nobody knows how far a message had got.
    fn held(&self) -> MutexGuard<'_, Option<Held>> {
        self.held.lock().unwrap_or_else(|broken| {
            let mut held = broken.into_inner();
            self.give_up(&mut held);
            held
        })
    }

    /// Ends the hand, for good, before anybody is told anything: nothing more
    /// is sent by it from here on.
    fn give_up(&self, held: &mut Option<Held>) {
        self.is_gone.store(true, Ordering::SeqCst);
        if let Some(Held { channel, process }) = held.take() {
            if let Some(process) = process {
                process.end();
            }
            drop(channel);
        }
    }

    /// The number this process has in the box, by the word of the kernel;
    /// `None` where there is no hand to tell it to, or nobody says.
    ///
    /// The caller asks afterwards whether the call still waits: then the
    /// number was that of who asked, and not of somebody who got its number
    /// here since.
    pub(crate) fn number_of(&self, process: u32) -> Option<u32> {
        if self.is_gone.load(Ordering::SeqCst) {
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
            name,
        };
        let Some(head) = head.bytes() else {
            return Handed::NotTaken;
        };
        let turn = Turn(&self.at_it);
        if self.at_it.fetch_add(1, Ordering::SeqCst) >= MOST_AT_THE_HAND {
            return Handed::Busy;
        }
        let mut held = self.held();
        let handed = match held.as_ref() {
            None => Ok(Handed::NotTaken),
            Some(hand) => through(&hand.channel, &head, job),
        };
        let handed = handed.unwrap_or_else(|handed| {
            self.give_up(&mut held);
            handed
        });
        drop(held);
        drop(turn);
        handed
    }
}

/// Starts the process of the hand, with nothing but the end it hears this
/// process through: no variable but the one that says its number, and nothing
/// at the three usual descriptors.
fn start(words: &[OsString], theirs: OwnedFd) -> io::Result<Child> {
    let mut command = Command::new("/proc/self/exe");
    command
        .env_clear()
        .env(HANDED, theirs.as_raw_fd().to_string())
        .arg0("mimir")
        .args(words)
        // As for any first process: a directory and a program. Neither is
        // looked at; the second says to whoever lists processes what it is.
        .args(["/", "hand"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // Which step failed is of no interest here. The end that reads stays
    // until the start is over, or a word nobody could read would end it.
    let (_told, tells) = rustix::pipe::pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK)?;
    // With the command goes this process's copy of the other end: the end of
    // the hand is then heard at ours.
    sys::start_first(&mut command, walls::enter_as_hand, tells, [theirs])
}

/// One message through the hand at the other end of this channel: what became
/// of it, as an error where the two no longer understand each other and the
/// hand has to go.
fn through(channel: &OwnedFd, head: &[u8; HEAD], job: &Job<'_>) -> Result<Handed, Handed> {
    match show(channel, head, job.socket) {
        Ok(()) => {}
        // Nothing was written: the hand knows nothing of this message, and
        // takes the next one (finding L1: descriptors of other programs of
        // the user count towards the first of these).
        Err(Errno::TOOMANYREFS | Errno::NOBUFS | Errno::NOMEM) => return Ok(Handed::NotTaken),
        Err(_) => return Err(Handed::NotTaken),
    }
    match hear(channel) {
        Ok(Some(Ok(_))) => {}
        // It did not get the socket: somebody took its descriptors away.
        Ok(None) => return Ok(Handed::NotTaken),
        Ok(Some(Err(_))) | Err(_) => return Err(Handed::NotTaken),
    }
    if !(job.still_asked)() {
        // Its word is waited for: then it has closed its descriptor.
        let is_heard = send_all(channel, &[TAKEN_BACK]).and_then(|()| hear(channel));
        return is_heard.map(|_| Handed::Gone).map_err(|_| Handed::Gone);
    }
    // It sends nothing of which a byte is missing. Where there are none, the
    // word itself is the last byte.
    if send_all(channel, &[GO])
        .and_then(|()| send_all(channel, job.bytes))
        .is_err()
    {
        return Err(Handed::NotTaken);
    }
    match hear(channel) {
        Ok(Some(went)) => Ok(Handed::Went(went)),
        Ok(None) | Err(_) => Err(Handed::Unknown),
    }
}

/// Shows the hand what comes, with the socket beside it. An error where
/// nothing was written, but for `EPIPE`, after which nobody may go on.
fn show(channel: &OwnedFd, head: &[u8; HEAD], socket: BorrowedFd<'_>) -> Result<(), Errno> {
    let with = [socket];
    let mut space = [MaybeUninit::<u8>::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut beside = SendAncillaryBuffer::new(&mut space);
    if !beside.push(SendAncillaryMessage::ScmRights(&with)) {
        return Err(Errno::INVAL);
    }
    loop {
        let parts = [IoSlice::new(head)];
        match sendmsg(channel, &parts, &mut beside, SendFlags::NOSIGNAL) {
            Ok(HEAD) => return Ok(()),
            Ok(_) => return Err(Errno::PIPE),
            Err(Errno::INTR) => {}
            Err(error) => return Err(error),
        }
    }
}

/// Reads a word of the hand.
fn hear(channel: &OwnedFd) -> io::Result<Word> {
    let mut bytes = [0_u8; WORD];
    // No descriptor comes with one; one that did is closed here.
    drop(receive(channel, &mut bytes)?);
    read_word(&bytes)
}

// ---------------------------------------------------------------------------
// On both sides. Nothing here asks for memory: the hand could get none.
// ---------------------------------------------------------------------------

/// Writes all of these bytes. Never raises the signal for a closed
/// connection: the error says it.
fn send_all(channel: &OwnedFd, mut bytes: &[u8]) -> io::Result<()> {
    while !bytes.is_empty() {
        let parts = [IoSlice::new(bytes)];
        let mut nothing = SendAncillaryBuffer::default();
        match sendmsg(channel, &parts, &mut nothing, SendFlags::NOSIGNAL) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(went) => bytes = &bytes[went.min(bytes.len())..],
            Err(Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

/// Reads exactly as many bytes as `into` has room for, and takes the
/// descriptor that came with them. More than one is an error.
fn receive(channel: &OwnedFd, into: &mut [u8]) -> io::Result<Option<OwnedFd>> {
    let mut with = None;
    let mut filled = 0;
    while filled < into.len() {
        let mut space = [MaybeUninit::<u8>::uninit(); rustix::cmsg_space!(ScmRights(1))];
        let mut beside = RecvAncillaryBuffer::new(&mut space);
        let mut parts = [IoSliceMut::new(&mut into[filled..])];
        let got = recvmsg(channel, &mut parts, &mut beside, RecvFlags::CMSG_CLOEXEC);
        let got = match got {
            Ok(got) => got.bytes,
            Err(Errno::INTR) => continue,
            Err(error) => return Err(error.into()),
        };
        if got == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        filled += got;
        for message in beside.drain() {
            let RecvAncillaryMessage::ScmRights(descriptors) = message else {
                continue;
            };
            for descriptor in descriptors {
                if with.replace(descriptor).is_some() {
                    return Err(io::ErrorKind::InvalidData.into());
                }
            }
        }
    }
    Ok(with)
}

// ---------------------------------------------------------------------------
// In the hand.
// ---------------------------------------------------------------------------

/// The user and the group the hand names: those of its box, which has no
/// others.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Who {
    user: Uid,
    group: Gid,
}

impl Who {
    pub(crate) fn of_this_process() -> Self {
        Self {
            user: rustix::process::geteuid(),
            group: rustix::process::getegid(),
        }
    }
}

/// Whether this process was started as a hand. Never the first process of a
/// box, whatever stands in the environment of its pane.
pub(crate) fn is_asked_for() -> bool {
    rustix::process::getpid() != Pid::INIT && std::env::var_os(HANDED).is_some()
}

/// Is the hand, until the outer process is gone. Comes back only where it
/// could not become one: then it has said nothing, and the box has none.
pub(crate) fn be() -> io::Error {
    let who = Who::of_this_process();
    match stand_ready() {
        Err(error) => error,
        Ok((channel, mut room)) => {
            if send_all(&channel, &written(READY)).is_ok() {
                serve(&channel, who, &mut room);
            }
            // Whatever the library clears away here that is not on the list
            // of the filter ends the process as well.
            std::process::exit(0)
        }
    }
}

/// Everything the hand does before it says that it is there. Nothing runs in
/// the box meanwhile. An error at any step is no hand.
fn stand_ready() -> io::Result<(OwnedFd, Vec<u8>)> {
    // Nobody looks into it: the first of two reasons. The second is the right
    // it has and nobody else in the box (`ptrace(2)`, "Ptrace access mode
    // checking", steps 4 and 5).
    rustix::process::set_dumpable_behavior(DumpableBehavior::NotDumpable)?;
    let number = std::env::var_os(HANDED);
    let number = number.and_then(|number| number.to_str()?.parse::<i32>().ok());
    let number = number.ok_or_else(|| io::Error::other("the hand of the box has no number"))?;
    let channel = sys::started_with(number)?;
    rustix::io::fcntl_setfd(&channel, FdFlags::CLOEXEC)?;
    // All the memory it will need: it can ask for none afterwards.
    let room = vec![0_u8; LONGEST_MESSAGE];
    keep_one_right_only()?;
    let list = u32::try_from(number).ok().and_then(filter::of_the_hand);
    let list = list.ok_or_else(|| io::Error::from_raw_os_error(libc::ENOSYS))?;
    sys::close_off(&list)?;
    Ok((channel, room))
}

/// Gives up every right but the one to name who sent a message, also what
/// would be handed on over an `exec`, and sees that it is so.
fn keep_one_right_only() -> io::Result<()> {
    let one = CapabilitySets {
        effective: CapabilitySet::SYS_ADMIN,
        permitted: CapabilitySet::SYS_ADMIN,
        inheritable: CapabilitySet::empty(),
    };
    rustix::thread::clear_ambient_capability_set()?;
    // Refused where it does not have the right.
    rustix::thread::set_capabilities(None, one)?;
    let left = rustix::thread::capabilities(None)?;
    let handed_on = rustix::thread::capability_is_in_ambient_set(CapabilitySet::SYS_ADMIN)?;
    if left != one || handed_on {
        return Err(io::Error::other("the hand has other rights than its one"));
    }
    Ok(())
}

/// Takes one message after the other and sends each, until the outer process
/// is gone or says something that is no message. `room` is for the bytes of
/// the longest one.
pub(crate) fn serve(channel: &OwnedFd, who: Who, room: &mut [u8]) {
    while serve_one(channel, who, room).is_ok() {}
}

fn serve_one(channel: &OwnedFd, who: Who, room: &mut [u8]) -> io::Result<()> {
    let wrong = || io::Error::from(io::ErrorKind::InvalidData);
    let mut head = [0_u8; HEAD];
    let socket = receive(channel, &mut head)?;
    let head = Head::read(&head).ok_or_else(wrong)?;
    let bytes = room.get_mut(..head.length).ok_or_else(wrong)?;
    let Some(socket) = socket else {
        // The kernel had no number for it left (`prlimit`).
        return send_all(channel, &written(None));
    };
    send_all(channel, &written(READY))?;
    let mut word = [0_u8; 1];
    if receive(channel, &mut word)?.is_some() {
        return Err(wrong());
    }
    let word = match word {
        [TAKEN_BACK] => READY,
        [GO] => {
            if receive(channel, bytes)?.is_some() {
                return Err(wrong());
            }
            Some(send_as(&socket, &head, bytes, who))
        }
        _ => return Err(wrong()),
    };
    // Before the answer: until then the outer process has its own open, so
    // this is never the last one ([`Job::socket`]).
    drop(socket);
    send_all(channel, &written(word))
}

/// Makes the call, which never waits, with the sender it was told.
fn send_as(socket: &OwnedFd, head: &Head<'_>, bytes: &[u8], who: Who) -> Result<usize, i32> {
    let sender = i32::try_from(head.sender).ok().and_then(Pid::from_raw);
    let sender = UCred {
        pid: sender.ok_or(libc::EINVAL)?,
        uid: who.user,
        gid: who.group,
    };
    let mut space = [MaybeUninit::<u8>::uninit(); rustix::cmsg_space!(ScmCredentials(1))];
    let mut beside = SendAncillaryBuffer::new(&mut space);
    if !beside.push(SendAncillaryMessage::ScmCredentials(sender)) {
        return Err(libc::EINVAL);
    }
    // The flags are the outer process's, bit for bit.
    let flags = SendFlags::from_bits_retain(u32::from_ne_bytes(head.flags.to_ne_bytes()))
        | SendFlags::NOSIGNAL
        | SendFlags::DONTWAIT;
    let parts = [IoSlice::new(bytes)];
    let went = match head.name {
        None => sendmsg(socket, &parts, &mut beside, flags),
        Some(name) => SocketAddrUnix::new_abstract_name(name)
            .and_then(|to| sendmsg_addr(socket, &to, &parts, &mut beside, flags)),
    };
    went.map_err(Errno::raw_os_error)
}

#[cfg(test)]
#[path = "hand_tests.rs"]
mod tests;
