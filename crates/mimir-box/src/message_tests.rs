//! What a call that sends carries is read as the hostile bytes it is.

use std::os::fd::AsFd;

use rustix::fs::OFlags;

use super::*;

/// The number the program has in its box.
const OWN: u32 = 7;

fn anything() -> OwnedFd {
    let flags = OFlags::PATH | OFlags::CLOEXEC;
    rustix::fs::open("/", flags, rustix::fs::Mode::empty()).expect("open")
}

/// One record beside a message: its length as it says, level, kind, and what
/// it carries.
fn record(length: u64, level: i32, kind: i32, carries: &[u8]) -> Vec<u8> {
    [
        &length.to_ne_bytes()[..],
        &level.to_ne_bytes(),
        &kind.to_ne_bytes(),
        carries,
    ]
    .concat()
}

fn carried(beside: &[u8]) -> (Result<(), i32>, Sent) {
    let mut sent = Sent {
        beside: beside.to_vec(),
        ..Sent::default()
    };
    let how = sent.carry(anything().as_fd(), &|| Some(OWN));
    (how, sent)
}

/// Fails if descriptors that travel with a message are found where there are
/// none, or a record that says it is longer than what was read is believed.
#[test]
fn what_goes_beside_a_message_is_read_by_its_own_lengths() {
    // A record that says it is 64 bytes long in 24 bytes.
    let (how, _) = carried(&record(64, 0, 0, &[0; 8]));
    assert_eq!(how, Err(libc::EINVAL));
    // One that carries no descriptor (`IP_TOS`) is left as it is.
    let one = record(20, libc::SOL_IP, 1, &[7, 0, 0, 0, 0, 0, 0, 0]);
    let (how, sent) = carried(&one);
    assert_eq!(how, Ok(()));
    assert_eq!(sent.beside, one);
    assert!(sent.carried.is_empty());
    // Too short to be a record: nothing, as the kernel has it.
    assert_eq!(carried(&[1, 2, 3]).0, Ok(()));
    assert_eq!(carried(&[0; 12]).0, Ok(()));
}

/// Finding H1 of the review of `w-box8`. Fails if a message with a descriptor
/// is not marked as one, or loses the mark once the descriptor has gone with
/// the first piece of a stream: the hand of the box would be given a part of
/// it. Take the line out of `Sent::carry` that sets it.
#[test]
fn a_message_that_carries_a_descriptor_stays_marked() {
    let handle = sys::handle_of(std::process::id()).expect("a handle on this process");
    let own = anything();
    let number = own.as_raw_fd().to_ne_bytes();
    let body = [&number[..], &[0; 4]].concat();
    let mut sent = Sent {
        beside: record(20, libc::SOL_SOCKET, libc::SCM_RIGHTS, &body),
        ..Sent::default()
    };
    assert!(!sent.carries);
    let how = sent.carry(handle.as_fd(), &|| Some(OWN));
    assert_eq!((how, sent.carried.len()), (Ok(()), 1));
    sent.carried.clear();
    assert!(sent.carries);
    let marks = record(20, libc::SOL_IP, 1, &[7, 0, 0, 0, 0, 0, 0, 0]);
    assert!(!carried(&marks).1.carries);
}

/// Finding L2. Fails (by a panic, which was the end of the guard) if a length
/// a program wrote is added to anything without a look: near the end of the
/// numbers, in the first record or in one behind it, also with a cut one.
#[test]
fn no_length_a_program_writes_breaks_the_reading_off() {
    let whole = record(16, libc::SOL_IP, 1, &[]);
    for length in [
        0,
        1,
        15,
        17,
        u64::MAX,
        u64::MAX - 7,
        u64::MAX - 15,
        u64::MAX - 16,
        u64::MAX / 2,
        1 << 32,
    ] {
        for carries in [libc::SCM_RIGHTS, libc::SCM_CREDENTIALS, 99] {
            let hostile = record(length, libc::SOL_SOCKET, carries, &[]);
            assert_eq!(carried(&hostile).0, Err(libc::EINVAL), "{length}");
            let behind = [whole.clone(), hostile].concat();
            assert_eq!(carried(&behind).0, Err(libc::EINVAL), "{length}");
        }
    }
    for cut in 0..whole.len() {
        let _ = carried(&[&whole[..], &whole[..cut]].concat());
    }
    // More descriptors than a message can carry are not taken one by one.
    let many = vec![0xff_u8; 4 * 300];
    let length = 16 + many.len() as u64;
    let (how, sent) = carried(&record(length, libc::SOL_SOCKET, libc::SCM_RIGHTS, &many));
    assert!(how.is_err());
    assert!(sent.carried.is_empty());
}

/// Finding M1. Fails if a record goes on beside a message that steers it after
/// its address was judged, sets when it leaves, or that nobody has looked at;
/// or if one that ordinary programs send is refused. The numbers are those of
/// the headers of the kernel.
#[test]
fn only_what_steers_nothing_goes_on_beside_a_message() {
    let one =
        |level: i32, kind: i32| carried(&record(20, level, kind, &[1, 0, 0, 0, 0, 0, 0, 0])).0;
    let (socket, ip, ipv6) = (libc::SOL_SOCKET, libc::IPPROTO_IP, libc::IPPROTO_IPV6);
    for (level, kind, name) in [
        (ip, 1, "IP_TOS"),
        (ip, 2, "IP_TTL"),
        (ipv6, 52, "IPV6_HOPLIMIT"),
        (ipv6, 62, "IPV6_DONTFRAG"),
        (ipv6, 67, "IPV6_TCLASS"),
        (libc::IPPROTO_UDP, 103, "UDP_SEGMENT"),
    ] {
        assert_eq!(one(level, kind), Ok(()), "{name}");
    }
    for (level, kind, name) in [
        (ip, 4, "IP_OPTIONS"),
        (ip, 7, "IP_RETOPTS"),
        (ip, 8, "IP_PKTINFO"),
        (ip, 52, "IP_PROTOCOL"),
        (ipv6, 2, "IPV6_2292PKTINFO"),
        (ipv6, 5, "IPV6_2292RTHDR"),
        (ipv6, 11, "IPV6_FLOWINFO"),
        (ipv6, 50, "IPV6_PKTINFO"),
        (ipv6, 54, "IPV6_HOPOPTS"),
        (ipv6, 55, "IPV6_RTHDRDSTOPTS"),
        (ipv6, 57, "IPV6_RTHDR"),
        (ipv6, 59, "IPV6_DSTOPTS"),
        (socket, 4, "SCM_PIDFD"),
        (socket, 36, "SO_MARK"),
        (socket, 37, "SO_TIMESTAMPING"),
        (socket, 61, "SCM_TXTIME"),
        (libc::IPPROTO_UDP, 1, "UDP_CORK"),
        (libc::SOL_NETLINK, 1, "nothing"),
    ] {
        assert_eq!(one(level, kind), Err(libc::EINVAL), "{name}");
    }
    // Behind one that goes on as well.
    let first = record(20, ip, 1, &[0; 8]);
    let behind = [first, record(28, ip, 8, &[0; 12])].concat();
    assert_eq!(carried(&behind).0, Err(libc::EINVAL));
    assert_eq!(GOES_ON.len(), 8, "each has a line in this test or the next");
}

/// Finding M1. Fails if a program can say it is another process, or if
/// anything of what it wrote about itself goes on: a server outside would
/// believe it, for the outer process may say more than the program.
#[test]
fn who_sends_is_written_as_the_kernel_would() {
    let says = |number: i32, user: u32| {
        let body = [
            &number.to_ne_bytes()[..],
            &user.to_ne_bytes(),
            &user.to_ne_bytes(),
        ]
        .concat();
        carried(&record(28, libc::SOL_SOCKET, libc::SCM_CREDENTIALS, &body))
    };
    let (how, sent) = says(OWN as i32, 0);
    assert_eq!(how, Ok(()));
    let user = rustix::process::geteuid().as_raw();
    let group = rustix::process::getegid().as_raw();
    assert_eq!(&sent.beside[16..20], &std::process::id().to_ne_bytes());
    assert_eq!(&sent.beside[20..24], &user.to_ne_bytes());
    assert_eq!(&sent.beside[24..28], &group.to_ne_bytes());
    // The number of the outer process, which a program can learn, too.
    for other in [1, 0, -1, std::process::id() as i32] {
        assert_eq!(says(other, user).0, Err(libc::EPERM), "{other}");
    }
    let short = record(24, libc::SOL_SOCKET, libc::SCM_CREDENTIALS, &[0; 8]);
    assert_eq!(carried(&short).0, Err(libc::EINVAL));
    assert_eq!(as_the_kernel_says(&[0; 12], None), Err(libc::EPERM));
}

/// The same class as finding M3 of the review of `w-box5`. Fails if a single
/// message can be begun for an address that was judged and sent later by a
/// `write` nobody asks about, or if a flag goes on that takes another way.
#[test]
fn no_flag_puts_a_message_off_or_sends_it_another_way() {
    let goes_on = |flags, kind, network| Sent::flags_go_on(flags, kind, network).is_ok();
    let (stream, single) = (libc::SOCK_STREAM, libc::SOCK_DGRAM);
    let usual = libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT | libc::MSG_ZEROCOPY;
    for kind in [stream, single] {
        assert!(goes_on(0, kind, true) && goes_on(usual, kind, true));
        for flag in [libc::MSG_DONTROUTE, libc::MSG_FASTOPEN, 0x10, 1 << 27] {
            assert!(!goes_on(flag, kind, true), "{flag:#x}");
        }
    }
    assert!(goes_on(libc::MSG_MORE, stream, true));
    assert!(goes_on(libc::MSG_MORE, single, false));
    assert!(!goes_on(libc::MSG_MORE, single, true));
}

/// Finding M4. Fails if a stream is cut where the kernel would send it whole,
/// if a piece leaves out a byte or has one twice, or if a single message goes
/// in two.
#[test]
fn a_stream_goes_in_pieces_and_a_message_in_one() {
    let parts = vec![(1000, 10), (5000, 0), (9000, 3 * PIECE), (1 << 40, 5)];
    let whole = 15 + 3 * PIECE;
    let mut sent = Sent::default();
    sent.take_stretches(parts.clone(), libc::SOCK_STREAM)
        .expect("taken");
    assert_eq!(sent.whole, whole);
    let mut seen = Vec::new();
    while sent.gone < sent.whole {
        let piece = sent.next_piece();
        let length: usize = piece.iter().map(|(_, length)| length).sum();
        assert!(length > 0 && length <= PIECE);
        seen.extend(piece);
        // Not all of a piece goes every time.
        sent.gone += length;
    }
    let mut joined: Vec<(u64, usize)> = Vec::new();
    for (at, length) in seen {
        match joined.last_mut() {
            Some((from, long)) if *from + *long as u64 == at => *long += length,
            _ => joined.push((at, length)),
        }
    }
    let expected: Vec<(u64, usize)> = parts.iter().copied().filter(|one| one.1 > 0).collect();
    assert_eq!(joined, expected);
    // From the middle of a part.
    sent.gone = 12;
    assert_eq!(sent.next_piece()[0], (9002, PIECE));

    let mut message = Sent::default();
    message
        .take_stretches(parts, libc::SOCK_DGRAM)
        .expect("taken");
    let piece = message.next_piece();
    assert_eq!(piece.iter().map(|(_, length)| length).sum::<usize>(), whole);
    let long = vec![(0, LONGEST_MESSAGE), (0, 1)];
    assert_eq!(
        message.take_stretches(long, libc::SOCK_DGRAM),
        Err(libc::EMSGSIZE)
    );
    // More than the kernel takes in one call counts as so much.
    let endless = vec![(0, usize::MAX >> 1), (0, usize::MAX >> 1)];
    let mut sent = Sent::default();
    assert_eq!(sent.take_stretches(endless, libc::SOCK_STREAM), Ok(()));
    assert_eq!(sent.whole, MOST_IN_ONE_CALL);
    assert!(Sent::default().next_piece().is_empty());
}
