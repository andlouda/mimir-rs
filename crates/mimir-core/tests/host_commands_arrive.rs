//! The commands Mimir writes into the settings file of a host, run as
//! Claude Code runs them, under every shell this machine has, against a
//! socket that listens: the line has to ARRIVE (finding HT-H1 of the review
//! of 25 December 2026).
//!
//! Until then every test of these commands ran `/bin/sh` (dash on the
//! development machine) with a socket outside a directory of Mimir's, and
//! held that the command ends with 0. Under a `/bin/sh` that is bash, the
//! reporting and the recording command of the default instance took their
//! own socket for another instance's and sent nothing, with exit 0, while
//! the page said "on". A hook that sends nothing in silence must not pass a
//! test again: here the socket lies where a host has it (`~/.mimir-rs/`, and
//! `~/.mimir-rs-<name>/` for a named instance), each command runs under
//! dash, bash (as `sh` and with `--posix`), busybox and whatever else is
//! there, and the test waits for the line.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use mimir_core::remote_hooks::{self, HookSender};
use mimir_proto::ssh::HostAgents;
use mimir_proto::{HookSenderKind, RecordLevel};
use serde_json::{json, Value};

const MARK: &str = "0123456789abcdef0123456789abcdef";
/// How long a line may take to arrive, and how long the test waits to see
/// that none does.
const BOUND: Duration = Duration::from_secs(8);
const QUIET: Duration = Duration::from_millis(300);

/// A shell as the words that stand in the place of `/bin/sh`.
struct Shell {
    name: String,
    words: String,
}

/// Every shell of this machine that can stand in the place of `/bin/sh`:
/// `/bin/sh` itself, dash, bash under the name `sh` (as on a host whose
/// `/bin/sh` is bash) and with `--posix`, busybox, and the other POSIX
/// shells where they are installed. `links` keeps the name `sh` for bash.
fn shells(links: &Path) -> Vec<Shell> {
    let mut found = vec![Shell {
        name: "/bin/sh".to_owned(),
        words: "/bin/sh".to_owned(),
    }];
    let installed = |name: &str| {
        ["/usr/bin", "/bin", "/usr/local/bin"]
            .iter()
            .map(|directory| Path::new(directory).join(name))
            .find(|path| path.is_file())
    };
    for name in ["dash", "ksh", "mksh", "yash"] {
        if let Some(path) = installed(name) {
            found.push(Shell {
                name: name.to_owned(),
                words: path.display().to_string(),
            });
        }
    }
    if let Some(bash) = installed("bash") {
        let as_sh = links.join("sh");
        std::os::unix::fs::symlink(&bash, &as_sh).unwrap();
        found.push(Shell {
            name: "bash as sh".to_owned(),
            words: as_sh.display().to_string(),
        });
        found.push(Shell {
            name: "bash --posix".to_owned(),
            words: format!("{} --posix", bash.display()),
        });
        found.push(Shell {
            name: "bash".to_owned(),
            words: bash.display().to_string(),
        });
    }
    if let Some(busybox) = installed("busybox") {
        found.push(Shell {
            name: "busybox sh".to_owned(),
            words: format!("{} sh", busybox.display()),
        });
    }
    found
}

/// The programs of this machine that can send, read and check, by kind.
fn programs() -> Vec<HookSender> {
    let mut found = Vec::new();
    for (kind, paths, probe) in [
        (
            HookSenderKind::Python3,
            ["/usr/bin/python3", "/bin/python3", "/usr/local/bin/python3"],
            &[
                "-I",
                "-c",
                "import _signal, json, re, socket; socket.AF_UNIX",
            ][..],
        ),
        (
            HookSenderKind::Perl,
            ["/usr/bin/perl", "/bin/perl", "/usr/local/bin/perl"],
            &["-MIO::Socket::UNIX", "-MJSON::PP", "-e", "1"][..],
        ),
    ] {
        let works = paths.iter().find(|path| {
            Command::new(path)
                .args(probe)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success())
        });
        if let Some(path) = works {
            found.push(HookSender {
                kind,
                path: (*path).to_owned(),
            });
        }
    }
    found
}

/// A command of Mimir's with another shell in the place of `/bin/sh`.
fn under(shell: &Shell, command: &str) -> String {
    let rest = command
        .strip_prefix("/bin/sh ")
        .expect("every command of Mimir's for a host starts with /bin/sh");
    format!("{} {rest}", shell.words)
}

/// The command as a named instance writes it: the name behind the word of
/// the hook, which is all that differs.
fn of_instance(command: &str, word: &str, name: &str) -> String {
    let own = format!("' {word} ");
    assert_eq!(command.matches(&own).count(), 1, "{command}");
    command.replacen(&own, &format!("' {word}-{name} "), 1)
}

/// A socket that listens in a directory of this name below a home made for
/// the test, as a host has it, and the first line a connection sends.
fn listening(
    home: &Path,
    directory: &str,
) -> (PathBuf, PathBuf, std::sync::mpsc::Receiver<Vec<u8>>) {
    let directory = home.join(directory);
    std::fs::create_dir(&directory).unwrap();
    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = directory.join("hook-a.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let (sender, seen) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut line = Vec::new();
            let _ = BufReader::new(&stream).read_until(b'\n', &mut line);
            let mut stream = stream;
            let _ = stream.write_all(b"\n");
            if sender.send(line).is_err() {
                break;
            }
        }
    });
    (directory, socket, seen)
}

/// Runs a command as Claude Code runs a command hook (`sh -c <command>`),
/// with this socket and the mark in its environment and this event as its
/// input, and waits for its end.
fn run(command: &str, socket: &Path, input: &Value) {
    let mut hook = Command::new("/bin/sh");
    hook.arg("-c")
        .arg(command)
        .env("MIMIR_PANE_MARK", MARK)
        .env("MIMIR_HOOK_SOCKET", socket)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = hook.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let input = serde_json::to_vec(input).unwrap();
    std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{command}");
}

fn event(name: &str) -> Value {
    json!({
        "session_id": "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10",
        "transcript_path": "/home/dev/.claude/projects/x/s.jsonl",
        "cwd": "/home/dev/project",
        "hook_event_name": name,
        "tool_name": "Bash",
        "tool_input": {"command": "ls"},
        "tool_use_id": "toolu_01ABC",
    })
}

/// Finding HT-H1. Guards the instance test of `HOOK_SCRIPT` and
/// `RECORD_SHELL` (`i=${0#mimir-hook}; case … */.mimir-rs"$i"/*`): with the
/// pattern written as it was (`*/.mimir-rs"${0#mimir-hook}"/*`), the rows
/// "bash as sh", "bash --posix" and "bash" of the default instance get no
/// line for the reporting and the recording command, and the test fails
/// with "nothing arrived". It also holds the other side: a command of one
/// instance sends nothing into the directory of another.
#[test]
fn every_command_for_a_host_reaches_its_socket_under_every_shell() {
    let programs = programs();
    assert!(
        !programs.is_empty(),
        "neither python3 nor perl with JSON::PP: the commands for a host cannot be run here, \
         and this test must not pass without running them"
    );
    let own = remote_hooks::remote_directory();
    let named = format!("{own}-dev");
    let links = tempfile::tempdir().unwrap();
    let shells = shells(links.path());
    // dash or bash at least beside /bin/sh, or the test proves little.
    assert!(shells.len() >= 2, "only /bin/sh was found");
    let mut ran = 0;
    for shell in &shells {
        for program in &programs {
            // (the name of the instance, the directory its socket is in,
            // the directory of the other instance)
            for (instance, here, there) in [
                (None, own.as_str(), named.as_str()),
                (Some("dev"), named.as_str(), own.as_str()),
            ] {
                let home = tempfile::tempdir().unwrap();
                let (directory, socket, seen) = listening(home.path(), here);
                let (_, other_socket, other_seen) = listening(home.path(), there);
                let directory = directory.display().to_string();
                let reporting = remote_hooks::hook_command(program, "Stop", None).unwrap();
                let recording =
                    remote_hooks::record_command(program, RecordLevel::Actions).unwrap();
                // The entry that asks: the listener of this test answers no
                // check, and an entry that holds would wait minutes for a
                // yes to the question that follows (`guard_hook/held.rs`).
                let checking = remote_hooks::asking_check_command(
                    program,
                    HostAgents::Personal,
                    &directory,
                )
                .unwrap();
                for (what, word, command, input, expected) in [
                    (
                        "reporting",
                        "mimir-hook",
                        reporting,
                        event("Stop"),
                        "\"event\"",
                    ),
                    (
                        "recording",
                        "mimir-record",
                        recording,
                        event("PostToolUse"),
                        "\"record\"",
                    ),
                    (
                        "checking",
                        "mimir-check",
                        checking,
                        event("PreToolUse"),
                        "\"check\"",
                    ),
                ] {
                    let command = match instance {
                        Some(name) => of_instance(&command, word, name),
                        None => command,
                    };
                    let command = under(shell, &command);
                    let row = format!(
                        "{what} under {} with {:?}, instance {instance:?}",
                        shell.name, program.kind
                    );
                    run(&command, &socket, &input);
                    let line = seen
                        .recv_timeout(BOUND)
                        .unwrap_or_else(|_| panic!("nothing arrived: {row}"));
                    let line = String::from_utf8(line).expect("a line of text");
                    assert!(line.ends_with('\n'), "{row}: {line}");
                    assert!(line.contains(expected), "{row}: {line}");
                    assert!(line.contains(MARK), "{row}: {line}");
                    ran += 1;
                    // The directory of another instance gets nothing from
                    // the reporting and the recording command: that
                    // instance's own entry reports there.
                    if what != "checking" {
                        run(&command, &other_socket, &input);
                        assert!(
                            other_seen.recv_timeout(QUIET).is_err(),
                            "a line for another instance: {row}"
                        );
                    }
                }
            }
        }
    }
    assert_eq!(ran, shells.len() * programs.len() * 6);
}
