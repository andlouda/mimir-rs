//! Who sent a message is true inside a box, tried from inside a real one
//! (`docs/SPEC.md`, "Die Hand in der Box"). The outer process makes a call
//! that sends over a socket of this machine through a small process inside,
//! the hand, which names the process that asked; before, the receiver heard
//! 0, and Chromium ended at that. What a program can do to the hand gets it
//! that 0 again and nothing else, and the hand never outlives its pane.
//!
//! Each test needs a machine that makes boxes for ordinary users and has
//! `python3`, and says a skip where it does not. The scripts say `own` for
//! the number of the process that sent, and the number they heard otherwise
//! (`0`: nobody the box knows).

use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixDatagram};
use std::path::Path;
use std::time::{Duration, Instant};

use mimir_testkit::programs::running_with as running;
use mimir_testkit::skip;

#[path = "support/pane_box.rs"]
mod support;

use support::{python_says, until, with_python, Place, PATIENCE};

/// What every script here begins with: a socket that asks who sent, what
/// arrived at one, and which process of the box is the hand.
const HEARS: &str = r#"
import ctypes, os, signal, socket, struct, sys, threading, time

def hand():
    for name in filter(str.isdigit, os.listdir("/proc")):
        try:
            words = open("/proc/%s/cmdline" % name, "rb").read().split(b"\0")
        except OSError:
            continue
        if words[1:] == [b"box", b"--first", b"/", b"hand", b""]:
            return int(name)
    return 0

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
/// `crates/mimir-box/src/calls.rs` makes the call itself again;
/// or the hand, where it names itself. With a descriptor beside it a message
/// arrives, with the descriptor, and says 0: the outer process sends those
/// itself, because closing one can hang (finding H1 of the review of
/// `w-box8`). The last line is what Chromium does: a child says who it is to
/// the process that made it.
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
            "with a descriptor 0 through",
            "a child own another",
        ],
        "{said}"
    );
}

/// Says another number than its own, and that of nobody.
const FORGES: &str = r#"
a, b = socket.socketpair(socket.AF_UNIX, socket.SOCK_SEQPACKET)
asks(b)
for number in (1, hand(), me + 1, 0):
    said = struct.pack("iII", number, os.getuid(), os.getgid())
    try:
        a.sendmsg([b"x"], [(socket.SOL_SOCKET, socket.SCM_CREDENTIALS, said)])
        print("went as", arrived(b)[0])
    except OSError as error:
        print(error.errno, nothing_waits(b))
"#;

/// Fails if a program in a box can say that another process sent its
/// message, now that there is somebody inside who may: the first process
/// inside (1), the hand itself, a neighbour, or nobody. Take the check of the number out of
/// `Sent::carry` in `crates/mimir-box/src/message.rs`, and the first one
/// arrives as from process 1.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_in_a_box_names_no_other_sender_than_itself() {
    let Some(place) = with_python() else { return };
    let said = python_says(&place, &format!("{HEARS}{FORGES}"), &[]).await;
    assert_eq!(said, "1 nothing\n".repeat(4), "{said}");
}

/// What a program has of the right of the hand, and what it can see of that
/// one and of the first process inside.
const RIGHTS: &str = r#"
def status(of):
    said = {}
    for line in open("/proc/%s/status" % of):
        word, _, value = line.partition(":")
        said[word] = value.strip()
    return said

def about(of):
    said = status(of)
    rights = ["%x" % int(said[one], 16) for one in ("CapInh", "CapPrm", "CapEff", "CapAmb")]
    return " ".join(rights + [said["Threads"], said["Seccomp"], said["NoNewPrivs"]])

print("the program", about("self"))
print("the first process", about(1))
print("the hand", about(hand()))

def refused(what):
    try:
        what()
    except OSError as error:
        return error.errno in (1, 13)
    return False

def reads(process):
    room = ctypes.create_string_buffer(8)
    ours = iovec(ctypes.cast(room, ctypes.c_void_p), 8)
    theirs = iovec(0x10000, 8)
    if libc.process_vm_readv(process, ctypes.byref(ours), 1, ctypes.byref(theirs), 1, 0) < 0:
        raise OSError(ctypes.get_errno(), "")

def attaches(process):
    libc.ptrace.argtypes = [ctypes.c_long, ctypes.c_long, ctypes.c_void_p, ctypes.c_void_p]
    if libc.ptrace(16, process, None, None) < 0:
        raise OSError(ctypes.get_errno(), "")

for name, process in (("the first process", 1), ("the hand", hand())):
    at = "/proc/%d/" % process
    looks = [
        lambda: os.listdir(at + "fd"),
        lambda: open(at + "mem", "rb"),
        lambda: open(at + "environ", "rb").read(),
        lambda: os.readlink(at + "root"),
        lambda: os.readlink(at + "ns/mnt"),
        lambda: reads(process),
        lambda: attaches(process),
    ]
    print(name, "is looked into:", [n for n, look in enumerate(looks) if not refused(look)])

for which in (signal.SIGKILL, signal.SIGSTOP):
    os.kill(1, which)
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

/// Finding M1 of the review of `w-box8`. Fails if the right of the hand is
/// anybody else's in the box, or if the hand has another one: each line says
/// what is inheritable, permitted, effective and handed on, how many threads
/// there are, whether a filter lies over the process (2), and that it gains
/// no right (1). The first process has one thread and no right, as without a
/// hand. Fails as well if a program can look into one of the two, by any of
/// seven ways: take `set_dumpable_behavior` **and** `keep_one_right` out, or
/// the program would still be refused by the other one. The last line: a
/// program still has no right to give itself other mounts (`EPERM`, 1).
#[tokio::test(flavor = "multi_thread")]
async fn the_right_of_the_hand_is_nobody_elses_and_nobody_looks_into_it() {
    let Some(place) = with_python() else { return };
    let said = python_says(&place, &format!("{HEARS}{RIGHTS}"), &[]).await;
    let heard: Vec<&str> = said.lines().collect();
    assert_eq!(
        heard,
        [
            "the program 0 0 0 0 1 2 1",
            "the first process 0 0 0 0 1 2 1",
            "the hand 0 200000 200000 0 1 2 1",
            "the first process is looked into: []",
            "the hand is looked into: []",
            "after the signals own",
            "no namespace for mounts 1",
        ],
        "{said}"
    );
}

/// Ends the hand, stops it, or takes its room for descriptors away, and goes
/// on sending: twenty messages, each read before the next one.
const WITHOUT: &str = r#"
a, b = socket.socketpair(socket.AF_UNIX, socket.SOCK_SEQPACKET)
asks(b)
a.sendmsg([b"x"])
print("before", who(arrived(b)[0], me))
it, how = hand(), sys.argv[1]
if how == "kill":
    os.kill(it, signal.SIGKILL)
elif how == "stop":
    os.kill(it, signal.SIGSTOP)
else:
    none = (ctypes.c_ulong * 2)(3, 3)
    if libc.prlimit(it, 7, ctypes.byref(none), None) != 0:
        print("no limit set", ctypes.get_errno())
began = time.monotonic()
senders, wrong = set(), 0
for n in range(20):
    a.sendmsg([b"%d" % n])
    data, beside, flags, address = b.recvmsg(64, 1024)
    senders.add(struct.unpack("iII", beside[0][2][:12])[0])
    wrong += data != b"%d" % n
print("after", sorted(senders), wrong, "in time" if time.monotonic() - began < 12 else "late")
if how == "stop":
    # What was stopped does not go on later.
    try:
        os.kill(it, signal.SIGCONT)
    except ProcessLookupError:
        pass
time.sleep(0.3)
print("nothing more" if nothing_waits(b) == "nothing" else "a message twice")
print("the hand is", "there" if hand() else "gone")
"#;

/// Finding M2 of the review of `w-box8`. Fails if a program that ends the
/// hand, stops it or starves it gets anything but what there was before there
/// was a hand: every message arrives, once and in its place, and says 0. A
/// stopped hand is ended (after five seconds, once) and does not go on later
/// with what it was given: leave `process.end()` out of `Hand::give_up`.
#[tokio::test(flavor = "multi_thread")]
async fn without_its_hand_a_box_sends_as_before_there_was_one() {
    let Some(place) = with_python() else { return };
    for (how, is_there) in [("kill", "gone"), ("stop", "gone"), ("limit", "there")] {
        let words = [how.to_owned()];
        let said = python_says(&place, &format!("{HEARS}{WITHOUT}"), &words).await;
        let expected =
            format!("before own\nafter [0] 0 in time\nnothing more\nthe hand is {is_there}\n");
        assert_eq!(said, expected, "{how}");
    }
}

/// Sends for a second, as fast as it goes, and ends the hand meanwhile.
const AMIDST: &str = r#"
a, b = socket.socketpair(socket.AF_UNIX, socket.SOCK_SEQPACKET)
got, went, failed = [], [], []

def read():
    while True:
        data = b.recv(64)
        if data == b"end":
            return
        got.append(int(data))

reader = threading.Thread(target=read)
reader.start()
threading.Timer(0.3, os.kill, (hand(), signal.SIGKILL)).start()
until, n = time.monotonic() + 1, 0
while time.monotonic() < until:
    try:
        a.sendmsg([b"%d" % n])
        went.append(n)
    except OSError as error:
        failed.append((n, error.errno))
    n += 1
a.send(b"end")
reader.join()
print("twice", len(got) - len(set(got)))
print("in their order", got == sorted(got))
print("lost without a word", len(set(went) - set(got)))
print("arrived and never sent", len(set(got) - set(went) - {n for n, _ in failed}))
print("failed", len(failed) <= 1 and all(error == 110 for _, error in failed))
print("enough" if len(went) > 100 and not hand() else "too few: %d" % len(went))
"#;

/// Fails if a message is sent twice or lost without a word where the hand is
/// ended in the middle of the work: at most the one it had whole fails, and
/// says so (`ETIMEDOUT`, 110).
#[tokio::test(flavor = "multi_thread")]
async fn a_hand_ended_amidst_its_work_costs_no_message_without_a_word() {
    let Some(place) = with_python() else { return };
    let said = python_says(&place, &format!("{HEARS}{AMIDST}"), &[]).await;
    let expected = "twice 0\nin their order True\nlost without a word 0\n\
                    arrived and never sent 0\nfailed True\nenough\n";
    assert_eq!(said, expected);
}

/// Closes the pane of a box in which `sleep` runs for `word` seconds, and
/// fails if any of it is left after a while: that process, or the outer one.
async fn ends_with_its_pane(place: &Place, code: &str, word: &str, said: &str) -> bool {
    let home = place.variable("HOME").expect("a home");
    std::fs::write(Path::new(&home).join("try.py"), code).expect("written");
    let script = format!("sleep {word} & python3 -I \"$HOME/try.py\"; wait");
    let (pty, mut events) = place.start(&script);
    let heard = until(&mut events, ".").await;
    let heard = String::from_utf8_lossy(&heard).into_owned();
    let outer = pty.process_id().expect("it runs");
    drop(events);
    pty.close();
    let began = Instant::now();
    let is_there = || Path::new(&format!("/proc/{outer}")).exists();
    while running(word) > 0 || is_there() {
        assert!(began.elapsed() < PATIENCE, "it runs on without a pane");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    if heard.contains("not here") {
        skip(&heard);
        return false;
    }
    assert!(heard.contains(said), "{heard}");
    true
}

/// Stops the hand, so that it does nothing by itself any more.
const STOPS: &str = r#"
os.kill(hand(), signal.SIGSTOP)
print("stopped.", flush=True)
"#;

/// Fails if a hand that does nothing any more keeps its box: after the end of
/// the program, or after the pane was closed. The first process inside counts
/// as ended only once the hand is collected: take the thread out that waits
/// in `Process::of` (`crates/mimir-box/src/hand.rs`), and both hang.
#[tokio::test(flavor = "multi_thread")]
async fn a_hand_that_stands_still_keeps_no_box() {
    let Some(place) = with_python() else { return };
    let code = format!("{HEARS}{STOPS}");
    // `says` waits for the end of the box, and gives up after a while.
    assert_eq!(python_says(&place, &code, &[]).await, "stopped.\n");
    let word = format!("7{}", std::process::id());
    assert!(ends_with_its_pane(&place, &code, &word, "stopped.").await);
}

/// Mounts a file system of its own in a sandbox inside the box, of one file,
/// served by a process that never answers when somebody closes it (`FLUSH`),
/// and sends that file over a socket. Says "hangs." once somebody else closes
/// a copy of it: only the guard has one.
const HANGS: &str = r#"
def not_here(what, error):
    print("not here: %s %s." % (what, error), flush=True)
    os._exit(0)

user, group = os.getuid(), os.getgid()
held = "/tmp/held"
open(held, "w").close()
NEWUSER, NEWNS = 0x10000000, 0x00020000
if libc.unshare(NEWUSER | NEWNS) != 0:
    not_here("unshare", ctypes.get_errno())
try:
    for name, text in (("setgroups", "deny"), ("uid_map", "%d %d 1" % (user, user)),
                       ("gid_map", "%d %d 1" % (group, group))):
        with open("/proc/self/" + name, "w") as file:
            file.write(text)
    device = os.open("/dev/fuse", os.O_RDWR)
except OSError as error:
    not_here("fuse", error.errno)
how = b"fd=%d,rootmode=100644,user_id=%d,group_id=%d" % (device, user, group)
if libc.mount(b"held", held.encode(), b"fuse", 6, how) != 0:
    not_here("mount", ctypes.get_errno())

if os.fork() == 0:
    def answer(which, body=b"", error=0):
        os.write(device, struct.pack("IiQ", 16 + len(body), error, which) + body)
    while True:
        asked = os.read(device, 1 << 20)
        length, call, which = struct.unpack("IIQ", asked[:16])
        if call == 26:    # INIT
            answer(which, struct.pack("4I2H2I2H8I", 7, 31, 0, 0, 1, 1, 4096, 1, 1, 0, *[0] * 8))
        elif call == 3:   # GETATTR
            answer(which, struct.pack("Q2I6Q10I", 1, 0, 0, 1, 0, 0, 0, 0, 0,
                                      0, 0, 0, 0o100644, 1, user, group, 0, 4096, 0))
        elif call == 14:  # OPEN
            answer(which, struct.pack("Q2I", 1, 0, 0))
        elif call == 25:  # FLUSH: whoever closes waits for this one
            print("hangs.", flush=True)
        elif call == 18:  # RELEASE
            answer(which)
        elif call not in (2, 36, 42):  # those want no answer
            answer(which, error=-38)

os.close(device)
file = os.open(held, os.O_RDONLY)
a, b = socket.socketpair(socket.AF_UNIX, socket.SOCK_SEQPACKET)
a.sendmsg([b"x"], [(socket.SOL_SOCKET, socket.SCM_RIGHTS, struct.pack("i", file))])
signal.pause()
"#;

/// Finding H1 of the review of `w-box8`, as it was found. Fails if closing a
/// descriptor that travels with a message can keep a box: no signal ends the
/// wait for `FLUSH`, so whoever closes must not be one the box waits for. To
/// see it fail: have the first process inside close it (the branch `w-box8`).
/// Skipped where a sandbox in a box can mount no such file system.
#[tokio::test(flavor = "multi_thread")]
async fn a_descriptor_nobody_can_close_keeps_no_box() {
    let Some(place) = with_python() else { return };
    let word = format!("6{}", std::process::id());
    let code = format!("{HEARS}{HANGS}");
    ends_with_its_pane(&place, &code, &word, "hangs.").await;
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

/// Sends single messages to a file in the home, in each way.
const SENDS_TO_A_FILE: &str = r#"
to = os.path.join(os.environ["HOME"], sys.argv[1])
s = socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM)
for send in (lambda: s.sendto(b"x", to), lambda: s.sendmsg([b"x"], [], 0, to)):
    try:
        send()
        print("reached")
    except OSError as error:
        print("refused" if error.errno in (2, 13, 111) else error.errno)
"#;

/// Fails if a single message reaches a socket that lies in the home and was
/// there before the box: its name is covered, and the guard judges the file.
/// Which error it is depends on the kernel and on the cover (no such file,
/// not allowed, nobody listens). To see it fail: let `Call::attempt` hand a
/// message to a file to the hand, and `through` take it.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_to_a_covered_socket_is_refused() {
    let Some(place) = with_python() else { return };
    let home = place.variable("HOME").expect("a home");
    let heard = match UnixDatagram::bind(Path::new(&home).join("covered")) {
        Ok(heard) => heard,
        Err(error) => return skip(&format!("no socket in the home: {error}")),
    };
    heard.set_nonblocking(true).expect("set");
    let words = ["covered".to_owned()];
    let said = python_says(&place, &format!("{HEARS}{SENDS_TO_A_FILE}"), &words).await;
    assert_eq!(said, "refused\nrefused\n", "{said}");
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
