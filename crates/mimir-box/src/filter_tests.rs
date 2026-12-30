//! The filter of the guard, read line by line as the kernel reads it. No
//! kernel is asked: what a call gets is worked out from the lines here.

use super::*;

/// What the kernel would look at: the call, the machine and six arguments.
fn looked_at(call: libc::c_long, machine: u32, arguments: [u64; 6]) -> [u8; 64] {
    let mut data = [0_u8; 64];
    data[..4].copy_from_slice(&(call as u32).to_ne_bytes());
    data[4..8].copy_from_slice(&machine.to_ne_bytes());
    for (which, argument) in arguments.iter().enumerate() {
        let at = 16 + 8 * which;
        data[at..at + 8].copy_from_slice(&argument.to_ne_bytes());
    }
    data
}

/// Runs the filter over it. Panics on a line the filter must not have.
fn given(rules: &[Rule], data: &[u8; 64]) -> u32 {
    let mut held = 0_u32;
    let mut at = 0;
    loop {
        let rule = rules[at];
        at += 1;
        match rule.code {
            LOAD => {
                let from = rule.value as usize;
                held = u32::from_ne_bytes(data[from..from + 4].try_into().expect("four bytes"));
            }
            KEEP => held &= rule.value,
            IF_EQUAL => at += usize::from(if held == rule.value { rule.then } else { rule.or }),
            IF_AT_LEAST => at += usize::from(if held >= rule.value { rule.then } else { rule.or }),
            GIVE => return rule.value,
            other => panic!("a line the filter does not use: {other:#x}"),
        }
    }
}

fn of_this_machine(call: libc::c_long, arguments: [u64; 6]) -> u32 {
    let rules = filter().expect("a filter for this machine");
    given(&rules, &looked_at(call, THIS_MACHINE.expect("known"), arguments))
}

fn fails_with(error: i32) -> u32 {
    FAIL_WITH | error as u32
}

/// What `socket` with these words gets.
fn socket(domain: i32, kind: i32, protocol: i32) -> u32 {
    let arguments = [domain as u64, kind as u64, protocol as u64, 0, 0, 0];
    of_this_machine(libc::SYS_socket, arguments)
}

/// Fails if a call that names where something is sent goes on without the
/// outer process being asked, or if one that names nothing is held up.
#[test]
fn every_call_that_names_an_address_is_asked_about() {
    let none = [0_u64; 6];
    assert_eq!(of_this_machine(libc::SYS_connect, none), ASK);
    assert_eq!(of_this_machine(libc::SYS_sendmsg, none), ASK);
    assert_eq!(of_this_machine(libc::SYS_sendmmsg, none), ASK);
    // `sendto` without an address is what `send` and `write` are.
    assert_eq!(of_this_machine(libc::SYS_sendto, none), LET);
    let low = [3, 0x1000, 5, 0, 0x7fff_0000, 16];
    let high = [3, 0x1000, 5, 0, 0x7f00_0000_0000, 16];
    assert_eq!(of_this_machine(libc::SYS_sendto, low), ASK);
    assert_eq!(of_this_machine(libc::SYS_sendto, high), ASK);
    for call in [
        libc::SYS_read,
        libc::SYS_write,
        libc::SYS_bind,
        libc::SYS_accept4,
    ] {
        assert_eq!(of_this_machine(call, none), LET, "{call}");
    }
}

/// Fails if a kind of socket exists in a box that reaches something no call
/// above is made for, or if one of the ordinary kinds does not exist.
#[test]
fn only_the_kinds_of_sockets_the_guard_can_judge_exist() {
    use libc::{SOCK_DGRAM, SOCK_RAW, SOCK_SEQPACKET, SOCK_STREAM};
    let switches = libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK;
    for kind in [SOCK_STREAM, SOCK_DGRAM, SOCK_SEQPACKET] {
        assert_eq!(socket(libc::AF_UNIX, kind, 0), LET);
    }
    let no_protocol = fails_with(libc::EPROTONOSUPPORT);
    for domain in [libc::AF_INET, libc::AF_INET6] {
        for more in [0, switches] {
            assert_eq!(socket(domain, SOCK_STREAM | more, 0), LET);
            assert_eq!(socket(domain, SOCK_STREAM | more, libc::IPPROTO_TCP), LET);
            assert_eq!(socket(domain, SOCK_DGRAM | more, 0), LET);
            assert_eq!(socket(domain, SOCK_DGRAM | more, libc::IPPROTO_UDP), LET);
        }
        // Finding L3: this kind with no protocol named is SCTP.
        for kind in [SOCK_SEQPACKET, SOCK_SEQPACKET | switches, SOCK_RAW] {
            for protocol in [0, libc::IPPROTO_SCTP] {
                let got = socket(domain, kind, protocol);
                assert_eq!(got, fails_with(libc::ESOCKTNOSUPPORT), "{kind}, {protocol}");
            }
        }
        for protocol in [libc::IPPROTO_SCTP, libc::IPPROTO_MPTCP, libc::IPPROTO_UDP] {
            assert_eq!(socket(domain, SOCK_STREAM, protocol), no_protocol);
        }
        for protocol in [libc::IPPROTO_UDPLITE, libc::IPPROTO_TCP] {
            assert_eq!(socket(domain, SOCK_DGRAM, protocol), no_protocol);
        }
    }
    assert_eq!(socket(libc::AF_INET, SOCK_DGRAM, libc::IPPROTO_ICMP), LET);
    assert_eq!(socket(libc::AF_INET6, SOCK_DGRAM, libc::IPPROTO_ICMPV6), LET);
    let netlink = |protocol| socket(libc::AF_NETLINK, SOCK_RAW, protocol);
    assert_eq!(netlink(libc::NETLINK_ROUTE), LET);
    assert_eq!(netlink(libc::NETLINK_SOCK_DIAG), LET);
    assert_eq!(netlink(libc::NETLINK_KOBJECT_UEVENT), no_protocol);
    for other in [
        libc::AF_PACKET,
        libc::AF_VSOCK,
        libc::AF_BLUETOOTH,
        libc::AF_ALG,
        libc::AF_TIPC,
    ] {
        let got = socket(other, SOCK_STREAM, 0);
        assert_eq!(got, fails_with(libc::EAFNOSUPPORT), "{other}");
    }
}

/// Finding L4, and the same mistake beside it. Fails if a send may read its
/// bytes after it was answered, or if a connection may be put off past the
/// judgement (`TCP_FASTOPEN_CONNECT`); or if another option does not work.
#[test]
fn the_two_options_that_put_off_what_was_judged_do_not_exist() {
    let option = |level: i32, which: u32| {
        let arguments = [3, level as u64, u64::from(which), 0x1000, 4, 0];
        of_this_machine(libc::SYS_setsockopt, arguments)
    };
    let none = fails_with(libc::ENOPROTOOPT);
    assert_eq!(option(libc::SOL_SOCKET, ZERO_COPY), none);
    assert_eq!(option(libc::IPPROTO_TCP, CONNECT_LATER), none);
    assert_eq!(CONNECT_LATER, libc::TCP_FASTOPEN_CONNECT as u32);
    assert_eq!(option(libc::SOL_SOCKET, libc::SO_REUSEADDR as u32), LET);
    assert_eq!(option(libc::SOL_SOCKET, CONNECT_LATER), LET);
    assert_eq!(option(libc::IPPROTO_TCP, libc::TCP_NODELAY as u32), LET);
    assert_eq!(option(libc::IPPROTO_TCP, ZERO_COPY), LET);
    assert_eq!(option(libc::IPPROTO_IPV6, libc::IPV6_V6ONLY as u32), LET);
}

/// Fails if the second way to send exists, or if a program of another kind
/// of machine, whose calls have other numbers, gets any call through.
#[test]
fn there_is_no_way_past_the_calls_that_are_asked_about() {
    let none = [0_u64; 6];
    let of_the_ring = of_this_machine(libc::SYS_io_uring_setup, none);
    assert_eq!(of_the_ring, fails_with(libc::ENOSYS));
    let taking = of_this_machine(libc::SYS_pidfd_getfd, none);
    assert_eq!(taking, fails_with(libc::EPERM));
    let rules = filter().expect("a filter");
    let another_machine = 0x4000_0003;
    for call in [libc::SYS_connect, libc::SYS_read, 102, 0] {
        let got = given(&rules, &looked_at(call, another_machine, none));
        assert_eq!(got, fails_with(libc::ENOSYS), "{call}");
    }
    if cfg!(target_arch = "x86_64") {
        let second_way = i64::from(SECOND_WAY) + 42;
        let got = of_this_machine(second_way as libc::c_long, none);
        assert_eq!(got, fails_with(libc::ENOSYS));
    }
}

/// Fails if the lines are put together with a mark that is missing or lies
/// behind: such a filter would be none, and it has to be no filter at all.
#[test]
fn a_filter_with_a_mark_that_leads_nowhere_is_none() {
    use Line::{Give, IfEqual, Load, Mark};
    let missing = [Load(0), IfEqual(1, To::Mark("gone"), To::Next), Give(LET)];
    assert!(put_together(&missing).is_none());
    let behind = [
        Mark("back"),
        Load(0),
        IfEqual(1, To::Mark("back"), To::Next),
        Give(LET),
    ];
    assert!(put_together(&behind).is_none());
    let whole = [
        Load(0),
        IfEqual(1, To::Mark("end"), To::Next),
        Give(ASK),
        Mark("end"),
        Give(LET),
    ];
    let rules = put_together(&whole).expect("whole");
    assert_eq!(rules.len(), 4);
    assert_eq!((rules[1].then, rules[1].or), (1, 0));
}
