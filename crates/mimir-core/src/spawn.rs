//! The one place that starts a process (finding P10 of the fifth review;
//! `docs/SPEC.md`, "Wie Mimir Programme startet").
//!
//! A new process gets every open file of Mimir's that is not marked as
//! closed on exec. The crate that opens a pseudo terminal (`pty-process`
//! 0.5.4) sets that mark only after opening it: a program started in the
//! moment between took Mimir's end of a pane along. It could read what the
//! pane shows, type into it, and keep it open after the pane was closed.
//! Opening the terminal with the mark from the start needs a way to hand
//! the crate a terminal of one's own, which it offers only as `unsafe`
//! (`Pty::from_fd`), and Mimir has no `unsafe`.
//!
//! So everything that starts a process in this crate takes the same turn:
//! [`crate::pty::Pty::spawn`] for the whole of opening and starting, the
//! functions here for the start alone. The turn is never held while a
//! program runs. A test below reads the sources and fails on a start
//! anywhere else.

use std::cell::Cell;
use std::future::Future;
use std::io;
use std::process::{ExitStatus, Output};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How long a start waits for its turn. The turn is held for the moment
/// of a start only; a start that does not come back (a directory or a
/// program on a filesystem that has stopped answering) holds it for as
/// long as that lasts, and whoever waits behind it is refused after this
/// time instead of waiting with it (finding R2 of the audit of
/// robustness).
pub(crate) const TURN_PATIENCE: Duration = Duration::from_secs(10);

/// The turn itself: taken or not, and the word that it was given back. A
/// lock of the standard library cannot be waited for with a deadline.
struct Turns {
    taken: Mutex<bool>,
    freed: Condvar,
}

static TURN: Turns = Turns {
    taken: Mutex::new(false),
    freed: Condvar::new(),
};

impl Turns {
    /// The turn if nobody has it.
    fn take_now(&'static self) -> Option<Turn> {
        let mut taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        if *taken {
            return None;
        }
        *taken = true;
        Some(Turn(self))
    }

    /// The turn, waited for at most `patience`.
    fn take_within(&'static self, patience: Duration) -> io::Result<Turn> {
        let until = Instant::now() + patience;
        let mut taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        while *taken {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "another program of Mimir's has not finished starting; this one was not started",
                ));
            }
            taken = self
                .freed
                .wait_timeout(taken, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        *taken = true;
        Ok(Turn(self))
    }
}

/// The turn at starting a process, given back when this is dropped.
pub(crate) struct Turn(&'static Turns);

impl Drop for Turn {
    fn drop(&mut self) {
        // Nothing is kept under the lock that a panic could leave half
        // done.
        *self.0.taken.lock().unwrap_or_else(PoisonError::into_inner) = false;
        self.0.freed.notify_one();
    }
}

thread_local! {
    /// Whether this thread is polling the core's own task right now.
    static ON_CORE_TASK: Cell<bool> = const { Cell::new(false) };
}

/// Does `work` as the core's own task: no program is started in it. The
/// core polls its loop through this, so that a start that was put on the
/// core's task by mistake is refused with a reason instead of being able
/// to hold the core for as long as the start hangs (finding R2 of the
/// audit of robustness).
pub(crate) fn on_core_task<T>(work: impl FnOnce() -> T) -> T {
    struct Back(bool);
    impl Drop for Back {
        fn drop(&mut self) {
            ON_CORE_TASK.with(|on| on.set(self.0));
        }
    }
    let _back = Back(ON_CORE_TASK.with(|on| on.replace(true)));
    work()
}

/// The turn at starting a process. Only for [`crate::pty::Pty::spawn`],
/// which opens a terminal under it, and for the functions of this module.
///
/// Refused on the core's own task ([`on_core_task`]), and after
/// [`TURN_PATIENCE`] of waiting. Whoever has to wait on a worker of the
/// runtime hands the worker's other tasks on first, so that they do not
/// wait with it.
pub(crate) fn turn() -> io::Result<Turn> {
    if ON_CORE_TASK.with(Cell::get) {
        return Err(io::Error::other(
            "no program is started on the core's own task; nothing was started",
        ));
    }
    if let Some(turn) = TURN.take_now() {
        return Ok(turn);
    }
    let wait = || TURN.take_within(TURN_PATIENCE);
    let on_workers = tokio::runtime::Handle::try_current().is_ok_and(|runtime| {
        matches!(
            runtime.runtime_flavor(),
            tokio::runtime::RuntimeFlavor::MultiThread
        )
    });
    if on_workers {
        tokio::task::block_in_place(wait)
    } else {
        wait()
    }
}

/// Starts a program.
pub(crate) fn start(command: &mut tokio::process::Command) -> io::Result<tokio::process::Child> {
    let _turn = turn()?;
    command.spawn()
}

/// Starts a program and waits for its end.
pub(crate) fn status(
    command: &mut tokio::process::Command,
) -> impl Future<Output = io::Result<ExitStatus>> {
    // `status` starts the program at once; what it gives back only waits.
    let started = turn().map(|_turn| command.status());
    async move { started?.await }
}

/// Starts a program, waits for its end and gives what it printed.
pub(crate) fn output(
    command: &mut tokio::process::Command,
) -> impl Future<Output = io::Result<Output>> {
    // As for `status`.
    let started = turn().map(|_turn| command.output());
    async move { started?.await }
}

/// Starts a program from a thread that may block.
pub(crate) fn start_blocking(
    command: &mut std::process::Command,
) -> io::Result<std::process::Child> {
    let _turn = turn()?;
    command.spawn()
}

/// For tests: a start that does not come back, as one whose program or
/// directory lies on a filesystem that has stopped answering. The standard
/// library's `spawn` waits in the parent until the child has called
/// `exec`, so a child held before that is, seen from Mimir, a call that
/// does not return; and Mimir has no `unsafe`, so no test can hold a real
/// child there. The hold stands at the head of
/// [`crate::pty::Pty::spawn`], before the turn is taken: seen from the
/// caller it is the same call that does not return, and no other test waits
/// for a turn a test holds.
#[cfg(test)]
pub(crate) mod held {
    use std::ffi::{OsStr, OsString};
    use std::sync::{Arc, Condvar, Mutex, PoisonError};
    use std::time::{Duration, Instant};

    #[derive(Default)]
    struct Gate {
        /// A start of the program has reached the hold; the hold is over.
        state: Mutex<(bool, bool)>,
        changed: Condvar,
    }

    static HELD: Mutex<Vec<(OsString, Arc<Gate>)>> = Mutex::new(Vec::new());

    /// Holds every start of exactly this program until it is dropped.
    pub(crate) struct Hold {
        program: OsString,
        gate: Arc<Gate>,
    }

    /// Holds the starts of `program`: a name no other test starts.
    pub(crate) fn hold(program: &OsStr) -> Hold {
        let gate = Arc::new(Gate::default());
        HELD.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((program.to_owned(), Arc::clone(&gate)));
        Hold {
            program: program.to_owned(),
            gate,
        }
    }

    impl Hold {
        /// Waits until a start has reached the hold; false if none has
        /// within `patience`.
        pub(crate) fn reached(&self, patience: Duration) -> bool {
            let until = Instant::now() + patience;
            let mut state = self
                .gate
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            while !state.0 {
                let left = until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return false;
                }
                state = self
                    .gate
                    .changed
                    .wait_timeout(state, left)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
            true
        }
    }

    impl Drop for Hold {
        fn drop(&mut self) {
            HELD.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .retain(|(program, _)| *program != self.program);
            self.gate
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .1 = true;
            self.gate.changed.notify_all();
        }
    }

    /// Called where a program is started: stands still while a test holds
    /// this program.
    pub(crate) fn wait(program: &OsStr) {
        let gate = HELD
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|(held, _)| held == program)
            .map(|(_, gate)| Arc::clone(gate));
        let Some(gate) = gate else {
            return;
        };
        let mut state = gate.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.0 = true;
        gate.changed.notify_all();
        while !state.1 {
            state = gate
                .changed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mimir_testkit::sources::{production_sources, AtLeast, Source};
    use std::path::{Path, PathBuf};
    use std::sync::mpsc;
    use std::time::Duration;

    /// The production code of these crates, through the one reader of the
    /// tests: every file at any depth, without what only a test build has
    /// (finding TQ-5).
    fn sources(crates: &[&str], files: usize, bytes: usize) -> Vec<Source> {
        production_sources(crates, AtLeast { files, bytes })
    }

    /// Finding P10: only this module starts a process, and only the module
    /// of the terminals opens a terminal.
    ///
    /// On the old code this fails for host.rs, ssh.rs, ssh_keys.rs and
    /// tmux.rs, each of which started its programs without the turn.
    ///
    /// Every crate that is linked into Mimir is read, and the hook program
    /// too. That one is a process of its own, which opens no terminal and so
    /// has none to hand on; what it may start is one program, `getent`, in
    /// one place ([`OF_THE_HOOK`]). Not read is `mimir-box`: what it starts,
    /// it starts in a process of its own (`mimir box`), which holds no
    /// terminal of another pane and marks what it was handed as closed on
    /// exec first. The two files that may are told
    /// by what they hold, not by their names: the one with the turn itself,
    /// and the one that opens the terminal. Finding TQ-5: a file was cut at
    /// its first test module, and only the core was read. To see it fail:
    /// write `let _ = std::process::Command::new("/bin/true").status();`
    /// into `installer/mod.rs` (below its test module), or into
    /// `mimir-agents/src/lib.rs`.
    #[test]
    fn no_process_is_started_around_the_turn() {
        let crates = [
            "mimir-core",
            "mimir-agents",
            "mimir-hook",
            "mimir-judge",
            "mimir-proto",
            "mimir-term",
        ];
        let sources = sources(&crates, 125, 1_200_000);
        let with_turn = |source: &&Source| source.code.contains("static TURN: Turns");
        let with_terminal = |source: &&Source| source.code.contains("pty_process::open()");
        assert_eq!(sources.iter().filter(with_turn).count(), 1);
        assert_eq!(sources.iter().filter(with_terminal).count(), 1);
        let mut around = Vec::new();
        let mut of_the_hook = 0;
        for source in &sources {
            if with_turn(&source) {
                continue;
            }
            let terminal = with_terminal(&source);
            for (number, line) in source.lines() {
                let starts = [
                    ".spawn()",
                    ".status()",
                    ".output()",
                    "Command::spawn",
                    "Command::status",
                    "Command::output",
                    ".exec()",
                ]
                .iter()
                .any(|start| line.contains(start));
                let opens = !terminal
                    && ["pty_process::", "openpt", ".spawn(pts)"]
                        .iter()
                        .any(|open| line.contains(open));
                if starts && !opens && source.name == OF_THE_HOOK {
                    assert!(source.code.contains("Command::new(program)"));
                    assert!(source.code.contains("GETENT.iter()"));
                    of_the_hook += 1;
                } else if starts || opens {
                    around.push(format!("{}:{number}: {line}", source.name));
                }
            }
            if terminal {
                let code = &source.code;
                let turn = code.find("crate::spawn::turn()").expect("the turn");
                let open = code.find("pty_process::open()").expect("the terminal");
                let start = code.find(".spawn(pts)").expect("the program");
                let end = code.find("drop(turn)").expect("the end of the turn");
                assert!(turn < open && open < start && start < end);
            }
        }
        assert!(around.is_empty(), "started around the turn: {around:#?}");
        assert_eq!(of_the_hook, 1, "one start in {OF_THE_HOOK}");
    }

    /// Where the hook program asks `getent` for the home of its user.
    const OF_THE_HOOK: &str = "mimir-hook/src/home.rs";

    /// The window starts no process itself: a start there could not take
    /// the turn of this crate.
    ///
    /// Nor does it let GPUI start one: on Linux `open_url` runs `xdg-open`,
    /// `open_with_system` and `reveal_path` do the same for a path, and
    /// `restart` runs a shell. An address goes through
    /// [`crate::open_link`]. With `cx.open_url` back in `workspace.rs` this
    /// fails and names the line.
    ///
    /// Of `std::process` the window may name how it ends and nothing else
    /// (finding TQ-5: `use std::process::{Command, Stdio};` does not hold
    /// the words `process::Command` and passed). To see it fail: write
    /// that `use` line into any file of `mimir-ui/src`.
    #[test]
    fn the_window_starts_no_process_itself() {
        for source in sources(&["mimir-ui"], 70, 1_000_000) {
            for (number, line) in source.lines() {
                let starts = [
                    "Command::new(",
                    "pty_process",
                    "open_url",
                    "open_with_system",
                    "reveal_path",
                    ".restart(",
                    "set_restart_path",
                ]
                .iter()
                .any(|start| line.contains(start));
                // Every `process::` is followed by one of the two words
                // that only end this process.
                let of_process = line.split("process::").skip(1).any(|behind| {
                    !["ExitCode", "exit("]
                        .iter()
                        .any(|ends| behind.starts_with(ends))
                });
                assert!(
                    !starts && !of_process,
                    "{}:{number} starts a process: {line}",
                    source.name
                );
            }
        }
    }

    /// What the other thread of the test below says.
    enum Said {
        /// It is about to ask for the start; this is its place in `/proc`.
        Asking(PathBuf),
        Started,
    }

    /// Whether this thread sleeps (`S` in its `stat`).
    fn sleeps(thread: &Path) -> bool {
        let stat = std::fs::read_to_string(Path::new("/proc").join(thread).join("stat"));
        stat.ok()
            .and_then(|stat| {
                let state = stat.rsplit_once(')')?.1.trim_start().chars().next()?;
                Some(state == 'S')
            })
            .unwrap_or(false)
    }

    /// Whoever starts a program waits while a terminal is being opened.
    ///
    /// Seen failing by mutation: without the turn in `start_blocking` the
    /// program runs while the turn is held.
    ///
    /// Finding TQ-4: "it did not start" was looked at after 200 ms, in
    /// which the other thread may not have run at all on a loaded machine.
    /// Now the other thread says first that it is about to ask, the test
    /// waits until that thread sleeps (in the lock of the turn, or, with
    /// the turn taken out, in the start of its program), and then starts
    /// and ends three programs of its own as a measure that grows with the
    /// load: a start that was not held back has said so by then. This is
    /// still no proof by order: that needs a look into the turn (a count
    /// of the threads that wait for it), which the production code does
    /// not offer.
    #[test]
    fn a_program_is_not_started_while_a_terminal_is_opened() {
        let patience = Duration::from_secs(60);
        let held = turn().unwrap();
        let (says, hears) = mpsc::channel();
        let other = std::thread::spawn(move || {
            let me = std::fs::read_link("/proc/thread-self").unwrap();
            says.send(Said::Asking(me)).unwrap();
            let mut child = start_blocking(&mut std::process::Command::new("/bin/true")).unwrap();
            says.send(Said::Started).unwrap();
            child.wait().unwrap()
        });
        let Ok(Said::Asking(thread)) = hears.recv_timeout(patience) else {
            panic!("the other thread did not get to ask");
        };
        let asked = std::time::Instant::now();
        while !sleeps(&thread) {
            assert!(hears.try_recv().is_err(), "started in the turn of another");
            assert!(asked.elapsed() < patience, "the other thread never waits");
            std::thread::yield_now();
        }
        for _ in 0..3 {
            let ended = std::process::Command::new("/bin/true").status().unwrap();
            assert!(ended.success());
        }
        assert!(hears.try_recv().is_err(), "started in the turn of another");
        drop(held);
        assert!(matches!(hears.recv_timeout(patience), Ok(Said::Started)));
        assert!(other.join().unwrap().success());
    }

    /// The turn is given back once the program runs: a long program keeps
    /// nobody from starting another.
    #[tokio::test]
    async fn a_running_program_does_not_hold_the_turn() {
        let mut long = tokio::process::Command::new("/bin/sleep");
        long.arg("600").kill_on_drop(true);
        let waiting = status(&mut long);
        let ended = tokio::time::timeout(
            Duration::from_secs(30),
            output(&mut tokio::process::Command::new("/bin/true")),
        )
        .await
        .expect("the turn is free")
        .unwrap();
        assert!(ended.status.success());
        drop(waiting);
    }

    /// Finding R2 of the audit of robustness: the turn had no deadline, so
    /// one start that did not come back kept every other start waiting for
    /// good. Fails if `take_within` waits without its deadline.
    #[test]
    fn a_turn_that_is_not_given_back_refuses_whoever_waits_behind_it() {
        // A turn of the test's own, so that it holds up no other test.
        static OWN: Turns = Turns {
            taken: Mutex::new(false),
            freed: Condvar::new(),
        };
        let held = OWN.take_now().expect("free at first");
        assert!(OWN.take_now().is_none());
        let refused = OWN.take_within(Duration::from_millis(1));
        assert!(
            matches!(&refused, Err(failure) if failure.kind() == io::ErrorKind::TimedOut),
            "waited without an end"
        );
        // Given back, it is to be had again.
        drop(held);
        assert!(OWN.take_within(Duration::ZERO).is_ok());
    }

    /// No program is started on the core's own task: the start is refused
    /// there, on this thread and only while the task is polled. Fails
    /// without the look at `ON_CORE_TASK` in `turn`.
    #[test]
    fn a_start_on_the_cores_own_task_is_refused() {
        let refused =
            on_core_task(|| start_blocking(&mut std::process::Command::new("/bin/true")).map(drop));
        assert!(refused.is_err(), "started on the core's task");
        // Nested and over: the thread is itself again.
        on_core_task(|| on_core_task(|| ()));
        let mut child = start_blocking(&mut std::process::Command::new("/bin/true")).unwrap();
        assert!(child.wait().unwrap().success());
    }
}
