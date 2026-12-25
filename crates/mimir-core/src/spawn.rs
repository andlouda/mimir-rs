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

use std::future::Future;
use std::io;
use std::process::{ExitStatus, Output};
use std::sync::{Mutex, MutexGuard, PoisonError};

static TURN: Mutex<()> = Mutex::new(());

/// The turn at starting a process. Only for [`crate::pty::Pty::spawn`],
/// which opens a terminal under it, and for the functions of this module.
pub(crate) fn turn() -> MutexGuard<'static, ()> {
    // Nothing is kept under the lock that a panic could leave half done.
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Starts a program.
pub(crate) fn start(command: &mut tokio::process::Command) -> io::Result<tokio::process::Child> {
    let _turn = turn();
    command.spawn()
}

/// Starts a program and waits for its end.
pub(crate) fn status(
    command: &mut tokio::process::Command,
) -> impl Future<Output = io::Result<ExitStatus>> {
    // `status` starts the program at once; what it gives back only waits.
    let _turn = turn();
    command.status()
}

/// Starts a program, waits for its end and gives what it printed.
pub(crate) fn output(
    command: &mut tokio::process::Command,
) -> impl Future<Output = io::Result<Output>> {
    // As for `status`.
    let _turn = turn();
    command.output()
}

/// Starts a program from a thread that may block.
pub(crate) fn start_blocking(
    command: &mut std::process::Command,
) -> io::Result<std::process::Child> {
    let _turn = turn();
    command.spawn()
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
    /// one place ([`OF_THE_HOOK`]). The two files that may are told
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
        let with_turn = |source: &&Source| source.code.contains("static TURN: Mutex<()>");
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
        let held = turn();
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
}
