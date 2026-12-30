//! The guard at work: a thread of this test is put under the filter, like a
//! program in a box, and the guard answers it. There are no walls here, and
//! every process that stands where this one does counts as one of the box.

use std::net::{TcpListener, TcpStream, UdpSocket};
use std::os::unix::net::UnixStream;
use std::sync::mpsc;

use super::*;
use crate::plan::Laid;

/// Runs `program` in a thread under the filter with a guard that answers it.
/// `None`, said as a skip, where the kernel has no such filter.
fn guarded<T: Send + 'static>(program: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tells, told) = mpsc::channel();
    let (go, goes) = mpsc::channel::<()>();
    let thread = std::thread::spawn(move || {
        rustix::thread::set_no_new_privs(true).expect("no new rights");
        let listener = sys::put_filter(&filter().expect("a filter"));
        let is_there = listener.is_ok();
        tells.send(listener).expect("told");
        // Without a word there is no guard to answer.
        let goes_on = goes.recv().is_ok();
        (is_there && goes_on).then(program)
    });
    let listener = match told.recv().expect("a word") {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("SKIP: this machine puts no filter over a thread: {error}");
            drop(go);
            return None;
        }
    };
    let me = std::process::id();
    let guard = Arc::new(Guard {
        listener,
        around: Around::of(me, Laid::default(), Vec::new()).expect("what is around"),
        wake: eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK).expect("a counter"),
        desk: Mutex::default(),
        work: Condvar::new(),
    });
    let stands = std::thread::spawn(move || guard.stand());
    go.send(()).expect("goes on");
    let said = thread.join().expect("the program");
    // It ends by itself once nobody is left.
    stands.join().expect("no panic").expect("no failure");
    said
}

/// Fails if ordinary work does not go on under the guard, or if an error is
/// another one than without it.
#[test]
fn a_program_connects_to_its_own_port_and_hears_that_nobody_listens() {
    let own = TcpListener::bind("127.0.0.1:0").expect("bound");
    let at = own.local_addr().expect("an address");
    let empty = {
        let gone = TcpListener::bind("127.0.0.1:0").expect("bound");
        gone.local_addr().expect("an address")
    };
    let said = guarded(move || {
        let reached = TcpStream::connect(at).map(|_| ());
        let refused = TcpStream::connect(empty).map(|_| ());
        (reached.is_ok(), refused.map_err(|error| error.raw_os_error()))
    });
    let Some(said) = said else { return };
    assert_eq!(said, (true, Err(Some(libc::ECONNREFUSED))));
}

/// Finding M3. Fails if a socket for single messages is connected to a port
/// of this machine, where `write` would reach whoever is there later; or if a
/// message to nobody is an error, which it is not without a box.
#[test]
fn single_messages_are_judged_one_by_one_and_never_connected_here() {
    let own = UdpSocket::bind("127.0.0.1:0").expect("bound");
    let at = own.local_addr().expect("an address");
    let empty = {
        let gone = UdpSocket::bind("127.0.0.1:0").expect("bound");
        gone.local_addr().expect("an address")
    };
    let said = guarded(move || {
        let socket = UdpSocket::bind("127.0.0.1:0").expect("bound");
        let error = |done: io::Result<()>| done.err().and_then(|error| error.raw_os_error());
        (
            error(socket.connect(empty)),
            error(socket.connect(at)),
            socket.send_to(b"lost", empty).ok(),
            socket.send_to(b"heard", at).ok(),
        )
    });
    let Some(said) = said else { return };
    let expected = (Some(libc::ECONNREFUSED), Some(libc::EACCES), Some(4), Some(5));
    assert_eq!(said, expected);
    let mut heard = [0_u8; 16];
    let (length, _) = own.recv_from(&mut heard).expect("the message");
    assert_eq!(&heard[..length], b"heard");
}

/// Finding M4. Fails if calls that wait hold up another one: far more of them
/// than there are threads that judge send into a line nobody reads, and a
/// connection beside them comes about at once. Then the line is read, and
/// each has sent everything, as a call that waits does without a guard.
#[test]
fn calls_that_wait_hold_up_no_other() {
    const MANY: usize = 3 * MOST_JUDGES;
    const MUCH: usize = 1 << 20;
    let own = TcpListener::bind("127.0.0.1:0").expect("bound");
    let at = own.local_addr().expect("an address");
    let (mut ends, mut others) = (Vec::new(), Vec::new());
    for _ in 0..MANY {
        let (one, other) = UnixStream::pair().expect("a pair");
        ends.push(one);
        others.push(other);
    }
    let said = guarded(move || {
        // Threads started here are under the filter as well.
        let sending: Vec<_> = ends
            .into_iter()
            .map(|end| {
                std::thread::spawn(move || sys::send(end.as_fd(), &vec![7; MUCH], 0, None, &[]).ok())
            })
            .collect();
        std::thread::sleep(Duration::from_millis(500));
        let began = Instant::now();
        let reached = TcpStream::connect(at).is_ok();
        let took = began.elapsed();
        let reading: Vec<_> = others
            .into_iter()
            .map(|mut other| {
                std::thread::spawn(move || io::copy(&mut other, &mut io::sink()).expect("read"))
            })
            .collect();
        let sent: Vec<_> = sending.into_iter().map(|one| one.join().expect("sent")).collect();
        let read: Vec<u64> = reading.into_iter().map(|one| one.join().expect("read")).collect();
        (reached, took, sent, read)
    });
    let Some((reached, took, sent, read)) = said else { return };
    assert!(reached && took < Duration::from_secs(3), "{took:?}");
    assert_eq!(sent, vec![Some(MUCH); MANY]);
    assert_eq!(read, vec![MUCH as u64; MANY]);
}

/// Finding M4. Fails if a program that does not wait is made to, or if the
/// time a program gives a call does not end it.
#[test]
fn a_call_waits_as_long_as_the_program_says() {
    let said = guarded(|| {
        let full = |end: &UnixStream| {
            let mut sent = 0;
            while let Ok(more) = sys::send(end.as_fd(), &[0; 4096], libc::MSG_DONTWAIT, None, &[]) {
                sent += more;
            }
            sent > 0
        };
        let error = |end: &UnixStream| {
            let began = Instant::now();
            let done = sys::send(end.as_fd(), &[0; 4096], 0, None, &[]);
            let error = done.err().and_then(|error| error.raw_os_error());
            (error, began.elapsed())
        };
        let (end, _other) = UnixStream::pair().expect("a pair");
        assert!(full(&end));
        end.set_nonblocking(true).expect("set");
        let at_once = error(&end);
        end.set_nonblocking(false).expect("set");
        end.set_write_timeout(Some(Duration::from_millis(300))).expect("set");
        (at_once, error(&end))
    });
    let Some((at_once, in_time)) = said else { return };
    assert_eq!(at_once.0, Some(libc::EAGAIN));
    assert_eq!(in_time.0, Some(libc::EAGAIN));
    let (least, most) = (Duration::from_millis(250), Duration::from_secs(5));
    assert!(in_time.1 >= least && in_time.1 < most, "{:?}", in_time.1);
}
