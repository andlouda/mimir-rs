//! The guard at work: a thread of this test is put under the filter, like a
//! program in a box, and the guard answers it. There are no walls here, and
//! every process that stands where this one does counts as one of the box.

use std::net::{TcpListener, TcpStream, UdpSocket};
use std::os::unix::net::UnixStream;
use std::sync::mpsc;

use super::*;
use crate::plan::Laid;

/// Ends the whole run of the tests, with a word, where one of these has not
/// ended by itself in time (finding L9): a thread whose call nobody answers
/// waits for ever, `cargo test` has no time limit, and a check that hangs says
/// nothing.
struct Watchdog {
    _ended: mpsc::Sender<()>,
}

const LONG_ENOUGH: Duration = Duration::from_secs(90);

impl Watchdog {
    fn new() -> Self {
        let (ended, waits) = mpsc::channel::<()>();
        let test = std::thread::current().name().unwrap_or("a test").to_owned();
        std::thread::spawn(move || {
            if waits.recv_timeout(LONG_ENOUGH) == Err(mpsc::RecvTimeoutError::Timeout) {
                eprintln!("{test}: the guard has not answered in {LONG_ENOUGH:?}");
                std::process::abort();
            }
        });
        Self { _ended: ended }
    }
}

/// Runs `program` in a thread under the filter with a guard that answers it.
/// `None`, said as a skip, where the kernel has no such filter.
fn guarded<T: Send + 'static>(program: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    // Says that it has ended by going away.
    let _watched = Watchdog::new();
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
        (
            reached.is_ok(),
            refused.map_err(|error| error.raw_os_error()),
        )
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
    let expected = (
        Some(libc::ECONNREFUSED),
        Some(libc::EACCES),
        Some(4),
        Some(5),
    );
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
    // More than goes in one piece (finding M4 of the review of `w-box6`: a
    // call over 1 MiB came back with a part of it).
    const MUCH: usize = 3 << 19;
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
                std::thread::spawn(move || {
                    sys::send(end.as_fd(), &vec![7; MUCH], 0, None, &[]).ok()
                })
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
        let sent: Vec<_> = sending
            .into_iter()
            .map(|one| one.join().expect("sent"))
            .collect();
        let read: Vec<u64> = reading
            .into_iter()
            .map(|one| one.join().expect("read"))
            .collect();
        (reached, took, sent, read)
    });
    let Some((reached, took, sent, read)) = said else {
        return;
    };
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
        end.set_write_timeout(Some(Duration::from_millis(300)))
            .expect("set");
        (at_once, error(&end))
    });
    let Some((at_once, in_time)) = said else {
        return;
    };
    assert_eq!(at_once.0, Some(libc::EAGAIN));
    assert_eq!(in_time.0, Some(libc::EAGAIN));
    let (least, most) = (Duration::from_millis(250), Duration::from_secs(5));
    assert!(in_time.1 >= least && in_time.1 < most, "{:?}", in_time.1);
}

/// A guard nobody asks: its answers go nowhere.
fn unasked() -> Arc<Guard> {
    let nothing = || eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK).expect("a counter");
    Arc::new(Guard {
        listener: nothing(),
        around: Around::of(std::process::id(), Laid::default(), Vec::new()).expect("around"),
        wake: nothing(),
        desk: Mutex::default(),
        work: Condvar::new(),
    })
}

/// Finding M2 of the review of `w-box6`. Fails if threads that hang end the
/// guard, and with it the box and whatever its user has not saved; if a call
/// is left without an answer then; or if nobody judges again once one of them
/// has come back.
#[test]
fn threads_that_hang_end_nothing() {
    let guard = unasked();
    let long_ago = Instant::now().checked_sub(JUDGED_WITHIN + AT_A_FILE);
    let Some(long_ago) = long_ago else {
        eprintln!("SKIP: this machine has run for less than a minute");
        return;
    };
    {
        let mut desk = guard.desk();
        desk.judges = MOST_JUDGES;
        desk.hanging = MOST_HANGING - 1;
        for work in 0..MOST_JUDGES as u64 {
            desk.busy.push(Busy {
                work,
                id: work,
                since: long_ago,
                is_at_a_file: false,
            });
        }
        desk.next_work = MOST_JUDGES as u64;
        desk.questions.push_back(Question::New(Asked::default()));
    }
    guard.give_up_who_hangs();
    let all = MOST_HANGING - 1 + MOST_JUDGES;
    {
        let desk = guard.desk();
        assert!(desk.busy.is_empty() && desk.questions.is_empty());
        assert_eq!((desk.judges, desk.hanging), (0, all));
    }
    // Every other call is answered at once and not kept.
    guard.hand_on(Question::New(Asked::default()));
    assert!(guard.desk().questions.is_empty());
    // They come back, one after the other: each is told that it was given up.
    for work in 0..MOST_JUDGES as u64 {
        assert!(!guard.put_down(work, work, Outcome::Done(Ok(0))));
    }
    assert_eq!(guard.desk().hanging, MOST_HANGING - 1);
    guard.hand_on(Question::New(Asked::default()));
    assert_eq!(guard.desk().judges, 1);
}

/// Fails if a thread at a file is given up as late as any other, or one that
/// opens none as early: on a machine without memory every call would fail.
#[test]
fn a_thread_hangs_after_a_time_that_fits_what_it_does() {
    let busy = |is_at_a_file, since| Busy {
        work: 0,
        id: 0,
        since,
        is_at_a_file,
    };
    let Some(before) = Instant::now().checked_sub(AT_A_FILE) else {
        eprintln!("SKIP: this machine has run for a few seconds only");
        return;
    };
    assert!(busy(true, before).hangs());
    assert!(!busy(false, before).hangs());
    assert!(!busy(true, Instant::now()).hangs());
}

/// Finding M3. Fails if a program in a box takes a name that is no file from
/// the whole machine, if it does not find its own by the name it knows or by
/// the one the system tells it, or if a name in the file system is made other
/// than it was written.
#[test]
fn a_program_names_its_sockets_and_finds_them() {
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::{SocketAddr, UnixListener};
    let me = std::process::id();
    let name = format!("mimir-guarded-{me}");
    let at = SocketAddr::from_abstract_name(&name).expect("a name");
    let file = std::env::temp_dir().join(format!("mimir-guarded-{me}.sock"));
    let _ = std::fs::remove_file(&file);
    let path = file.clone();
    let said = guarded(move || {
        let listener = UnixListener::bind_addr(&at).expect("bound");
        let known = UnixStream::connect_addr(&at).is_ok();
        let told = listener.local_addr().expect("a name");
        let by_the_told = UnixStream::connect_addr(&told).is_ok();
        let in_a_file = UnixListener::bind(&path).expect("bound");
        let written = in_a_file.local_addr().expect("a name");
        // It is another one than a program outside would take.
        let is_its_own = SocketAddr::as_abstract_name(&told) != SocketAddr::as_abstract_name(&at);
        let written = written.as_pathname().map(std::path::Path::to_owned);
        (known, by_the_told, is_its_own, written)
    });
    let made = std::fs::remove_file(&file).is_ok();
    let Some((known, by_the_told, is_its_own, written)) = said else {
        return;
    };
    assert!(known && by_the_told && is_its_own && made);
    assert_eq!(written, Some(file));
}
