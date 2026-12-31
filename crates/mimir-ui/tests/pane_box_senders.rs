//! Who sent a message is true inside a box, tried from inside a real one
//! (`docs/SPEC.md`, "Die Hand in der Box"). The outer process makes every
//! call that sends over a socket of this machine through a thread of the
//! first process inside, which names the process that asked; before, the
//! receiver heard 0, and Chromium ended at that.
//!
//! Each test needs a machine that makes boxes for ordinary users and has
//! `python3`, and says a skip where it does not. The scripts say `own` for
//! the number of the process that sent, and the number they heard otherwise
//! (`0`: nobody the box knows).

use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixDatagram};

#[path = "support/pane_box.rs"]
mod support;

use support::{python_says, with_python};

/// What every script here begins with: a socket that asks who sent, and what
/// arrived at one.
const HEARS: &str = r#"
import ctypes, os, socket, struct, sys

def asks(s):
    s.setsockopt(socket.SOL_SOCKET, socket.SO_PASSCRED, 1)

def arrived(s):
    data, beside, flags, address = s.recvmsg(64, 1024)
    sender, carried = -1, []
    for level, kind, said in beside:
        if level == socket.SOL_SOCKET and kind == socket.SCM_CREDENTIALS:
            sender = struct.unpack("iII", said[:12])[0]
        if level == socket.SOL_SOCKET and kind == socket.SCM_RIGHTS:
            carried = list(struct.unpack("%di" % (len(said) // 4), said[:len(said) // 4 * 4]))
    return sender, carried

def who(number, expected):
    return "own" if number == expected else str(number)

def nothing_waits(s):
    s.setblocking(False)
    try:
        s.recv(8)
        return "something"
    except BlockingIOError:
        return "nothing"
    finally:
        s.setblocking(True)

class iovec(ctypes.Structure):
    _fields_ = [("base", ctypes.c_void_p), ("len", ctypes.c_size_t)]

class msghdr(ctypes.Structure):
    _fields_ = [("name", ctypes.c_void_p), ("namelen", ctypes.c_uint),
                ("iov", ctypes.POINTER(iovec)), ("iovlen", ctypes.c_size_t),
                ("control", ctypes.c_void_p), ("controllen", ctypes.c_size_t),
                ("flags", ctypes.c_int)]

class mmsghdr(ctypes.Structure):
    _fields_ = [("hdr", msghdr), ("len", ctypes.c_uint)]

libc = ctypes.CDLL(None, use_errno=True)
me = os.getpid()
"#;

/// Sends in every way that is asked about, and says whom the receiver heard.
const SENDS: &str = r#"
a, b = socket.socketpair(socket.AF_UNIX, socket.SOCK_SEQPACKET)
asks(b)

a.sendmsg([b"x"])
print("sendmsg", who(arrived(b)[0], me))

own = struct.pack("iII", me, os.getuid(), os.getgid())
a.sendmsg([b"x"], [(socket.SOL_SOCKET, socket.SCM_CREDENTIALS, own)])
print("sendmsg with its own number", who(arrived(b)[0], me))

a.send(b"x")
print("send", who(arrived(b)[0], me))

byte = ctypes.create_string_buffer(b"x", 1)
part = iovec(ctypes.cast(byte, ctypes.c_void_p), 1)
two = (mmsghdr * 2)()
for one in two:
    one.hdr.iov = ctypes.pointer(part)
    one.hdr.iovlen = 1
went = libc.sendmmsg(a.fileno(), two, 2, 0)
if went >= 1:
    print("sendmmsg went", who(arrived(b)[0], me))
else:
    print("sendmmsg failed", ctypes.get_errno())

r = socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM)
r.bind("\0mimir-senders-%d" % me)
asks(r)
s = socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM)
s.sendto(b"x", r.getsockname())
print("sendto a name", who(arrived(r)[0], me))
s.sendmsg([b"x"], [], 0, r.getsockname())
print("sendmsg to a name", who(arrived(r)[0], me))

c, d = socket.socketpair(socket.AF_UNIX, socket.SOCK_STREAM)
asks(d)
c.sendmsg([b"x"])
print("sendmsg on a stream", who(arrived(d)[0], me))

reads, writes = os.pipe()
a.sendmsg([b"x"], [(socket.SOL_SOCKET, socket.SCM_RIGHTS, struct.pack("i", reads))])
sender, carried = arrived(b)
os.write(writes, b"through")
came = os.read(carried[0], 7).decode() if len(carried) == 1 else "nothing"
print("with a descriptor", who(sender, me), came)

e, f = socket.socketpair(socket.AF_UNIX, socket.SOCK_SEQPACKET)
asks(f)
sys.stdout.flush()
child = os.fork()
if child == 0:
    e.sendmsg([b"CHILD_PING\0"])
    os._exit(0)
heard = arrived(f)[0]
os.waitpid(child, 0)
print("a child", who(heard, child), "another" if child != me else "the same")
"#;

/// Fails if a receiver in a box hears another sender than the process that
/// sent: 0, as before the hand, where `Call::send` in
/// `crates/mimir-box/src/calls.rs` makes the call itself again; or the first
/// process inside, where the hand names itself. The last line is what
/// Chromium does: a child says who it is to the process that made it.
#[tokio::test(flavor = "multi_thread")]
async fn whoever_receives_in_a_box_hears_who_sent() {
    let Some(place) = with_python() else { return };
    let said = python_says(&place, &format!("{HEARS}{SENDS}"), &[]).await;
    let heard: Vec<&str> = said.lines().collect();
    assert_eq!(
        heard,
        [
            "sendmsg own",
            "sendmsg with its own number own",
            "send own",
            "sendmmsg went own",
            "sendto a name own",
            "sendmsg to a name own",
            "sendmsg on a stream own",
            "with a descriptor own through",
            "a child own another",
        ],
        "{said}"
    );
}

/// Says another number than its own, and that of nobody.
const FORGES: &str = r#"
a, b = socket.socketpair(socket.AF_UNIX, socket.SOCK_SEQPACKET)
asks(b)
for number in (1, me + 1, 0):
    said = struct.pack("iII", number, os.getuid(), os.getgid())
    try:
        a.sendmsg([b"x"], [(socket.SOL_SOCKET, socket.SCM_CREDENTIALS, said)])
        print("went as", arrived(b)[0])
    except OSError as error:
        print(error.errno, nothing_waits(b))
"#;

/// Fails if a program in a box can say that another process sent its
/// message, now that there is somebody inside who may: the first process
/// inside (1), a neighbour, or nobody. Take the check of the number out of
/// `Sent::carry` in `crates/mimir-box/src/message.rs`, and the first one
/// arrives as from process 1.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_in_a_box_names_no_other_sender_than_itself() {
    let Some(place) = with_python() else { return };
    let said = python_says(&place, &format!("{HEARS}{FORGES}"), &[]).await;
    assert_eq!(said, "1 nothing\n1 nothing\n1 nothing\n", "{said}");
}

/// What a program has of the right the first process inside keeps for its
/// hand, and what it can do to that one.
const RIGHTS: &str = r#"
def rights(of):
    found = set()
    for line in open("/proc/%s/status" % of):
        word, _, value = line.partition(":")
        if word in ("CapInh", "CapPrm", "CapEff", "CapAmb"):
            found.add(int(value, 16))
    return "none" if found == {0} else "some"

print("the program", rights("self"))
print("the first thread of the first process", rights("1"))
try:
    os.listdir("/proc/1/fd")
    print("its descriptors are seen")
except OSError as error:
    print("its descriptors", error.errno)
import signal
for which in (signal.SIGKILL, signal.SIGSTOP):
    try:
        os.kill(1, which)
    except OSError:
        pass
a, b = socket.socketpair(socket.AF_UNIX, socket.SOCK_SEQPACKET)
asks(b)
a.sendmsg([b"x"])
print("after the signals", who(arrived(b)[0], me))
CLONE_NEWNS = 0x00020000
if libc.unshare(CLONE_NEWNS) == 0:
    print("a namespace for mounts of its own")
else:
    print("no namespace for mounts", ctypes.get_errno())
"#;

/// Fails if the right the first process inside keeps reaches the program of
/// the pane: every set of rights of the program is empty, and so is that of
/// the thread that started it (take `keep_no_right` out of
/// `hand::begin_inside`, and both say "some"). Nobody in the box sees the
/// descriptors of the first process, and its hand goes on after the two
/// signals nobody can hold back (`KILL`, `STOP`): the kernel hands neither to
/// the first process of a namespace from inside it. The last line: a program
/// still has no right to give itself other mounts (`EPERM`, 1).
#[tokio::test(flavor = "multi_thread")]
async fn the_right_of_the_hand_is_not_the_programs() {
    let Some(place) = with_python() else { return };
    let said = python_says(&place, &format!("{HEARS}{RIGHTS}"), &[]).await;
    let heard: Vec<&str> = said.lines().collect();
    assert_eq!(
        heard,
        [
            "the program none",
            "the first thread of the first process none",
            "its descriptors 13",
            "after the signals own",
            "no namespace for mounts 1",
        ],
        "{said}"
    );
}

/// Sends single messages to the name that is the first word, in each way.
const SENDS_OUT: &str = r#"
to = "\0" + sys.argv[1]
s = socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM)
for send in (lambda: s.sendto(b"x", to), lambda: s.sendmsg([b"x"], [], 0, to)):
    try:
        send()
        print("reached")
    except OSError as error:
        print(error.errno)
"#;

/// A socket for single messages at a name that is no file, bound outside
/// every box, as a service of the machine has one.
fn outside(name: &str) -> UnixDatagram {
    let at = SocketAddr::from_abstract_name(name).expect("a name");
    let socket = UnixDatagram::bind_addr(&at).expect("bound");
    socket.set_nonblocking(true).expect("set");
    socket
}

/// Fails if the hand is a way out: a single message to a name that is no
/// file and was bound outside the box is still refused (13), and nothing
/// arrives. Let `Hand::send` take what `reach::judge` has not let through,
/// or hand it the address the program wrote in the place of the judged one.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_to_a_socket_outside_is_still_refused() {
    let Some(place) = with_python() else { return };
    let name = format!("mimir-senders-outside-{}", std::process::id());
    let heard = outside(&name);
    let said = python_says(&place, &format!("{HEARS}{SENDS_OUT}"), &[name]).await;
    assert_eq!(said, "13\n13\n", "{said}");
    assert!(heard.recv(&mut [0_u8; 8]).is_err(), "a message arrived");
}

/// One thread sends over a descriptor without an address, again and again.
/// A second one puts another socket under the same number and writes an
/// address into the same message, and takes both back, as fast as it can.
const SWAPS: &str = r#"
import threading, time

name = sys.argv[1].encode()
# The address as the kernel reads one (`struct sockaddr_un`), byte for byte:
# a field of characters would be cut at the byte 0 the name begins with.
written = struct.pack("H", socket.AF_UNIX) + b"\0" + name
to = ctypes.create_string_buffer(written, 110)
to_length = len(written)

a, b = socket.socketpair(socket.AF_UNIX, socket.SOCK_DGRAM)
loose = socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM)
number = os.dup(a.fileno())

byte = ctypes.create_string_buffer(b"x", 1)
part = iovec(ctypes.cast(byte, ctypes.c_void_p), 1)
message = msghdr()
message.iov = ctypes.pointer(part)
message.iovlen = 1

sys.setswitchinterval(0.0002)
over = False
swaps = 0

def swap():
    global swaps
    while not over:
        os.dup2(loose.fileno(), number)
        message.name = ctypes.addressof(to)
        message.namelen = to_length
        os.dup2(a.fileno(), number)
        message.name = None
        message.namelen = 0
        swaps += 1

second = threading.Thread(target=swap)
second.start()
calls = 0
until = time.monotonic() + 3
while time.monotonic() < until:
    libc.sendmsg(number, ctypes.byref(message), socket.MSG_DONTWAIT)
    calls += 1
over = True
second.join()
# That the address is the one of the socket outside: said plainly, with
# nobody in between, it is refused (13), and not unknown (111).
message.name = ctypes.addressof(to)
message.namelen = to_length
plain = libc.sendmsg(loose.fileno(), ctypes.byref(message), socket.MSG_DONTWAIT)
refused = ctypes.get_errno() if plain < 0 else 0
enough = calls > 50 and swaps > 50
print("tried" if enough else "too few: %d calls, %d swaps" % (calls, swaps), refused)
"#;

/// Fails if a second thread can turn a message that was looked at into
/// another one: with the socket under its number exchanged and an address
/// written into the message after the look, a message would leave for a
/// socket outside the box. Nothing does, because the guard, and the hand
/// after it, send only the copies that were judged: its own descriptor, its
/// own copy of the address. To see it fail: let a message without an address
/// go on to the kernel as the program wrote it (`SECCOMP_USER_NOTIF_FLAG_CONTINUE`),
/// which is the shortcut finding C of 31 December 2026 rejected.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_thread_cannot_swap_what_was_judged() {
    let Some(place) = with_python() else { return };
    let name = format!("mimir-senders-swap-{}", std::process::id());
    let heard = outside(&name);
    let said = python_says(&place, &format!("{HEARS}{SWAPS}"), &[name]).await;
    assert_eq!(said, "tried 13\n", "{said}");
    assert!(heard.recv(&mut [0_u8; 8]).is_err(), "a message arrived");
}
