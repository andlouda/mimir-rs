//! The box a pane runs in (`docs/SPEC.md`, "Laufzeit eines Panes"): what
//! `mimir box` does once it has read its arguments.
//!
//! Three processes. The **outer** one is what tmux or Mimir started as the
//! program of the pane ([`run`]): it builds the walls ([`walls`]) and then
//! carries bytes, sizes and signals between the terminal of the pane and one
//! inside ([`relay`]). The **first one inside** ([`first_inside`]) is process
//! 1 of the box: it starts the program, collects what is orphaned to it and
//! hands the exit code on. The **program** has the terminal inside and no
//! right over the box.
//!
//! The first one inside is a process of its own because the kernel does not
//! deliver a signal to process 1 that it has no handler for: `Ctrl-C` would
//! do nothing to a program that is process 1 itself. And a program that is
//! not made for it does not collect orphans.
//!
//! Every step fails closed: [`Refused`] says which one, and no program was
//! started. There is no way from here to a program without a box.
//!
//! The walls hide files. What a program reaches at the moment it connects
//! (a name that is no file, a port of this machine, a socket under a name it
//! got later) is the guard's ([`guard`]): a filter over the first process
//! inside and everything below it ([`filter`]), answered by the outer
//! process, which judges ([`reach`], [`ports`], [`files`], [`members`]) and
//! makes the call itself ([`calls`], with [`message`] and [`binds`]). A
//! message over a socket of this machine it has sent by a thread of the first
//! process inside, so that whoever receives hears who sent ([`hand`]).
//!
//! This crate knows no path of Mimir's and no text for the user: which places
//! are hidden is the caller's to say ([`Plan`]), and so is the sentence.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::PathBuf;
use std::process::{Command, ExitStatus, Stdio};

use rustix::pipe::PipeFlags;
use rustix::process::{DumpableBehavior, Pid, Signal, WaitOptions};

mod binds;
mod calls;
mod files;
mod filter;
mod guard;
mod hand;
mod left_behind;
mod members;
mod message;
mod other_ways;
mod plan;
mod ports;
mod reach;
mod relay;
mod sys;
mod walls;

pub use left_behind::remove_left_in;
pub use plan::{Hide, LetIn, Named, Own, Plan};
pub use reach::{vouched_by, vouching_name, Vouched};
pub use walls::FRESH;

/// The exit code of a box that was not made.
pub const NOT_MADE: u8 = 125;
/// The exit code where the program is there and cannot be run, as a shell
/// has it.
const CANNOT_RUN: u8 = 126;
/// The exit code where there is no such program, as a shell has it.
const NO_PROGRAM: u8 = 127;

/// The signals that are handed on to the program.
const HANDED_ON: [Signal; 6] = [
    Signal::HUP,
    Signal::INT,
    Signal::QUIT,
    Signal::TERM,
    Signal::USR1,
    Signal::USR2,
];

/// A step on the way to a program in its box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// The box was not started in a terminal.
    Outside,
    /// The namespaces of its own.
    Namespaces,
    /// The numbers of the user and the group in them.
    Numbers,
    /// Mounts of its own.
    Mounts,
    /// One of the places that are to be hidden.
    Hide,
    /// The terminals of its own.
    Terminal,
    /// The `/proc` of its own.
    Proc,
    /// The first process inside.
    Start,
    /// The program of the pane.
    Program,
    /// The user is root, for whom there are no walls.
    Root,
    /// One of the places that are to be hidden lies where the user can have
    /// a copy of everything made (a snapshot), which no cover lies on.
    Snapshot,
    /// The system did not say which sockets there are.
    Search,
    /// The guard over what a program reaches: the kernel is too old for it
    /// (before 5.19), forbids it, or the first process inside did not hand
    /// it over.
    Guard,
    /// The guard ended while the box ran, and the box with it.
    Unguarded,
}

impl Step {
    /// Every step.
    pub const ALL: [Self; 14] = [
        Self::Unguarded,
        Self::Guard,
        Self::Search,
        Self::Snapshot,
        Self::Root,
        Self::Outside,
        Self::Namespaces,
        Self::Numbers,
        Self::Mounts,
        Self::Hide,
        Self::Terminal,
        Self::Proc,
        Self::Start,
        Self::Program,
    ];

    /// The word for it, for whoever reads what a box that was tried said.
    pub fn word(self) -> &'static str {
        match self {
            Self::Outside => "outside",
            Self::Namespaces => "namespaces",
            Self::Numbers => "numbers",
            Self::Mounts => "mounts",
            Self::Hide => "hide",
            Self::Terminal => "terminal",
            Self::Proc => "proc",
            Self::Start => "start",
            Self::Program => "program",
            Self::Root => "root",
            Self::Snapshot => "snapshot",
            Self::Search => "search",
            Self::Guard => "guard",
            Self::Unguarded => "unguarded",
        }
    }

    /// The step of a word.
    pub fn of_word(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|step| step.word() == word)
    }

    fn number(self) -> u8 {
        self as u8
    }

    fn of_number(number: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|step| step.number() == number)
    }
}

/// A box that was not made, or a program that was not started in it.
#[derive(Debug)]
pub struct Refused {
    pub step: Step,
    pub error: io::Error,
    /// The place, where one could not be hidden.
    pub path: Option<PathBuf>,
}

impl Refused {
    pub(crate) fn at(step: Step, error: io::Error) -> Self {
        Self {
            step,
            error,
            path: None,
        }
    }

    /// The exit code that says it.
    pub fn code(&self) -> u8 {
        match (self.step, self.error.kind()) {
            (Step::Program, io::ErrorKind::NotFound) => NO_PROGRAM,
            (Step::Program, _) => CANNOT_RUN,
            _ => NOT_MADE,
        }
    }
}

/// What a box is made for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    /// What is put in the place of what is outside.
    pub plan: Plan,
    /// The variables that lead to them.
    pub forget: Vec<OsString>,
    /// The words that make this program the first process inside: what comes
    /// behind them is the directory to start in, then the program.
    pub first: Vec<OsString>,
    /// The program and its arguments.
    pub program: Vec<OsString>,
}

/// Builds the box and runs the program of `job` in it, until it ends. The
/// exit code is the program's, or 128 and the number of the signal that
/// ended it.
///
/// Called by a process with one thread, before anything else has run in it.
pub fn run(job: &Job) -> Result<u8, Refused> {
    sys::hand_on_no_descriptor().map_err(|error| Refused::at(Step::Outside, error))?;
    let directory = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let outer =
        relay::Outer::of_this_process().map_err(|error| Refused::at(Step::Outside, error))?;
    let built = walls::build(&job.plan)?;
    // Removed at the end of this function, once the box is gone.
    let _fresh = built.fresh;
    // Held back from here on: a change of size between the look below and
    // the first round of the relay is seen by the relay.
    let mut heard = HANDED_ON.to_vec();
    heard.extend([Signal::CHILD, Signal::WINCH]);
    let signals = sys::Signals::instead_of_handlers(&heard)
        .map_err(|error| Refused::at(Step::Terminal, error))?;
    outer
        .shape(&built.theirs)
        .map_err(|error| Refused::at(Step::Terminal, error))?;
    let (mut child, watch) = start_inside(job, &directory, built.theirs, built.laid)?;
    let ended = relay::between(&outer, built.ours, &signals, &mut child);
    if ended.is_err() {
        // Without the relay the box has no terminal: it ends with it.
        let _ = child.kill();
        let _ = child.wait();
    }
    if let Some(error) = watch.failed() {
        return Err(Refused::at(Step::Unguarded, error));
    }
    ended
        .map(code_of)
        .map_err(|error| Refused::at(Step::Start, error))
}

/// Builds a box with these places hidden and ends it again, to know whether
/// this machine can. `first` as in [`Job::first`], for a program that ends
/// at once and well.
pub fn try_out(job: &Job) -> Result<(), Refused> {
    sys::hand_on_no_descriptor().map_err(|error| Refused::at(Step::Outside, error))?;
    let built = walls::build(&job.plan)?;
    let _fresh = built.fresh;
    let (mut child, watch) = start_inside(job, &PathBuf::from("/"), built.theirs, built.laid)?;
    let ended = child
        .wait()
        .map_err(|error| Refused::at(Step::Start, error))?;
    if let Some(error) = watch.failed() {
        return Err(Refused::at(Step::Unguarded, error));
    }
    if ended.success() {
        Ok(())
    } else {
        Err(Refused::at(
            Step::Start,
            io::Error::other("the first process inside did not end well"),
        ))
    }
}

/// Starts the first process inside, with `theirs` as its terminal, and the
/// guard over it. `laid` is what the walls have laid.
fn start_inside(
    job: &Job,
    directory: &std::path::Path,
    theirs: std::os::fd::OwnedFd,
    laid: plan::Laid,
) -> Result<(std::process::Child, guard::Watch), Refused> {
    let at = |error: io::Error| Refused::at(Step::Start, error);
    let (told, tells) = rustix::pipe::pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK)
        .map_err(|error| at(error.into()))?;
    let copy = |of: &std::os::fd::OwnedFd| of.try_clone().map(Stdio::from);
    // Out of whatever directory this was started in: it may lie under what
    // was covered, or in the `/proc` of outside, and an open directory leads
    // past every mount. The first one inside goes there again by its name.
    std::env::set_current_dir("/").map_err(at)?;
    let at_guard = |error: io::Error| Refused::at(Step::Guard, error);
    let mut hand_over = guard::HandOver::new().map_err(at_guard)?;
    let (Some(words), Some(kept)) = (hand_over.words(), hand_over.theirs.take()) else {
        return Err(at_guard(io::ErrorKind::InvalidData.into()));
    };
    // The pair through which the hand inside hears this process: who sent a
    // message is then true in the box (`hand`).
    let (hand, hears) = hand::pair().map_err(at_guard)?;
    let mut kept = Vec::from(kept);
    let mut command = Command::new("/proc/self/exe");
    command
        .env(guard::HANDED, words)
        .env(hand::HANDED, hears.as_raw_fd().to_string())
        .arg0("mimir")
        .args(&job.first)
        .arg(directory)
        .args(&job.program)
        .stdin(copy(&theirs).map_err(at)?)
        .stdout(copy(&theirs).map_err(at)?)
        .stderr(Stdio::from(theirs));
    for name in &job.forget {
        command.env_remove(name);
    }
    // The thread the guard stands on is there before the numbers are left:
    // afterwards this one can begin no other (`sys::leave_the_numbers`).
    let stem = guard::Stem::begin().map_err(at_guard)?;
    sys::leave_the_numbers().map_err(|error| Refused::at(Step::Namespaces, error))?;
    // This process's copy of the end inside goes with the command, like the
    // others: the hand then hears when the outer process is gone.
    kept.push(hears);
    let started = sys::start_first(&mut command, walls::enter, tells, kept);
    // With the command go this process's copies of the terminal inside, so
    // that its end is heard, and of the pipe.
    drop(command);
    let mut child = started.map_err(|error| {
        let mut step = [0_u8; 1];
        let step = match File::from(told).read(&mut step) {
            Ok(1) => Step::of_number(step[0]),
            _ => None,
        };
        Refused::at(step.unwrap_or(Step::Start), error)
    })?;
    // Nothing runs inside before the guard is in this process's hands: the
    // first one inside waits for it. Without it there is no box.
    let guarded = hand_over.take(child.id()).and_then(|taken| {
        let by_name = job.plan.by_name.clone();
        let mut around = reach::Around::of(child.id(), laid, by_name)?;
        // Asked while the first one inside stands still, like everything
        // else that is known of the box.
        around.hand = hand::Hand::of(child.id(), hand);
        taken.go_on(around, stem)
    });
    match guarded {
        Ok(watch) => Ok((child, watch)),
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(at_guard(error))
        }
    }
}

/// What the first process does inside of a box that is only tried
/// ([`try_out`]): it hands its guard over like every first process, and ends.
/// So a machine on which the guard does not come about is known before a pane
/// is to open in a box.
pub fn end_inside() -> Result<u8, Refused> {
    stand_under_the_guard()?;
    Ok(0)
}

/// What every first process inside does before anything else. It begins its
/// hand and gives up, in this thread, the one right it was started with
/// ([`hand::begin_inside`]): what this thread starts has no right over the
/// box, as ever. Then it puts the filter over this thread and hands the guard
/// over ([`guard::raise`]). The hand is another thread, begun before the
/// filter: it is not under it, and it starts nothing.
fn stand_under_the_guard() -> Result<(), Refused> {
    let at_guard = |error: io::Error| Refused::at(Step::Guard, error);
    hand::begin_inside().map_err(at_guard)?;
    guard::raise().map_err(at_guard)
}

/// What the first process inside does: it starts the program in
/// `directory`, hands signals on to it, collects every process that ends,
/// and ends with the code of the program. The kernel then ends whatever is
/// left in the box.
pub fn first_inside(directory: PathBuf, program: &[OsString]) -> Result<u8, Refused> {
    let at_start = |error: io::Error| Refused::at(Step::Start, error);
    if rustix::process::getpid() != Pid::INIT {
        // Started by hand: there is no box around it.
        return Err(at_start(io::Error::other("this is not inside a box")));
    }
    let Some((name, arguments)) = program.split_first() else {
        return Err(Refused::at(
            Step::Program,
            io::ErrorKind::InvalidInput.into(),
        ));
    };
    // Before anything else: from here on this thread, and everything it
    // starts, has no right over the box and reaches only what the outer
    // process allows (`guard`).
    stand_under_the_guard()?;
    // Nobody in the box attaches to this process: it could be made to forget
    // that it ends with the outer one. The mark goes with `exec`, so the
    // program can be looked into as anywhere.
    rustix::process::set_dumpable_behavior(DumpableBehavior::NotDumpable)
        .map_err(|error| at_start(error.into()))?;
    let mut heard = HANDED_ON.to_vec();
    heard.push(Signal::CHILD);
    let signals = sys::Signals::instead_of_handlers(&heard).map_err(at_start)?;
    // By its name, as it is seen in here. A directory that was covered is
    // empty now, and one that is gone is no reason not to start.
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let _ = std::env::set_current_dir(directory)
        .or_else(|error| home.map_or(Err(error), std::env::set_current_dir));
    let mut command = Command::new(name);
    command
        .args(arguments)
        .env_remove(guard::HANDED)
        .env_remove(hand::HANDED);
    let child = sys::start_on_its_terminal(&mut command, &HANDED_ON)
        .map_err(|error| Refused::at(Step::Program, error))?;
    let child = i32::try_from(child.id())
        .ok()
        .and_then(Pid::from_raw)
        .ok_or_else(|| at_start(io::ErrorKind::InvalidData.into()))?;
    loop {
        relay::wait_for(&signals).map_err(at_start)?;
        while let Some(signal) = signals.next().map_err(at_start)? {
            if let Some(signal) = Signal::from_named_raw(signal).filter(|one| *one != Signal::CHILD)
            {
                // One that has ended is collected below.
                let _ = rustix::process::kill_process(child, signal);
            }
        }
        // Whoever has ended, the program or an orphan. Asked in every round:
        // one signal may stand for several.
        while let Ok(Some((ended, status))) = rustix::process::wait(WaitOptions::NOHANG) {
            if ended == child {
                return Ok(code_of(ExitStatus::from_raw(status.as_raw())));
            }
        }
    }
}

/// The exit code that stands for how a program ended, as a shell says it.
fn code_of(status: ExitStatus) -> u8 {
    let code = status
        .code()
        .or_else(|| status.signal().map(|signal| 128 + signal))
        .unwrap_or(i32::from(NOT_MADE));
    u8::try_from(code & 0xff).unwrap_or(NOT_MADE)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fails if two steps share a word or a number, or if one is missing
    /// from the list: what a box that was tried says is read by these.
    #[test]
    fn every_step_is_told_by_its_word_and_its_number() {
        for step in Step::ALL {
            assert_eq!(Step::of_word(step.word()), Some(step));
            assert_eq!(Step::of_number(step.number()), Some(step));
        }
        assert_eq!(Step::of_word("anything"), None);
        assert_eq!(Step::of_number(200), None);
    }

    /// Fails if a signal is taken for a code, or a code is changed.
    #[test]
    fn the_code_is_the_programs_own_or_says_the_signal() {
        assert_eq!(code_of(ExitStatus::from_raw(0)), 0);
        assert_eq!(code_of(ExitStatus::from_raw(7 << 8)), 7);
        assert_eq!(code_of(ExitStatus::from_raw(255 << 8)), 255);
        assert_eq!(code_of(ExitStatus::from_raw(15)), 143);
    }

    /// Fails if a missing program reads like a box that was not made.
    #[test]
    fn a_program_that_is_not_there_has_the_code_a_shell_gives_it() {
        let refused = |step, kind: io::ErrorKind| Refused::at(step, kind.into()).code();
        assert_eq!(refused(Step::Program, io::ErrorKind::NotFound), 127);
        assert_eq!(refused(Step::Program, io::ErrorKind::PermissionDenied), 126);
        assert_eq!(refused(Step::Mounts, io::ErrorKind::NotFound), 125);
    }

    /// Finding A9. Fails if root gets a box, whose walls would not hold, or if
    /// anybody else gets another number in it than outside.
    #[test]
    fn root_is_refused_and_everybody_else_stays_who_they_are() {
        let refused = walls::numbers(0, 1000).expect_err("no box for root");
        assert_eq!(refused.step, Step::Root);
        assert_eq!(refused.code(), NOT_MADE);
        let numbers = walls::numbers(1000, 0).expect("a box");
        assert_eq!(numbers, ("1000 1000 1".to_owned(), "0 0 1".to_owned()));
    }

    /// Fails if the first process inside runs its program where there is no
    /// box: this test is not process 1.
    #[test]
    fn the_first_process_inside_starts_nothing_outside_a_box() {
        let marker = std::env::temp_dir().join(format!("mimir-box-{}", std::process::id()));
        let program = ["touch".into(), marker.clone().into_os_string()];
        let refused = first_inside(PathBuf::from("/"), &program).expect_err("no box");
        assert_eq!(refused.step, Step::Start);
        assert!(!marker.exists());
    }
}
