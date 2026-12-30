//! The tmux servers that tests start, and their end.
//!
//! A tmux server detaches from whoever started it, so nothing ends it but
//! somebody who means to. Tests did that with `kill-server` in a `Drop` of
//! their own, each a little differently, and over fifty servers were left on
//! the development machine by December 2026: the SSH tests ended the tmux
//! server first and `sshd` after it, and a login that was still on its way
//! started the server anew in between, with nobody left to end it.
//!
//! Here it is once. [`Guard`] ends the server of a socket, [`end_all_in`]
//! everything that was started with a directory as its `TMUX_TMPDIR`
//! (`crate::sshd::Daemon` calls it, after `sshd` is gone). Both look until
//! nothing is left, and both take only what names the directory of the test:
//! never a server by its name, never one of the user's. `ci/check.sh` fails
//! when a server of a test is left all the same.

use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// How long the end of a server may take before the test is told.
const PATIENCE: Duration = Duration::from_secs(10);

/// Ends the tmux server that listens on a socket of the test, with all its
/// sessions, when it is dropped. Put it before the temporary directory in the
/// struct that holds both: fields are dropped in their order.
#[derive(Debug)]
pub struct Guard {
    socket: PathBuf,
}

impl Guard {
    /// For the server on this socket, whether it runs already or not.
    ///
    /// # Panics
    ///
    /// When the socket does not lie in a directory of its own below the
    /// directory for temporary files: it could be the user's.
    pub fn at(socket: impl Into<PathBuf>) -> Self {
        let socket = socket.into();
        assert_of_a_test(&socket);
        Self { socket }
    }

    /// The same for a test that cannot use the directory for temporary files,
    /// because a box has a `/tmp` of its own: `directory` is the one cargo
    /// makes for the tests of a crate, `env!("CARGO_TARGET_TMPDIR")`.
    ///
    /// # Panics
    ///
    /// When `directory` is not called as cargo calls it, and as [`Guard::at`]
    /// where the socket does not lie in a directory of its own below it.
    pub fn in_target(directory: &Path, socket: impl Into<PathBuf>) -> Self {
        let socket = socket.into();
        assert!(
            is_of_cargo(directory),
            "{} is not cargo's",
            directory.display()
        );
        assert_below(&socket, directory);
        Self { socket }
    }

    /// Ends the server now, as a restart of the machine does. A test may
    /// start another one on the socket afterwards.
    pub fn end(&self) {
        end_matching(|arguments, _| {
            let mut words = arguments.split(|byte| *byte == 0);
            // `tmux -S <socket> …`, client or server: the server keeps the
            // words of the client that started it.
            words.next().is_some_and(is_tmux)
                && words.any(|word| word == self.socket.as_os_str().as_bytes())
        });
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.end();
    }
}

/// Ends everything that was started with exactly this directory as its
/// `TMUX_TMPDIR`: the server, its clients, and what runs in its panes.
///
/// # Panics
///
/// As [`Guard::at`].
pub fn end_all_in(directory: &Path) {
    assert_of_a_test(directory);
    let mut wanted = b"TMUX_TMPDIR=".to_vec();
    wanted.extend_from_slice(directory.as_os_str().as_bytes());
    end_matching(|_, environment| {
        environment
            .split(|byte| *byte == 0)
            .any(|entry| entry == wanted)
    });
}

fn is_tmux(program: &[u8]) -> bool {
    program.rsplit(|byte| *byte == b'/').next() == Some(b"tmux")
}

/// Whether a directory is called as `CARGO_TARGET_TMPDIR` is, `target/tmp`, and
/// is not the `/tmp` everybody shares.
fn is_of_cargo(directory: &Path) -> bool {
    directory.is_absolute() && directory.ends_with("tmp") && directory.components().count() > 2
}

/// A path below a directory of its own in the directory for temporary files.
fn assert_of_a_test(path: &Path) {
    assert_below(path, &std::env::temp_dir());
}

fn assert_below(path: &Path, temporary: &Path) {
    let below = path.strip_prefix(temporary).ok();
    let own = below.is_some_and(|below| {
        below.components().count() > 1
            && below
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
            // The place of the user's own servers.
            && !below.starts_with(format!("tmux-{}", user_id()))
    });
    assert!(own, "{} is no place of a test", path.display());
}

fn user_id() -> u32 {
    use std::os::unix::fs::MetadataExt;
    fs::metadata("/proc/self").map_or(0, |about| about.uid())
}

/// Ends every process whose command line and environment `is_ours` takes,
/// until two looks in a row find none: one that was just being started is
/// found by the second.
fn end_matching(is_ours: impl Fn(&[u8], &[u8]) -> bool) {
    let deadline = Instant::now() + PATIENCE;
    let mut quiet = 0;
    while quiet < 2 {
        let found = matching(&is_ours);
        if found.is_empty() {
            quiet += 1;
        } else {
            quiet = 0;
            if Instant::now() >= deadline {
                let left = format!("processes of a tmux server of this test are left: {found:?}");
                // A second panic would end the whole test program.
                assert!(thread::panicking(), "{left}");
                eprintln!("{left}");
                return;
            }
            let _ = Command::new("kill")
                .arg("-KILL")
                .args(found.iter().map(u32::to_string))
                .stderr(Stdio::null())
                .status();
        }
        thread::sleep(Duration::from_millis(20));
    }
}

/// The processes of this user that `is_ours` takes, without this one.
fn matching(is_ours: &impl Fn(&[u8], &[u8]) -> bool) -> Vec<u32> {
    fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
        .filter(|id| *id != std::process::id())
        .filter(|id| {
            // Another user's process does not give its environment, and a
            // process that ended gives nothing at all.
            let read = |what: &str| fs::read(format!("/proc/{id}/{what}"));
            match (read("cmdline"), read("environ")) {
                (Ok(arguments), Ok(environment)) => is_ours(&arguments, &environment),
                _ => false,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmux() -> Command {
        let mut tmux = Command::new("tmux");
        tmux.env_remove("TMUX").args(["-f", "/dev/null"]);
        tmux
    }

    fn has_session(socket: &Path) -> bool {
        tmux()
            .arg("-S")
            .arg(socket)
            .args(["has-session", "-t", "=left"])
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    /// Fails if `Guard` does nothing when it is dropped, or takes a server
    /// on another socket with it.
    #[test]
    fn a_guard_ends_its_own_server_and_no_other() {
        if crate::programs::need("tmux").is_none() {
            return;
        }
        let place = tempfile::tempdir().unwrap();
        let (mine, other) = (place.path().join("a.socket"), place.path().join("b.socket"));
        let (guard, keeps) = (Guard::at(&mine), Guard::at(&other));
        for socket in [&mine, &other] {
            let started = tmux()
                .arg("-S")
                .arg(socket)
                .args(["new-session", "-d", "-s", "left", "sleep 60"])
                .status()
                .unwrap();
            assert!(started.success() && has_session(socket));
        }
        drop(guard);
        assert!(!has_session(&mine));
        assert!(has_session(&other));
        drop(keeps);
        assert!(!has_session(&other));
    }

    /// The way the servers were left behind: one is started while the end is
    /// on its way.
    ///
    /// Fails if only a server that listens already is ended, as `kill-server`
    /// does, and not what is about to start one.
    #[test]
    fn one_that_is_just_being_started_is_ended_too() {
        if crate::programs::need("tmux").is_none() {
            return;
        }
        let place = tempfile::tempdir().unwrap();
        let directory = place.path().join("tmux");
        fs::create_dir(&directory).unwrap();
        let mut late = Command::new("/bin/sh")
            .args([
                "-c",
                "sleep 0.3; exec tmux -L late -f /dev/null new-session -d -s left 'sleep 60'",
            ])
            .env_remove("TMUX")
            .env("TMUX_TMPDIR", &directory)
            .spawn()
            .unwrap();
        end_all_in(&directory);
        let _ = late.wait();
        let socket = directory.join(format!("tmux-{}", user_id())).join("late");
        thread::sleep(Duration::from_millis(500));
        assert!(!has_session(&socket));
        assert!(!socket.exists(), "it was never started");
    }

    /// Fails if the place is not looked at: the server of the user's own
    /// Mimir listens in this very directory.
    #[test]
    fn nothing_outside_a_directory_of_a_test_is_ever_ended() {
        let temporary = std::env::temp_dir();
        for path in [
            PathBuf::from("/"),
            temporary.clone(),
            temporary.join("mimir"),
            temporary.join(format!("tmux-{}", user_id())).join("mimir"),
            temporary
                .join("test")
                .join("..")
                .join("tmux-1")
                .join("mimir"),
            PathBuf::from("/run/user/1000/mimir"),
        ] {
            // The question alone, without a `Guard`: where this test fails,
            // one that was made would end the very server it is about.
            let refused = std::panic::catch_unwind(|| assert_of_a_test(&path));
            assert!(refused.is_err(), "{}", path.display());
        }
        assert!(!is_of_cargo(Path::new("/tmp")));
        assert!(is_of_cargo(Path::new("/x/target/tmp")));
    }
}
