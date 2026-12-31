//! A socket gets the name that says who connects, and a call that waits makes
//! room for a signal. What a call that sends carries: `message_tests.rs`.

use super::*;

/// Findings L1 and M7. Fails if a socket that is connected to something let
/// in does not say who connects, if a program can say it itself for another,
/// or if the name can be guessed.
#[test]
fn a_socket_says_for_whom_it_was_connected_and_nobody_else_writes_that() {
    use crate::reach::{vouched_by, vouching_name, Vouched};
    let new = || std::os::unix::net::UnixDatagram::unbound().expect("a socket");
    let name_of =
        |socket: &std::os::unix::net::UnixDatagram| sys::own_name(socket.as_fd()).expect("a name");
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

/// Finding L6, and what came before it. Fails if a signal that has come for a
/// program with one thread does not end its call as the kernel would (`Ctrl-Z`
/// did nothing until the call was over); if a number of the kernel's own may
/// reach a program with several, where another thread takes the signal; or if
/// one ends a call that the thread holds back.
#[test]
fn a_waiting_call_makes_room_for_a_signal_as_the_kernel_would() {
    let status = |threads: u32, its: u64, shared: u64, held_back: u64| {
        format!(
            "Name:\tx\nThreads:\t{threads}\nSigQ:\t1/2\nSigPnd:\t{its:016x}\nShdPnd:\t{shared:016x}\nSigBlk:\t{held_back:016x}\n"
        )
    };
    let one = |signal: i32| 1_u64 << (signal - 1);
    for signal in [libc::SIGINT, libc::SIGTSTP, libc::SIGWINCH, libc::SIGUSR1] {
        for (its, shared) in [(one(signal), 0), (0, one(signal))] {
            let alone = status(1, its, shared, 0);
            assert_eq!(interruption_in(&alone, false), Some(AS_THE_KERNEL_WOULD));
            assert_eq!(interruption_in(&alone, true), Some(libc::EINTR));
            assert_eq!(
                interruption_in(&status(1, its, shared, one(signal)), false),
                None
            );
        }
    }
    for signal in ENDS_A_CALL {
        assert_eq!(
            interruption_in(&status(2, 0, one(signal), 0), false),
            Some(libc::EINTR)
        );
        assert_eq!(
            interruption_in(&status(2, 0, one(signal), one(signal)), false),
            None
        );
    }
    for signal in [libc::SIGTSTP, libc::SIGCHLD, libc::SIGWINCH, libc::SIGPIPE] {
        assert_eq!(
            interruption_in(&status(2, one(signal), one(signal), 0), false),
            None
        );
    }
    assert_eq!(interruption_in(&status(1, 0, 0, 0), false), None);
    assert_eq!(interruption_in("Name:\tx\n", false), None);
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
