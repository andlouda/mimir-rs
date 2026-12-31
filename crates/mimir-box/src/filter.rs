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
const END: u32 = 0x8000_0000;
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
/// The options of a socket a program in a box may set, by their level, each
/// with the marks of its place in the filter. Everything else does not exist
/// (`ENOPROTOOPT`), as with a kernel that does not know it.
///
/// By a list, because an option can change where a call goes **after** the
/// outer process has judged it (finding M1): over which interface or by which
/// way a packet leaves (`SO_BINDTODEVICE`, `SO_MARK`, `IP_OPTIONS`,
/// `IPV6_RTHDR`, a standing `IPV6_PKTINFO`), as whom a socket speaks
/// (`IP_TRANSPARENT`), when a message or a connection really leaves
/// (`UDP_CORK`, `SO_TXTIME`, `TCP_FASTOPEN_CONNECT`), who of several listeners
/// gets a connection (the programs for `SO_REUSEPORT`), or whether the bytes
/// are read after the call (`SO_ZEROCOPY`). What is here sets sizes, times and
/// marks of one connection, or what a program is told of what it receives. The
/// names stand in `filter_tests.rs`.
const OPTIONS: [(i32, &str, &[u32]); 6] = [
    (
        libc::SOL_SOCKET,
        "of a socket",
        &[
            2, 6, 7, 8, 9, 10, 11, 12, 13, 15, 16, 18, 19, 20, 21, 26, 27, 29, 32, 33, 34, 35, 37,
            40, 42, 44, 46, 47, 63, 64, 65, 66, 67, 69, 70, 72, 73, 74, 76,
        ],
    ),
    (
        libc::IPPROTO_TCP,
        "of tcp",
        &[
            1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 13, 16, 17, 18, 23, 25, 27, 36,
        ],
    ),
    (
        libc::IPPROTO_IP,
        "of ip",
        &[
            1, 2, 6, 7, 8, 10, 11, 12, 13, 14, 20, 21, 24, 25, 26, 33, 34, 49,
        ],
    ),
    (
        libc::IPPROTO_IPV6,
        "of ipv6",
        &[
            16, 18, 19, 23, 24, 25, 26, 29, 31, 49, 51, 60, 62, 66, 67, 70, 73, 74,
        ],
    ),
    (libc::IPPROTO_UDP, "of udp", &[103, 104]),
    (
        libc::SOL_NETLINK,
        "of the kernel",
        &[1, 2, 3, 4, 5, 10, 11, 12],
    ),
];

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
/// everything. `io_uring` does not exist. `connect`, `bind`, `sendmsg` and
/// `sendmmsg` are asked about, and `sendto` where it names an address. A new
/// socket is of this machine (`AF_UNIX`), of the network, or speaks with the
/// kernel about routes and sockets; no other kind exists. Of the network
/// there are TCP, UDP and the echo of `ping`, by a list: SCTP, DCCP and
/// UDP-Lite have connections or ports of their own that nobody judges, and
/// MPTCP listens at sockets the lists of the system name otherwise (programs
/// fall back to TCP). Of the options of a socket there is a list
/// ([`OPTIONS`]), and nobody takes a descriptor out of another process.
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
        // A second line beside the kernel's own: a server in the box gets a
        // handle on the outer process, which connects to it. The kernel lets
        // nobody look into a process that has rights in the same user
        // namespace which the one that looks lacks (`ptrace(2)`, "Ptrace
        // access mode checking", 5.2), and the outer process has them all.
        IfEqual(call(libc::SYS_pidfd_getfd), Next, To::Mark("no taking")),
        fail(libc::EPERM),
        Mark("no taking"),
        IfEqual(call(libc::SYS_connect), ask, Next),
        IfEqual(call(libc::SYS_bind), ask, Next),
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
    ]);
    lines.extend(options());
    lines.extend([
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

/// The filter the hand of a box closes itself off with (`crate::hand`), once
/// it has everything it needs. `None` as in [`filter`].
///
/// By a list of what is let through, and every other call ends it: it reads
/// from its one `channel` and from nothing else, sends, closes, and ends.
/// There is no way to a file, a new socket, a connection, memory that runs,
/// another process or a mount, whatever became of the bytes in it.
///
/// `fcntl` only to ask whether a descriptor is open: the standard library
/// does before it closes one, where a program is built with its checks.
pub(crate) fn of_the_hand(channel: u32) -> Option<Vec<Rule>> {
    use Line::{Give, IfAtLeast, IfEqual, Load, Mark};
    use To::Next;
    let machine = THIS_MACHINE?;
    let pass = To::Mark("let");
    let end = To::Mark("end");
    let mut lines = vec![
        Load(MACHINE_AT),
        IfEqual(machine, Next, end),
        Load(CALL_AT),
    ];
    if cfg!(target_arch = "x86_64") {
        lines.push(IfAtLeast(SECOND_WAY, end, Next));
    }
    lines.extend([
        IfEqual(call(libc::SYS_sendmsg), pass, Next),
        IfEqual(call(libc::SYS_close), pass, Next),
        IfEqual(call(libc::SYS_exit_group), pass, Next),
        IfEqual(call(libc::SYS_recvmsg), To::Mark("hears"), Next),
        IfEqual(call(libc::SYS_fcntl), To::Mark("is it open"), end),
        Mark("hears"),
        Load(argument_at(0)),
        IfEqual(channel, pass, end),
        Mark("is it open"),
        Load(argument_at(1)),
        IfEqual(libc::F_GETFD.unsigned_abs(), pass, end),
        Mark("end"),
        Give(END),
        Mark("let"),
        Give(LET),
    ]);
    put_together(&lines)
}

/// The lines for `setsockopt`. The level and the option are numbers in the
/// arguments, so the filter decides alone.
fn options() -> Vec<Line> {
    use Line::{Give, IfEqual, Load, Mark};
    use To::Next;
    let mut lines = vec![
        IfEqual(call(libc::SYS_setsockopt), Next, To::Mark("no option")),
        Load(argument_at(1)),
    ];
    for (level, mark, _) in OPTIONS {
        lines.push(IfEqual(level.unsigned_abs(), To::Mark(mark), Next));
    }
    lines.push(fail(libc::ENOPROTOOPT));
    for (_, mark, options) in OPTIONS {
        lines.extend([Mark(mark), Load(argument_at(2))]);
        let good = |option: &u32| IfEqual(*option, To::Mark("a good option"), Next);
        lines.extend(options.iter().map(good));
        lines.push(fail(libc::ENOPROTOOPT));
    }
    lines.extend([Mark("a good option"), Give(LET), Mark("no option")]);
    lines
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
