//! Which sockets with a name in the file system may be reached, tried with
//! real ones in a directory of this test. The tricks are those of finding H2
//! of the review of 30 December 2026: what a program in a box can do to a
//! name.

use std::io::Read;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;

use super::*;

/// A directory that goes with the test.
struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let place = format!("guard-of-mimir-{name}-{}", std::process::id());
        let place = std::env::temp_dir().join(place);
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir(&place).expect("made");
        Self(std::fs::canonicalize(place).expect("its real name"))
    }

    fn at(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn held(path: &Path) -> OwnedFd {
    rustix::fs::open(path, ONLY_LOOK | OFlags::NOFOLLOW, Mode::empty()).expect("opened")
}

fn files(let_in: Vec<(OwnedFd, bool)>, by_name: Vec<Named>) -> Files {
    let laid = Laid {
        let_in,
        own: Vec::new(),
    };
    Files::of(std::process::id(), laid, by_name).expect("what is there")
}

/// What is said of a connection to this name by this process.
fn judged(files: &Files, name: &Path, members: &Members) -> Verdict {
    files.judge(name, libc::SOCK_STREAM, std::process::id(), true, members)
}

fn is_refused(verdict: &Verdict) -> bool {
    matches!(verdict, Verdict::No(libc::EACCES))
}

fn is_let_in(verdict: &Verdict) -> bool {
    matches!(verdict, Verdict::Through { let_in: true, .. })
}

fn is_reached(verdict: &Verdict) -> bool {
    matches!(verdict, Verdict::Through { let_in: false, .. })
}

/// Finding H1. Fails if a listener nobody of the box is gets a byte, or if
/// the judgement needs the socket of the program: it is not even handed over.
#[test]
fn who_listens_is_asked_with_a_socket_of_the_outer_process() {
    let place = Place::new("asked");
    let listener = UnixListener::bind(place.at("s")).expect("bound");
    let files = files(Vec::new(), Vec::new());
    assert!(is_refused(&judged(
        &files,
        &place.at("s"),
        &Members::nobody()
    )));
    let (mut touched, _) = listener.accept().expect("somebody asked");
    let mut byte = [0_u8; 1];
    assert_eq!(touched.read(&mut byte).expect("the end"), 0);
    // Not remembered as one that may be reached.
    assert!(is_refused(&judged(
        &files,
        &place.at("s"),
        &Members::nobody()
    )));
    // Neither a file nor a name that is not there is a socket.
    std::fs::write(place.at("file"), "x").expect("written");
    let said = |name| judged(&files, &place.at(name), &Members::nobody());
    assert!(matches!(said("file"), Verdict::No(libc::ECONNREFUSED)));
    assert!(matches!(said("nothing"), Verdict::No(libc::ENOENT)));
}

/// Fails if a socket of the box is refused, or if its listener sees a second
/// connection that says nothing: it is asked once, and then it is known.
#[test]
fn a_listener_of_the_box_is_asked_once() {
    let place = Place::new("once");
    let listener = UnixListener::bind(place.at("s")).expect("bound");
    let members = Members::of(std::process::id()).expect("this process");
    let files = files(Vec::new(), Vec::new());
    let first = judged(&files, &place.at("s"), &members);
    let own = sys::new_socket(libc::AF_UNIX, libc::SOCK_STREAM).expect("a socket");
    // Held for as long as it is reached through its number.
    let file = held(&place.at("s"));
    sys::connect_to(own.as_fd(), &address_through(&file)).expect("connected");
    if sys::listener_of(own.as_fd()).is_err() {
        eprintln!("SKIP: this kernel does not say who listens (before 6.5)");
        return;
    }
    assert!(is_reached(&first));
    assert!(is_reached(&judged(&files, &place.at("s"), &members)));
    listener.set_nonblocking(true).expect("set");
    // The one that asked, and the one of this test.
    assert!(listener.accept().is_ok() && listener.accept().is_ok());
    assert!(listener.accept().is_err());
}

/// Finding H2. Fails if a socket counts as let in by the name it is found
/// under: the four lines of the review (the directory moved away, another in
/// its place, a foreign socket linked to the name in it).
#[test]
fn a_foreign_socket_under_a_name_that_was_let_in_is_not_let_in() {
    let place = Place::new("planted");
    let nobody = Members::nobody();
    std::fs::create_dir(place.at("ssh-x")).expect("made");
    let _agent = UnixListener::bind(place.at("ssh-x/agent.1")).expect("bound");
    let _foreign = UnixListener::bind(place.at("service.sock")).expect("bound");
    let name = place.at("ssh-x/agent.1");
    let files = files(vec![(held(&name), true)], Vec::new());
    assert!(is_let_in(&judged(&files, &name, &nobody)));

    std::fs::rename(place.at("ssh-x"), place.at("old")).expect("moved");
    std::fs::create_dir(place.at("evil")).expect("made");
    std::os::unix::fs::symlink("evil", place.at("ssh-x")).expect("linked");
    std::fs::hard_link(place.at("service.sock"), place.at("evil/agent.1")).expect("linked");
    assert!(is_refused(&judged(&files, &name, &nobody)));
    // Moved instead of linked.
    std::fs::remove_file(place.at("evil/agent.1")).expect("removed");
    std::fs::rename(place.at("service.sock"), place.at("evil/agent.1")).expect("moved");
    assert!(is_refused(&judged(&files, &name, &nobody)));
    // The agent is the agent, wherever it lies by now.
    assert!(is_let_in(&judged(
        &files,
        &place.at("old/agent.1"),
        &nobody
    )));
}

/// Fails if a service that was started again in a directory that was let in
/// is not found, if a directory a program can write into lets anything in,
/// or if a link in one is followed.
#[test]
fn a_directory_lets_in_what_lies_in_it_now_where_nobody_can_plant_there() {
    let place = Place::new("directory");
    let nobody = Members::nobody();
    for name in ["closed", "open", "elsewhere"] {
        std::fs::create_dir(place.at(name)).expect("made");
    }
    let let_in = vec![
        (held(&place.at("closed")), true),
        (held(&place.at("open")), false),
    ];
    let files = files(let_in, Vec::new());
    let _later = UnixListener::bind(place.at("closed/control.sock")).expect("bound");
    let _planted = UnixListener::bind(place.at("open/s")).expect("bound");
    let _other = UnixListener::bind(place.at("elsewhere/s")).expect("bound");
    std::os::unix::fs::symlink("../elsewhere", place.at("closed/link")).expect("linked");
    assert!(is_let_in(&judged(
        &files,
        &place.at("closed/control.sock"),
        &nobody
    )));
    assert!(is_refused(&judged(&files, &place.at("open/s"), &nobody)));
    assert!(is_refused(&judged(
        &files,
        &place.at("closed/link/s"),
        &nobody
    )));
}

/// Finding M5. Fails if an agent in the home is refused, if a foreign socket
/// at its name is taken for it, or if the agent counts as another one for
/// being found under another name.
#[test]
fn an_agent_is_known_by_the_name_it_was_bound_to() {
    let place = Place::new("agent");
    let nobody = Members::nobody();
    let by_name = vec![
        Named {
            name: place.at("agent"),
            begins: false,
        },
        Named {
            name: place.at("gnupg/S."),
            begins: true,
        },
    ];
    let files = files(Vec::new(), by_name);
    std::fs::create_dir(place.at("gnupg")).expect("made");
    let _agent = UnixListener::bind(place.at("agent")).expect("bound");
    let _gpg = UnixListener::bind(place.at("gnupg/S.gpg-agent")).expect("bound");
    let _foreign = UnixListener::bind(place.at("service.sock")).expect("bound");
    let _second = UnixListener::bind(place.at("second.sock")).expect("bound");
    let said = |name: &str| judged(&files, &place.at(name), &nobody);
    assert!(is_reached(&said("agent")));
    assert!(is_reached(&said("gnupg/S.gpg-agent")));
    assert!(is_refused(&said("service.sock")));

    std::fs::rename(place.at("agent"), place.at("moved")).expect("moved");
    std::fs::hard_link(place.at("service.sock"), place.at("agent")).expect("linked");
    std::fs::rename(place.at("second.sock"), place.at("gnupg/S.x")).expect("moved");
    assert!(is_refused(&said("agent")));
    assert!(is_refused(&said("gnupg/S.x")));
    assert!(is_reached(&said("moved")));
}

/// Fails if a name is taken for an allowed one that only begins like it, or
/// lies further down, or is no file.
#[test]
fn a_name_is_the_allowed_one_or_is_not() {
    let address = |name: &[u8]| [&[1_u8, 0][..], name].concat();
    let one = Named {
        name: "/h/a".into(),
        begins: false,
    };
    let some = Named {
        name: "/h/.gnupg/S.".into(),
        begins: true,
    };
    assert!(is_named(&address(b"/h/a"), &one));
    assert!(is_named(&address(b"/h/a\0"), &one));
    for other in [&b"/h/ab"[..], b"/h/a/b", b"/h", b"\0/h/a", b"", b"h/a"] {
        assert!(!is_named(&address(other), &one), "{other:?}");
    }
    assert!(!is_named(b"", &one));
    assert!(is_named(&address(b"/h/.gnupg/S.gpg-agent.ssh\0"), &some));
    for other in [&b"/h/.gnupg/x"[..], b"/h/.gnupg/S.d/x", b"/h/.gnupg"] {
        assert!(!is_named(&address(other), &some), "{other:?}");
    }
}

/// Fails if a socket for single messages reaches somebody of whom the kernel
/// says nothing.
#[test]
fn single_messages_go_only_where_the_file_says_enough() {
    let place = Place::new("messages");
    let _heard = std::os::unix::net::UnixDatagram::bind(place.at("s")).expect("bound");
    let members = Members::of(std::process::id()).expect("this process");
    let files = files(Vec::new(), Vec::new());
    for connects in [true, false] {
        let me = std::process::id();
        let said = files.judge(&place.at("s"), libc::SOCK_DGRAM, me, connects, &members);
        assert!(is_refused(&said));
    }
}
