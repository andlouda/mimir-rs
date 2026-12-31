//! The hand of a box, at work between threads of this test. There are no
//! walls here and no right over anything: the kernel lets a process name
//! itself as the sender of a message and nobody else. That is what shows
//! that the hand names whom it is told, and nobody it thinks of itself.

use std::io::Read;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixDatagram, UnixStream};

use rustix::net::sockopt::set_socket_passcred;

use super::*;

/// A hand that serves in a thread of this test, as it serves in the first
/// process inside. The thread ends when the hand is dropped.
fn a_hand() -> Hand {
    let (ours, theirs) = pair().expect("a pair");
    std::thread::spawn(move || serve(&theirs));
    Hand::at_level(ours, 0)
}

/// A pair of sockets for single messages, of which the second asks who sent.
fn a_pair_that_asks() -> (UnixDatagram, UnixDatagram) {
    let (from, to) = UnixDatagram::pair().expect("a pair");
    set_socket_passcred(&to, true).expect("asks who sent");
    (from, to)
}

fn me() -> u32 {
    std::process::id()
}

/// A number that is a process and is not this one.
fn somebody_else() -> u32 {
    if me() == 1 {
        2
    } else {
        1
    }
}

fn yes() -> bool {
    true
}

/// Whoever asked still waits.
static WAITS: fn() -> bool = yes;

/// One message with nothing beside it, of somebody who still waits.
fn job<'a>(socket: &'a UnixDatagram, bytes: &'a [u8], sender: u32) -> Job<'a> {
    Job {
        socket: socket.as_fd(),
        bytes,
        flags: 0,
        to: None,
        carried: &[],
        sender,
        still_asked: &WAITS,
    }
}

/// What arrived at a socket that asks who sent: the bytes, the number of the
/// sender, and the descriptors that came along.
fn arrived(at: &UnixDatagram) -> (Vec<u8>, Option<i32>, Vec<OwnedFd>) {
    let mut bytes = [0_u8; 64];
    let mut space =
        [MaybeUninit::<u8>::uninit(); rustix::cmsg_space!(ScmRights(4), ScmCredentials(1))];
    let mut beside = RecvAncillaryBuffer::new(&mut space);
    let got = recvmsg(
        at,
        &mut [IoSliceMut::new(&mut bytes)],
        &mut beside,
        RecvFlags::CMSG_CLOEXEC,
    )
    .expect("a message");
    let (mut sender, mut carried) = (None, Vec::new());
    for message in beside.drain() {
        if let RecvAncillaryMessage::ScmCredentials(who) = message {
            sender = Some(who.pid.as_raw_nonzero().get());
        } else if let RecvAncillaryMessage::ScmRights(descriptors) = message {
            carried.extend(descriptors);
        }
    }
    (bytes[..got.bytes].to_vec(), sender, carried)
}

/// Whether nothing waits at a socket.
fn nothing_arrived(at: &UnixDatagram) -> bool {
    at.set_nonblocking(true).expect("set");
    let waits = at.recv(&mut [0_u8; 8]);
    at.set_nonblocking(false).expect("set");
    waits.is_err_and(|error| error.kind() == io::ErrorKind::WouldBlock)
}

/// The address of a name that is no file, as the kernel reads one.
fn address_of(name: &[u8]) -> Vec<u8> {
    let mut address = (libc::AF_UNIX as u16).to_ne_bytes().to_vec();
    address.push(0);
    address.extend(name);
    address
}

/// Fails if a message does not arrive as it was given: its bytes, and the
/// sender that was named, where the receiver asks. To see it fail: let
/// `Order::send` leave the record of the sender out, or cut the bytes.
#[test]
fn a_message_goes_through_the_hand_and_says_who_was_named() {
    let hand = a_hand();
    let (from, to) = a_pair_that_asks();
    assert_eq!(hand.send(&job(&from, b"hello", me())), Handed::Went(Ok(5)));
    let (bytes, sender, carried) = arrived(&to);
    assert_eq!(bytes, b"hello");
    assert_eq!(sender, i32::try_from(me()).ok());
    assert!(carried.is_empty());
    // One after the other, each with its answer.
    assert_eq!(hand.send(&job(&from, b"", me())), Handed::Went(Ok(0)));
    assert_eq!(hand.send(&job(&from, b"again", me())), Handed::Went(Ok(5)));
    assert_eq!(arrived(&to).0, b"");
    assert_eq!(arrived(&to).0, b"again");
}

/// The heart of it. Fails if the hand names another sender than the one it
/// is told: write `std::process::id()` in the place of `self.sender` in
/// `Order::send`, and this message arrives. Without the right over a box the
/// kernel refuses every number that is not the caller's own, so the refusal
/// shows that exactly the number that was given was named.
#[test]
fn the_hand_names_whom_it_is_told_and_nobody_else() {
    if has_the_right() {
        eprintln!("SKIP: these tests run with the right to name any sender");
        return;
    }
    let hand = a_hand();
    let (from, to) = a_pair_that_asks();
    let refused = hand.send(&job(&from, b"x", somebody_else()));
    assert_eq!(refused, Handed::Went(Err(libc::EPERM)));
    assert!(nothing_arrived(&to), "a message with a sender nobody may name");
    // The hand goes on after an error.
    assert_eq!(hand.send(&job(&from, b"y", me())), Handed::Went(Ok(1)));
    assert_eq!(arrived(&to).0, b"y");
}

/// Fails if the descriptors that travel with a message do not arrive, or
/// arrive as other ones: leave `carried` out of `give`, or out of
/// `Order::send`.
#[test]
fn what_travels_with_a_message_arrives_with_it() {
    let hand = a_hand();
    let (from, to) = a_pair_that_asks();
    let (reads, writes) = rustix::pipe::pipe().expect("a pipe");
    let (other, _kept) = rustix::pipe::pipe().expect("a pipe");
    let carried = [reads, other];
    let with = Job {
        carried: &carried,
        ..job(&from, b"with", me())
    };
    assert_eq!(hand.send(&with), Handed::Went(Ok(4)));
    let (bytes, sender, came) = arrived(&to);
    assert_eq!(bytes, b"with");
    assert_eq!(sender, i32::try_from(me()).ok());
    assert_eq!(came.len(), 2);
    // The first one that came is the reading end of the first pipe.
    rustix::io::write(&writes, b"through").expect("written");
    let mut read = [0_u8; 7];
    assert_eq!(rustix::io::read(&came[0], &mut read), Ok(7));
    assert_eq!(&read, b"through");
    // And the next message carries nothing of the one before.
    assert_eq!(hand.send(&job(&from, b"bare", me())), Handed::Went(Ok(4)));
    assert!(arrived(&to).2.is_empty());
}

/// Fails if a message to a name that is no file does not arrive there, or if
/// one to a file is taken: the hand opens no path, whoever asked sends that
/// through the file it holds.
#[test]
fn a_message_to_a_name_goes_there_and_one_to_a_file_is_not_taken() {
    let hand = a_hand();
    let name = format!("mimir-hand-test-{}\0with a byte 0", me());
    let at = SocketAddr::from_abstract_name(name.as_bytes()).expect("a name");
    let to = UnixDatagram::bind_addr(&at).expect("bound");
    set_socket_passcred(&to, true).expect("asks who sent");
    let from = UnixDatagram::unbound().expect("a socket");
    let address = address_of(name.as_bytes());
    let named = Job {
        to: Some(&address),
        ..job(&from, b"named", me())
    };
    assert_eq!(hand.send(&named), Handed::Went(Ok(5)));
    let (bytes, sender, _) = arrived(&to);
    assert_eq!(bytes, b"named");
    assert_eq!(sender, i32::try_from(me()).ok());

    let mut file = (libc::AF_UNIX as u16).to_ne_bytes().to_vec();
    file.extend(b"/proc/self/fd/3\0");
    let to_a_file = Job {
        to: Some(&file),
        ..job(&from, b"file", me())
    };
    assert_eq!(hand.send(&to_a_file), Handed::NotTaken);
    // Nor one whose head is out of bounds: no sender, or a name too long.
    assert_eq!(hand.send(&job(&from, b"x", 0)), Handed::NotTaken);
    let long = address_of(&[b'n'; LONGEST_NAME + 1]);
    let too_long = Job {
        to: Some(&long),
        ..job(&from, b"x", me())
    };
    assert_eq!(hand.send(&too_long), Handed::NotTaken);
    assert!(nothing_arrived(&to));
    // The hand is still there after what it did not take.
    assert_eq!(hand.send(&named), Handed::Went(Ok(5)));
}

/// Fails if a long piece of a stream is cut on the way to the hand, or if the
/// hand waits where the socket has no room: it never waits, and says how
/// much went.
#[test]
fn a_piece_of_a_stream_goes_as_far_as_there_is_room() {
    let hand = a_hand();
    let (from, mut to) = UnixStream::pair().expect("a pair");
    let piece: Vec<u8> = (0..200_000_u32).map(|at| (at % 251) as u8).collect();
    let stream = Job {
        socket: from.as_fd(),
        bytes: &piece,
        flags: libc::MSG_NOSIGNAL,
        to: None,
        carried: &[],
        sender: me(),
        still_asked: &WAITS,
    };
    let Handed::Went(Ok(went)) = hand.send(&stream) else {
        panic!("the piece was not sent");
    };
    assert!(went > 0 && went <= piece.len(), "{went}");
    let mut read = vec![0_u8; went];
    to.read_exact(&mut read).expect("read");
    assert_eq!(read, piece[..went]);
    // Full now, or soon: the answer is "no room", and never a wait.
    let mut full = false;
    for _ in 0..64 {
        match hand.send(&stream) {
            Handed::Went(Ok(_)) => {}
            Handed::Went(Err(error)) => {
                assert_eq!(error, libc::EAGAIN);
                full = true;
                break;
            }
            other => panic!("{other:?}"),
        }
    }
    assert!(full, "a socket nobody reads from took everything");
}

/// Fails if a message is sent for somebody who is gone by the time its turn
/// has come: the number of its sender may be another process's by then. To
/// see it fail: take the look out of `Hand::send`.
#[test]
fn nothing_is_sent_for_whoever_no_longer_waits() {
    let hand = a_hand();
    let (from, to) = a_pair_that_asks();
    let asked = std::cell::Cell::new(0);
    let is_gone = || {
        asked.set(asked.get() + 1);
        false
    };
    let late = Job {
        still_asked: &is_gone,
        ..job(&from, b"late", me())
    };
    assert_eq!(hand.send(&late), Handed::Gone);
    assert_eq!(asked.get(), 1);
    assert!(nothing_arrived(&to));
    // The hand is there for the next one.
    assert_eq!(hand.send(&job(&from, b"next", me())), Handed::Went(Ok(4)));
    assert_eq!(arrived(&to).0, b"next");
    // Where there is no hand, nobody is asked: whoever sends then looks itself.
    assert_eq!(Hand::nobody().send(&late), Handed::NotTaken);
    assert_eq!(asked.get(), 1);
}

/// Fails if a hand that is gone is waited for, or asked again and again: the
/// outer process then sends as it did before there was one.
#[test]
fn a_hand_that_is_gone_takes_nothing() {
    let (ours, theirs) = pair().expect("a pair");
    drop(theirs);
    let hand = Hand::at_level(ours, 0);
    let (from, to) = a_pair_that_asks();
    assert!(hand.number_of(me()).is_some());
    assert_eq!(hand.send(&job(&from, b"x", me())), Handed::NotTaken);
    assert_eq!(hand.send(&job(&from, b"x", me())), Handed::NotTaken);
    // Nobody is asked for a number that nobody would be told.
    assert_eq!(hand.number_of(me()), None);
    assert!(nothing_arrived(&to));
    assert_eq!(Hand::nobody().send(&job(&from, b"x", me())), Handed::NotTaken);
    assert_eq!(Hand::nobody().number_of(me()), None);
}

/// Fails if a message the hand had whole is sent a second time where its
/// answer never came: it may have gone. To see it fail: answer `NotTaken`
/// where `hear` fails in `Hand::send`.
#[test]
fn a_message_the_hand_had_whole_is_never_sent_twice() {
    let (ours, theirs) = pair().expect("a pair");
    let hand = Hand::at_level(ours, 0);
    let took = std::thread::spawn(move || {
        let mut bytes = vec![0_u8; 64];
        // Takes it, and goes without a word.
        take(&theirs, &mut bytes).map(|order| order.length)
    });
    let (from, to) = a_pair_that_asks();
    let lost = hand.send(&job(&from, b"once", me()));
    assert_eq!(lost, Handed::Went(Err(libc::ETIMEDOUT)));
    assert_eq!(took.join().expect("no panic").ok(), Some(4));
    assert!(nothing_arrived(&to));
    // And the hand is gone for good.
    assert_eq!(hand.send(&job(&from, b"x", me())), Handed::NotTaken);
}

/// Fails if the hand sends something of a message that did not come whole,
/// or goes on after one that is no message: it ends, and its end closes.
#[test]
fn the_hand_sends_nothing_of_what_is_no_whole_message() {
    let (ours, theirs) = pair().expect("a pair");
    let serves = std::thread::spawn(move || serve(&theirs));
    let (from, to) = a_pair_that_asks();
    // A head that says five bytes follow, the socket, and then two bytes.
    let head = Head {
        sender: me(),
        flags: 0,
        length: 5,
        name: None,
        carried: 0,
    };
    let head = head.bytes().expect("within bounds");
    send_with(&ours, &head, &[from.as_fd()]).expect("given");
    send_all(&ours, b"ab").expect("given");
    drop(ours);
    serves.join().expect("no panic");
    assert!(nothing_arrived(&to));

    // A head with two sockets beside it is no message.
    let (ours, theirs) = pair().expect("a pair");
    let serves = std::thread::spawn(move || serve(&theirs));
    send_with(&ours, &head, &[from.as_fd(), to.as_fd()]).expect("given");
    // It may be gone before these are written.
    let _ = send_all(&ours, b"abcde");
    serves.join().expect("no panic");
    assert!(nothing_arrived(&to));
    // Its end is closed: no answer comes back.
    let answer = rustix::io::read(&ours, &mut [0_u8; ANSWER]);
    assert!(!matches!(answer, Ok(read) if read > 0), "{answer:?}");
}

/// Fails if what stands before a message is read as another than it was
/// written, or if a number out of bounds is believed: nothing is reserved
/// for a length nobody may send.
#[test]
fn what_stands_before_a_message_is_read_as_it_was_written_and_within_bounds() {
    let head = Head {
        sender: 7,
        flags: libc::MSG_EOR | libc::MSG_DONTWAIT,
        length: 5,
        name: Some(3),
        carried: 2,
    };
    let written = head.bytes().expect("within bounds");
    assert_eq!(Head::read(&written), Some(head));
    let bare = Head { name: None, ..head };
    assert_eq!(Head::read(&bare.bytes().expect("within")), Some(bare));
    let empty_name = Head {
        name: Some(0),
        ..head
    };
    assert_eq!(
        Head::read(&empty_name.bytes().expect("within")),
        Some(empty_name)
    );
    let negative = Head { flags: -1, ..head };
    assert_eq!(
        Head::read(&negative.bytes().expect("within")),
        Some(negative)
    );
    let most = Head {
        length: LONGEST_MESSAGE,
        name: Some(LONGEST_NAME),
        carried: MOST_CARRIED,
        ..head
    };
    assert_eq!(Head::read(&most.bytes().expect("within")), Some(most));

    assert_eq!(Head { sender: 0, ..head }.bytes(), None);
    let too_long = Head {
        length: LONGEST_MESSAGE + 1,
        ..head
    };
    assert_eq!(too_long.bytes(), None);
    let long_name = Head {
        name: Some(LONGEST_NAME + 1),
        ..head
    };
    assert_eq!(long_name.bytes(), None);
    let too_many = Head {
        carried: MOST_CARRIED + 1,
        ..head
    };
    assert_eq!(too_many.bytes(), None);

    // Bytes nobody writes: a length of a name without a name, a mark that is
    // neither, and the byte that is kept free.
    let odd = |at: usize, byte: u8| {
        let mut odd = written;
        odd[at] = byte;
        Head::read(&odd)
    };
    assert_eq!(odd(14, 0), None);
    assert_eq!(odd(14, 2), None);
    assert_eq!(odd(15, 1), None);
}

/// Fails if the number of a sender is read at the wrong place of the line:
/// the number it has outside, or the one it has in a sandbox of its own
/// inside the box, would name another process of the box, or none.
#[test]
fn the_number_of_a_sender_is_the_one_it_has_in_the_box() {
    let first = "Name:\tmimir\nTgid:\t4242\nNStgid:\t4242\t1\nNSpid:\t4242\t1\n";
    assert_eq!(level_in(first), Some(1));
    // Mimir in a namespace of its own, seen from further out.
    assert_eq!(level_in("NStgid:\t900\t4242\t1\n"), Some(2));
    // Not the first process of anything, and no line at all.
    assert_eq!(level_in("NStgid:\t4242\n"), None);
    assert_eq!(level_in("NStgid:\t4242\t7\n"), None);
    assert_eq!(level_in("Name:\tmimir\n"), None);

    // The line of the process, and not that of a thread of it.
    let sender = "Tgid:\t4300\nNStgid:\t4300\t17\nNSpid:\t4301\t18\n";
    assert_eq!(number_in(sender, 1), Some(17));
    // In a sandbox inside the box: the number in the box.
    assert_eq!(number_in("NStgid:\t4300\t17\t1\n", 1), Some(17));
    assert_eq!(number_in("NStgid:\t900\t4300\t17\n", 2), Some(17));
    // Not of the box, a number that is none, and nonsense.
    assert_eq!(number_in("NStgid:\t4300\n", 1), None);
    assert_eq!(number_in("NStgid:\t4300\t0\n", 1), None);
    assert_eq!(number_in("NStgid:\t4300\tx\n", 1), None);
    assert_eq!(number_in("Name:\tsh\n", 1), None);

    // Asked of the system: this test is in no box, and has a number.
    assert_eq!(Hand::at_level(pair().expect("a pair").0, 0).number_of(me()), Some(me()));
}

/// Fails if an address that names a file, or nothing, is taken for a name
/// that is no file; or if a name is cut at a byte 0 inside it.
#[test]
fn only_a_name_that_is_no_file_is_one_for_the_hand() {
    assert_eq!(name_in(&address_of(b"x\0y")), Some(&b"x\0y"[..]));
    assert_eq!(name_in(&address_of(b"")), Some(&b""[..]));
    let unix = (libc::AF_UNIX as u16).to_ne_bytes();
    assert_eq!(name_in(&[unix[0], unix[1], b'/', b't']), None);
    assert_eq!(name_in(&unix), None);
    assert_eq!(name_in(&[unix[0]]), None);
    assert_eq!(name_in(&[]), None);
    let network = (libc::AF_INET as u16).to_ne_bytes();
    assert_eq!(name_in(&[network[0], network[1], 0, 1, 2, 3]), None);
}
