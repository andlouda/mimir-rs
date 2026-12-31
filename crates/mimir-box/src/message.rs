//! What a call that sends carries (`docs/SPEC.md`, "Die Wache am Ort des
//! Zugriffs"): read from the memory of the program for [`crate::calls`],
//! with every length and count bounded before anything is reserved for it.
//!
//! The bytes are read in pieces, right before they are sent, and none are
//! kept while a call waits. A second look at them is no gap: they are what
//! is said, and nothing is judged by them. Whom a message is for and what
//! goes beside it is copied once.

use std::io;
use std::os::fd::{AsRawFd, BorrowedFd, OwnedFd};

use crate::members::said_in;
use crate::sys;

/// The most bytes that are read and sent at once. A stream goes on with the
/// next piece; a single message that is longer than [`LONGEST_MESSAGE`] is
/// refused.
const PIECE: usize = 256 << 10;
/// The longest single message. The kernel's own bound is the room of the
/// socket, a few hundred thousand bytes on an ordinary machine.
pub(crate) const LONGEST_MESSAGE: usize = 1 << 20;
/// The most the kernel takes in one call, whatever is asked
/// (`MAX_RW_COUNT`): of a longer one it says that this much went.
const MOST_IN_ONE_CALL: usize = 0x7fff_f000;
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
pub(crate) const MESSAGE: usize = 56;

/// The kinds of records that go on beside a message (finding M1), by level
/// and kind. Every other one is refused as the kernel refuses one it does not
/// know (`EINVAL`): `IP_PKTINFO`, `IPV6_PKTINFO`, `IP_RETOPTS` and
/// `IPV6_RTHDR` choose the interface, the sender or the way of a packet
/// **after** its address was judged, `SCM_TXTIME` when it leaves, `SO_MARK`
/// which routes count, and what a later kernel adds nobody has looked at.
const GOES_ON: [(i32, i32); 8] = [
    // Descriptors: each is taken from the program and handed on.
    (libc::SOL_SOCKET, libc::SCM_RIGHTS),
    // Who sends: checked, and written as the kernel would.
    (libc::SOL_SOCKET, libc::SCM_CREDENTIALS),
    // Marks of the packet itself: the kind of service (also for ECN), how far
    // it goes, whether it may be cut.
    (libc::IPPROTO_IP, libc::IP_TOS),
    (libc::IPPROTO_IP, libc::IP_TTL),
    (libc::IPPROTO_IPV6, libc::IPV6_TCLASS),
    (libc::IPPROTO_IPV6, libc::IPV6_HOPLIMIT),
    (libc::IPPROTO_IPV6, libc::IPV6_DONTFRAG),
    // Several packets of one size to the same address (QUIC).
    (libc::IPPROTO_UDP, UDP_SEGMENT),
];
/// `linux/udp.h`.
const UDP_SEGMENT: i32 = 103;

/// The flags of a call that sends which go on. Any other makes it fail with
/// "not supported": `MSG_DONTROUTE` takes another way than the one that was
/// asked for, `MSG_FASTOPEN` connects as well, and may be put off.
const FLAGS: i32 = libc::MSG_OOB
    | libc::MSG_DONTWAIT
    | libc::MSG_EOR
    | libc::MSG_CONFIRM
    | libc::MSG_NOSIGNAL
    | libc::MSG_MORE
    | libc::MSG_ZEROCOPY
    // Two that say something of receiving: the kernel does not look at them
    // here, and programs hand them on all the same.
    | libc::MSG_WAITALL
    | libc::MSG_CMSG_CLOEXEC;

/// What a call that sends carries.
#[derive(Default)]
pub(crate) struct Sent {
    /// Where the bytes lie in the program, and how many they are.
    stretches: Vec<(u64, usize)>,
    pub(crate) whole: usize,
    /// How many of them are sent at once.
    at_once: usize,
    /// How many of them have gone.
    pub(crate) gone: usize,
    pub(crate) flags: i32,
    pub(crate) address: Option<Vec<u8>>,
    pub(crate) beside: Vec<u8>,
    /// The descriptors that go with the message, until it is sent.
    pub(crate) carried: Vec<OwnedFd>,
    /// Whether any do, also once they have gone: then this process makes the
    /// whole call itself (`crate::hand`).
    pub(crate) carries: bool,
    /// Where the number of bytes is written for a call that sends several
    /// messages; it then answers with the number of messages.
    pub(crate) counted_at: Option<u64>,
}

impl Sent {
    /// Of `sendto`.
    pub(crate) fn of_bytes(at: u64, length: u64, kind: i32) -> Result<Self, i32> {
        let length = usize::try_from(length).map_err(|_| libc::EINVAL)?;
        let mut sent = Self::default();
        sent.take_stretches(vec![(at, length)], kind)?;
        Ok(sent)
    }

    /// Reads a record of a message (`struct msghdr`) and what it points to.
    /// `process` is who sends, `handle` a handle on it.
    pub(crate) fn of_a_message(
        thread: u32,
        process: u32,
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
        for part in listed.as_chunks::<16>().0 {
            let at = word_at(part, 0).ok_or(libc::EFAULT)?;
            let length = word_at(part, 8).ok_or(libc::EFAULT)?;
            // One that is negative for the kernel.
            let length = isize::try_from(length).map_err(|_| libc::EINVAL)?;
            stretches.push((at, length.unsigned_abs()));
        }
        let mut sent = Self::default();
        sent.take_stretches(stretches, kind)?;
        let beside = usize::try_from(word(40)?).map_err(|_| libc::ENOBUFS)?;
        if beside > MOST_BESIDE {
            return Err(libc::ENOBUFS);
        }
        if word(32)? != 0 && beside > 0 {
            sent.beside = read(thread, word(32)?, beside)?;
            sent.carry(handle, &|| own_number_of(process))?;
        }
        sent.address = address_at(thread, word(0)?, word(8)?)?;
        Ok(sent)
    }

    /// Whether these flags go on with a message of this kind; the error where
    /// they do not. `is_of_the_network` for a socket of the network.
    ///
    /// A single message to the network is not kept open (`MSG_MORE`): the
    /// kernel would hold it for the address it was begun with, and any later
    /// `write`, of which nobody is asked, would send it to whoever is there by
    /// then (the mistake of finding M3 of the review of `w-box5` once more).
    pub(crate) fn flags_go_on(flags: i32, kind: i32, is_of_the_network: bool) -> Result<(), i32> {
        let is_kept_open = flags & libc::MSG_MORE != 0;
        if flags & !FLAGS != 0 || (is_kept_open && is_of_the_network && kind == libc::SOCK_DGRAM) {
            return Err(libc::EOPNOTSUPP);
        }
        Ok(())
    }

    /// Notes where the bytes are. A message cannot be cut; of a stream so
    /// much counts as the kernel takes in one call.
    fn take_stretches(&mut self, stretches: Vec<(u64, usize)>, kind: i32) -> Result<(), i32> {
        let is_a_stream = kind == libc::SOCK_STREAM;
        let (most, at_once) = if is_a_stream {
            (MOST_IN_ONE_CALL, PIECE)
        } else {
            (LONGEST_MESSAGE, LONGEST_MESSAGE)
        };
        self.whole = 0;
        self.at_once = at_once;
        for (at, length) in stretches {
            let left = most - self.whole;
            if length > left && !is_a_stream {
                return Err(libc::EMSGSIZE);
            }
            let length = length.min(left);
            self.whole += length;
            if length > 0 {
                self.stretches.push((at, length));
            }
        }
        Ok(())
    }

    /// Where the bytes lie that go next: all of a single message, and of a
    /// stream the next piece.
    pub(crate) fn next_piece(&self) -> Vec<(u64, usize)> {
        let mut passed = self.gone;
        let mut left = self.at_once;
        let mut piece = Vec::new();
        for (at, length) in &self.stretches {
            if passed >= *length {
                passed -= length;
                continue;
            }
            let from = at.wrapping_add(passed as u64);
            let more = (length - passed).min(left);
            passed = 0;
            left -= more;
            piece.push((from, more));
            if left == 0 {
                break;
            }
        }
        piece
    }

    /// What goes beside a message is a row of records. Each has to be of a
    /// kind that goes on ([`GOES_ON`]). Descriptors are numbers of the
    /// program: each is taken from it, and its number here is written in its
    /// place. Who sends is written as the kernel would say it
    /// ([`as_the_kernel_says`]); `own_number` is the number the sender has
    /// where it stands.
    ///
    /// The records are read as the kernel reads them (`CMSG_NXTHDR`): what is
    /// behind the last whole one is nothing. Every length is one the program
    /// wrote (finding L2: a sum of two of them ran over).
    pub(crate) fn carry(
        &mut self,
        handle: BorrowedFd<'_>,
        own_number: &dyn Fn() -> Option<u32>,
    ) -> Result<(), i32> {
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
            let level = number_at(&self.beside, at + 8).ok_or(libc::EINVAL)?;
            let kind = number_at(&self.beside, at + 12).ok_or(libc::EINVAL)?;
            if !GOES_ON.contains(&(level, kind)) {
                return Err(libc::EINVAL);
            }
            let carries = at + HEAD..end;
            match (level, kind) {
                (libc::SOL_SOCKET, libc::SCM_RIGHTS) => {
                    let mut one = carries.start;
                    while one + 4 <= end {
                        if self.carried.len() == MOST_CARRIED {
                            return Err(libc::EINVAL);
                        }
                        let theirs = number_at(&self.beside, one).ok_or(libc::EINVAL)?;
                        let ours = sys::descriptor_of(handle, theirs).map_err(errno)?;
                        self.beside[one..one + 4].copy_from_slice(&ours.as_raw_fd().to_ne_bytes());
                        self.carried.push(ours);
                        self.carries = true;
                        one += 4;
                    }
                }
                (libc::SOL_SOCKET, libc::SCM_CREDENTIALS) => {
                    let said = as_the_kernel_says(&self.beside[carries.clone()], own_number())?;
                    self.beside[carries].copy_from_slice(&said);
                }
                _ => {}
            }
            // `end` is no more than what was read, so this cannot run over.
            at = end.next_multiple_of(8);
        }
        Ok(())
    }
}

/// What is sent for a record that says who sends (`struct ucred`: the number
/// of the process, the user, the group). A program can say its own number and
/// no other (`unix(7)`), and hears "not permitted" as without a box where it
/// says another. What goes on is what the kernel puts into every message of
/// whoever makes the call: the outer process, and its user and group. So the
/// record says no more than none would, and nothing of what the program wrote
/// in it is believed.
///
/// Where the hand of the box makes the call (`crate::hand`), this record is
/// not handed on at all: the hand writes one of its own, with the number the
/// kernel has for who asked. The check here comes before both.
fn as_the_kernel_says(said: &[u8], own_number: Option<u32>) -> Result<[u8; 12], i32> {
    let number = number_at(said, 0).filter(|_| said.len() == 12);
    let number = number.ok_or(libc::EINVAL)?;
    if own_number.is_none() || u32::try_from(number).ok() != own_number {
        return Err(libc::EPERM);
    }
    let mut record = [0_u8; 12];
    record[..4].copy_from_slice(&std::process::id().to_ne_bytes());
    record[4..8].copy_from_slice(&rustix::process::geteuid().as_raw().to_ne_bytes());
    record[8..].copy_from_slice(&rustix::process::getegid().as_raw().to_ne_bytes());
    Ok(record)
}

/// The number a process has where it stands itself: the last one in the line
/// `NSpid` (`proc_pid_status(5)`).
fn own_number_of(process: u32) -> Option<u32> {
    let status = std::fs::read_to_string(format!("/proc/{process}/status")).ok()?;
    said_in(&status, "NSpid:")?
        .split_whitespace()
        .next_back()?
        .parse()
        .ok()
}

/// Copies an address. `None` where the call names none.
pub(crate) fn address_at(thread: u32, at: u64, length: u64) -> Result<Option<Vec<u8>>, i32> {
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

/// The number the system has for an error; "not allowed" where it has none.
pub(crate) fn errno(error: io::Error) -> i32 {
    error.raw_os_error().unwrap_or(libc::EACCES)
}

#[cfg(test)]
#[path = "message_tests.rs"]
mod tests;
