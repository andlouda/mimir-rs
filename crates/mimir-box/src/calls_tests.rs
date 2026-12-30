//! What a call says is read as the hostile bytes it is, and a socket gets
//! the name that says who connects.

use super::*;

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
    let how = sent.carry(anything().as_fd());
    (how, sent)
}

/// Fails if descriptors that travel with a message are found where there are
/// none, or a record that says it is longer than what was read is believed.
#[test]
fn what_goes_beside_a_message_is_read_by_its_own_lengths() {
    // A record that says it is 64 bytes long in 24 bytes.
    let (how, _) = carried(&record(64, 0, 0, &[0; 8]));
    assert_eq!(how, Err(libc::EINVAL));
    // One that carries no descriptor is left as it is.
    let one = record(20, libc::SOL_IP, 1, &[7, 0, 0, 0, 0, 0, 0, 0]);
    let (how, sent) = carried(&one);
    assert_eq!(how, Ok(()));
    assert_eq!(sent.beside, one);
    assert!(sent.carried.is_empty());
    // Too short to be a record: nothing, as the kernel has it.
    assert_eq!(carried(&[1, 2, 3]).0, Ok(()));
    assert_eq!(carried(&[0; 12]).0, Ok(()));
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
        for carries in [libc::SCM_RIGHTS, 2] {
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

/// Findings L1 and M7. Fails if a socket that is connected to something let
/// in does not say who connects, if a program can say it itself for another,
/// or if the name can be guessed.
#[test]
fn a_socket_says_for_whom_it_was_connected_and_nobody_else_writes_that() {
    use crate::reach::{vouched_by, vouching_name, Vouched};
    let new = || std::os::unix::net::UnixDatagram::unbound().expect("a socket");
    let name_of = |socket: &std::os::unix::net::UnixDatagram| sys::own_name(socket.as_fd()).expect("a name");
    let socket = new();
    assert_eq!(vouch(socket.as_fd(), 4711, 815), Ok(()));
    let name = name_of(&socket);
    let said = Vouched::For {
        outer: 4711,
        process: 815,
    };
    assert_eq!(vouched_by(&name[3..]), said);
    // Tried again: it keeps its name. For another process it is refused.
    assert_eq!(vouch(socket.as_fd(), 4711, 815), Ok(()));
    assert_eq!(name_of(&socket), name);
    assert_eq!(vouch(socket.as_fd(), 4711, 816), Err(libc::EACCES));
    assert_eq!(vouch(socket.as_fd(), 4712, 815), Err(libc::EACCES));
    // Another socket of the same process has another name.
    let second = new();
    assert_eq!(vouch(second.as_fd(), 4711, 815), Ok(()));
    assert_ne!(name_of(&second), name);
    // A name a program gave its socket itself, a forged one included.
    let forged = new();
    sys::name(forged.as_fd(), &vouching_name(4711, 1, 7)).expect("named");
    assert_eq!(vouch(forged.as_fd(), 4711, 815), Err(libc::EACCES));
}

/// Fails if a signal that ends a call is missed, or if one does that was not
/// sent to end anything, or that the thread holds back.
#[test]
fn a_waiting_call_ends_by_the_signals_that_are_sent_to_end_it() {
    let status = |its: u64, shared: u64, held_back: u64| {
        format!(
            "Name:\tx\nSigQ:\t1/2\nSigPnd:\t{its:016x}\nShdPnd:\t{shared:016x}\nSigBlk:\t{held_back:016x}\n"
        )
    };
    let one = |signal: i32| 1_u64 << (signal - 1);
    for signal in ENDS_A_CALL {
        assert!(ends_a_call(&status(one(signal), 0, 0)));
        assert!(ends_a_call(&status(0, one(signal), 0)));
        assert!(!ends_a_call(&status(0, one(signal), one(signal))));
    }
    for signal in [libc::SIGCHLD, libc::SIGWINCH, libc::SIGPIPE] {
        assert!(!ends_a_call(&status(one(signal), one(signal), 0)));
    }
    assert!(!ends_a_call(&status(0, 0, 0)));
    assert!(!ends_a_call("Name:\tx\n"));
}

/// Fails if the switch that says whether a program waits is not where the
/// program had it after a call was made for it.
#[test]
fn the_switch_of_the_program_is_put_back() {
    let (socket, _other) = std::os::unix::net::UnixStream::pair().expect("a pair");
    let socket = OwnedFd::from(socket);
    let is_set = || {
        let flags = rustix::fs::fcntl_getfl(&socket).expect("flags");
        flags.contains(OFlags::NONBLOCK)
    };
    for waits in [true, false] {
        let before = is_set();
        let during = std::cell::Cell::new(false);
        let failed = without_waiting(&socket, waits, || {
            during.set(is_set());
            Err(io::ErrorKind::Other.into())
        });
        assert!(failed.is_err());
        assert_eq!((during.get(), is_set()), (waits, before));
    }
}
