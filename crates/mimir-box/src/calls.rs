//! One call the outer process makes in the place of a program in the box
//! (`docs/SPEC.md`, "Die Wache am Ort des Zugriffs"): what it says is copied
//! once ([`Call::read`]), and then it is judged and made with the copy
//! ([`Call::attempt`]).
//!
//! **Nothing here waits.** A call that would wait comes back as
//! [`Outcome::Waits`] and is tried again when there is a reason to; where it
//! names an address, that is judged again each time. The switch of the
//! socket that says whether the program waits is the program's, and shared
//! with it: a message is sent with a flag of its own, and for a connection
//! the switch is set for that one system call.
//!
//! **What a program says is hostile** ([`crate::message`]).

use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rustix::event::{poll, PollFd, PollFlags, Timespec};
use rustix::fs::OFlags;

use crate::binds::Stand;
use crate::files::address_through;
use crate::hand::{Hand, Handed, Job, A_TURN};
use crate::members::said_in;
use crate::message::{address_at, errno, Sent, MESSAGE};
use crate::reach::{self, About, Around, Place, Verdict};
use crate::sys::{self, Asked};

/// How long is waited for a connection to a port of this box before the
/// program is told that it is on its way. The kernel is done with one within
/// the call where the line of the listener has room.
const AT_ONCE: Duration = Duration::from_millis(5);
/// How long until a call is tried again of which nobody says when it can go
/// on: a listener whose line was full, a receiver that has room for others.
pub(crate) const A_MOMENT: Duration = Duration::from_millis(20);
/// How much of a stream is sent in one try. Then others have their turn.
const MOST_IN_ONE_TRY: usize = 4 << 20;
/// How often a name is thought up for a socket before it is given up.
const NAMES_TRIED: usize = 8;
/// The signals by which somebody ends a program or a call that takes too
/// long: `HUP`, `INT`, `QUIT`, `ALRM` and `TERM`.
const ENDS_A_CALL: [i32; 5] = [
    libc::SIGHUP,
    libc::SIGINT,
    libc::SIGQUIT,
    libc::SIGALRM,
    libc::SIGTERM,
];
/// What the kernel itself answers to a call that waited when a signal came
/// (`ERESTARTSYS`). A program never sees the number: on the way back to it the
/// kernel lets the signal have its way (a stop, a function of the program) and
/// then makes the call again or gives `EINTR`, as the program has asked for.
const AS_THE_KERNEL_WOULD: i32 = 512;

/// A call whose words were copied.
pub(crate) struct Call {
    pub(crate) id: u64,
    /// The thread that made it, which waits for the answer.
    thread: u32,
    process: u32,
    /// The process, for the signal a closed connection has.
    handle: OwnedFd,
    /// Closed before `listeners`: a connection on its way ends before the
    /// place it goes to is anybody else's.
    socket: OwnedFd,
    about: About,
    /// Whether the program waits on this socket.
    waits: bool,
    /// Until when, where it said so.
    until: Option<Instant>,
    what: What,
    /// The sockets of the box that listen where a connection of this machine
    /// is on its way to. While they are held nobody else gets the port, and
    /// the kernel can go on asking there, as without a box, for as long as it
    /// takes.
    listeners: Vec<OwnedFd>,
}

enum What {
    Connect {
        address: Vec<u8>,
        /// The connection is on its way: what is left is to hear how it went.
        on_its_way: bool,
    },
    /// Gives the socket a name.
    Name {
        address: Vec<u8>,
    },
    Send(Sent),
}

/// What came of a try.
pub(crate) enum Outcome {
    /// The call is over with this.
    Done(Result<i64, i32>),
    /// Whoever made it is gone.
    Gone,
    Waits(Box<Call>, Reason),
    /// The call is over with this error, and its connection goes on: it has
    /// to be looked after until it has come about or not
    /// ([`Call::is_listened_to`]).
    GoesOn(Box<Call>, i32),
}

/// When a call that waits is tried again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reason {
    /// When its socket can take something, or has ended.
    Socket,
    /// After this time.
    Time(Duration),
}

/// What came of a try at sending.
enum Sending {
    Over(Result<i64, i32>),
    /// There is no room now.
    NoRoom,
    /// There is more, and others wait.
    More,
    /// Others stand before it at the hand of the box.
    NoTurn,
    Gone,
}

impl Call {
    /// Copies what the call says, once. `None`: whoever made it is gone, or
    /// it was a call for nothing, which is answered already.
    pub(crate) fn read(listener: BorrowedFd<'_>, asked: &Asked) -> Result<Option<Self>, i32> {
        if asked.thread == 0 {
            return Err(libc::EACCES);
        }
        let thread = asked.thread;
        let process = reach::process_of(thread).ok_or(libc::EACCES)?;
        let handle = sys::handle_of(process).map_err(errno)?;
        // The kernel takes it as a number of 32 bits, whatever is above.
        let number = asked.arguments[0] as i32;
        // Not every failure is a wrong number: this process can be out of
        // descriptors itself (finding L7).
        let socket = sys::descriptor_of(handle.as_fd(), number).map_err(errno)?;
        let about = About::of(socket.as_fd()).map_err(|_| libc::ENOTSOCK)?;
        let arguments = asked.arguments;
        let what = match asked.call as libc::c_long {
            libc::SYS_connect => What::Connect {
                address: address_at(thread, arguments[1], arguments[2])?.ok_or(libc::EFAULT)?,
                on_its_way: false,
            },
            libc::SYS_bind => What::Name {
                address: address_at(thread, arguments[1], arguments[2])?.ok_or(libc::EINVAL)?,
            },
            libc::SYS_sendto => {
                let mut sent = Sent::of_bytes(arguments[1], arguments[2], about.kind)?;
                sent.flags = arguments[3] as i32;
                sent.address = address_at(thread, arguments[4], arguments[5])?;
                What::Send(sent)
            }
            other => {
                let several = other == libc::SYS_sendmmsg;
                if several && arguments[2] as u32 == 0 {
                    let _ = sys::answer(listener, asked.id, Ok(0));
                    return Ok(None);
                }
                let handle = handle.as_fd();
                let mut sent =
                    Sent::of_a_message(thread, process, handle, arguments[1], about.kind)?;
                sent.flags = arguments[if several { 3 } else { 2 }] as i32;
                if several {
                    let counted_at = arguments[1].checked_add(MESSAGE as u64);
                    sent.counted_at = Some(counted_at.ok_or(libc::EFAULT)?);
                }
                What::Send(sent)
            }
        };
        if let What::Send(sent) = &what {
            let is_of_the_network = matches!(about.domain, libc::AF_INET | libc::AF_INET6);
            Sent::flags_go_on(sent.flags, about.kind, is_of_the_network)?;
        }
        // Everything was read from who asked, and not from somebody who got
        // its number since.
        if !sys::still_asked(listener, asked.id) {
            return Ok(None);
        }
        let waits = rustix::fs::fcntl_getfl(&socket)
            .map_or(true, |flags| !flags.contains(OFlags::NONBLOCK));
        let patience = sys::patience_of(socket.as_fd()).unwrap_or(None);
        Ok(Some(Self {
            id: asked.id,
            thread,
            process,
            handle,
            socket,
            about,
            waits,
            until: patience.and_then(|patience| Instant::now().checked_add(patience)),
            what,
            listeners: Vec::new(),
        }))
    }

    /// Whether it leads to a file, which has to be opened to be judged and
    /// may lie where nothing answers.
    pub(crate) fn names_a_file(&self) -> bool {
        let address = match &self.what {
            What::Connect { address, .. } | What::Name { address } => Some(address),
            What::Send(sent) => sent.address.as_ref(),
        };
        address.is_some_and(|address| reach::names_a_file(&self.about, address))
    }

    pub(crate) fn socket(&self) -> BorrowedFd<'_> {
        self.socket.as_fd()
    }

    /// Until when the program waits, where it said so.
    pub(crate) fn until(&self) -> Option<Instant> {
        self.until
    }

    /// Whether a signal has come that the call has to make room for, and what
    /// is answered then. The kernel holds every signal back that is not deadly
    /// until the call was answered.
    pub(crate) fn interruption(&self) -> Option<i32> {
        let status = std::fs::read_to_string(format!("/proc/{}/status", self.thread)).ok()?;
        interruption_in(&status, self.until.is_some())
    }

    /// The answer to a call that is given up while it waits: what has gone of
    /// a stream, or this error.
    pub(crate) fn given_up(&self, error: i32) -> Result<i64, i32> {
        match &self.what {
            What::Send(sent) if sent.gone > 0 => self.sent_so_far(sent),
            _ => Err(error),
        }
    }

    /// The answer to one whose time is over ([`Call::until`]).
    pub(crate) fn out_of_time(&self) -> Result<i64, i32> {
        // `socket(7)`, SO_SNDTIMEO.
        let error = match self.what {
            What::Send(_) => libc::EAGAIN,
            What::Connect { .. } | What::Name { .. } => libc::EINPROGRESS,
        };
        self.given_up(error)
    }

    /// Whether a connection to a port of the box is on its way: it must not
    /// be left alone, or it would arrive at whoever listens there later.
    pub(crate) fn is_under_way_here(&self) -> bool {
        !self.listeners.is_empty()
            && matches!(
                self.what,
                What::Connect {
                    on_its_way: true,
                    ..
                }
            )
    }

    /// Whether a process of the box still listens where it goes. True for
    /// every other call.
    pub(crate) fn is_listened_to(&self, around: &Around) -> bool {
        self.listeners.is_empty() || self.listeners.iter().any(|one| around.is_held(one.as_fd()))
    }

    /// Whether a process of the box still has the socket open.
    pub(crate) fn is_wanted(&self, around: &Around) -> bool {
        around.is_held(self.socket())
    }

    /// Takes a connection back that is on its way: no kind of address does
    /// that.
    pub(crate) fn take_back(&self) {
        let nowhere = [0_u8; 16];
        let _ = sys::connect_to(self.socket(), &nowhere);
    }

    /// Judges it and makes it, as far as that goes without waiting.
    pub(crate) fn attempt(mut self, listener: BorrowedFd<'_>, around: &Around) -> Outcome {
        if matches!(
            &self.what,
            What::Connect {
                on_its_way: true,
                ..
            }
        ) {
            return self.hear_how_it_went();
        }
        let (address, connects) = match &self.what {
            What::Name { address } => return self.name_it(address, listener, around),
            What::Connect { address, .. } => (Some(address), true),
            What::Send(sent) => (sent.address.as_ref(), false),
        };
        let verdict = address.map_or(Verdict::Go, |address| {
            reach::judge(&self.about, address, self.thread, connects, around)
        });
        // A path was opened as the thread sees it: it was still that thread.
        if !sys::still_asked(listener, self.id) {
            return Outcome::Gone;
        }
        // Held until the call was made: the address leads through it.
        let mut through: Option<Arc<OwnedFd>> = None;
        let mut instead: Option<Vec<u8>> = None;
        match verdict {
            Verdict::Go => {}
            Verdict::To(address) => instead = Some(address),
            Verdict::Here(listeners) => self.listeners = listeners,
            Verdict::Through { file, let_in } => {
                if connects && let_in {
                    if let Err(error) = vouch(self.socket(), std::process::id(), self.process) {
                        return Outcome::Done(Err(error));
                    }
                }
                instead = Some(address_through(&file));
                through = Some(file);
            }
            Verdict::Lost => return Outcome::Done(self.lost()),
            Verdict::Later if self.waits => {
                return Outcome::Waits(Box::new(self), Reason::Time(A_MOMENT))
            }
            Verdict::Later => return Outcome::Done(Err(libc::EAGAIN)),
            Verdict::No(error) => return Outcome::Done(self.given_up(error)),
        }
        let made = if connects {
            self.connect(instead.as_deref())
        } else {
            // A message through a file is the outer process's own to send:
            // the hand opens no path.
            let hand = through.is_none().then_some(&around.hand);
            match self.send(instead.as_deref(), listener, hand) {
                Sending::Over(answer) => Outcome::Done(answer),
                Sending::Gone => Outcome::Gone,
                Sending::More => Outcome::Waits(Box::new(self), Reason::Time(Duration::ZERO)),
                Sending::NoTurn => Outcome::Waits(Box::new(self), Reason::Time(A_TURN)),
                Sending::NoRoom => {
                    // A receiver that is full says nothing through the socket
                    // of whoever sends to its address.
                    let reason = if self.names_somebody() {
                        Reason::Time(A_MOMENT)
                    } else {
                        Reason::Socket
                    };
                    Outcome::Waits(Box::new(self), reason)
                }
            }
        };
        drop(through);
        made
    }

    fn names_somebody(&self) -> bool {
        matches!(&self.what, What::Send(sent) if sent.address.is_some())
    }

    /// Gives the socket its name.
    fn name_it(&self, address: &[u8], listener: BorrowedFd<'_>, around: &Around) -> Outcome {
        let place = reach::place(&self.about, address, around);
        // Where it stands is looked up first, and below it is asked whether it
        // was still that thread.
        let stand = match place {
            Place::File => match Stand::of(self.thread) {
                Ok(stand) => Some(stand),
                Err(error) => return Outcome::Done(Err(errno(error))),
            },
            _ => None,
        };
        if !sys::still_asked(listener, self.id) {
            return Outcome::Gone;
        }
        let named = match (place, stand) {
            (Place::At(address), _) => sys::name(self.socket(), &address),
            (Place::File, Some(stand)) => stand.name(self.socket(), address),
            (Place::File, None) => return Outcome::Done(Err(libc::EACCES)),
            (Place::No(error), _) => return Outcome::Done(Err(error)),
        };
        Outcome::Done(named.map(|()| 0).map_err(errno))
    }

    /// Connects, to `instead` where that is another address than the one that
    /// was written.
    fn connect(mut self, instead: Option<&[u8]>) -> Outcome {
        let What::Connect {
            address,
            on_its_way,
        } = &mut self.what
        else {
            return Outcome::Done(Err(libc::EACCES));
        };
        let address = instead.unwrap_or(address.as_slice());
        let connected = without_waiting(&self.socket, self.waits, || {
            sys::connect_to(self.socket.as_fd(), address)
        });
        let error = match connected {
            Ok(()) => return Outcome::Done(Ok(0)),
            Err(error) => errno(error),
        };
        let is_here = !self.listeners.is_empty();
        match error {
            libc::EINPROGRESS if is_here && can_go_on(self.socket.as_fd(), AT_ONCE) => {
                self.hear_how_it_went()
            }
            // Begun by this call, or by one before it that was interrupted.
            libc::EINPROGRESS | libc::EALREADY if self.waits => {
                *on_its_way = true;
                Outcome::Waits(Box::new(self), Reason::Socket)
            }
            // The line of the listener is full. The kernel asks again by
            // itself; the program is told what it is told without a box.
            libc::EINPROGRESS if is_here => {
                *on_its_way = true;
                Outcome::GoesOn(Box::new(self), error)
            }
            // The same at a socket of this machine.
            libc::EAGAIN if self.waits && self.about.domain == libc::AF_UNIX => {
                Outcome::Waits(Box::new(self), Reason::Time(A_MOMENT))
            }
            error => Outcome::Done(Err(error)),
        }
    }

    /// Of a connection that was on its way.
    fn hear_how_it_went(self) -> Outcome {
        if !can_go_on(self.socket.as_fd(), Duration::ZERO) {
            return Outcome::Waits(Box::new(self), Reason::Socket);
        }
        let went = sys::number_of(self.socket.as_fd(), libc::SOL_SOCKET, libc::SO_ERROR);
        Outcome::Done(match went {
            Ok(0) => Ok(0),
            Ok(error) => Err(error),
            Err(error) => Err(errno(error)),
        })
    }

    /// Sends what is left, to `instead` where that is another address than the
    /// one that was written.
    ///
    /// Over a socket of this machine the `hand` of the box makes the call,
    /// where there is one, so that whoever receives hears who sent
    /// (`crate::hand`). It gets what this process would have sent with: the
    /// same descriptor, the same address, the bytes that were just read.
    /// Where it does not take a message, this process sends it as ever.
    ///
    /// A message with which descriptors travel is this process's own to send
    /// and to close: closing one can hang where no signal ends it, and a
    /// process of the box that hangs so keeps the box alive (finding H1 of
    /// the review of `w-box8`). A thread that hangs here does not.
    fn send(
        &mut self,
        instead: Option<&[u8]>,
        listener: BorrowedFd<'_>,
        hand: Option<&Hand>,
    ) -> Sending {
        let is_a_stream = self.about.kind == libc::SOCK_STREAM;
        let carries = matches!(&self.what, What::Send(sent) if sent.carries);
        let hand = hand.filter(|_| self.about.domain == libc::AF_UNIX && !carries);
        // Who sends, by its number in the box. Asked before the first look
        // below at whether the call still waits: so it is the number of who
        // asked, and stays that for as long as the call waits.
        let (process, id) = (self.process, self.id);
        let sender =
            hand.and_then(|hand| hand.number_of(process).map(|sender| (hand, sender)));
        let What::Send(sent) = &mut self.what else {
            return Sending::Over(Err(libc::EACCES));
        };
        let waits = self.waits && sent.flags & libc::MSG_DONTWAIT == 0;
        // The bytes are read before the call returns, never later (finding
        // L4): the option that asks for it does not exist in a box, and
        // without it the flag says nothing.
        let all_flags = (sent.flags | libc::MSG_DONTWAIT) & !libc::MSG_ZEROCOPY;
        let began_at = sent.gone;
        loop {
            let bytes = match sys::read_from(self.thread, &sent.next_piece()) {
                Ok(bytes) => bytes,
                // What was readable before has gone, as the kernel says it.
                Err(_) if sent.gone > 0 => break,
                Err(error) => return Sending::Over(Err(errno(error))),
            };
            // Read from who asked, and not from somebody who got its number.
            if !sys::still_asked(listener, self.id) {
                return Sending::Gone;
            }
            let is_last = sent.gone + bytes.len() >= sent.whole;
            // The byte that is urgent is the last one of all.
            let flags = if is_last {
                all_flags
            } else {
                all_flags & !libc::MSG_OOB
            };
            let address = instead.or(sent.address.as_deref());
            let handed = match sender {
                Some((hand, sender)) => hand.send(&Job {
                    socket: self.socket.as_fd(),
                    bytes: &bytes,
                    flags,
                    to: address,
                    sender,
                    still_asked: &|| sys::still_asked(listener, id),
                }),
                None => Handed::NotTaken,
            };
            let went = match handed {
                Handed::Went(went) => went.map_err(io::Error::from_raw_os_error),
                Handed::NotTaken => {
                    sys::send(self.socket.as_fd(), &bytes, flags, address, &sent.beside)
                }
                Handed::Gone => return Sending::Gone,
                Handed::Busy => return Sending::NoTurn,
                // It may have gone. An error, also where a part of a stream
                // went before: told how much, the program would send the
                // rest, and this piece perhaps a second time.
                Handed::Unknown => return Sending::Over(Err(libc::ETIMEDOUT)),
            };
            match went {
                Ok(went) => {
                    sent.gone += went;
                    // What goes beside the bytes has gone with the first.
                    sent.beside.clear();
                    sent.carried.clear();
                    if sent.gone >= sent.whole || went == 0 || !is_a_stream {
                        break;
                    }
                    if sent.gone - began_at >= MOST_IN_ONE_TRY {
                        if waits {
                            return Sending::More;
                        }
                        break;
                    }
                }
                Err(error) => match errno(error) {
                    libc::EINTR => {}
                    libc::EAGAIN if waits => return Sending::NoRoom,
                    _ if sent.gone > 0 => break,
                    error => {
                        if error == libc::EPIPE && sent.flags & libc::MSG_NOSIGNAL == 0 {
                            // The signal the program would have got.
                            sys::reach(self.handle.as_fd(), libc::SIGPIPE);
                        }
                        return Sending::Over(Err(error));
                    }
                },
            }
        }
        // Something has gone: the error is never asked for.
        Sending::Over(match &self.what {
            What::Send(sent) => self.sent_so_far(sent),
            _ => Err(libc::EACCES),
        })
    }

    /// The answer to a message nobody was there to take.
    fn lost(&self) -> Result<i64, i32> {
        match &self.what {
            What::Send(sent) => self.answer_of(sent, sent.whole),
            _ => Err(libc::ECONNREFUSED),
        }
    }

    /// The answer to a call of which this much has gone.
    fn sent_so_far(&self, sent: &Sent) -> Result<i64, i32> {
        self.answer_of(sent, sent.gone)
    }

    fn answer_of(&self, sent: &Sent, gone: usize) -> Result<i64, i32> {
        let Some(counted_at) = sent.counted_at else {
            return i64::try_from(gone).map_err(|_| libc::EIO);
        };
        let count = u32::try_from(gone).unwrap_or(u32::MAX).to_ne_bytes();
        sys::write_to(self.thread, counted_at, &count).map_err(errno)?;
        Ok(1)
    }
}

/// Does `work`, a system call that would wait, with the switch of the socket
/// set that keeps it from that, and puts the switch back where the program
/// had it (`waits`). Any other switch the program changes meanwhile stays.
fn without_waiting(
    socket: &OwnedFd,
    waits: bool,
    work: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    if !waits {
        return work();
    }
    let flags = rustix::fs::fcntl_getfl(socket)?;
    rustix::fs::fcntl_setfl(socket, flags | OFlags::NONBLOCK)?;
    let done = work();
    let flags = rustix::fs::fcntl_getfl(socket)?;
    rustix::fs::fcntl_setfl(socket, flags & !OFlags::NONBLOCK)?;
    done
}

/// Whether a socket can take something, or has ended, within this time.
fn can_go_on(socket: BorrowedFd<'_>, within: Duration) -> bool {
    let until = Instant::now() + within;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        let wait = Timespec {
            tv_sec: i64::try_from(left.as_secs()).unwrap_or(0),
            tv_nsec: i64::from(left.subsec_nanos()),
        };
        let mut on = [PollFd::from_borrowed_fd(socket, PollFlags::OUT)];
        match poll(&mut on, Some(&wait)) {
            Ok(ready) => return ready > 0,
            Err(rustix::io::Errno::INTR) if !left.is_zero() => {}
            Err(_) => return false,
        }
    }
}

/// Gives a socket that is about to be connected to something Mimir let in a
/// name that says which process connects: the outer process makes the
/// connection, so the other end would see only that (`mimir_core::lineage`,
/// "vouched"). A socket that has another name already is not connected there:
/// a program could have written a name itself that says somebody else.
pub(crate) fn vouch(socket: BorrowedFd<'_>, outer: u32, process: u32) -> Result<(), i32> {
    let has = sys::own_name(socket).map_err(errno)?;
    if has.len() > 2 {
        // The name it got here before, for a connection that did not come
        // about then: a program tries again with the same socket. It says the
        // truth, whoever wrote it.
        let truth = reach::Vouched::For { outer, process };
        let is_ours = has[2] == 0 && reach::vouched_by(&has[3..]) == truth;
        return if is_ours { Ok(()) } else { Err(libc::EACCES) };
    }
    for _ in 0..NAMES_TRIED {
        let mut secret = [0_u8; 8];
        let all = rustix::rand::getrandom(&mut secret, rustix::rand::GetRandomFlags::empty());
        if all != Ok(secret.len()) {
            return Err(libc::EACCES);
        }
        let name = reach::vouching_name(outer, process, u64::from_ne_bytes(secret));
        match sys::name(socket, &name) {
            Ok(()) => return Ok(()),
            Err(error) if error.raw_os_error() == Some(libc::EADDRINUSE) => {}
            Err(_) => return Err(libc::EACCES),
        }
    }
    Err(libc::EACCES)
}

/// What is answered to a call of a thread because of the signals that have
/// come for it, by what the system says of it (`/proc/<thread>/status`).
/// `None`: it waits on. `is_timed`: the program has said how long it waits.
///
/// Where the process has one thread, that one gets every signal, and the call
/// ends as the kernel would end it ([`AS_THE_KERNEL_WOULD`]): `Ctrl-Z` stops
/// the program, a function of its own for a signal runs, and then the call
/// goes on. With a time set it is `EINTR` (`signal(7)`). In a process with
/// several threads nobody can say from here which one gets a signal, and one
/// that got none would see the kernel's own number: there a call ends only by
/// the signals somebody sends to end it.
pub(crate) fn interruption_in(status: &str, is_timed: bool) -> Option<i32> {
    let set = |word: &str| u64::from_str_radix(said_in(status, word)?, 16).ok();
    let come = (set("SigPnd:")? | set("ShdPnd:")?) & !set("SigBlk:")?;
    let ends = ENDS_A_CALL
        .iter()
        .fold(0_u64, |all, signal| all | (1 << (signal - 1)));
    let is_alone = said_in(status, "Threads:") == Some("1");
    match (come != 0, is_alone) {
        (true, true) if is_timed => Some(libc::EINTR),
        (true, true) => Some(AS_THE_KERNEL_WOULD),
        (true, false) if come & ends != 0 => Some(libc::EINTR),
        _ => None,
    }
}

#[cfg(test)]
#[path = "calls_tests.rs"]
mod tests;
