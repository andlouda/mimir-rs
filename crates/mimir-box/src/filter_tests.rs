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
            IF_EQUAL => {
                at += usize::from(if held == rule.value {
                    rule.then
                } else {
                    rule.or
                })
            }
            IF_AT_LEAST => {
                at += usize::from(if held >= rule.value {
                    rule.then
                } else {
                    rule.or
                })
            }
            GIVE => return rule.value,
            other => panic!("a line the filter does not use: {other:#x}"),
        }
    }
}

fn of_this_machine(call: libc::c_long, arguments: [u64; 6]) -> u32 {
    let rules = filter().expect("a filter for this machine");
    given(
        &rules,
        &looked_at(call, THIS_MACHINE.expect("known"), arguments),
    )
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
    // Where a program listens is judged as well (finding M3).
    assert_eq!(of_this_machine(libc::SYS_bind, none), ASK);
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
        libc::SYS_listen,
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
    assert_eq!(
        socket(libc::AF_INET6, SOCK_DGRAM, libc::IPPROTO_ICMPV6),
        LET
    );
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

/// What `setsockopt` with this level and option gets.
fn option(level: i32, which: i32) -> u32 {
    let arguments = [3, level as u64, which as u64, 0x1000, 4, 0];
    of_this_machine(libc::SYS_setsockopt, arguments)
}

/// Finding M1, and L4 of the review before. Fails if an option exists in a box
/// that steers a packet after its address was judged, puts off what was
/// judged, or reads the bytes after the call. Each by its number in the
/// headers of the kernel (`asm-generic/socket.h`, `linux/in.h`,
/// `linux/in6.h`, `linux/tcp.h`, `linux/udp.h`).
#[test]
fn no_option_exists_that_steers_or_puts_off_what_was_judged() {
    let none = fails_with(libc::ENOPROTOOPT);
    let (socket, ip, ipv6) = (libc::SOL_SOCKET, libc::IPPROTO_IP, libc::IPPROTO_IPV6);
    let (tcp, udp) = (libc::IPPROTO_TCP, libc::IPPROTO_UDP);
    for (level, which, name) in [
        (socket, 5, "SO_DONTROUTE"),
        (socket, 25, "SO_BINDTODEVICE"),
        (socket, 36, "SO_MARK"),
        (socket, 50, "SO_ATTACH_BPF"),
        (socket, 51, "SO_ATTACH_REUSEPORT_CBPF"),
        (socket, 52, "SO_ATTACH_REUSEPORT_EBPF"),
        (socket, 60, "SO_ZEROCOPY"),
        (socket, 61, "SO_TXTIME"),
        (socket, 62, "SO_BINDTOIFINDEX"),
        (ip, 3, "IP_HDRINCL"),
        (ip, 4, "IP_OPTIONS"),
        (ip, 9, "IP_PKTOPTIONS"),
        (ip, 15, "IP_FREEBIND"),
        (ip, 19, "IP_TRANSPARENT"),
        (ip, 32, "IP_MULTICAST_IF"),
        (ip, 35, "IP_ADD_MEMBERSHIP"),
        (ip, 50, "IP_UNICAST_IF"),
        (ipv6, 1, "IPV6_ADDRFORM"),
        (ipv6, 5, "IPV6_2292RTHDR"),
        (ipv6, 6, "IPV6_2292PKTOPTIONS"),
        (ipv6, 17, "IPV6_MULTICAST_IF"),
        (ipv6, 20, "IPV6_JOIN_GROUP"),
        (ipv6, 50, "IPV6_PKTINFO"),
        (ipv6, 54, "IPV6_HOPOPTS"),
        (ipv6, 55, "IPV6_RTHDRDSTOPTS"),
        (ipv6, 57, "IPV6_RTHDR"),
        (ipv6, 59, "IPV6_DSTOPTS"),
        (ipv6, 75, "IPV6_TRANSPARENT"),
        (ipv6, 76, "IPV6_UNICAST_IF"),
        (ipv6, 78, "IPV6_FREEBIND"),
        (tcp, 19, "TCP_REPAIR"),
        (tcp, 30, "TCP_FASTOPEN_CONNECT"),
        (tcp, 31, "TCP_ULP"),
        (udp, 1, "UDP_CORK"),
        (udp, 100, "UDP_ENCAP"),
        // Levels nobody looked at.
        (255, 1, "ICMP_FILTER"),
        (libc::SOL_TLS, 1, "TLS_TX"),
        (284, 1, "of MPTCP"),
        // Beyond every list.
        (socket, 1000, "nothing"),
        (-1, 2, "nothing"),
    ] {
        assert_eq!(option(level, which), none, "{name}");
    }
}

/// Fails if an option ordinary programs set does not exist in a box: those a
/// server, a client, a resolver, `ssh` and the runtimes of the usual languages
/// set. And if the list has one that is not named in one of these two tests.
#[test]
fn the_options_ordinary_programs_set_are_there() {
    let socket = [
        (2, "SO_REUSEADDR"),
        (6, "SO_BROADCAST"),
        (7, "SO_SNDBUF"),
        (8, "SO_RCVBUF"),
        (9, "SO_KEEPALIVE"),
        (10, "SO_OOBINLINE"),
        (11, "SO_NO_CHECK"),
        (12, "SO_PRIORITY"),
        (13, "SO_LINGER"),
        (15, "SO_REUSEPORT"),
        (16, "SO_PASSCRED"),
        (18, "SO_RCVLOWAT"),
        (19, "SO_SNDLOWAT"),
        (20, "SO_RCVTIMEO"),
        (21, "SO_SNDTIMEO"),
        (26, "SO_ATTACH_FILTER"),
        (27, "SO_DETACH_FILTER"),
        (29, "SO_TIMESTAMP"),
        (32, "SO_SNDBUFFORCE"),
        (33, "SO_RCVBUFFORCE"),
        (34, "SO_PASSSEC"),
        (35, "SO_TIMESTAMPNS"),
        (37, "SO_TIMESTAMPING"),
        (40, "SO_RXQ_OVFL"),
        (42, "SO_PEEK_OFF"),
        (44, "SO_LOCK_FILTER"),
        (46, "SO_BUSY_POLL"),
        (47, "SO_MAX_PACING_RATE"),
        (63, "SO_TIMESTAMP_NEW"),
        (64, "SO_TIMESTAMPNS_NEW"),
        (65, "SO_TIMESTAMPING_NEW"),
        (66, "SO_RCVTIMEO_NEW"),
        (67, "SO_SNDTIMEO_NEW"),
        (69, "SO_PREFER_BUSY_POLL"),
        (70, "SO_BUSY_POLL_BUDGET"),
        (72, "SO_BUF_LOCK"),
        (73, "SO_RESERVE_MEM"),
        (74, "SO_TXREHASH"),
        (76, "SO_PASSPIDFD"),
    ];
    let tcp = [
        (1, "TCP_NODELAY"),
        (2, "TCP_MAXSEG"),
        (3, "TCP_CORK"),
        (4, "TCP_KEEPIDLE"),
        (5, "TCP_KEEPINTVL"),
        (6, "TCP_KEEPCNT"),
        (7, "TCP_SYNCNT"),
        (8, "TCP_LINGER2"),
        (9, "TCP_DEFER_ACCEPT"),
        (10, "TCP_WINDOW_CLAMP"),
        (12, "TCP_QUICKACK"),
        (13, "TCP_CONGESTION"),
        (16, "TCP_THIN_LINEAR_TIMEOUTS"),
        (17, "TCP_THIN_DUPACK"),
        (18, "TCP_USER_TIMEOUT"),
        (23, "TCP_FASTOPEN, of a listener"),
        (25, "TCP_NOTSENT_LOWAT"),
        (27, "TCP_SAVE_SYN"),
        (36, "TCP_INQ"),
    ];
    // Where a name is also one of what goes beside a message, the option
    // only asks to be told of it (`ip(7)`, IP_PKTINFO, IP_RETOPTS).
    let ip = [
        (1, "IP_TOS"),
        (2, "IP_TTL"),
        (6, "IP_RECVOPTS"),
        (7, "IP_RETOPTS"),
        (8, "IP_PKTINFO"),
        (10, "IP_MTU_DISCOVER"),
        (11, "IP_RECVERR"),
        (12, "IP_RECVTTL"),
        (13, "IP_RECVTOS"),
        (14, "IP_MTU"),
        (20, "IP_RECVORIGDSTADDR"),
        (21, "IP_MINTTL"),
        (24, "IP_BIND_ADDRESS_NO_PORT"),
        (25, "IP_RECVFRAGSIZE"),
        (26, "IP_RECVERR_RFC4884"),
        (33, "IP_MULTICAST_TTL"),
        (34, "IP_MULTICAST_LOOP"),
        (49, "IP_MULTICAST_ALL"),
    ];
    let ipv6 = [
        (16, "IPV6_UNICAST_HOPS"),
        (18, "IPV6_MULTICAST_HOPS"),
        (19, "IPV6_MULTICAST_LOOP"),
        (23, "IPV6_MTU_DISCOVER"),
        (24, "IPV6_MTU"),
        (25, "IPV6_RECVERR"),
        (26, "IPV6_V6ONLY"),
        (29, "IPV6_MULTICAST_ALL"),
        (31, "IPV6_RECVERR_RFC4884"),
        (49, "IPV6_RECVPKTINFO"),
        (51, "IPV6_RECVHOPLIMIT"),
        (60, "IPV6_RECVPATHMTU"),
        (62, "IPV6_DONTFRAG"),
        (66, "IPV6_RECVTCLASS"),
        (67, "IPV6_TCLASS"),
        (70, "IPV6_AUTOFLOWLABEL"),
        (73, "IPV6_MINHOPCOUNT"),
        (74, "IPV6_RECVORIGDSTADDR"),
    ];
    let udp = [(103, "UDP_SEGMENT"), (104, "UDP_GRO")];
    let kernel = [
        (1, "NETLINK_ADD_MEMBERSHIP"),
        (2, "NETLINK_DROP_MEMBERSHIP"),
        (3, "NETLINK_PKTINFO"),
        (4, "NETLINK_BROADCAST_ERROR"),
        (5, "NETLINK_NO_ENOBUFS"),
        (10, "NETLINK_CAP_ACK"),
        (11, "NETLINK_EXT_ACK"),
        (12, "NETLINK_GET_STRICT_CHK"),
    ];
    let all: [(i32, &[(i32, &str)]); 6] = [
        (libc::SOL_SOCKET, &socket),
        (libc::IPPROTO_TCP, &tcp),
        (libc::IPPROTO_IP, &ip),
        (libc::IPPROTO_IPV6, &ipv6),
        (libc::IPPROTO_UDP, &udp),
        (libc::SOL_NETLINK, &kernel),
    ];
    for ((level, options), (listed_level, _, listed)) in all.into_iter().zip(OPTIONS) {
        assert_eq!(level, listed_level);
        for (which, name) in options {
            assert_eq!(option(level, *which), LET, "{name}");
        }
        let named: Vec<u32> = options.iter().map(|(which, _)| *which as u32).collect();
        assert_eq!(listed, named, "each has its name here");
    }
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

/// Fails if the hand of a box can make a call it is not made for: only its
/// one channel is read from, and whatever opens, connects, starts, looks into
/// another process or changes a mount ends it. To see it fail: let one more
/// call through in [`of_the_hand`].
#[test]
fn the_hand_can_receive_send_close_and_end_and_nothing_else() {
    let rules = of_the_hand(7).expect("a filter for this machine");
    let machine = THIS_MACHINE.expect("known");
    let got = |call, first: u64, second: u64| {
        let arguments = [first, second, 0, 0, 0, 0];
        given(&rules, &looked_at(call, machine, arguments))
    };
    assert_eq!(got(libc::SYS_recvmsg, 7, 0), LET);
    assert_eq!(got(libc::SYS_recvmsg, 8, 0), END);
    assert_eq!(got(libc::SYS_sendmsg, 8, 0), LET);
    assert_eq!(got(libc::SYS_close, 8, 0), LET);
    assert_eq!(got(libc::SYS_exit_group, 0, 0), LET);
    // Whether a descriptor is open, and never another one of it.
    assert_eq!(got(libc::SYS_fcntl, 8, libc::F_GETFD as u64), LET);
    for other in [libc::F_DUPFD, libc::F_SETFD, libc::F_SETFL, libc::F_SETOWN] {
        assert_eq!(got(libc::SYS_fcntl, 8, other as u64), END, "{other}");
    }
    for call in [
        libc::SYS_openat,
        libc::SYS_read,
        libc::SYS_write,
        libc::SYS_socket,
        libc::SYS_connect,
        libc::SYS_sendto,
        libc::SYS_sendmmsg,
        libc::SYS_dup,
        libc::SYS_clone,
        libc::SYS_execve,
        libc::SYS_mount,
        libc::SYS_umount2,
        libc::SYS_unshare,
        libc::SYS_setns,
        libc::SYS_ptrace,
        libc::SYS_process_vm_writev,
        libc::SYS_pidfd_getfd,
        libc::SYS_kill,
        libc::SYS_mmap,
        libc::SYS_mprotect,
        libc::SYS_prctl,
        libc::SYS_capset,
        libc::SYS_io_uring_setup,
    ] {
        assert_eq!(got(call, 7, libc::F_GETFD as u64), END, "{call}");
    }
    // A call of another kind of machine has other numbers.
    let another = looked_at(libc::SYS_sendmsg, 0x4000_0003, [7, 0, 0, 0, 0, 0]);
    assert_eq!(given(&rules, &another), END);
    if cfg!(target_arch = "x86_64") {
        let second_way = libc::SYS_sendmsg + SECOND_WAY as libc::c_long;
        assert_eq!(got(second_way, 7, 0), END);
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
