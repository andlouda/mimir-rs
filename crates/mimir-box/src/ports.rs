//! Who is at a port of this machine (`docs/SPEC.md`, "Die Wache am Ort des
//! Zugriffs"), by the word of the kernel. Asked for every connection to this
//! machine, so it has to be cheap.
//!
//! For connections the kernel is asked for the sockets that **listen at this
//! port** and gives those alone (`sock_diag(7)`): the list a person reads
//! (`/proc/net/tcp`) also has every connection that is open or has just
//! ended, thousands under a load test, and would be written and read anew for
//! each one more. It is read where the kernel does not answer that question.
//! For single messages the list is short and is read.
//!
//! Nothing here is remembered: an answer from a moment ago could name nobody
//! where somebody listens by now.

use std::io;
use std::os::fd::AsFd;

use crate::sys;

const LISTENING: [&str; 2] = ["/proc/net/tcp", "/proc/net/tcp6"];
const BOUND: [&str; 2] = ["/proc/net/udp", "/proc/net/udp6"];

// `linux/netlink.h` and `linux/sock_diag.h`.
const IS_OVER: u16 = 3;
const BY_FAMILY: u16 = 20;
/// A question, for all that fit it (`NLM_F_REQUEST`, `NLM_F_DUMP`).
const ASKS_FOR_ALL: u16 = 0x1 | 0x300;
/// The answer changed while it was given (`NLM_F_DUMP_INTR`).
const WAS_DISTURBED: u16 = 0x10;
/// The head of a message, and a socket behind it (`struct inet_diag_msg`):
/// where its port and its number stand.
const HEAD: usize = 16;
const A_SOCKET: usize = 72;
const PORT_AT: usize = 4;
const NUMBER_AT: usize = 68;
/// The state of a socket that listens (`TCP_LISTEN`), as a bit.
const LISTENS: u32 = 1 << 10;
/// How many pieces of an answer are read. One port is never that many.
const MOST_PIECES: usize = 256;

/// The sockets at a port, by their numbers. `None` for one whose number does
/// not read: the caller then has one it cannot find in the box.
pub(crate) type AtPort = Vec<Option<u64>>;

/// Those that listen for connections at this port, at whatever address.
pub(crate) fn listening_at(port: u16) -> io::Result<AtPort> {
    match told_by_the_kernel(port) {
        Some(found) => Ok(found),
        None => in_the_lists(LISTENING, port, true),
    }
}

/// Those that take single messages at this port.
pub(crate) fn bound_at(port: u16) -> io::Result<AtPort> {
    in_the_lists(BOUND, port, false)
}

fn in_the_lists(lists: [&str; 2], port: u16, listens_only: bool) -> io::Result<AtPort> {
    let mut found = Vec::new();
    for list in lists {
        match std::fs::read_to_string(list) {
            Ok(text) => found.extend(at_port(&text, port, listens_only)),
            // A machine without the newer kind of address has no such list.
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(found)
}

/// `None` where the kernel does not answer this question, or not whole.
fn told_by_the_kernel(port: u16) -> Option<AtPort> {
    let mut found = Vec::new();
    for family in [libc::AF_INET, libc::AF_INET6] {
        let question = question(u8::try_from(family).ok()?, port);
        let socket = sys::ask_the_kernel(libc::NETLINK_SOCK_DIAG, &question).ok()?;
        let mut answer = vec![0_u8; 16 << 10];
        let mut is_over = false;
        for _ in 0..MOST_PIECES {
            let length = sys::hear(socket.as_fd(), &mut answer).ok()?;
            is_over = read(answer.get(..length)?, port, &mut found)?;
            if is_over {
                break;
            }
        }
        if !is_over {
            return None;
        }
    }
    Some(found)
}

/// The question for every socket of this family that listens at this port.
pub(crate) fn question(family: u8, port: u16) -> Vec<u8> {
    let mut question = Vec::new();
    // The head: length, kind, what kind of question, number, sender.
    question.extend(72_u32.to_ne_bytes());
    question.extend(BY_FAMILY.to_ne_bytes());
    question.extend(ASKS_FOR_ALL.to_ne_bytes());
    question.extend(1_u32.to_ne_bytes());
    question.extend(0_u32.to_ne_bytes());
    // `struct inet_diag_req_v2`: the family, the protocol, nothing more than
    // the socket itself, in this state, with this port of its own.
    question.extend([family, libc::IPPROTO_TCP as u8, 0, 0]);
    question.extend(LISTENS.to_ne_bytes());
    question.extend(port.to_be_bytes());
    question.resize(72, 0);
    question
}

/// Reads one piece of the answer: whether it was the last. `None` where it
/// does not read, says an error, or was disturbed: then nothing of it counts.
pub(crate) fn read(answer: &[u8], port: u16, found: &mut AtPort) -> Option<bool> {
    let mut rest = answer;
    while !rest.is_empty() {
        let length = u32::from_ne_bytes(rest.get(..4)?.try_into().ok()?);
        let length = usize::try_from(length).ok()?;
        let kind = u16::from_ne_bytes(rest.get(4..6)?.try_into().ok()?);
        let flags = u16::from_ne_bytes(rest.get(6..8)?.try_into().ok()?);
        if length < HEAD || flags & WAS_DISTURBED != 0 {
            return None;
        }
        let body = rest.get(HEAD..length)?;
        match kind {
            IS_OVER => {
                // It ends with 0, or with the error that ended it.
                let went = body.get(..4).map_or(Some(0), |word| {
                    Some(i32::from_ne_bytes(word.try_into().ok()?))
                })?;
                return (went == 0).then_some(true);
            }
            BY_FAMILY if body.len() >= A_SOCKET => {
                let its = u16::from_be_bytes(body.get(PORT_AT..PORT_AT + 2)?.try_into().ok()?);
                let number = body.get(NUMBER_AT..NUMBER_AT + 4)?.try_into().ok()?;
                let number = u32::from_ne_bytes(number);
                if its == port {
                    // 0 stands for a socket no process holds as a file.
                    found.push((number != 0).then_some(u64::from(number)));
                }
            }
            _ => return None,
        }
        rest = rest.get(length.next_multiple_of(4)..).unwrap_or_default();
    }
    Some(false)
}

/// The sockets a list of the system has at this port.
pub(crate) fn at_port(list: &str, port: u16, listens_only: bool) -> AtPort {
    let wanted = format!(":{port:04X}");
    list.lines()
        .skip(1)
        .filter_map(|line| {
            let words: Vec<&str> = line.split_whitespace().collect();
            let local = words.get(1)?;
            if !local.ends_with(&wanted) {
                return None;
            }
            // `0A`: it listens.
            if listens_only && words.get(3) != Some(&"0A") {
                return None;
            }
            Some(words.get(9).and_then(|number| number.parse().ok()))
        })
        .collect()
}

#[cfg(test)]
#[path = "ports_tests.rs"]
mod tests;
