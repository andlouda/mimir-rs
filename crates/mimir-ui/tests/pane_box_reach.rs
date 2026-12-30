//! What a program in a box reaches at the moment it connects, tried from
//! inside a real one (`docs/SPEC.md`, "Die Wache am Ort des Zugriffs"). The
//! walls hide files; these are the ways that are no files, or that came
//! about after the box was made.
//!
//! Each test needs a machine that makes boxes for ordinary users and has
//! `python3`, and says a skip where it does not. The scripts say the number
//! of the error the system gave (`13`: not allowed, `111`: nobody listens,
//! `38`: no such call) or a word.

use std::net::TcpListener;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixListener};
use std::path::Path;
use std::time::Duration;

use mimir_testkit::skip;

#[path = "support/pane_box.rs"]
mod support;

use support::Place;

const NOT_ALLOWED: &str = "13\n";
const NOBODY_LISTENS: &str = "111\n";
const NO_SUCH_CALL: &str = "38\n";

/// A place whose machine makes boxes and has the interpreter the scripts
/// are written for.
fn place() -> Option<Place> {
    let place = Place::new();
    if !place.can() {
        return None;
    }
    if !Path::new("/usr/bin/python3").exists() {
        skip("no python3 to try the ways out with");
        return None;
    }
    Some(place)
}

/// What a script of the interpreter says in a box.
async fn says(place: &Place, code: &str, words: &[String]) -> String {
    let home = place.variable("HOME").expect("a home");
    std::fs::write(Path::new(&home).join("try.py"), code).expect("written");
    let script = format!("python3 -I \"$HOME/try.py\" {}", words.join(" "));
    place.says(&script).await.0
}

/// Connects to what the first word names and says how it went.
const CONNECT: &str = r#"
import socket, sys
kind, to = sys.argv[1], sys.argv[2]
try:
    if kind == "no-file":
        s = socket.socket(socket.AF_UNIX); s.connect("\0" + to)
    elif kind == "file":
        s = socket.socket(socket.AF_UNIX); s.connect(to)
    elif kind == "port":
        s = socket.socket(); s.connect(("127.0.0.1", int(to)))
    elif kind == "message":
        s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); s.sendto(b"x", ("127.0.0.1", int(to)))
    print("reached")
except OSError as e:
    print(e.errno)
"#;

/// Fails if a socket with a name that is no file, bound outside the box, is
/// reached (the X server listens at one): let `no_file` in `reach.rs` say
/// `Go`, or take `connect` out of the filter.
#[tokio::test(flavor = "multi_thread")]
async fn a_socket_without_a_file_that_is_bound_outside_is_not_reached() {
    let Some(place) = place() else { return };
    let name = format!("mimir-reach-test-{}", std::process::id());
    let at = SocketAddr::from_abstract_name(&name).expect("a name");
    let _listener = UnixListener::bind_addr(&at).expect("bound");
    let said = says(&place, CONNECT, &["no-file".into(), name]).await;
    assert_eq!(said, NOT_ALLOWED);
    let said = says(&place, CONNECT, &["no-file".into(), "mimir-reach-nobody".into()]).await;
    assert_eq!(said, NOBODY_LISTENS);
}

/// Fails if a port of this machine at which a program outside the box
/// listens is reached, by a connection or by a single message: let `here`
/// in `reach.rs` say `Go`.
#[tokio::test(flavor = "multi_thread")]
async fn a_port_of_this_machine_that_somebody_outside_listens_at_is_not_reached() {
    let Some(place) = place() else { return };
    let listener = TcpListener::bind("127.0.0.1:0").expect("bound");
    let port = listener.local_addr().expect("an address").port().to_string();
    assert_eq!(says(&place, CONNECT, &["port".into(), port]).await, NOT_ALLOWED);
    let heard = std::net::UdpSocket::bind("127.0.0.1:0").expect("bound");
    let port = heard.local_addr().expect("an address").port().to_string();
    assert_eq!(says(&place, CONNECT, &["message".into(), port]).await, NOT_ALLOWED);
    heard.set_nonblocking(true).expect("set");
    assert!(heard.recv_from(&mut [0; 8]).is_err(), "the message arrived");
    listener.set_nonblocking(true).expect("set");
    assert!(listener.accept().is_err(), "somebody connected");
}

/// Fails if the guard takes ordinary work away: a program in a box reaches
/// what it listens at itself, by a port, by a name that is no file and by a
/// socket in its home, and a port at which nobody listens says so.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_reaches_what_was_made_in_its_own_box() {
    let Some(place) = place() else { return };
    let code = r#"
import socket, os
def tried(make, listen_at, connect_to):
    a = make(); a.bind(listen_at); a.listen(4)
    b = make()
    try:
        b.connect(connect_to(a)); b.sendall(b"x"); c = a.accept()[0]; print(c.recv(1).decode())
    except OSError as e:
        print(e.errno)
tcp = lambda: socket.socket()
unix = lambda: socket.socket(socket.AF_UNIX)
tried(tcp, ("127.0.0.1", 0), lambda a: a.getsockname())
tried(unix, "\0mimir-reach-own-%d" % os.getpid(), lambda a: a.getsockname())
at = os.path.join(os.environ["HOME"], "own.sock")
tried(unix, at, lambda a: at)
s = socket.socket()
try:
    s.connect(("127.0.0.1", 9)); print("reached")
except OSError as e:
    print(e.errno)
"#;
    let said = says(&place, code, &[]).await;
    // The socket in the home needs a kernel that says who listens (6.5):
    // an older one refuses it, which `docs/SPEC.md` names as the price.
    let newer = said == "x\nx\nx\n111\n";
    let older = said == "x\nx\n13\n111\n";
    assert!(newer || older, "{said}");
}

/// Fails if a socket that came to be after the box was made is reached: the
/// walls know nothing of it, only the guard does. Take the question who
/// listens (`listener_is_of_the_box`) out of `guard.rs`.
#[tokio::test(flavor = "multi_thread")]
async fn a_socket_that_begins_to_listen_after_the_box_was_made_is_not_reached() {
    let Some(place) = place() else { return };
    let home = place.variable("HOME").expect("a home");
    let at = Path::new(&home).join("late.sock");
    let later = at.clone();
    let listens = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(2));
        UnixListener::bind(later).expect("bound")
    });
    let code = format!("import time\ntime.sleep(5)\n{CONNECT}");
    let said = says(&place, &code, &["file".into(), at.display().to_string()]).await;
    let listener = listens.join().expect("joined");
    assert_eq!(said, NOT_ALLOWED);
    // Nothing was sent to whoever listens there.
    listener.set_nonblocking(true).expect("set");
    if let Ok((mut connection, _)) = listener.accept() {
        use std::io::Read;
        let mut byte = [0_u8; 1];
        assert!(matches!(connection.read(&mut byte), Ok(0) | Err(_)));
    }
}

/// Fails if the second way to send exists in a box, on which no call above
/// is asked about: take `io_uring_setup` out of the filter.
#[tokio::test(flavor = "multi_thread")]
async fn the_second_way_to_send_does_not_exist_in_a_box() {
    let Some(place) = place() else { return };
    let code = r#"
import ctypes
libc = ctypes.CDLL(None, use_errno=True)
given = libc.syscall(425, 4, ctypes.create_string_buffer(120))
print(ctypes.get_errno() if given < 0 else "made")
"#;
    assert_eq!(says(&place, code, &[]).await, NO_SUCH_CALL);
}

/// Fails if the guard judges an address and the kernel then reads another
/// one: a thread of the program writes the address of a port outside over
/// the address of its own port, again and again, while another connects.
/// Let the guard answer "go on" instead of connecting itself.
#[tokio::test(flavor = "multi_thread")]
async fn an_address_that_is_changed_after_the_look_reaches_nothing() {
    let Some(place) = place() else { return };
    let outside = TcpListener::bind("127.0.0.1:0").expect("bound");
    let port = outside.local_addr().expect("an address").port().to_string();
    let code = r#"
import socket, struct, threading, ctypes, sys
outside = int(sys.argv[1])
own = socket.socket(); own.bind(("127.0.0.1", 0)); own.listen(64); own.settimeout(0)
mine = own.getsockname()[1]
def address(port):
    return struct.pack("=H", 2) + struct.pack("!H", port) + bytes([127, 0, 0, 1]) + bytes(8)
named = ctypes.create_string_buffer(address(mine), 16)
done = threading.Event()
def flip():
    while not done.is_set():
        named.raw = address(outside); named.raw = address(mine)
other = threading.Thread(target=flip); other.start()
libc = ctypes.CDLL(None, use_errno=True)
for _ in range(400):
    s = socket.socket(); libc.connect(s.fileno(), named, 16); s.close()
    try:
        own.accept()[0].close()
    except OSError:
        pass
done.set(); other.join(); print("done")
"#;
    assert_eq!(says(&place, code, &[port]).await, "done\n");
    outside.set_nonblocking(true).expect("set");
    assert!(outside.accept().is_err(), "a connection reached the port outside");
}
