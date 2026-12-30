//! The filter of the guard (`docs/SPEC.md`, "Die Wache am Ort des
//! Zugriffs"): which system calls of a program in the box stop, so that the
//! outer process is asked about them ([`crate::guard`]), and what it decides
//! alone.
//!
//! Alone it decides only what stands in the arguments themselves. Those are
//! numbers the kernel has copied already: no other thread of the program
//! changes them after the look.

use crate::sys::Rule;

// What a filter line does (`linux/filter.h`), and what it gives back
// (`linux/seccomp.h`).
const LOAD: u16 = 0x20;
const KEEP: u16 = 0x54;
const IF_EQUAL: u16 = 0x15;
const IF_AT_LEAST: u16 = 0x35;
const GIVE: u16 = 0x06;
const LET: u32 = 0x7fff_0000;
const ASK: u32 = 0x7fc0_0000;
const FAIL_WITH: u32 = 0x0005_0000;
// Where the kernel puts what a filter looks at (`struct seccomp_data`).
const CALL_AT: u32 = 0;
const MACHINE_AT: u32 = 4;
const fn argument_at(which: u32) -> u32 {
    16 + 8 * which
}

/// The kind of machine this program was built for, as the kernel names it.
#[cfg(target_arch = "aarch64")]
const THIS_MACHINE: Option<u32> = Some(0xC000_00B7);
#[cfg(target_arch = "x86_64")]
const THIS_MACHINE: Option<u32> = Some(0xC000_003E);
#[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
const THIS_MACHINE: Option<u32> = None;
/// From where the numbers of calls belong to the second way of calling that
/// one kind of machine has (x32).
const SECOND_WAY: u32 = 0x4000_0000;
/// The part of the second argument of `socket` that says the kind; the rest
/// are switches (`SOCK_CLOEXEC`, `SOCK_NONBLOCK`).
const KIND_OF_SOCKET: u32 = 0xf;
/// The option after which a send may leave its bytes where they are and read
/// them later (`asm-generic/socket.h`): the outer process sends from a copy
/// that is gone by then.
const ZERO_COPY: u32 = 60;
/// The option after which a connection is made by the first `write` and not
/// by `connect` (`linux/tcp.h`): whoever listens by then was never judged.
const CONNECT_LATER: u32 = 30;

/// Where a line of the filter goes on.
#[derive(Debug, Clone, Copy)]
enum To {
    Next,
    Mark(&'static str),
}

/// A line of the filter before the distances are counted.
#[derive(Debug, Clone, Copy)]
enum Line {
    Load(u32),
    /// Of what was loaded, only these bits.
    Keep(u32),
    IfEqual(u32, To, To),
    IfAtLeast(u32, To, To),
    Give(u32),
    Mark(&'static str),
}

fn fail(error: i32) -> Line {
    Line::Give(FAIL_WITH | (error.unsigned_abs() & 0xffff))
}

fn call(number: libc::c_long) -> u32 {
    u32::try_from(number).unwrap_or(u32::MAX)
}

/// The filter. `None` on a machine it is not written for: no box there.
///
/// In words: a program of another kind of machine gets "no such call" for
/// everything. `io_uring` does not exist. `connect`, `sendmsg` and
/// `sendmmsg` are asked about, and `sendto` where it names an address. A new
/// socket is of this machine (`AF_UNIX`), of the network, or speaks with the
/// kernel about routes and sockets; no other kind exists. Of the network
/// there are TCP, UDP and the echo of `ping`, by a list: SCTP, DCCP and
/// UDP-Lite have connections or ports of their own that nobody judges, and
/// MPTCP listens at sockets the lists of the system name otherwise (programs
/// fall back to TCP). Two options of a socket do not exist ([`ZERO_COPY`],
/// [`CONNECT_LATER`]), and nobody takes a descriptor out of another process.
/// Everything else goes on as without a filter.
pub(crate) fn filter() -> Option<Vec<Rule>> {
    use Line::{Give, IfAtLeast, IfEqual, Keep, Load, Mark};
    use To::Next;
    let machine = THIS_MACHINE?;
    let ask = To::Mark("ask");
    let pass = To::Mark("let");
    let mut lines = vec![
        Load(MACHINE_AT),
        IfEqual(machine, To::Mark("ours"), Next),
        fail(libc::ENOSYS),
        Mark("ours"),
        Load(CALL_AT),
    ];
    if cfg!(target_arch = "x86_64") {
        lines.extend([
            IfAtLeast(SECOND_WAY, Next, To::Mark("first way")),
            fail(libc::ENOSYS),
            Mark("first way"),
        ]);
    }
    lines.extend([
        IfEqual(call(libc::SYS_io_uring_setup), Next, To::Mark("no ring")),
        fail(libc::ENOSYS),
        Mark("no ring"),
        // A second line behind the kernel's own: a server in the box gets a
        // handle on the outer process, which connects to it.
        IfEqual(call(libc::SYS_pidfd_getfd), Next, To::Mark("no taking")),
        fail(libc::EPERM),
        Mark("no taking"),
        IfEqual(call(libc::SYS_connect), ask, Next),
        IfEqual(call(libc::SYS_sendmsg), ask, Next),
        IfEqual(call(libc::SYS_sendmmsg), ask, Next),
        IfEqual(call(libc::SYS_sendto), Next, To::Mark("not sendto")),
        // The address is the fifth argument; both halves of it are zero
        // where there is none. The pointer itself is no memory of the
        // program: nobody changes it after it was looked at.
        Load(argument_at(4)),
        IfEqual(0, Next, ask),
        Load(argument_at(4) + 4),
        IfEqual(0, pass, ask),
        Mark("not sendto"),
        IfEqual(call(libc::SYS_setsockopt), Next, To::Mark("no option")),
        Load(argument_at(1)),
        IfEqual(libc::SOL_SOCKET as u32, To::Mark("of a socket"), Next),
        IfEqual(libc::IPPROTO_TCP as u32, To::Mark("of tcp"), pass),
        Mark("of a socket"),
        Load(argument_at(2)),
        IfEqual(ZERO_COPY, To::Mark("no such option"), pass),
        Mark("of tcp"),
        Load(argument_at(2)),
        IfEqual(CONNECT_LATER, Next, pass),
        Mark("no such option"),
        fail(libc::ENOPROTOOPT),
        Mark("no option"),
        IfEqual(call(libc::SYS_socket), Next, pass),
        Load(argument_at(0)),
        IfEqual(libc::AF_UNIX as u32, pass, Next),
        IfEqual(libc::AF_NETLINK as u32, To::Mark("kernel"), Next),
        IfEqual(libc::AF_INET as u32, To::Mark("network"), Next),
        IfEqual(libc::AF_INET6 as u32, To::Mark("network"), Next),
        fail(libc::EAFNOSUPPORT),
        Mark("network"),
        Load(argument_at(1)),
        Keep(KIND_OF_SOCKET),
        IfEqual(libc::SOCK_STREAM as u32, To::Mark("stream"), Next),
        IfEqual(libc::SOCK_DGRAM as u32, To::Mark("messages"), Next),
        fail(libc::ESOCKTNOSUPPORT),
        Mark("stream"),
        Load(argument_at(2)),
        IfEqual(0, pass, Next),
        IfEqual(libc::IPPROTO_TCP as u32, pass, Next),
        fail(libc::EPROTONOSUPPORT),
        Mark("messages"),
        Load(argument_at(2)),
        IfEqual(0, pass, Next),
        IfEqual(libc::IPPROTO_UDP as u32, pass, Next),
        IfEqual(libc::IPPROTO_ICMP as u32, pass, Next),
        IfEqual(libc::IPPROTO_ICMPV6 as u32, pass, Next),
        fail(libc::EPROTONOSUPPORT),
        Mark("kernel"),
        Load(argument_at(2)),
        IfEqual(libc::NETLINK_ROUTE as u32, pass, Next),
        IfEqual(libc::NETLINK_SOCK_DIAG as u32, pass, Next),
        fail(libc::EPROTONOSUPPORT),
        Mark("ask"),
        Give(ASK),
        Mark("let"),
        Give(LET),
    ]);
    put_together(&lines)
}

/// Counts the distances. `None` where a mark is missing, lies behind, or
/// lies too far ahead: a filter that is not whole is none.
fn put_together(lines: &[Line]) -> Option<Vec<Rule>> {
    // The place of each mark among the lines that stay.
    let mut marks: Vec<(&str, usize)> = Vec::new();
    let mut place = 0;
    for line in lines {
        match line {
            Line::Mark(name) => marks.push((name, place)),
            _ => place += 1,
        }
    }
    let distance = |to: To, from: usize| -> Option<u8> {
        match to {
            To::Next => Some(0),
            To::Mark(name) => {
                let (_, at) = marks.iter().find(|(known, _)| *known == name)?;
                u8::try_from(at.checked_sub(from + 1)?).ok()
            }
        }
    };
    let plain = |code: u16, value: u32| Rule {
        code,
        then: 0,
        or: 0,
        value,
    };
    let mut rules = Vec::new();
    for line in lines {
        let at = rules.len();
        let rule = match *line {
            Line::Mark(_) => continue,
            Line::Load(from) => plain(LOAD, from),
            Line::Keep(bits) => plain(KEEP, bits),
            Line::Give(what) => plain(GIVE, what),
            Line::IfEqual(value, then, or) => Rule {
                code: IF_EQUAL,
                then: distance(then, at)?,
                or: distance(or, at)?,
                value,
            },
            Line::IfAtLeast(value, then, or) => Rule {
                code: IF_AT_LEAST,
                then: distance(then, at)?,
                or: distance(or, at)?,
                value,
            },
        };
        rules.push(rule);
    }
    Some(rules)
}

#[cfg(test)]
#[path = "filter_tests.rs"]
mod tests;
