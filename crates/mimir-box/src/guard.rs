//! The guard at the point of reach (`docs/SPEC.md`, "Die Wache am Ort des
//! Zugriffs").
//!
//! The walls hide names of files as they are when the box is made. A program
//! reaches a service at the moment it connects, and by more than names of
//! files: a name that is no file (an abstract socket), a port of this machine,
//! a socket that got another name since. So every call that names where
//! something is sent is stopped by a filter ([`crate::filter`]), and the
//! outer process is asked.
//!
//! **The outer process does the call itself** ([`crate::calls`]). What a call
//! points to lies in the memory of the program, which another thread of it
//! can change after it was looked at; a call that was let through would read
//! it again. So the address is copied once, judged ([`crate::reach`]), and the
//! call is made with the copy on a second descriptor of the same socket. The
//! program gets the result. Nothing is ever let through after a look at
//! memory.
//!
//! **No call holds up another** (finding M4). One thread takes the questions
//! and does nothing that can wait. A few others ([`MOST_JUDGES`]) judge and
//! make the calls, none of which waits either: one that would is put down
//! with the first thread, which hears when it can go on, whether whoever made
//! it is still there, and whether a signal came that ends it. A thread that
//! hangs all the same (a file on a disk that does not answer, memory that is
//! never there) is given up after [`JUDGED_WITHIN`], and another one takes
//! its place.
//!
//! **Fail closed.** The filter is put over the first process inside before
//! the program exists and cannot be taken off. If the outer process ends,
//! every stopped call fails (`ENOSYS`) and the box ends with it. If the guard
//! ends, whatever the reason, it ends the box, and the pane says so
//! ([`Watch`]). A call the outer process cannot judge is refused.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use rustix::event::{eventfd, poll, EventfdFlags, PollFd, PollFlags, Timespec};
use rustix::process::{getrlimit, setrlimit, Resource, Rlimit};

use crate::calls::{Call, Outcome, Reason};
use crate::filter::filter;
use crate::reach::Around;
use crate::sys::{self, Asked};

/// The variable in which the first process inside finds the numbers of the
/// two descriptors it hands the guard over with. Its program never sees it.
pub(crate) const HANDED: &str = "MIMIR_BOX_GUARD";
/// How long the outer process waits for the first one inside to say that the
/// filter is on.
const HANDING_OVER: Duration = Duration::from_secs(10);

/// The most threads that judge at once.
const MOST_JUDGES: usize = 16;
/// How long one of them has for one try at a call. Nothing in it waits, so
/// one that needs longer hangs. Its call fails with "timed out".
const JUDGED_WITHIN: Duration = Duration::from_secs(5);
/// How many may hang before no name of a file is opened any more: each such
/// call then fails at once with "timed out".
const MOST_HANGING_AT_FILES: usize = 16;
/// How many may hang at all. No ordinary program gets here; the box ends.
const MOST_HANGING: usize = 64;
/// How many calls may wait at once. One more fails with "try again".
const MOST_WAITING: usize = 512;
/// How often it is asked of a call that waits whether whoever made it is
/// still there, and of the threads whether one hangs.
const ROUND: Duration = Duration::from_millis(100);
/// How long the socket of a call that waits is left alone first: one that
/// says it can go on and cannot is not asked again without a pause.
const A_BREATH: Duration = Duration::from_millis(1);
/// How long a thread that judges stays when there is nothing to do.
const IDLES_FOR: Duration = Duration::from_secs(10);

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

/// The guard was taken, and the first process inside still waits: nothing
/// runs in the box before [`Taken::go_on`].
pub(crate) struct Taken {
    listener: OwnedFd,
    first: OwnedFd,
    go: OwnedFd,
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
    /// number `first` here.
    pub(crate) fn take(self, first: u32) -> io::Result<Taken> {
        let wait = timespec(HANDING_OVER);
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
        let first = sys::handle_of(first)?;
        let listener = sys::descriptor_of(first.as_fd(), number)?;
        Ok(Taken {
            listener,
            first,
            go: self.go,
        })
    }
}

/// The guard while its box runs.
pub(crate) struct Watch(Arc<Mutex<Option<io::Error>>>);

impl Watch {
    /// Why the guard ended the box, if it did.
    pub(crate) fn failed(&self) -> Option<io::Error> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

impl Taken {
    /// Starts to answer, and lets the first process inside go on. `around`
    /// was asked while it stood still: so it says how things were before any
    /// program of the box ran.
    pub(crate) fn go_on(self, around: Around) -> io::Result<Watch> {
        let as_many_as_allowed = getrlimit(Resource::Nofile);
        // A call that waits holds descriptors. What cannot be raised stays:
        // then a call fails with the error the system has for it. The box has
        // its own limit already: it was started before.
        let _ = setrlimit(
            Resource::Nofile,
            Rlimit {
                current: as_many_as_allowed.maximum,
                maximum: as_many_as_allowed.maximum,
            },
        );
        let guard = Arc::new(Guard {
            listener: self.listener,
            around,
            wake: eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?,
            desk: Mutex::default(),
            work: Condvar::new(),
        });
        let failed = Arc::new(Mutex::new(None));
        let watch = Watch(Arc::clone(&failed));
        let first = self.first;
        std::thread::Builder::new()
            .name("guard".to_owned())
            .spawn(move || {
                let ended = catch_unwind(AssertUnwindSafe(|| guard.stand()))
                    .unwrap_or_else(|_| Err(io::Error::other("the guard broke off")));
                if let Err(error) = ended {
                    *failed.lock().unwrap_or_else(PoisonError::into_inner) = Some(error);
                }
                // No box without its guard. Where nobody is left in the box
                // this does nothing.
                sys::reach(first.as_fd(), libc::SIGKILL);
            })?;
        std::fs::File::from(self.go).write_all(&[1])?;
        Ok(watch)
    }
}

/// Something for a thread that judges.
enum Question {
    New(Asked),
    /// One that waited and may go on.
    Again(Box<Call>),
}

impl Question {
    fn id(&self) -> u64 {
        match self {
            Self::New(asked) => asked.id,
            Self::Again(call) => call.id,
        }
    }
}

/// A thread at work.
struct Busy {
    /// Which piece of work it is: another one each time.
    work: u64,
    /// The call it is for.
    id: u64,
    since: Instant,
}

/// A call that waits.
struct Waiting {
    call: Box<Call>,
    /// Whether its socket says when it can go on.
    by_socket: bool,
    /// Not before.
    from: Instant,
}

/// What the threads share. Held for a moment only: nobody makes a system
/// call for a program while it is held.
#[derive(Default)]
struct Desk {
    questions: VecDeque<Question>,
    /// Threads that judge, without those that were given up; how many of them
    /// have nothing to do; and those at work.
    judges: usize,
    idle: usize,
    busy: Vec<Busy>,
    next_work: u64,
    /// Threads that were given up and hang still.
    hanging: usize,
    /// Calls that began to wait since the first thread looked last, and how
    /// many wait altogether.
    new_waiting: Vec<Waiting>,
    waiting: usize,
}

struct Guard {
    listener: OwnedFd,
    around: Around,
    /// Wakes the first thread.
    wake: OwnedFd,
    desk: Mutex<Desk>,
    /// Wakes a thread that judges.
    work: Condvar,
}

impl Guard {
    fn desk(&self) -> MutexGuard<'_, Desk> {
        self.desk.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn answer(&self, id: u64, result: Result<i64, i32>) {
        // Whoever asked may be gone; then there is nobody to tell.
        let _ = sys::answer(self.listener.as_fd(), id, result);
    }

    /// The first thread: takes questions and hands them on, until nobody is
    /// left in the box. An error is one the guard cannot go on with.
    fn stand(self: &Arc<Self>) -> io::Result<()> {
        let mut waiting: Vec<Waiting> = Vec::new();
        let mut looked = Instant::now();
        loop {
            let (is_working, new) = {
                let mut desk = self.desk();
                let is_working = !desk.busy.is_empty() || !desk.questions.is_empty();
                (is_working, std::mem::take(&mut desk.new_waiting))
            };
            waiting.extend(new);
            if looked.elapsed() >= ROUND {
                looked = Instant::now();
                self.let_go(&mut waiting);
                self.give_up_who_hangs()?;
            }
            let now = Instant::now();
            let at_most = if waiting.is_empty() && !is_working {
                None
            } else {
                // One that may be asked of its socket already is heard by
                // the wait itself.
                let next = waiting
                    .iter()
                    .filter(|one| !one.by_socket || one.from > now)
                    .map(|one| one.from.saturating_duration_since(now))
                    .min();
                Some(timespec(next.map_or(ROUND, |next| next.min(ROUND))))
            };
            let mut on = vec![
                PollFd::new(&self.listener, PollFlags::IN),
                PollFd::new(&self.wake, PollFlags::IN),
            ];
            let by_socket: Vec<usize> = (0..waiting.len())
                .filter(|at| waiting[*at].by_socket && waiting[*at].from <= now)
                .collect();
            for at in &by_socket {
                let socket = waiting[*at].call.socket();
                on.push(PollFd::from_borrowed_fd(socket, PollFlags::OUT));
            }
            match poll(&mut on, at_most.as_ref()) {
                Ok(_) | Err(rustix::io::Errno::INTR) => {}
                Err(error) => return Err(error.into()),
            }
            let said: Vec<PollFlags> = on.iter().map(PollFd::revents).collect();
            drop(on);
            if !said[1].is_empty() {
                // Only that it was woken counts.
                let _ = rustix::io::read(&self.wake, &mut [0_u8; 8]);
            }
            let now = Instant::now();
            let ready: Vec<usize> = (0..waiting.len())
                .filter(|at| {
                    let place = by_socket.iter().position(|one| one == at);
                    match place {
                        Some(place) => !said[2 + place].is_empty(),
                        None => !waiting[*at].by_socket && waiting[*at].from <= now,
                    }
                })
                .collect();
            // From the end, so that the places before it stay.
            for at in ready.into_iter().rev() {
                let one = waiting.swap_remove(at);
                self.desk().waiting -= 1;
                self.hand_on(Question::Again(one.call));
            }
            if said[0].contains(PollFlags::IN) {
                match sys::next_asked(self.listener.as_fd()) {
                    Ok(asked) => self.hand_on(Question::New(asked)),
                    // The call was given up before it was taken.
                    Err(error)
                        if error.raw_os_error() == Some(libc::ENOENT)
                            || error.kind() == io::ErrorKind::Interrupted => {}
                    Err(error) => return Err(error),
                }
            } else if !said[0].is_empty() {
                // Nobody is left under the filter.
                return Ok(());
            }
        }
    }

    /// Looks at every call that waits: whether whoever made it is still
    /// there, wants to end it, or has waited as long as it said.
    fn let_go(&self, waiting: &mut Vec<Waiting>) {
        let now = Instant::now();
        let mut at = 0;
        while at < waiting.len() {
            let call = &waiting[at].call;
            let id = call.id;
            let is_there = sys::still_asked(self.listener.as_fd(), id);
            let is_over = call.until().is_some_and(|until| until <= now);
            if is_there && !is_over && !call.is_interrupted() {
                at += 1;
                continue;
            }
            let call = waiting.swap_remove(at).call;
            self.desk().waiting -= 1;
            // Of one that is gone the socket is closed here with it: the
            // other end sees that nobody is there any more.
            if is_there {
                let answer = if is_over {
                    call.out_of_time()
                } else {
                    call.given_up(libc::EINTR)
                };
                self.answer(id, answer);
            }
        }
    }

    /// Gives up the threads that hang: whoever waits for one is told, and
    /// another one takes its place.
    fn give_up_who_hangs(self: &Arc<Self>) -> io::Result<()> {
        let (late, hanging) = {
            let mut desk = self.desk();
            let mut late: Vec<u64> = Vec::new();
            desk.busy.retain(|one| {
                let is_late = one.since.elapsed() >= JUDGED_WITHIN;
                if is_late {
                    late.push(one.id);
                }
                !is_late
            });
            desk.judges -= late.len();
            desk.hanging += late.len();
            (late, desk.hanging)
        };
        for id in late {
            self.answer(id, Err(libc::ETIMEDOUT));
        }
        if hanging > MOST_HANGING {
            return Err(io::Error::other("too many calls hang"));
        }
        self.see_that_somebody_judges();
        Ok(())
    }

    fn hand_on(self: &Arc<Self>, question: Question) {
        self.desk().questions.push_back(question);
        self.see_that_somebody_judges();
        self.work.notify_one();
    }

    /// Starts another thread where there is more to do than there are threads
    /// with nothing to do.
    fn see_that_somebody_judges(self: &Arc<Self>) {
        let mut desk = self.desk();
        if desk.questions.len() <= desk.idle || desk.judges >= MOST_JUDGES {
            return;
        }
        let guard = Arc::clone(self);
        let started = std::thread::Builder::new()
            .name("guard judges".to_owned())
            .spawn(move || guard.judge());
        if started.is_ok() {
            desk.judges += 1;
            return;
        }
        if desk.judges > 0 {
            return;
        }
        // Nobody is there and nobody comes: better an answer than none.
        let left = std::mem::take(&mut desk.questions);
        drop(desk);
        for question in left {
            self.answer(question.id(), Err(libc::EAGAIN));
        }
    }

    /// A thread that judges: one question after the other, until there is
    /// nothing to do for a while or it was given up.
    fn judge(&self) {
        while let Some((work, question)) = self.next_question() {
            let id = question.id();
            // Nothing a program says should break this off. If it does, the
            // one call is refused, and the others go on.
            let outcome = catch_unwind(AssertUnwindSafe(|| self.look_at(question)))
                .unwrap_or(Outcome::Done(Err(libc::EACCES)));
            if !self.put_down(work, id, outcome) {
                return;
            }
        }
    }

    fn next_question(&self) -> Option<(u64, Question)> {
        let mut desk = self.desk();
        loop {
            if let Some(question) = desk.questions.pop_front() {
                let work = desk.next_work;
                desk.next_work += 1;
                desk.busy.push(Busy {
                    work,
                    id: question.id(),
                    since: Instant::now(),
                });
                return Some((work, question));
            }
            desk.idle += 1;
            let waited = self.work.wait_timeout(desk, IDLES_FOR);
            let (back, how) = waited.unwrap_or_else(PoisonError::into_inner);
            desk = back;
            desk.idle -= 1;
            if how.timed_out() && desk.questions.is_empty() {
                desk.judges -= 1;
                return None;
            }
        }
    }

    fn look_at(&self, question: Question) -> Outcome {
        let listener = self.listener.as_fd();
        let call = match question {
            Question::Again(call) => *call,
            Question::New(asked) => match Call::read(listener, &asked) {
                Ok(Some(call)) => call,
                Ok(None) => return Outcome::Gone,
                Err(error) => return Outcome::Done(Err(error)),
            },
        };
        if call.names_a_file() && self.desk().hanging >= MOST_HANGING_AT_FILES {
            return Outcome::Done(call.given_up(libc::ETIMEDOUT));
        }
        call.attempt(listener, &self.around)
    }

    /// Takes what came of a question. False for a thread that was given up:
    /// whoever asked was told so, and another one is there in its place.
    fn put_down(&self, work: u64, id: u64, outcome: Outcome) -> bool {
        let mut desk = self.desk();
        let Some(at) = desk.busy.iter().position(|one| one.work == work) else {
            desk.hanging = desk.hanging.saturating_sub(1);
            return false;
        };
        desk.busy.swap_remove(at);
        let answer = match outcome {
            Outcome::Gone => return true,
            Outcome::Done(answer) => answer,
            Outcome::Waits(call, _) if desk.waiting >= MOST_WAITING => {
                drop(desk);
                self.answer(id, call.given_up(libc::EAGAIN));
                return true;
            }
            Outcome::Waits(call, reason) => {
                let (by_socket, pause) = match reason {
                    Reason::Socket => (true, A_BREATH),
                    Reason::Time(pause) => (false, pause),
                };
                desk.waiting += 1;
                desk.new_waiting.push(Waiting {
                    call,
                    by_socket,
                    from: Instant::now() + pause,
                });
                drop(desk);
                // A counter that is full has woken it already.
                let _ = rustix::io::write(&self.wake, &1_u64.to_ne_bytes());
                return true;
            }
        };
        drop(desk);
        self.answer(id, answer);
        true
    }
}

fn timespec(time: Duration) -> Timespec {
    Timespec {
        tv_sec: i64::try_from(time.as_secs()).unwrap_or(i64::MAX),
        tv_nsec: i64::from(time.subsec_nanos()),
    }
}

#[cfg(test)]
#[path = "guard_tests.rs"]
mod tests;
