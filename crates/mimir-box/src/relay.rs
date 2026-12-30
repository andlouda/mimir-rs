//! Carries bytes, sizes and signals between the terminal of the pane and the
//! one inside the box.
//!
//! The bytes are not looked at. The terminal of the pane is raw while this
//! runs, so everything a terminal does (echo, lines, `Ctrl-C`, `\r\n`) is done
//! once, by the one inside, with the settings the outer one had.
//!
//! One loop over `poll`, no thread and no runtime: a process with a second
//! thread cannot leave its namespaces.

use std::io;
use std::os::fd::OwnedFd;
use std::process::{Child, ExitStatus};
use std::time::{Duration, Instant};

use rustix::event::{poll, PollFd, PollFlags, Timespec};
use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;
use rustix::process::{kill_process, Pid, Signal};
use rustix::termios::{tcgetattr, tcgetwinsize, tcsetattr, tcsetwinsize, OptionalActions, Termios};

use crate::sys::Signals;

/// The most bytes on their way in one direction. Nothing more is read until
/// they are written: whoever writes faster than the other side reads waits,
/// as at any terminal.
const MOST_ON_THE_WAY: usize = 64 << 10;
/// How long what the program wrote last is offered to a terminal that takes
/// nothing, once the program has ended.
const LAST_WORDS: Duration = Duration::from_secs(2);
/// How long the program has to end once the terminal of its pane is gone. Less
/// than whoever closed the pane gives this process (two seconds in Mimir's
/// core): it still has to remove the box's own `/tmp` (finding N7).
const AFTER_THE_TERMINAL: Duration = Duration::from_secs(1);

/// The terminal of the pane, as this process was started in it.
pub(crate) struct Outer {
    terminal: OwnedFd,
    /// How it was set, for the terminal inside and for the end.
    before: Termios,
}

impl Outer {
    /// The terminal at the standard input. Opened anew: that it does not
    /// wait is then a matter of this descriptor alone, and not of every
    /// process that shares the one we were given.
    pub(crate) fn of_this_process() -> io::Result<Self> {
        let given = io::stdin();
        let before = tcgetattr(&given)?;
        let terminal = rustix::fs::open(
            "/proc/self/fd/0",
            OFlags::RDWR | OFlags::NOCTTY | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        Ok(Self { terminal, before })
    }

    /// Gives the terminal inside the settings and the size of this one.
    pub(crate) fn shape(&self, inside: &OwnedFd) -> io::Result<()> {
        tcsetattr(inside, OptionalActions::Now, &self.before)?;
        tcsetwinsize(inside, tcgetwinsize(&self.terminal)?)?;
        Ok(())
    }

    /// Lets every byte through as it is.
    fn make_raw(&self) -> io::Result<()> {
        let mut raw = self.before.clone();
        raw.make_raw();
        tcsetattr(&self.terminal, OptionalActions::Now, &raw)?;
        Ok(())
    }
}

impl Drop for Outer {
    fn drop(&mut self) {
        // One that is gone needs nothing.
        let _ = tcsetattr(&self.terminal, OptionalActions::Now, &self.before);
    }
}

/// Bytes that were read and not yet written.
#[derive(Default)]
struct OnTheWay {
    bytes: Vec<u8>,
    written: usize,
}

/// What came of a try at one side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    /// It goes on.
    Open,
    /// Nobody is there any more.
    Gone,
}

impl OnTheWay {
    fn is_empty(&self) -> bool {
        self.written == self.bytes.len()
    }

    /// Reads what is there, if everything read before was written.
    fn fill(&mut self, from: &OwnedFd) -> io::Result<Side> {
        if !self.is_empty() {
            return Ok(Side::Open);
        }
        self.written = 0;
        self.bytes.resize(MOST_ON_THE_WAY, 0);
        let read = rustix::io::read(from, self.bytes.as_mut_slice());
        self.bytes.truncate(*read.as_ref().unwrap_or(&0));
        match read {
            Ok(0) | Err(Errno::IO) => Ok(Side::Gone),
            Ok(_) | Err(Errno::AGAIN | Errno::INTR) => Ok(Side::Open),
            Err(error) => Err(error.into()),
        }
    }

    /// Writes what the other side takes now.
    fn drain(&mut self, to: &OwnedFd) -> io::Result<Side> {
        while !self.is_empty() {
            match rustix::io::write(to, &self.bytes[self.written..]) {
                Ok(written) => self.written += written,
                Err(Errno::AGAIN) => return Ok(Side::Open),
                Err(Errno::INTR) => {}
                Err(Errno::IO) => {
                    self.written = self.bytes.len();
                    return Ok(Side::Gone);
                }
                Err(error) => return Err(error.into()),
            }
        }
        Ok(Side::Open)
    }
}

/// Waits until a signal has come.
pub(crate) fn wait_for(signals: &Signals) -> io::Result<()> {
    wait(&mut [PollFd::new(signals, PollFlags::IN)], None)
}

fn wait(on: &mut [PollFd<'_>], at_most: Option<Duration>) -> io::Result<()> {
    let at_most = at_most.map(|time| Timespec {
        tv_sec: i64::try_from(time.as_secs()).unwrap_or(i64::MAX),
        tv_nsec: i64::from(time.subsec_nanos()),
    });
    match poll(on, at_most.as_ref()) {
        Ok(_) | Err(Errno::INTR) => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// Carries everything between the two terminals until the first process
/// inside has ended, and says how. `inside` is this process's end of the
/// terminal in the box.
///
/// When the terminal of the pane goes, the one inside goes: the program
/// hears it as at any terminal (`SIGHUP`) and gets [`AFTER_THE_TERMINAL`].
/// Then the box ends, whatever the program does with the signal: a program
/// that went on without its pane would be one nobody can place any more
/// (finding A8 of the review of 30 December 2026).
pub(crate) fn between(
    outer: &Outer,
    inside: OwnedFd,
    signals: &Signals,
    child: &mut Child,
) -> io::Result<ExitStatus> {
    outer.make_raw()?;
    let first = i32::try_from(child.id()).ok().and_then(Pid::from_raw);
    let mut inside = Some(inside);
    let mut outer_is_there = true;
    let mut ends_at = None;
    let mut typed = OnTheWay::default();
    let mut shown = OnTheWay::default();
    let ended = loop {
        while let Some(signal) = signals.next()? {
            match Signal::from_named_raw(signal) {
                Some(Signal::CHILD) | None => {}
                Some(Signal::WINCH) => {
                    if let Some(inside) = &inside {
                        // The kernel tells the program. A terminal that is
                        // gone has no size.
                        let _ = tcgetwinsize(&outer.terminal)
                            .and_then(|size| tcsetwinsize(inside, size));
                    }
                }
                Some(other) => {
                    if let Some(first) = first {
                        let _ = kill_process(first, other);
                    }
                    // The pane is closed, also where its terminal still
                    // stands for a moment.
                    outer_is_there &= other != Signal::HUP;
                }
            }
        }
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if !outer_is_there {
            inside = None;
            let until = *ends_at.get_or_insert_with(|| Instant::now() + AFTER_THE_TERMINAL);
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                // Process 1 of the box: the kernel ends everything in it.
                child.kill()?;
                break child.wait()?;
            }
            wait(&mut [PollFd::new(signals, PollFlags::IN)], Some(left))?;
            continue;
        }
        let Some(terminal) = &inside else {
            return Err(io::ErrorKind::BrokenPipe.into());
        };
        let wants = |read: bool, write: bool| {
            let mut flags = PollFlags::empty();
            flags.set(PollFlags::IN, read);
            flags.set(PollFlags::OUT, write);
            flags
        };
        let mut on = [
            PollFd::new(signals, PollFlags::IN),
            PollFd::new(
                &outer.terminal,
                wants(typed.is_empty(), !shown.is_empty()),
            ),
            PollFd::new(terminal, wants(shown.is_empty(), !typed.is_empty())),
        ];
        wait(&mut on, None)?;
        let [_, at_outer, at_inside] = on.map(|one| one.revents());
        let hung_up = PollFlags::HUP | PollFlags::ERR;
        if at_inside.intersects(PollFlags::OUT) {
            typed.drain(terminal)?;
        }
        if at_outer.intersects(PollFlags::OUT) && shown.drain(&outer.terminal)? == Side::Gone {
            outer_is_there = false;
        }
        // A terminal that has gone says so in every round, also while what was
        // typed before still waits for the program.
        if at_outer.intersects(hung_up)
            || (at_outer.intersects(PollFlags::IN)
                && typed.fill(&outer.terminal)? == Side::Gone)
        {
            outer_is_there = false;
        }
        if at_inside.intersects(PollFlags::IN | hung_up) && shown.is_empty() {
            // Gone here means that nobody inside has the terminal open at
            // this moment; whether the box has ended is asked of the child.
            if shown.fill(terminal)? == Side::Gone {
                wait_a_moment(signals)?;
            }
        }
        // At once, without another round: what was typed is there a moment
        // earlier.
        typed.drain(terminal)?;
        if shown.drain(&outer.terminal)? == Side::Gone {
            outer_is_there = false;
        }
    };
    if let (Some(terminal), true) = (&inside, outer_is_there) {
        last_words(&outer.terminal, terminal, shown);
    }
    Ok(ended)
}

/// The terminal inside says at once and again and again that nobody has it
/// open. The next look is after a signal, or after a moment.
fn wait_a_moment(signals: &Signals) -> io::Result<()> {
    let moment = Some(Duration::from_millis(20));
    wait(&mut [PollFd::new(signals, PollFlags::IN)], moment)
}

/// What the program wrote before it ended is still in the terminal inside:
/// it is carried over to its end. A failure ends it; the code of the program
/// is known already.
fn last_words(outer: &OwnedFd, inside: &OwnedFd, mut shown: OnTheWay) {
    let until = Instant::now() + LAST_WORDS;
    let mut inside_is_there = true;
    while inside_is_there || !shown.is_empty() {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        if shown.is_empty() {
            // Every process inside has ended: once everything is read, the
            // terminal says that nobody is there.
            match shown.fill(inside) {
                Ok(Side::Open) => {}
                Ok(Side::Gone) => inside_is_there = false,
                Err(_) => return,
            }
        }
        match shown.drain(outer) {
            Ok(Side::Open) => {}
            Ok(Side::Gone) | Err(_) => return,
        }
        let waited = if shown.is_empty() {
            if !inside_is_there {
                return;
            }
            wait(&mut [PollFd::new(inside, PollFlags::IN)], Some(left))
        } else {
            wait(&mut [PollFd::new(outer, PollFlags::OUT)], Some(left))
        };
        if waited.is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two ends of something that carries bytes and does not wait.
    fn pair() -> (OwnedFd, OwnedFd) {
        let (read, write) =
            rustix::pipe::pipe_with(rustix::pipe::PipeFlags::NONBLOCK).expect("a pipe");
        (read, write)
    }

    /// Fails if a byte is changed or lost where one side takes less than the
    /// other gives: a pipe takes 64 KiB, and this writes more.
    #[test]
    fn every_byte_goes_over_unchanged_also_past_a_side_that_is_full() {
        let sent: Vec<u8> = (0..200_000_u32).map(|n| (n % 251) as u8).collect();
        let (source, into_source) = pair();
        let (out, target) = pair();
        let mut left = sent.as_slice();
        let mut way = OnTheWay::default();
        let mut got = Vec::new();
        while got.len() < sent.len() {
            if !left.is_empty() {
                match rustix::io::write(&into_source, left) {
                    Ok(written) => left = &left[written..],
                    Err(Errno::AGAIN) => {}
                    Err(error) => panic!("{error}"),
                }
            }
            assert_eq!(way.fill(&source).expect("reads"), Side::Open);
            assert_eq!(way.drain(&target).expect("writes"), Side::Open);
            let mut some = [0_u8; 1000];
            if let Ok(read) = rustix::io::read(&out, &mut some) {
                got.extend_from_slice(&some[..read]);
            }
        }
        assert!(got == sent, "the bytes are not the same");
    }

    /// Fails if a side that is gone is asked again and again.
    #[test]
    fn a_side_that_is_gone_is_told_from_one_that_has_nothing_yet() {
        let (source, into_source) = pair();
        let mut way = OnTheWay::default();
        assert_eq!(way.fill(&source).expect("nothing yet"), Side::Open);
        drop(into_source);
        assert_eq!(way.fill(&source).expect("gone"), Side::Gone);
    }
}
