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
    use std::path::{Path, PathBuf};
    use std::sync::mpsc;
    use std::time::Duration;

    /// Every `.rs` file below a directory.
    fn sources(directory: &Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        let mut stack = vec![directory.to_owned()];
        while let Some(directory) = stack.pop() {
            for entry in std::fs::read_dir(&directory).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|extension| extension == "rs") {
                    found.push(path);
                }
            }
        }
        found
    }

    /// Finding P10: only this module starts a process, and only
    /// `pty.rs` opens a terminal.
    ///
    /// On the old code this fails for host.rs, ssh.rs, ssh_keys.rs and
    /// tmux.rs, each of which started its programs without the turn.
    #[test]
    fn no_process_is_started_around_the_turn() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut around = Vec::new();
        for path in sources(&source) {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if name == "spawn.rs" || name.ends_with("_tests.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let code = text.split("#[cfg(test)]\nmod tests").next().unwrap_or("");
            for (number, line) in code.lines().enumerate() {
                let line = line.trim();
                if line.starts_with("//") {
                    continue;
                }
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
                let opens = name != "pty.rs"
                    && ["pty_process::", "openpt", ".spawn(pts)"]
                        .iter()
                        .any(|open| line.contains(open));
                if starts || opens {
                    around.push(format!("{name}:{}: {line}", number + 1));
                }
            }
            if name == "pty.rs" {
                let turn = code.find("crate::spawn::turn()").expect("the turn");
                let open = code.find("pty_process::open()").expect("the terminal");
                let start = code.find(".spawn(pts)").expect("the program");
                let end = code.find("drop(turn)").expect("the end of the turn");
                assert!(turn < open && open < start && start < end);
            }
        }
        assert!(around.is_empty(), "started around the turn: {around:#?}");
    }

    /// The window starts no process itself: a start there could not take
    /// the turn of this crate.
    ///
    /// Nor does it let GPUI start one: on Linux `open_url` runs `xdg-open`,
    /// `open_with_system` and `reveal_path` do the same for a path, and
    /// `restart` runs a shell. An address goes through
    /// [`crate::open_link`]. With `cx.open_url` back in `workspace.rs` this
    /// fails and names the line.
    #[test]
    fn the_window_starts_no_process_itself() {
        let window = Path::new(env!("CARGO_MANIFEST_DIR")).join("../mimir-ui/src");
        for path in sources(&window) {
            let text = std::fs::read_to_string(&path).unwrap();
            let code = text.split("#[cfg(test)]\nmod tests").next().unwrap_or("");
            for (number, line) in code.lines().enumerate() {
                if line.trim_start().starts_with("//") {
                    continue;
                }
                let starts = [
                    "process::Command",
                    "pty_process",
                    "smol::process",
                    "open_url",
                    "open_with_system",
                    "reveal_path",
                    ".restart(",
                    "set_restart_path",
                ]
                .iter()
                .any(|start| line.contains(start));
                assert!(
                    !starts,
                    "{}:{} starts a process: {line}",
                    path.display(),
                    number + 1
                );
            }
        }
    }

    /// Whoever starts a program waits while a terminal is being opened.
    ///
    /// Seen failing by mutation: without the turn in `start_blocking` the
    /// program runs while the turn is held.
    #[test]
    fn a_program_is_not_started_while_a_terminal_is_opened() {
        let held = turn();
        let (started, hears) = mpsc::channel();
        let other = std::thread::spawn(move || {
            let mut child = start_blocking(&mut std::process::Command::new("/bin/true")).unwrap();
            started.send(()).unwrap();
            child.wait().unwrap()
        });
        assert!(
            hears.recv_timeout(Duration::from_millis(200)).is_err(),
            "started in the turn of another"
        );
        drop(held);
        hears.recv_timeout(Duration::from_secs(30)).unwrap();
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
