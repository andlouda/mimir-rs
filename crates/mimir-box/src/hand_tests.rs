//! The hand of a box, at work in a thread of this test. There are no walls
//! here and no right over anything: the kernel lets a process name itself as
//! the sender of a message and nobody else. That is what shows that the hand
//! names whom it is told, and nobody it thinks of itself. The process of its
//! own, with its right and its filter, is tried in a real box
//! (`crates/mimir-ui/tests/pane_box_senders.rs`).

use std::io::Read;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixDatagram, UnixStream};
use std::sync::mpsc;
use std::thread::JoinHandle;

use rustix::net::sockopt::set_socket_passcred;
use rustix::process::{kill_process, Signal};

use super::*;
use crate::hand_words::LONGEST_NAME;

/// A hand that serves in a thread of this test, as it serves in its process.
/// The thread ends when the hand is dropped.
fn a_hand() -> Hand {
    let (ours, theirs) = pair().expect("a pair");
    std::thread::spawn(move || serves(&theirs));
    Hand::at_level(ours, None, 0)
}

fn serves(theirs: &OwnedFd) {
    let mut room = vec![0_u8; LONGEST_MESSAGE];
    serve(theirs, Who::of_this_process(), &mut room);
}

/// Somebody at the other end who does what this says, and goes.
fn instead_of_a_hand<T: Send + 'static>(
    does: impl FnOnce(OwnedFd) -> T + Send + 'static,
) -> (Hand, JoinHandle<T>) {
    let (ours, theirs) = pair().expect("a pair");
    let there = std::thread::spawn(move || does(theirs));
    (Hand::at_level(ours, None, 0), there)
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

/// One message of somebody who still waits.
fn job<'a>(socket: &'a impl AsFd, bytes: &'a [u8], sender: u32) -> Job<'a> {
    Job {
        socket: socket.as_fd(),
        bytes,
        flags: 0,
        to: None,
        sender,
        still_asked: &WAITS,
    }
}

/// What arrived at a socket that asks who sent: the bytes, and the number of
/// the sender.
fn arrived(at: &UnixDatagram) -> (Vec<u8>, Option<i32>) {
    let mut bytes = [0_u8; 64];
    let mut space = [MaybeUninit::<u8>::uninit(); rustix::cmsg_space!(ScmCredentials(1))];
    let mut beside = RecvAncillaryBuffer::new(&mut space);
    let mut parts = [IoSliceMut::new(&mut bytes)];
    let got = recvmsg(at, &mut parts, &mut beside, RecvFlags::CMSG_CLOEXEC);
    let got = got.expect("a message").bytes;
    let mut sender = None;
    for message in beside.drain() {
        if let RecvAncillaryMessage::ScmCredentials(who) = message {
            sender = Some(who.pid.as_raw_nonzero().get());
        }
    }
    (bytes[..got].to_vec(), sender)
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

/// The head of a message of this many bytes from this process.
fn head_for(length: usize) -> [u8; HEAD] {
    let head = Head {
        sender: me(),
        flags: 0,
        length,
        name: None,
    };
    head.bytes().expect("within bounds")
}

/// Fails if a message does not arrive as it was given: its bytes, and the
/// sender that was named, where the receiver asks. To see it fail: let
/// `send_as` leave the record of the sender out, or cut the bytes.
#[test]
fn a_message_goes_through_the_hand_and_says_who_was_named() {
    let hand = a_hand();
    let (from, to) = a_pair_that_asks();
    assert_eq!(hand.send(&job(&from, b"hello", me())), Handed::Went(Ok(5)));
    let own = i32::try_from(me()).ok();
    assert_eq!(arrived(&to), (b"hello".to_vec(), own));
    // One after the other, each with its answer; one of them is empty.
    assert_eq!(hand.send(&job(&from, b"", me())), Handed::Went(Ok(0)));
    assert_eq!(hand.send(&job(&from, b"again", me())), Handed::Went(Ok(5)));
    assert_eq!(arrived(&to).0, b"");
    assert_eq!(arrived(&to).0, b"again");
    assert!(nothing_arrived(&to));
}

/// The heart of it. Fails if the hand names another sender than the one it
/// is told: write `std::process::id()` in the place of `head.sender` in
/// `send_as`, and this message arrives. Without the right over a box the
/// kernel refuses every number that is not the caller's own, so the refusal
/// shows that exactly the number that was given was named.
#[test]
fn the_hand_names_whom_it_is_told_and_nobody_else() {
    let own = rustix::thread::capabilities(None).expect("the rights of this thread");
    if own.effective.contains(CapabilitySet::SYS_ADMIN) {
        eprintln!("SKIP: these tests run with the right to name any sender");
        return;
    }
    let hand = a_hand();
    let (from, to) = a_pair_that_asks();
    let refused = hand.send(&job(&from, b"x", somebody_else()));
    assert_eq!(refused, Handed::Went(Err(libc::EPERM)));
    assert!(
        nothing_arrived(&to),
        "a message with a sender nobody may name"
    );
    // The hand goes on after an error.
    assert_eq!(hand.send(&job(&from, b"y", me())), Handed::Went(Ok(1)));
    assert_eq!(arrived(&to).0, b"y");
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
    assert_eq!(arrived(&to), (b"named".to_vec(), i32::try_from(me()).ok()));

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
    let stream = job(&from, &piece, me());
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

/// Finding H1 of the review of `w-box8`. Fails if the hand still has a socket
/// open when its answer is there: it could then be the last to close it, and
/// would clear away whatever lies unread in it, which can hang. To see it
/// fail: move `drop(socket)` in `serve_one` behind the answer.
#[test]
fn the_hand_has_closed_the_socket_before_it_answers() {
    let hand = a_hand();
    for gone in [false, true] {
        let (from, mut to) = UnixStream::pair().expect("a pair");
        let answers = move || !gone;
        let one = Job {
            still_asked: &answers,
            ..job(&from, b"x", me())
        };
        let expected = if gone {
            Handed::Gone
        } else {
            Handed::Went(Ok(1))
        };
        assert_eq!(hand.send(&one), expected);
        drop(from);
        to.set_nonblocking(true).expect("set");
        let mut read = Vec::new();
        // The end, and not "nothing yet": nobody has the other side open.
        to.read_to_end(&mut read).expect("the end");
        assert_eq!(read.len(), usize::from(!gone));
    }
}

/// Fails if a message is sent for somebody who is gone by the time its turn
/// has come: the number of its sender may be another process's by then. To
/// see it fail: take the look out of `through`.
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
    // Also where there is no hand (any more): the outer process sends then,
    // and may have stood in line for one until now.
    assert_eq!(Hand::nobody().send(&late), Handed::Gone);
    assert_eq!(asked.get(), 2);
}

/// Finding M1 of the review of `w-box9`. Fails if a message goes back to be
/// sent by the outer process although whoever asked was killed, or was told
/// "timed out", while it stood at a hand that then ended: it would arrive
/// from nobody, or twice. To see it fail: take the look at the end of
/// `Hand::send` out. The hand ends at each of the points where it can, and
/// the caller is there until then.
#[test]
fn nothing_goes_back_to_be_sent_for_whoever_is_gone_meanwhile() {
    // Before a word, and after "ready", where the look before the word to go
    // on still found the caller waiting.
    for says_ready in [false, true] {
        let (tell, told) = mpsc::channel::<()>();
        let (hand, there) = instead_of_a_hand(move |theirs| {
            receive(&theirs, &mut [0_u8; HEAD]).expect("shown");
            if says_ready {
                send_all(&theirs, &written(READY)).expect("said");
            }
            drop(theirs);
            drop(tell);
        });
        let (from, to) = a_pair_that_asks();
        let looks = std::cell::Cell::new(0);
        let still_asked = || {
            // The other end is closed for certain once this is over.
            let _ = told.recv();
            looks.set(looks.get() + 1);
            says_ready && looks.get() == 1
        };
        let late = Job {
            still_asked: &still_asked,
            ..job(&from, b"late", me())
        };
        assert_eq!(hand.send(&late), Handed::Gone, "{says_ready}");
        assert_eq!(looks.get(), 1 + i32::from(says_ready));
        there.join().expect("no panic");
        assert!(nothing_arrived(&to));
    }
}

/// Finding L1 of the review of `w-box9`. Fails if a message leaves for an
/// address that was judged long ago: whoever stood here for longer than a
/// moment comes back to be judged anew, whether the hand is there or not.
#[test]
fn an_address_judged_long_ago_is_judged_anew() {
    for goes_on in [true, false] {
        let (hand, there) = instead_of_a_hand(move |theirs| {
            receive(&theirs, &mut [0_u8; HEAD]).expect("shown");
            std::thread::sleep(JUDGED_FOR);
            if !goes_on {
                return TAKEN_BACK;
            }
            send_all(&theirs, &written(READY)).expect("said");
            let mut word = [GO];
            receive(&theirs, &mut word).expect("a word");
            send_all(&theirs, &written(READY)).expect("said");
            word[0]
        });
        let (from, to) = a_pair_that_asks();
        let address = address_of(b"a name nobody has");
        let named = Job {
            to: Some(&address),
            ..job(&from, b"x", me())
        };
        assert_eq!(hand.send(&named), Handed::Busy, "{goes_on}");
        assert_eq!(there.join().expect("no panic"), TAKEN_BACK);
        assert!(nothing_arrived(&to));
    }
}

/// Fails if a hand that is gone is waited for, or asked again and again: the
/// outer process then sends as it did before there was one.
#[test]
fn a_hand_that_is_gone_takes_nothing() {
    let (ours, theirs) = pair().expect("a pair");
    drop(theirs);
    let hand = Hand::at_level(ours, None, 0);
    let (from, to) = a_pair_that_asks();
    assert_eq!(hand.number_of(me()), Some(me()));
    assert_eq!(hand.send(&job(&from, b"x", me())), Handed::NotTaken);
    assert_eq!(hand.send(&job(&from, b"x", me())), Handed::NotTaken);
    // Nobody is asked for a number that nobody would be told.
    assert_eq!(hand.number_of(me()), None);
    assert!(nothing_arrived(&to));
    assert_eq!(
        Hand::nobody().send(&job(&from, b"x", me())),
        Handed::NotTaken
    );
    assert_eq!(Hand::nobody().number_of(me()), None);
}

/// Finding M2. Fails if a hand that ends after it has the socket and before it
/// has the bytes costs the program an error: it has certainly sent nothing,
/// so whoever asked sends. To see it fail: answer `Unknown` where `through`
/// cannot write the bytes.
#[test]
fn a_hand_that_ends_before_it_has_everything_has_sent_nothing() {
    let (tell, told) = mpsc::channel::<()>();
    let (hand, there) = instead_of_a_hand(move |theirs| {
        let shown = receive(&theirs, &mut [0_u8; HEAD]);
        send_all(&theirs, &written(READY)).expect("said");
        drop(theirs);
        // Said by going away.
        drop(tell);
        shown.expect("shown").is_some()
    });
    let (from, to) = a_pair_that_asks();
    // The word to go on is given once the other end is closed for certain.
    let once_it_is_gone = || told.recv().is_err();
    let message = Job {
        still_asked: &once_it_is_gone,
        ..job(&from, b"x", me())
    };
    assert_eq!(hand.send(&message), Handed::NotTaken);
    assert!(there.join().expect("no panic"), "it had the socket");
    assert!(nothing_arrived(&to));
}

/// Finding M2: a program can take the descriptors of the hand away
/// (`prlimit`). Fails if a hand that did not get the socket is taken for one
/// that sent, or if it stays: it is of no use any more, and only one that is
/// gone is seen from outside, so that the user is told.
#[test]
fn a_hand_without_room_for_the_socket_says_so_and_is_given_up() {
    // As the hand sees it: a head arrives, and nothing beside it.
    let (ours, theirs) = pair().expect("a pair");
    let serves = std::thread::spawn(move || serves(&theirs));
    for _ in 0..2 {
        send_all(&ours, &head_for(1)).expect("shown");
        assert_eq!(hear(&ours).expect("a word"), None);
    }
    drop(ours);
    serves.join().expect("no panic");

    // As the outer process sees it.
    let (hand, there) = instead_of_a_hand(|theirs| {
        receive(&theirs, &mut [0_u8; HEAD]).expect("shown");
        send_all(&theirs, &written(None)).expect("said");
        // The end: nobody has the other side open any more.
        receive(&theirs, &mut [0_u8; 1]).is_err()
    });
    let (from, to) = a_pair_that_asks();
    for _ in 0..2 {
        assert_eq!(hand.send(&job(&from, b"x", me())), Handed::NotTaken);
        assert_eq!(hand.number_of(me()), None);
    }
    assert!(there.join().expect("no panic"));
    assert!(nothing_arrived(&to));
}

/// Fails if a message the hand had whole is sent a second time where its
/// answer never came: it may have gone. To see it fail: answer `NotTaken` at
/// the end of `through`.
#[test]
fn a_message_the_hand_had_whole_is_never_sent_twice() {
    let (hand, there) = instead_of_a_hand(|theirs| {
        receive(&theirs, &mut [0_u8; HEAD]).expect("shown");
        send_all(&theirs, &written(READY)).expect("said");
        // Takes all of it, and goes without a word.
        let mut rest = [0_u8; 5];
        receive(&theirs, &mut rest).expect("the bytes");
        rest
    });
    let (from, to) = a_pair_that_asks();
    let lost = hand.send(&job(&from, b"once", me()));
    assert_eq!(lost, Handed::Unknown);
    assert_eq!(&there.join().expect("no panic"), b"\x01once");
    assert!(nothing_arrived(&to));
    // And the hand is gone for good.
    assert_eq!(hand.send(&job(&from, b"x", me())), Handed::NotTaken);
}

/// Fails if a hand that was stopped is waited for without an end, if it is
/// only left alone and could go on later, or if a second message waits as
/// well. The process here is no hand: it only stands still. Takes as long as
/// a hand has for a word.
#[test]
fn a_hand_that_stands_still_is_ended_before_anybody_is_told() {
    let child = Command::new("sleep").arg("1000").spawn().expect("sleep");
    let number = child.id();
    let as_a_number = i32::try_from(number).ok().and_then(Pid::from_raw);
    let waits = Stem::begin().expect("a thread");
    let process = Process::of(child, waits).expect("a handle");
    kill_process(as_a_number.expect("a number"), Signal::STOP).expect("stopped");
    let (ours, theirs) = pair().expect("a pair");
    let hand = Hand::at_level(ours, Some(process), 0);
    let (from, to) = a_pair_that_asks();
    let began = Instant::now();
    assert_eq!(hand.send(&job(&from, b"x", me())), Handed::NotTaken);
    assert!(began.elapsed() < WITHIN + ENDS_WITHIN);
    // It has ended, and is collected in a moment: no zombie stays, which
    // would keep the numbers of a box, and its first process, for ever.
    let until = Instant::now() + ENDS_WITHIN;
    while std::path::Path::new(&format!("/proc/{number}")).exists() {
        assert!(Instant::now() < until, "nobody collected it");
        std::thread::sleep(Duration::from_millis(5));
    }
    let again = Instant::now();
    assert_eq!(hand.send(&job(&from, b"x", me())), Handed::NotTaken);
    assert!(again.elapsed() < Duration::from_secs(1));
    assert!(nothing_arrived(&to));
    drop(theirs);
}

/// Finding L5. Fails if more calls stand at the hand than may, so that none
/// of the threads that judge is left for the network; or if a place is not
/// given back.
#[test]
fn only_so_many_stand_at_the_hand_at_once() {
    let hand = a_hand();
    let (from, to) = a_pair_that_asks();
    hand.at_it.store(MOST_AT_THE_HAND, Ordering::SeqCst);
    assert_eq!(hand.send(&job(&from, b"x", me())), Handed::Busy);
    assert_eq!(hand.at_it.load(Ordering::SeqCst), MOST_AT_THE_HAND);
    assert!(nothing_arrived(&to));
    hand.at_it.store(MOST_AT_THE_HAND - 1, Ordering::SeqCst);
    for _ in 0..3 {
        assert_eq!(hand.send(&job(&from, b"x", me())), Handed::Went(Ok(1)));
    }
    assert_eq!(hand.at_it.load(Ordering::SeqCst), MOST_AT_THE_HAND - 1);
}

/// Shows the hand a head with these sockets beside it.
fn show_with(channel: &OwnedFd, head: &[u8; HEAD], sockets: &[BorrowedFd<'_>]) {
    let mut space = [MaybeUninit::<u8>::uninit(); rustix::cmsg_space!(ScmRights(4))];
    let mut beside = SendAncillaryBuffer::new(&mut space);
    assert!(beside.push(SendAncillaryMessage::ScmRights(sockets)));
    let parts = [IoSlice::new(head)];
    let went = sendmsg(channel, &parts, &mut beside, SendFlags::NOSIGNAL);
    assert_eq!(went, Ok(HEAD));
}

/// Fails if the hand sends something of a message that did not come whole,
/// or goes on after one that is no message: it ends, and its end closes.
#[test]
fn the_hand_sends_nothing_of_what_is_no_whole_message() {
    let (from, to) = a_pair_that_asks();
    // Five bytes were said to follow, and two do.
    let (ours, theirs) = pair().expect("a pair");
    let there = std::thread::spawn(move || serves(&theirs));
    show(&ours, &head_for(5), from.as_fd()).expect("shown");
    assert_eq!(hear(&ours).expect("a word"), READY);
    send_all(&ours, &[GO, b'a', b'b']).expect("given");
    drop(ours);
    there.join().expect("no panic");
    assert!(nothing_arrived(&to));

    // A word that is neither "go on" nor "taken back".
    let (ours, theirs) = pair().expect("a pair");
    let there = std::thread::spawn(move || serves(&theirs));
    show(&ours, &head_for(1), from.as_fd()).expect("shown");
    assert_eq!(hear(&ours).expect("a word"), READY);
    send_all(&ours, &[7]).expect("given");
    there.join().expect("no panic");
    assert!(hear(&ours).is_err(), "its end is closed");
    assert!(nothing_arrived(&to));

    // A head with two sockets beside it, and one that is no head.
    let nonsense = [0_u8; HEAD];
    let (one, two) = (from.as_fd(), to.as_fd());
    for (head, sockets) in [(head_for(1), &[one, two][..]), (nonsense, &[one][..])] {
        let (ours, theirs) = pair().expect("a pair");
        let there = std::thread::spawn(move || serves(&theirs));
        show_with(&ours, &head, sockets);
        there.join().expect("no panic");
        assert!(hear(&ours).is_err(), "its end is closed");
    }
    assert!(nothing_arrived(&to));
}

/// Fails if what stands before a message is read as another than it was
/// written, or if a number out of bounds is believed.
#[test]
fn what_stands_before_a_message_is_read_as_it_was_written_and_within_bounds() {
    let head = Head {
        sender: 7,
        flags: libc::MSG_EOR | libc::MSG_DONTWAIT,
        length: 5,
        name: Some(b"a\0b"),
    };
    let longest = [b'n'; LONGEST_NAME];
    for one in [
        head,
        Head { name: None, ..head },
        Head {
            name: Some(b""),
            ..head
        },
        Head { flags: -1, ..head },
        Head {
            length: LONGEST_MESSAGE,
            name: Some(&longest),
            ..head
        },
    ] {
        let written = one.bytes().expect("within bounds");
        assert_eq!(Head::read(&written), Some(one));
    }

    let too_long = [b'n'; LONGEST_NAME + 1];
    for one in [
        Head { sender: 0, ..head },
        Head {
            length: LONGEST_MESSAGE + 1,
            ..head
        },
        Head {
            name: Some(&too_long),
            ..head
        },
    ] {
        assert_eq!(one.bytes(), None);
    }

    // Bytes nobody writes: a name without its mark, a mark that is neither,
    // a name that is longer than its room, and something where nothing is.
    let written = head.bytes().expect("within bounds");
    for (at, byte) in [(13, 0), (13, 2), (12, 108), (14, 1), (19, 1), (127, 1)] {
        let mut odd = written;
        odd[at] = byte;
        assert_eq!(Head::read(&odd), None, "{at}: {byte}");
    }
}

/// Fails if a word of the hand is read as another one than it said, or if
/// one it never says is believed.
#[test]
fn a_word_of_the_hand_is_read_as_it_was_said() {
    for word in [
        None,
        READY,
        Some(Ok(LONGEST_MESSAGE)),
        Some(Err(libc::EPERM)),
        Some(Err(libc::EAGAIN)),
    ] {
        assert_eq!(read_word(&written(word)).expect("a word"), word);
    }
    // An error without a number is one all the same.
    let odd = read_word(&written(Some(Err(0)))).expect("a word");
    assert_eq!(odd, Some(Err(libc::EIO)));
    let of = |error: i32, went: u64| {
        let mut bytes = [0_u8; WORD];
        bytes[..4].copy_from_slice(&error.to_ne_bytes());
        bytes[4..].copy_from_slice(&went.to_ne_bytes());
        read_word(&bytes).is_err()
    };
    assert!(of(0, u64::MAX) && of(0, LONGEST_MESSAGE as u64 + 1));
    assert!(of(-2, 0) && of(-1, 1) && of(libc::EPERM, 1));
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
