//! The guard at the point of reach (`docs/SPEC.md`, "Die Wache am Ort des
//! Zugriffs").
//!
//! The walls hide names of files as they are when the box is made. A program
//! reaches a service at the moment it connects, and by more than names of
//! files: a name that is no file (an abstract socket), a port of this machine,
//! a socket that got another name since. So every call that names where
//! something is sent is stopped by a filter, and the outer process is asked.
//!
//! **The outer process does the call itself.** What a call points to lies in
//! the memory of the program, which another thread of it can change after it
//! was looked at; a call that was let through would read it again. So the
//! address is copied once, judged ([`crate::reach`]), and the call is made
//! with the copy on a second descriptor of the same socket. The program gets
//! the result. Nothing is ever let through after a look at memory.
//!
//! **What the filter decides alone** needs no look at memory: which kinds of
//! sockets there are at all, and that the second way to send (`io_uring`)
//! and programs of another machine word size do not exist in a box.
//!
//! **Fail closed.** The filter is put over the first process inside before
//! the program exists and cannot be taken off. If the outer process ends,
//! every stopped call fails (`ENOSYS`) and the box ends with it. A call the
//! outer process cannot judge is refused.

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use rustix::event::{poll, PollFd, PollFlags, Timespec};
use rustix::fs::OFlags;

use crate::reach::{self, Around, Verdict};
use crate::sys::{self, Asked, Rule};

/// The variable in which the first process inside finds the numbers of the
/// two descriptors it hands the guard over with. Its program never sees it.
pub(crate) const HANDED: &str = "MIMIR_BOX_GUARD";
/// How long the outer process waits for the first one inside to say that the
/// filter is on.
const HANDING_OVER: Duration = Duration::from_secs(10);
/// The most threads that each do one call that may wait. One more call is
/// done by the thread that takes the questions, and the others wait for it.
const MOST_WAITING: usize = 64;
/// The most bytes of one call that are sent on. A stream is told that fewer
/// went; a message that is longer than this is refused.
const MOST_BYTES: usize = 1 << 20;
/// The most a call carries beside its bytes.
const MOST_BESIDE: usize = 64 << 10;
/// The most parts one message is made of, as the kernel has it.
const MOST_PARTS: usize = 1024;
/// The longest address there is.
const LONGEST_ADDRESS: usize = 128;
/// How long the record of a message is (`struct msghdr` on a machine with
/// words of 64 bits), and where its parts lie.
const MESSAGE: usize = 56;

// What a filter line does (`linux/filter.h`), and what it gives back
// (`linux/seccomp.h`).
const LOAD: u16 = 0x20;
const IF_EQUAL: u16 = 0x15;
const IF_AT_LEAST: u16 = 0x35;
const GIVE: u16 = 0x06;
const LET: u32 = 0x7fff_0000;
const ASK: u32 = 0x7fc0_0000;
const FAIL_WITH: u32 = 0x0005_0000;
// Where the kernel puts what a filter looks at (`struct seccomp_data`).
const CALL_AT: u32 = 0;
const MACHINE_AT: u32 = 4;
const fn argument_at(which: u32) -> u32 {
    16 + 8 * which
}

/// The kind of machine this program was built for, as the kernel names it.
#[cfg(target_arch = "aarch64")]
const THIS_MACHINE: Option<u32> = Some(0xC000_00B7);
#[cfg(target_arch = "x86_64")]
const THIS_MACHINE: Option<u32> = Some(0xC000_003E);
#[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
const THIS_MACHINE: Option<u32> = None;
/// From where the numbers of calls belong to the second way of calling that
/// one kind of machine has (x32).
const SECOND_WAY: u32 = 0x4000_0000;

/// Where a line of the filter goes on.
#[derive(Debug, Clone, Copy)]
enum To {
    Next,
    Mark(&'static str),
}

/// A line of the filter before the distances are counted.
#[derive(Debug, Clone, Copy)]
enum Line {
    Load(u32),
    IfEqual(u32, To, To),
    IfAtLeast(u32, To, To),
    Give(u32),
    Mark(&'static str),
}

fn fail(error: i32) -> Line {
    Line::Give(FAIL_WITH | (error.unsigned_abs() & 0xffff))
}

fn call(number: libc::c_long) -> u32 {
    u32::try_from(number).unwrap_or(u32::MAX)
}

/// The filter. `None` on a machine it is not written for: no box there.
///
/// In words: a program of another kind of machine gets "no such call" for
/// everything. `io_uring` does not exist. `connect`, `sendmsg` and
/// `sendmmsg` are asked about, and `sendto` where it names an address. A new
/// socket is of this machine (`AF_UNIX`), of the network (`AF_INET`,
/// `AF_INET6`, not SCTP, whose connections are made past `connect`), or
/// speaks with the kernel about routes and sockets; no other kind exists.
/// Everything else goes on as without a filter.
pub(crate) fn filter() -> Option<Vec<Rule>> {
    use Line::{Give, IfAtLeast, IfEqual, Load, Mark};
    use To::Next;
    let machine = THIS_MACHINE?;
    let ask = To::Mark("ask");
    let pass = To::Mark("let");
    let mut lines = vec![
        Load(MACHINE_AT),
        IfEqual(machine, To::Mark("ours"), Next),
        fail(libc::ENOSYS),
        Mark("ours"),
        Load(CALL_AT),
    ];
    if cfg!(target_arch = "x86_64") {
        lines.extend([
            IfAtLeast(SECOND_WAY, Next, To::Mark("first way")),
            fail(libc::ENOSYS),
            Mark("first way"),
        ]);
    }
    lines.extend([
        IfEqual(call(libc::SYS_io_uring_setup), Next, To::Mark("no ring")),
        fail(libc::ENOSYS),
        Mark("no ring"),
        IfEqual(call(libc::SYS_connect), ask, Next),
        IfEqual(call(libc::SYS_sendmsg), ask, Next),
        IfEqual(call(libc::SYS_sendmmsg), ask, Next),
        IfEqual(call(libc::SYS_sendto), Next, To::Mark("not sendto")),
        // The address is the fifth argument; both halves of it are zero
        // where there is none. The pointer itself is no memory of the
        // program: nobody changes it after it was looked at.
        Load(argument_at(4)),
        IfEqual(0, Next, ask),
        Load(argument_at(4) + 4),
        IfEqual(0, pass, ask),
        Mark("not sendto"),
        IfEqual(call(libc::SYS_socket), Next, pass),
        Load(argument_at(0)),
        IfEqual(libc::AF_UNIX as u32, pass, Next),
        IfEqual(libc::AF_NETLINK as u32, To::Mark("kernel"), Next),
        IfEqual(libc::AF_INET as u32, To::Mark("network"), Next),
        IfEqual(libc::AF_INET6 as u32, To::Mark("network"), Next),
        fail(libc::EAFNOSUPPORT),
        Mark("network"),
        Load(argument_at(2)),
        IfEqual(libc::IPPROTO_SCTP as u32, Next, pass),
        fail(libc::EPROTONOSUPPORT),
        Mark("kernel"),
        Load(argument_at(2)),
        IfEqual(libc::NETLINK_ROUTE as u32, pass, Next),
        IfEqual(libc::NETLINK_SOCK_DIAG as u32, pass, Next),
        fail(libc::EPROTONOSUPPORT),
        Mark("ask"),
        Give(ASK),
        Mark("let"),
        Give(LET),
    ]);
    put_together(&lines)
}

/// Counts the distances. `None` where a mark is missing, lies behind, or
/// lies too far ahead: a filter that is not whole is none.
fn put_together(lines: &[Line]) -> Option<Vec<Rule>> {
    // The place of each mark among the lines that stay.
    let mut marks: Vec<(&str, usize)> = Vec::new();
    let mut place = 0;
    for line in lines {
        match line {
            Line::Mark(name) => marks.push((name, place)),
            _ => place += 1,
        }
    }
    let distance = |to: To, from: usize| -> Option<u8> {
        match to {
            To::Next => Some(0),
            To::Mark(name) => {
                let (_, at) = marks.iter().find(|(known, _)| *known == name)?;
                u8::try_from(at.checked_sub(from + 1)?).ok()
            }
        }
    };
    let mut rules = Vec::new();
    for line in lines {
        let at = rules.len();
        let rule = match *line {
            Line::Mark(_) => continue,
            Line::Load(from) => Rule {
                code: LOAD,
                then: 0,
                or: 0,
                value: from,
            },
            Line::Give(what) => Rule {
                code: GIVE,
                then: 0,
                or: 0,
                value: what,
            },
            Line::IfEqual(value, then, or) => Rule {
                code: IF_EQUAL,
                then: distance(then, at)?,
                or: distance(or, at)?,
                value,
            },
            Line::IfAtLeast(value, then, or) => Rule {
                code: IF_AT_LEAST,
                then: distance(then, at)?,
                or: distance(or, at)?,
                value,
            },
        };
        rules.push(rule);
    }
    Some(rules)
}

/// What the first process inside does before it starts anything: it puts the
/// filter over itself, tells the outer process under which number the guard
/// can be taken, and waits until it was. From then on it holds no end of it.
pub(crate) fn raise() -> io::Result<()> {
    let no_guard = || io::Error::other("the box was started without its guard");
    let handed = std::env::var_os(HANDED).ok_or_else(no_guard)?;
    let handed = handed.to_str().ok_or_else(no_guard)?;
    let (tell, go) = handed.split_once(',').ok_or_else(no_guard)?;
    let number = |word: &str| word.parse::<i32>().map_err(|_| no_guard());
    let mut tell = std::fs::File::from(sys::started_with(number(tell)?)?);
    let mut go = std::fs::File::from(sys::started_with(number(go)?)?);
    let rules = filter().ok_or_else(|| io::Error::from_raw_os_error(libc::ENOSYS))?;
    let listener = sys::put_filter(&rules)?;
    writeln!(tell, "{}", listener.as_raw_fd())?;
    drop(tell);
    let mut taken = [0_u8; 1];
    // The end of the pipe without a byte: the outer process is gone or could
    // not take it. Then nothing is started.
    go.read_exact(&mut taken)?;
    Ok(())
}

/// The ends the outer process keeps of the two pipes the guard is handed
/// over with, and the ends the first process inside gets.
pub(crate) struct HandOver {
    told: OwnedFd,
    go: OwnedFd,
    /// For the first process inside: where it writes, and where it reads.
    pub(crate) theirs: Option<[OwnedFd; 2]>,
}

impl HandOver {
    pub(crate) fn new() -> io::Result<Self> {
        let (told, tells) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC)?;
        let (waits, go) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC)?;
        Ok(Self {
            told,
            go,
            theirs: Some([tells, waits]),
        })
    }

    /// What the variable says ([`HANDED`]).
    pub(crate) fn words(&self) -> Option<OsString> {
        let [tells, waits] = self.theirs.as_ref()?;
        Some(format!("{},{}", tells.as_raw_fd(), waits.as_raw_fd()).into())
    }

    /// Takes the guard from the first process inside, which runs under the
    /// number `first` here, and lets it go on.
    pub(crate) fn take(self, first: u32) -> io::Result<OwnedFd> {
        let wait = Timespec {
            tv_sec: i64::try_from(HANDING_OVER.as_secs()).unwrap_or(i64::MAX),
            tv_nsec: 0,
        };
        let mut told = std::fs::File::from(self.told);
        let mut line = Vec::new();
        while !line.ends_with(b"\n") && line.len() < 16 {
            let ready = poll(&mut [PollFd::new(&told, PollFlags::IN)], Some(&wait))?;
            let mut byte = [0_u8; 1];
            if ready == 0 || told.read(&mut byte)? == 0 {
                return Err(io::Error::other("the first process inside raised no guard"));
            }
            line.push(byte[0]);
        }
        let number = std::str::from_utf8(&line)
            .ok()
            .and_then(|line| line.trim().parse::<i32>().ok())
            .ok_or(io::ErrorKind::InvalidData)?;
        let handle = sys::handle_of(first)?;
        let listener = sys::descriptor_of(handle.as_fd(), number)?;
        std::fs::File::from(self.go).write_all(&[1])?;
        Ok(listener)
    }
}

/// Starts the thread that answers. It ends with the process.
pub(crate) fn watch(listener: OwnedFd, around: Around) -> io::Result<()> {
    let guard = Arc::new(Guard {
        listener,
        around,
        waiting: AtomicUsize::new(0),
        vouched: AtomicU64::new(0),
    });
    std::thread::Builder::new()
        .name("guard".to_owned())
        .spawn(move || loop {
            match sys::next_asked(guard.listener.as_fd()) {
                Ok(asked) => Guard::take(&guard, asked),
                // The call was given up before it was taken.
                Err(error) if error.raw_os_error() == Some(libc::ENOENT) => {}
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                // Nobody is left under the filter.
                Err(_) => return,
            }
        })?;
    Ok(())
}

struct Guard {
    listener: OwnedFd,
    around: Around,
    waiting: AtomicUsize,
    /// How many connections were given a name that says who made them.
    vouched: AtomicU64,
}

/// A call that was judged and may be made.
struct Ready {
    socket: OwnedFd,
    /// The process, for the signal a closed connection has.
    handle: OwnedFd,
    thread: u32,
    what: What,
}

enum What {
    Connect {
        address: Vec<u8>,
        /// The file of the socket, held open: the address leads through it.
        through: Option<OwnedFd>,
        /// Whether who listens there has to be of this box.
        of_the_box: bool,
    },
    Send {
        bytes: Vec<u8>,
        flags: i32,
        address: Option<Vec<u8>>,
        through: Option<OwnedFd>,
        beside: Vec<u8>,
        /// The descriptors that go with the message, until it is sent.
        carried: Vec<OwnedFd>,
        /// Where the number of bytes is written for a call that sends
        /// several messages; it then answers with the number of messages.
        counted_at: Option<u64>,
    },
}

impl Guard {
    fn take(guard: &Arc<Self>, asked: Asked) {
        let ready = match guard.judge(&asked) {
            Ok(Some(ready)) => ready,
            Ok(None) => return,
            Err(error) => {
                guard.answer(asked.id, Err(error));
                return;
            }
        };
        // A socket that does not wait is done at once; one that may wait
        // (a connection over the network, a full line) gets a thread, so
        // that nobody else in the box waits with it.
        let waits = rustix::fs::fcntl_getfl(&ready.socket)
            .map_or(true, |flags| !flags.contains(OFlags::NONBLOCK));
        if waits && guard.waiting.fetch_add(1, Ordering::SeqCst) < MOST_WAITING {
            let shared = Arc::clone(guard);
            let id = asked.id;
            let spawned = std::thread::Builder::new()
                .name("guard call".to_owned())
                .spawn(move || {
                    let result = shared.make(ready);
                    shared.answer(id, result);
                    shared.waiting.fetch_sub(1, Ordering::SeqCst);
                });
            if spawned.is_err() {
                guard.waiting.fetch_sub(1, Ordering::SeqCst);
                guard.answer(asked.id, Err(libc::EAGAIN));
            }
            return;
        }
        if waits {
            guard.waiting.fetch_sub(1, Ordering::SeqCst);
        }
        let result = guard.make(ready);
        guard.answer(asked.id, result);
    }

    fn answer(&self, id: u64, result: Result<i64, i32>) {
        // Whoever asked may be gone; then there is nobody to tell.
        let _ = sys::answer(self.listener.as_fd(), id, result);
    }

    /// Reads what the call says, once, and judges where it leads.
    /// `Ok(None)`: whoever asked is gone.
    fn judge(&self, asked: &Asked) -> Result<Option<Ready>, i32> {
        if asked.thread == 0 {
            return Err(libc::EACCES);
        }
        let thread = asked.thread;
        let process = reach::process_of(thread).ok_or(libc::EACCES)?;
        let handle = sys::handle_of(process).map_err(errno)?;
        let number = i32::try_from(asked.arguments[0]).map_err(|_| libc::EBADF)?;
        let socket = sys::descriptor_of(handle.as_fd(), number).map_err(|_| libc::EBADF)?;
        let about = |which| sys::number_of(socket.as_fd(), libc::SOL_SOCKET, which);
        let domain = about(libc::SO_DOMAIN).map_err(|_| libc::ENOTSOCK)?;
        let kind = about(libc::SO_TYPE).map_err(|_| libc::ENOTSOCK)?;
        let read = |at: u64, length: usize| sys::read_from(thread, &[(at, length)]).map_err(errno);
        let address = |at: u64, length: u64| -> Result<Option<Vec<u8>>, i32> {
            if at == 0 || length == 0 {
                return Ok(None);
            }
            let length = usize::try_from(length).map_err(|_| libc::EINVAL)?;
            if !(2..=LONGEST_ADDRESS).contains(&length) {
                return Err(libc::EINVAL);
            }
            read(at, length).map(Some)
        };
        let arguments = asked.arguments;
        let connects = asked.call as libc::c_long == libc::SYS_connect;
        let mut sent = Sent::default();
        let to = if connects {
            Some(address(arguments[1], arguments[2])?.ok_or(libc::EFAULT)?)
        } else if asked.call as libc::c_long == libc::SYS_sendto {
            let length = usize::try_from(arguments[2]).map_err(|_| libc::EINVAL)?;
            sent.take_bytes(thread, &[(arguments[1], length)], kind)?;
            sent.flags = arguments[3] as i32;
            address(arguments[4], arguments[5])?
        } else {
            let several = asked.call as libc::c_long == libc::SYS_sendmmsg;
            if several && arguments[2] == 0 {
                self.answer(asked.id, Ok(0));
                return Ok(None);
            }
            let record = read(arguments[1], MESSAGE)?;
            let word = |at: usize| u64::from_ne_bytes(record[at..at + 8].try_into().unwrap_or_default());
            let name_length = u64::from(u32::from_ne_bytes(record[8..12].try_into().unwrap_or_default()));
            let parts = usize::try_from(word(24)).map_err(|_| libc::EMSGSIZE)?;
            if parts > MOST_PARTS {
                return Err(libc::EMSGSIZE);
            }
            let listed = read(word(16), parts * 16)?;
            let stretches: Vec<(u64, usize)> = listed
                .chunks_exact(16)
                .map(|part| {
                    let at = u64::from_ne_bytes(part[..8].try_into().unwrap_or_default());
                    let length = u64::from_ne_bytes(part[8..].try_into().unwrap_or_default());
                    (at, usize::try_from(length).unwrap_or(usize::MAX))
                })
                .collect();
            sent.take_bytes(thread, &stretches, kind)?;
            let beside = usize::try_from(word(40)).map_err(|_| libc::ENOBUFS)?;
            if beside > MOST_BESIDE {
                return Err(libc::ENOBUFS);
            }
            if word(32) != 0 && beside > 0 {
                sent.beside = read(word(32), beside)?;
                sent.carry(handle.as_fd())?;
            }
            sent.flags = arguments[if several { 3 } else { 2 }] as i32;
            sent.counted_at = several.then_some(arguments[1] + MESSAGE as u64);
            address(word(0), name_length)?
        };
        // Everything was read from who asked, and not from somebody who got
        // its number since.
        if !sys::still_asked(self.listener.as_fd(), asked.id) {
            return Ok(None);
        }
        let mut through = None;
        let mut of_the_box = false;
        let mut address = to;
        if let Some(bytes) = &address {
            match reach::judge(domain, kind, bytes, thread, connects, &self.around) {
                Verdict::Go => {}
                Verdict::Through { file, let_in } => {
                    if connects && let_in {
                        self.vouch(&socket, process)?;
                    }
                    of_the_box = !let_in;
                    address = Some(reach::address_through(&file));
                    through = Some(file);
                }
                Verdict::No(error) => return Err(error),
            }
        }
        let what = if connects {
            What::Connect {
                address: address.ok_or(libc::EFAULT)?,
                through,
                of_the_box,
            }
        } else {
            What::Send {
                bytes: sent.bytes,
                flags: sent.flags,
                address,
                through,
                beside: sent.beside,
                carried: sent.carried,
                counted_at: sent.counted_at,
            }
        };
        Ok(Some(Ready {
            socket,
            handle,
            thread,
            what,
        }))
    }

    /// Gives a socket that is about to be connected to something Mimir let in
    /// a name that says which process connects: the outer process makes the
    /// connection, so the other end would see only that
    /// (`mimir_core::lineage`, "vouched"). A socket that has another name
    /// already is not connected there: a program could have written a name
    /// itself that says somebody else.
    fn vouch(&self, socket: &OwnedFd, process: u32) -> Result<(), i32> {
        let outer = std::process::id();
        let has = sys::own_name(socket.as_fd()).map_err(errno)?;
        if has.len() > 2 {
            // The name it got here before, for a connection that did not
            // come about then: a program tries again with the same socket.
            // It says the truth, whoever wrote it.
            let ours = has.get(2) == Some(&0)
                && reach::vouched_by(&has[3..]) == Some((outer, process));
            return if ours { Ok(()) } else { Err(libc::EACCES) };
        }
        let which = self.vouched.fetch_add(1, Ordering::SeqCst);
        let name = reach::vouching_name(outer, process, which);
        sys::name(socket.as_fd(), &name).map_err(|_| libc::EACCES)
    }

    /// Makes the call, with the copies.
    fn make(&self, ready: Ready) -> Result<i64, i32> {
        let socket = ready.socket.as_fd();
        match ready.what {
            What::Connect {
                address,
                through,
                of_the_box,
            } => {
                let connected = sys::connect_to(socket, &address);
                drop(through);
                connected.map_err(errno)?;
                if of_the_box && !reach::listener_is_of_the_box(socket, &self.around) {
                    // Nothing was sent. The connection is ended, and the
                    // program is told that it was not allowed.
                    sys::end(socket);
                    return Err(libc::EACCES);
                }
                Ok(0)
            }
            What::Send {
                bytes,
                flags,
                address,
                through,
                beside,
                carried,
                counted_at,
            } => {
                let sent = sys::send(socket, &bytes, flags, address.as_deref(), &beside);
                drop((through, carried));
                let sent = match sent {
                    Ok(sent) => sent,
                    Err(error) => {
                        let error = errno(error);
                        if error == libc::EPIPE && flags & libc::MSG_NOSIGNAL == 0 {
                            // The signal the program would have got.
                            sys::reach(ready.handle.as_fd(), libc::SIGPIPE);
                        }
                        return Err(error);
                    }
                };
                let Some(counted_at) = counted_at else {
                    return i64::try_from(sent).map_err(|_| libc::EIO);
                };
                let count = u32::try_from(sent).unwrap_or(u32::MAX).to_ne_bytes();
                sys::write_to(ready.thread, counted_at, &count).map_err(errno)?;
                Ok(1)
            }
        }
    }
}

/// What a call that sends carries.
#[derive(Default)]
struct Sent {
    bytes: Vec<u8>,
    flags: i32,
    beside: Vec<u8>,
    carried: Vec<OwnedFd>,
    counted_at: Option<u64>,
}

impl Sent {
    /// Reads the bytes. Of a stream only the first [`MOST_BYTES`]: the
    /// program is told how many went and sends the rest. A message cannot be
    /// cut.
    fn take_bytes(&mut self, thread: u32, stretches: &[(u64, usize)], kind: i32) -> Result<(), i32> {
        let mut left = MOST_BYTES;
        let mut taken = Vec::new();
        for (at, length) in stretches {
            if *length > left && kind != libc::SOCK_STREAM {
                return Err(libc::EMSGSIZE);
            }
            let length = (*length).min(left);
            left -= length;
            if length > 0 {
                taken.push((*at, length));
            }
        }
        self.bytes = sys::read_from(thread, &taken).map_err(errno)?;
        Ok(())
    }

    /// Descriptors that go with a message are numbers of the program. Each
    /// is taken from it, and its number here is written in its place.
    fn carry(&mut self, handle: std::os::fd::BorrowedFd<'_>) -> Result<(), i32> {
        // `struct cmsghdr`: a length of 8 bytes, the level, the kind, then
        // what it carries; each begins at a multiple of 8.
        const HEAD: usize = 16;
        let mut at = 0;
        while at + HEAD <= self.beside.len() {
            let number = |from: usize| number_at(&self.beside, from);
            let length = u64::from_ne_bytes(self.beside[at..at + 8].try_into().unwrap_or_default());
            let length = usize::try_from(length).map_err(|_| libc::EINVAL)?;
            if length < HEAD || at + length > self.beside.len() {
                return Err(libc::EINVAL);
            }
            let carries = number(at + 8) == libc::SOL_SOCKET && number(at + 12) == libc::SCM_RIGHTS;
            if carries {
                let mut one = at + HEAD;
                while one + 4 <= at + length {
                    let theirs = number_at(&self.beside, one);
                    let ours = sys::descriptor_of(handle, theirs).map_err(|_| libc::EBADF)?;
                    self.beside[one..one + 4].copy_from_slice(&ours.as_raw_fd().to_ne_bytes());
                    self.carried.push(ours);
                    one += 4;
                }
            }
            at += length.div_ceil(8) * 8;
        }
        Ok(())
    }
}

/// The four bytes from here on, as a number.
fn number_at(bytes: &[u8], from: usize) -> i32 {
    i32::from_ne_bytes(bytes[from..from + 4].try_into().unwrap_or_default())
}

/// The number the system has for an error; "not allowed" where it has none.
fn errno(error: io::Error) -> i32 {
    error.raw_os_error().unwrap_or(libc::EACCES)
}

#[cfg(test)]
#[path = "guard_tests.rs"]
mod tests;
