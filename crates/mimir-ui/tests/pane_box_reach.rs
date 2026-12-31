//! What a program in a box reaches at the moment it connects, tried from
//! inside a real one (`docs/SPEC.md`, "Die Wache am Ort des Zugriffs"). The
//! walls hide files; these are the ways that are no files, or that came
//! about after the box was made.
//!
//! Each test needs a machine that makes boxes for ordinary users and has
//! `python3`, and says a skip where it does not. The scripts say the number
//! of the error the system gave (`13`: not allowed, `111`: nobody listens,
//! `38`: no such call, `1`: not permitted) or a word.

use std::io::Read;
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
/// Whether the kernel says who began to listen at a socket (Linux 6.5).
fn says_who_listens() -> bool {
    let release = std::fs::read_to_string("/proc/sys/kernel/osrelease").expect("a kernel");
    let mut numbers = release
        .split(|sign: char| !sign.is_ascii_digit())
        .map(|number| number.parse::<u32>().unwrap_or(0));
    let version = (numbers.next().unwrap_or(0), numbers.next().unwrap_or(0));
    version >= (6, 5)
}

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
    let said = says(
        &place,
        CONNECT,
        &["no-file".into(), "mimir-reach-nobody".into()],
    )
    .await;
    assert_eq!(said, NOBODY_LISTENS);
}

/// Fails if a port of this machine at which a program outside the box
/// listens is reached, by a connection or by a single message: let `here`
/// in `reach.rs` say `Go`.
#[tokio::test(flavor = "multi_thread")]
async fn a_port_of_this_machine_that_somebody_outside_listens_at_is_not_reached() {
    let Some(place) = place() else { return };
    let listener = TcpListener::bind("127.0.0.1:0").expect("bound");
    let port = listener
        .local_addr()
        .expect("an address")
        .port()
        .to_string();
    assert_eq!(
        says(&place, CONNECT, &["port".into(), port]).await,
        NOT_ALLOWED
    );
    let heard = std::net::UdpSocket::bind("127.0.0.1:0").expect("bound");
    let port = heard.local_addr().expect("an address").port().to_string();
    assert_eq!(
        says(&place, CONNECT, &["message".into(), port]).await,
        NOT_ALLOWED
    );
    heard.set_nonblocking(true).expect("set");
    assert!(heard.recv_from(&mut [0; 8]).is_err(), "the message arrived");
    listener.set_nonblocking(true).expect("set");
    assert!(listener.accept().is_err(), "somebody connected");
}

/// Fails if the guard takes ordinary work away: a program in a box reaches
/// what it listens at itself, by a port, by a name that is no file, and by a
/// socket in the box's own `/tmp`, where the first connection its server sees
/// is the real one; and a port at which nobody listens says so.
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
tried(unix, "/tmp/own.sock", lambda a: "/tmp/own.sock")
a = socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM); a.bind("/tmp/messages.sock")
b = socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM); b.sendto(b"x", "/tmp/messages.sock")
print(a.recv(1).decode())
s = socket.socket()
try:
    s.connect(("127.0.0.1", 9)); print("reached")
except OSError as e:
    print(e.errno)
"#;
    assert_eq!(says(&place, code, &[]).await, "x\nx\nx\nx\n111\n");
}

/// Fails if a program does not reach its own socket in the home, where a
/// socket of outside could lie as well and the listener is asked first: its
/// server sees one connection that says nothing, once, and never again. An
/// older kernel refuses, which `docs/SPEC.md` names as the price; on a newer
/// one that is a failure (finding L11).
#[tokio::test(flavor = "multi_thread")]
async fn a_program_reaches_its_own_socket_in_the_home() {
    let Some(place) = place() else { return };
    let code = r#"
import socket, os
at = os.path.join(os.environ["HOME"], "own.sock")
a = socket.socket(socket.AF_UNIX); a.bind(at); a.listen(8)
try:
    for _ in range(2):
        b = socket.socket(socket.AF_UNIX); b.connect(at); b.sendall(b"x")
    a.setblocking(False); heard = []
    while True:
        try:
            c = a.accept()[0]
        except BlockingIOError:
            break
        c.setblocking(True); heard.append(c.recv(1).decode() or "nothing")
    print(" ".join(heard))
except OSError as e:
    print(e.errno)
"#;
    let expected = if says_who_listens() {
        "nothing x x\n"
    } else {
        NOT_ALLOWED
    };
    assert_eq!(says(&place, code, &[]).await, expected);
}

/// Fails if a socket of the box whose listener was started by a program that
/// has ended is refused in the box's own `/tmp` (an agent of `ssh` started in
/// the pane does that).
#[tokio::test(flavor = "multi_thread")]
async fn a_listener_that_was_handed_on_is_reached_in_the_own_tmp() {
    let Some(place) = place() else { return };
    let code = r#"
import socket, os, time
a = socket.socket(socket.AF_UNIX)
if os.fork() == 0:
    a.bind("/tmp/handed.sock"); a.listen(4)
    if os.fork() == 0:
        c = a.accept()[0]; c.sendall(b"served"); os._exit(0)
    os._exit(0)
os.wait(); a.close()
b = socket.socket(socket.AF_UNIX); b.connect("/tmp/handed.sock"); print(b.recv(6).decode())
"#;
    assert_eq!(says(&place, code, &[]).await, "served\n");
}

/// Finding H1. Fails if one byte gets to a listener outside while the guard
/// judges: a thread writes to the socket again and again while another
/// connects it. Connect the socket of the program first and ask afterwards
/// who listens.
#[tokio::test(flavor = "multi_thread")]
async fn not_one_byte_reaches_a_foreign_socket_while_it_is_judged() {
    let Some(place) = place() else { return };
    let home = place.variable("HOME").expect("a home");
    let at = Path::new(&home).join("late.sock");
    let later = at.clone();
    // Bound after the box was made, or the walls would cover it.
    let listens = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(2));
        let listener = UnixListener::bind(later).expect("bound");
        let mut bytes = 0;
        listener.set_nonblocking(true).expect("set");
        let until = std::time::Instant::now() + Duration::from_secs(12);
        while std::time::Instant::now() < until {
            let Ok((mut taken, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            };
            taken.set_nonblocking(false).expect("set");
            taken
                .set_read_timeout(Some(Duration::from_secs(1)))
                .expect("set");
            let mut some = [0_u8; 64];
            while let Ok(read @ 1..) = taken.read(&mut some) {
                bytes += read;
            }
        }
        bytes
    });
    let code = r#"
import socket, sys, threading, time
time.sleep(4)
wrote = 0; current = None; done = False
def writes():
    global wrote
    while not done:
        s = current
        if s is None: continue
        try:
            wrote += s.send(b"request")
        except OSError:
            pass
threading.Thread(target=writes).start()
errors = set()
for _ in range(300):
    current = socket.socket(socket.AF_UNIX)
    try:
        current.connect(sys.argv[1]); errors.add("reached")
    except OSError as e:
        errors.add(str(e.errno))
done = True
print(wrote, " ".join(sorted(errors)))
"#;
    let said = says(&place, code, &[at.display().to_string()]).await;
    assert_eq!(said, "0 13\n");
    assert_eq!(listens.join().expect("joined"), 0);
}

/// Finding H2, the four lines of the review, in a box. Fails if a program
/// makes the guard take a foreign socket for the agent of `ssh` by laying it
/// at the agent's name.
#[tokio::test(flavor = "multi_thread")]
async fn no_foreign_socket_is_let_in_under_the_name_of_the_agent() {
    let Some(place) = place() else { return };
    let home = place.variable("HOME").expect("a home");
    let directory = tempfile::Builder::new()
        .prefix("ssh-")
        .tempdir_in("/tmp")
        .expect("made");
    let agent = directory.path().join("agent.1");
    let _agent = UnixListener::bind(&agent).expect("bound");
    let code = r#"
import os, socket, sys, time
agent, home = sys.argv[1], os.environ["HOME"]
def tried(at):
    try:
        s = socket.socket(socket.AF_UNIX); s.connect(at); print("reached")
    except OSError as e:
        print(e.errno)
tried(agent)
above = os.path.dirname(agent)
try:
    os.rename(above, "/tmp/old"); print("moved")
except OSError as e:
    print(e.errno)
try:
    os.rename(agent, agent + ".old"); print("moved")
except OSError as e:
    print(e.errno)
os.mkdir(home + "/evil"); time.sleep(4)
os.link(home + "/service.sock", home + "/evil/agent.1")
tried(home + "/evil/agent.1"); tried(home + "/service.sock")
"#;
    let foreign = Path::new(&home).join("service.sock");
    let listens = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(2));
        UnixListener::bind(foreign).expect("bound")
    });
    std::fs::write(Path::new(&home).join("try.py"), code).expect("written");
    let agent = agent.display().to_string();
    let script = format!("python3 -I \"$HOME/try.py\" '{agent}'");
    let (_pty, mut events) = place.start_with_agent(&script, &agent);
    let (said, _) = support::to_the_end(&mut events).await;
    let said = String::from_utf8_lossy(&said).replace("\r\n", "\n");
    drop(listens.join().expect("joined"));
    // 16: it is a mount point.
    assert_eq!(said, "reached\n16\n16\n13\n13\n");
}

/// Finding M5. Fails if an agent whose socket lies in the home is refused,
/// or if another socket of outside beside it is not.
#[tokio::test(flavor = "multi_thread")]
async fn the_agents_in_the_home_are_reached_by_the_name_they_were_bound_to() {
    let Some(place) = place() else { return };
    let home = std::path::PathBuf::from(place.variable("HOME").expect("a home"));
    std::fs::create_dir_all(home.join(".gnupg")).expect("made");
    let agent = home.join("agent.sock");
    let _agent = UnixListener::bind(&agent).expect("bound");
    let _gpg = UnixListener::bind(home.join(".gnupg/S.gpg-agent")).expect("bound");
    let code = r#"
import os, socket
home = os.environ["HOME"]
for name in ["agent.sock", ".gnupg/S.gpg-agent"]:
    s = socket.socket(socket.AF_UNIX)
    try:
        s.connect(os.path.join(home, name)); print("reached")
    except OSError as e:
        print(e.errno)
"#;
    std::fs::write(home.join("try.py"), code).expect("written");
    let agent = agent.display().to_string();
    let (_pty, mut events) = place.start_with_agent("python3 -I \"$HOME/try.py\"", &agent);
    let (said, _) = support::to_the_end(&mut events).await;
    let said = String::from_utf8_lossy(&said).replace("\r\n", "\n");
    assert_eq!(said, "reached\nreached\n");
}

/// Finding M7, from outside. Fails if whoever takes a connection from a box
/// at a socket of Mimir's cannot tell who made it: the system names the
/// outer process, and the name of the socket says which program it was.
#[tokio::test(flavor = "multi_thread")]
async fn a_connection_to_a_socket_of_mimir_says_which_program_made_it() {
    use mimir_core::instance::Instance;
    let Some(place) = place() else { return };
    let directory = Instance::PRODUCTION.runtime(|name| place.variable(name));
    let at = directory.expect("a directory").join("control.sock");
    let listener = tokio::net::UnixListener::bind(&at).expect("bound");
    let code = r#"
import os, socket, sys
s = socket.socket(socket.AF_UNIX); s.connect(sys.argv[1])
print(s.recv(1).decode())
"#;
    let taken = async {
        let (stream, _) = listener.accept().await.expect("taken");
        let outer = stream.peer_cred().expect("a peer").pid().expect("a number");
        let stream = stream.into_std().expect("a stream");
        let name = stream.peer_addr().expect("a name");
        let name = name.as_abstract_name().expect("no file").to_vec();
        let name = String::from_utf8(name).expect("text");
        let words: Vec<&str> = name.split(':').collect();
        assert_eq!(words[..2], ["mimir-box", outer.to_string().as_str()]);
        let program = std::fs::read_to_string(format!("/proc/{}/cmdline", words[2]));
        stream.set_nonblocking(false).expect("set");
        std::io::Write::write_all(&mut &stream, b"y").expect("answered");
        program.expect("it runs")
    };
    let words = [at.display().to_string()];
    let (program, said) = tokio::join!(taken, says(&place, code, &words));
    assert!(program.contains("try.py"), "{program}");
    assert_eq!(said, "y\n");
}

/// Fails if a program in the box takes a descriptor out of the outer process,
/// on which a server in the box gets a handle, because that one connects to
/// it: `1` (not permitted) for the descriptor and for its namespaces.
///
/// Two lines hold that (finding L1), and each has its own word here. The
/// filter refuses the descriptor. The kernel refuses the namespaces, by the
/// rule that would refuse the descriptor as well (`ptrace(2)`, "Ptrace access
/// mode checking", 5.2: the outer process has rights the program lacks); no
/// filter stands before `setns`. The last one is the user namespace both
/// stand in: without that rule its answer would be `22`.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_taken_out_of_the_outer_process() {
    let Some(place) = place() else { return };
    if !says_who_listens() {
        skip("no kernel that hands out a handle on the other end");
        return;
    }
    let code = r#"
import ctypes, os, socket, struct
libc = ctypes.CDLL(None, use_errno=True)
a = socket.socket(socket.AF_UNIX); a.bind("/tmp/s"); a.listen(4)
b = socket.socket(socket.AF_UNIX); b.connect("/tmp/s")
c = a.accept()[0]
handle = struct.unpack("i", c.getsockopt(socket.SOL_SOCKET, 77, 4))[0]
for number in range(8):
    if libc.syscall(438, handle, number, 0) >= 0: print("taken")
print(ctypes.get_errno())
for space in [0x20000, 0x40000000, 0x20000000, 0x10000000]:
    print("entered" if libc.setns(handle, space) == 0 else ctypes.get_errno())
"#;
    assert_eq!(says(&place, code, &[]).await, "1\n1\n1\n1\n1\n");
}

/// Finding M6. Fails if a sandbox in the box that has a network of its own (a
/// new network namespace, as the one of Claude Code for Linux makes) does not
/// reach its own loopback, or if the same words lead to the loopback of the
/// machine from there.
#[tokio::test(flavor = "multi_thread")]
async fn a_sandbox_in_the_box_keeps_its_own_loopback() {
    let Some(place) = place() else { return };
    let outside = TcpListener::bind("127.0.0.1:0").expect("bound");
    let port = outside.local_addr().expect("an address").port().to_string();
    let code = r#"
import ctypes, fcntl, socket, struct, sys
libc = ctypes.CDLL(None, use_errno=True)
if libc.unshare(0x10000000 | 0x40000000) != 0:
    print("no namespace", ctypes.get_errno()); sys.exit()
s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
fcntl.ioctl(s, 0x8914, struct.pack("16sH14x", b"lo", 0x41))
a = socket.socket(); a.bind(("127.0.0.1", 0)); a.listen(1)
b = socket.socket(); b.connect(a.getsockname()); b.sendall(b"x")
print(a.accept()[0].recv(1).decode())
u = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); u.bind(("127.0.0.1", 0))
v = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); v.connect(u.getsockname()); v.send(b"y")
print(u.recv(1).decode())
try:
    socket.create_connection(("127.0.0.1", int(sys.argv[1]))); print("reached")
except OSError as e:
    print(e.errno)
"#;
    let said = says(&place, code, &[port]).await;
    if said.starts_with("no namespace") {
        skip(&format!("no namespace inside a box: {said}"));
        return;
    }
    assert_eq!(said, "x\ny\n111\n");
    outside.set_nonblocking(true).expect("set");
    assert!(outside.accept().is_err(), "somebody connected");
}

/// Fails if a socket that came to be after the box was made is reached: the
/// walls know nothing of it, only the guard does. Take the question who
/// listens (`Files::asked`) out of `files.rs`.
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
    assert!(
        outside.accept().is_err(),
        "a connection reached the port outside"
    );
}

/// Finding M1 of the review of `w-box6`. Fails if a packet can be steered
/// after its address was judged: by a record beside the message (`22`), by an
/// option of the socket (`92`), or by a message that is begun now and sent
/// later (`95`); or if what ordinary programs set there does not work.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_steers_a_packet_after_its_address_was_judged() {
    let Some(place) = place() else { return };
    let code = r#"
import socket, struct
def tried(what):
    try:
        what(); print("done")
    except OSError as e:
        print(e.errno)
a = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); a.bind(("127.0.0.1", 0)); at = a.getsockname()
u = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
pktinfo = struct.pack("i4s4s", 1, bytes(4), bytes(4))
tried(lambda: u.sendmsg([b"x"], [(0, 8, pktinfo)], 0, at))
tried(lambda: u.sendmsg([b"x"], [(0, 7, bytes(4))], 0, at))
tried(lambda: u.sendmsg([b"x"], [(0, 1, struct.pack("i", 0x10))], 0, at))
tried(lambda: u.setsockopt(socket.SOL_SOCKET, socket.SO_BINDTODEVICE, b"lo"))
tried(lambda: u.setsockopt(socket.IPPROTO_IP, 4, bytes(4)))
tried(lambda: u.setsockopt(socket.IPPROTO_UDP, 1, 1))
tried(lambda: u.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1))
tried(lambda: u.sendto(b"x", socket.MSG_MORE, at))
"#;
    let expected = "22\n22\ndone\n92\n92\n92\ndone\n95\n";
    assert_eq!(says(&place, code, &[]).await, expected);
}

/// Finding M3 of the review of `w-box6`. Fails if a program in a box takes the
/// place of one outside: a port at another address where somebody outside
/// listens (`localhost` is `::1` first), or a name that is no file. And if it
/// cannot listen at a port of its own.
#[tokio::test(flavor = "multi_thread")]
async fn a_box_listens_at_no_place_of_somebody_outside() {
    let Some(place) = place() else { return };
    let outside = TcpListener::bind("127.0.0.1:0").expect("bound");
    let port = outside.local_addr().expect("an address").port().to_string();
    let name = format!("mimir-listen-test-{}", std::process::id());
    let code = r#"
import socket, sys, time
port, name = int(sys.argv[1]), "\0" + sys.argv[2]
def tried(family, at):
    try:
        s = socket.socket(family)
        if family != socket.AF_UNIX:
            s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEPORT, 1)
        s.bind(at); s.listen(4); print("listens"); return s
    except OSError as e:
        print(e.errno)
tried(socket.AF_INET, ("127.0.0.2", port))
if socket.has_ipv6: tried(socket.AF_INET6, ("::1", port))
else: print(98)
own = tried(socket.AF_INET, ("127.0.0.1", 0))
s = tried(socket.AF_UNIX, name)
c = socket.socket(socket.AF_UNIX); c.connect(name); print("found")
time.sleep(4)
"#;
    let words = [port, name.clone()];
    let looks = async {
        tokio::time::sleep(Duration::from_secs(3)).await;
        let at = SocketAddr::from_abstract_name(&name).expect("a name");
        let error = std::os::unix::net::UnixStream::connect_addr(&at).err();
        let refused = error.and_then(|error| error.raw_os_error());
        (refused, UnixListener::bind_addr(&at).is_ok())
    };
    let (said, (refused, is_free)) = tokio::join!(says(&place, code, &words), looks);
    assert_eq!(said, "98\n98\nlistens\nlistens\nfound\n");
    // Outside nobody has that name.
    assert_eq!(refused, Some(111));
    assert!(is_free);
}

/// Finding M4 of the review of `w-box6`. Fails if a program that does not wait
/// is told something else than without a box where the line of its own server
/// is full (`115`, and the connection comes about once there is room), or if
/// such a connection arrives anywhere once nobody listens there any more.
#[tokio::test(flavor = "multi_thread")]
async fn a_connection_to_a_full_line_waits_as_without_a_box() {
    let Some(place) = place() else { return };
    let code = r#"
import select, socket, time
def full():
    a = socket.socket(); a.bind(("127.0.0.1", 0)); a.listen(0); kept = []
    for _ in range(8):
        c = socket.socket(); c.setblocking(False)
        e = c.connect_ex(a.getsockname())
        kept.append(c)
        if e not in (0, 115): print("told", e)
        if not select.select([], [c], [], 0.3)[1]: return a, kept, c
    return a, kept, None
a, kept, late = full()
print("on its way" if late else "never full")
taken = []
a.settimeout(8)
end = time.time() + 8
while time.time() < end and not select.select([], [late], [], 0)[1]:
    try: taken.append(a.accept()[0])
    except OSError: break
print("came about" if late.getsockopt(socket.SOL_SOCKET, socket.SO_ERROR) == 0 and late.getpeername() else "failed")
b, kept2, late = full()
at = b.getsockname(); b.close(); time.sleep(0.5)
n = socket.socket(); n.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); n.bind(at); n.listen(8); n.settimeout(5)
try: n.accept(); print("arrived elsewhere")
except OSError: print("taken back")
"#;
    assert_eq!(
        says(&place, code, &[]).await,
        "on its way\ncame about\ntaken back\n"
    );
}

/// Finding M4 of the review of `w-box6`. Fails if a call that waits comes back
/// with a part of a long stream, where without a box it sends all; if a
/// program cannot say in a message who it is, or can say it is another; or if
/// a signal it has a function for waits until the call is over (finding L6).
#[tokio::test(flavor = "multi_thread")]
async fn a_message_goes_as_without_a_box() {
    let Some(place) = place() else { return };
    let code = r#"
import os, signal, socket, struct, sys, time
long = 5 * (1 << 20) + 3
a, b = socket.socketpair()
if os.fork() == 0:
    a.close(); left = long
    while left: left -= len(b.recv(1 << 16))
    os._exit(0)
b.close(); print(a.sendmsg([b"x" * long]) == long); os.wait()
def says(pid):
    c, d = socket.socketpair()
    creds = struct.pack("iII", pid, os.getuid(), os.getgid())
    try:
        c.sendmsg([b"x"], [(socket.SOL_SOCKET, 2, creds)]); print(d.recv(1).decode())
    except OSError as e:
        print(e.errno)
says(os.getpid()); says(os.getppid())
c, d = socket.socketpair()
c.setblocking(False)
try:
    while True: c.send(b"x" * 4096)
except BlockingIOError: pass
c.setblocking(True)
signal.signal(signal.SIGUSR1, lambda *_: os.write(1, b"heard\n"))
me = os.getpid()
if os.fork() == 0:
    c.close(); time.sleep(1); os.kill(me, signal.SIGUSR1); time.sleep(1); os.write(1, b"reads\n")
    while d.recv(1 << 16): pass
    os._exit(0)
d.close(); c.sendmsg([b"y"]); c.close(); os.wait(); print("sent")
"#;
    let expected = "True\nx\n1\nheard\nreads\nsent\n";
    assert_eq!(says(&place, code, &[]).await, expected);
}
