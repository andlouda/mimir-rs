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
    for call in [libc::SYS_read, libc::SYS_write, libc::SYS_bind, libc::SYS_accept4] {
        assert_eq!(of_this_machine(call, none), LET, "{call}");
    }
}

/// Fails if a kind of socket exists in a box that reaches something no call
/// above is made for, or if one of the ordinary kinds does not exist.
#[test]
fn only_the_kinds_of_sockets_the_guard_can_judge_exist() {
    let socket = |domain: i32, protocol: i32| {
        of_this_machine(libc::SYS_socket, [domain as u64, 1, protocol as u64, 0, 0, 0])
    };
    assert_eq!(socket(libc::AF_UNIX, 0), LET);
    assert_eq!(socket(libc::AF_INET, 0), LET);
    assert_eq!(socket(libc::AF_INET6, libc::IPPROTO_TCP), LET);
    assert_eq!(socket(libc::AF_INET, libc::IPPROTO_SCTP), fails_with(libc::EPROTONOSUPPORT));
    assert_eq!(socket(libc::AF_INET6, libc::IPPROTO_SCTP), fails_with(libc::EPROTONOSUPPORT));
    assert_eq!(socket(libc::AF_NETLINK, libc::NETLINK_ROUTE), LET);
    assert_eq!(socket(libc::AF_NETLINK, libc::NETLINK_SOCK_DIAG), LET);
    assert_eq!(socket(libc::AF_NETLINK, libc::NETLINK_KOBJECT_UEVENT), fails_with(libc::EPROTONOSUPPORT));
    for other in [libc::AF_PACKET, libc::AF_VSOCK, libc::AF_BLUETOOTH, libc::AF_ALG, libc::AF_TIPC] {
        assert_eq!(socket(other, 0), fails_with(libc::EAFNOSUPPORT), "{other}");
    }
}

/// Fails if the second way to send exists, or if a program of another kind
/// of machine, whose calls have other numbers, gets any call through.
#[test]
fn there_is_no_way_past_the_calls_that_are_asked_about() {
    let none = [0_u64; 6];
    assert_eq!(of_this_machine(libc::SYS_io_uring_setup, none), fails_with(libc::ENOSYS));
    let rules = filter().expect("a filter");
    let another_machine = 0x4000_0003;
    for call in [libc::SYS_connect, libc::SYS_read, 102, 0] {
        let got = given(&rules, &looked_at(call, another_machine, none));
        assert_eq!(got, fails_with(libc::ENOSYS), "{call}");
    }
    if cfg!(target_arch = "x86_64") {
        let second_way = i64::from(SECOND_WAY) + 42;
        assert_eq!(of_this_machine(second_way as libc::c_long, none), fails_with(libc::ENOSYS));
    }
}

/// Fails if the lines are put together with a mark that is missing or lies
/// behind: such a filter would be none, and it has to be no filter at all.
#[test]
fn a_filter_with_a_mark_that_leads_nowhere_is_none() {
    use Line::{Give, IfEqual, Load, Mark};
    let missing = [Load(0), IfEqual(1, To::Mark("gone"), To::Next), Give(LET)];
    assert!(put_together(&missing).is_none());
    let behind = [Mark("back"), Load(0), IfEqual(1, To::Mark("back"), To::Next), Give(LET)];
    assert!(put_together(&behind).is_none());
    let whole = [Load(0), IfEqual(1, To::Mark("end"), To::Next), Give(ASK), Mark("end"), Give(LET)];
    let rules = put_together(&whole).expect("whole");
    assert_eq!(rules.len(), 4);
    assert_eq!((rules[1].then, rules[1].or), (1, 0));
}

/// Fails if descriptors that travel with a message are found where there are
/// none, or a record that says it is longer than what was read is believed.
#[test]
fn what_goes_beside_a_message_is_read_by_its_own_lengths() {
    // A record that says it is 64 bytes long in 24 bytes.
    let mut sent = Sent {
        beside: [64_u64.to_ne_bytes().as_slice(), &[0_u8; 16]].concat(),
        ..Sent::default()
    };
    let own = rustix::fs::open("/", OFlags::PATH | OFlags::CLOEXEC, rustix::fs::Mode::empty()).expect("open");
    assert_eq!(sent.carry(own.as_fd()), Err(libc::EINVAL));
    // One that carries no descriptor is left as it is.
    let mut record = 20_u64.to_ne_bytes().to_vec();
    record.extend(libc::SOL_IP.to_ne_bytes());
    record.extend(1_i32.to_ne_bytes());
    record.extend(7_i32.to_ne_bytes());
    record.extend([0_u8; 4]);
    let mut sent = Sent {
        beside: record.clone(),
        ..Sent::default()
    };
    assert_eq!(sent.carry(own.as_fd()), Ok(()));
    assert_eq!(sent.beside, record);
    assert!(sent.carried.is_empty());
}
