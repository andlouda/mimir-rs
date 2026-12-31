//! What the outer process and the hand of a box say to each other, byte by
//! byte ([`crate::hand`]), and how the number of a sender is read. Its tests
//! stand with those of the hand (`hand_tests.rs`).

use std::io;

use crate::members::said_in;
use crate::message::LONGEST_MESSAGE;

/// How long what stands before a message is, where the name begins in it, and
/// how long a word of the hand is.
pub(crate) const HEAD: usize = 128;
const NAME_AT: usize = 20;
pub(crate) const WORD: usize = 12;
/// The longest name that is no file (`struct sockaddr_un`, without the byte 0
/// it begins with).
pub(crate) const LONGEST_NAME: usize = 107;
/// The line in which the system says which number a process has in each
/// process namespace it is seen from (`proc_pid_status(5)`).
const NUMBERS: &str = "NStgid:";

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
pub(crate) const READY: Word = Some(Ok(0));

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
