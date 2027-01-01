//! The checking hook on a host, as Claude Code runs it: the command Mimir
//! writes into `~/.claude/settings.json` (perl or python3), an event of
//! `PreToolUse` on its input, and the core of Mimir behind the socket in
//! `MIMIR_HOOK_SOCKET` (docs/SPEC.md, "Hooks prüfen (PreToolUse)").
//!
//! Here the "host" is this machine and the socket is the core's own
//! `hook.sock`: the line and the answer are the same as over a forwarded
//! socket, which `tests/hooks_ssh.rs` covers. Every case of the shared
//! table must come out of the script exactly as the core judged it; every
//! way of failing must end in `ask` within the bound; and no text of a
//! command may stand in any log afterwards.
//!
//! Without python3 (or perl with `JSON::PP`) the tests for that program
//! say so and do nothing.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use mimir_core::guard::{Decision, MAX_CHECKS_PER_SECOND};
use mimir_core::hook_server::HookListener;
use mimir_core::remote_hooks::{self, HookSender};
use mimir_core::store::Store;
use mimir_core::{Core, CoreOptions};
use mimir_proto::ssh::HostAgents;
use mimir_proto::HookSenderKind;
use serde_json::{json, Value};

#[path = "guard_hook/answers_of_mimir.rs"]
mod answers_of_mimir;
#[path = "guard_hook/bar_list.rs"]
mod bar_list;
#[path = "guard_hook/deadlines.rs"]
mod deadlines;
#[path = "guard_hook/environment_of_the_hook.rs"]
mod environment_of_the_hook;
#[path = "guard_hook/held.rs"]
mod held;
#[path = "guard_hook/mimir_away.rs"]
mod mimir_away;
#[path = "guard_hook/tiny_rule.rs"]
mod tiny_rule;
#[path = "guard_hook/verdicts.rs"]
mod verdicts;

const CASES: &str = include_str!("data/guard_cases.json");
const FORMS: &str = include_str!("data/ssh_file_forms.json");
const MARK: &str = "0123456789abcdef0123456789abcdef";
/// The most a hook may take, whatever happens: its own bound of three
/// seconds and room for starting the interpreter on a busy machine.
const BOUND: Duration = Duration::from_millis(4500);

/// The checkers this machine has, by kind and path: the interpreters at
/// the places the script on a host looks at, with what it imports
/// (`ci/test-programs.txt`). A missing one is said as a skip of its own, so
/// a run with one checker is not taken for a run with both, and a list
/// that is empty is never a silent pass (findings TQ-1 and TQ-2).
fn checkers() -> Vec<HookSender> {
    let mut found = Vec::new();
    for (program, kind) in [
        ("python3", HookSenderKind::Python3),
        ("perl", HookSenderKind::Perl),
    ] {
        if let Some(path) = mimir_testkit::programs::need(program) {
            found.push(HookSender {
                kind,
                path: path.to_string_lossy().into_owned(),
            });
        }
    }
    found
}

/// An event of `PreToolUse` as Claude Code hands it to a hook.
fn event(tool: &str, input: &Value) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "session_id": "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10",
        "transcript_path": "/home/dev/.claude/projects/x/0b7d1c9e.jsonl",
        "cwd": "/home/dev/project",
        "permission_mode": "default",
        "hook_event_name": "PreToolUse",
        "tool_name": tool,
        "tool_input": input,
        "tool_use_id": "toolu_01ABC",
    }))
    .unwrap()
}

/// Runs the command of the checking hook as Claude Code does (`sh -c`),
/// with this socket and the mark in its environment, and says how it
/// ended and how long it took.
fn run_hook(checker: &HookSender, socket: Option<&Path>, input: &[u8]) -> (Output, Duration) {
    run_hook_for(checker, HostAgents::Personal, socket, input)
}

/// The directory of Mimir's sockets the hooks of these tests name: one
/// that is not there, so that a hook without a socket in its environment
/// finds no Mimir in it.
const NO_DIRECTORY: &str = "/nonexistent/mimir-test/.mimir-rs";

/// [`run_hook`] for agents of this kind.
fn run_hook_for(
    checker: &HookSender,
    agents: HostAgents,
    socket: Option<&Path>,
    input: &[u8],
) -> (Output, Duration) {
    run_hook_in(checker, agents, NO_DIRECTORY, socket, input)
}

/// [`run_hook_for`] with this directory of Mimir's sockets in the entry.
fn run_hook_in(
    checker: &HookSender,
    agents: HostAgents,
    directory: &str,
    socket: Option<&Path>,
    input: &[u8],
) -> (Output, Duration) {
    // The entry that asks: what these tests are about is what the checker
    // judges and says to Claude Code, by the shell with the short deadline.
    // It is the entry of before 1 January 2027, and what every entry does
    // outside of a pane of Mimir. The entry a setup writes today holds its
    // questions in a pane (`docs/SPEC.md`, "Mimir fragt im eigenen Fenster:
    // halten statt fragen"); `guard_hook/held.rs` is about that one.
    let command = remote_hooks::asking_check_command(checker, agents, directory)
        .expect("a command for the checker");
    run_command("/bin/sh", &command, &[], socket, input)
}

/// Runs a command of a hook with this shell as Claude Code does (`-c`),
/// with these variables besides the socket and the mark, and says how it
/// ended and how long it took.
fn run_command(
    shell: &str,
    command: &str,
    variables: &[(&str, &str)],
    socket: Option<&Path>,
    input: &[u8],
) -> (Output, Duration) {
    let mut hook = Command::new(shell);
    for (name, value) in variables {
        hook.env(name, value);
    }
    hook.arg("-c")
        .arg(command)
        .env_remove("MIMIR_HOOK_SOCKET")
        .env("MIMIR_PANE_MARK", MARK)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(socket) = socket {
        hook.env("MIMIR_HOOK_SOCKET", socket);
    }
    let started = Instant::now();
    let mut child = hook.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let input = input.to_vec();
    std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(child.wait_with_output());
    });
    let output = receiver
        .recv_timeout(BOUND + Duration::from_secs(5))
        .expect("the hook ends")
        .unwrap();
    (output, started.elapsed())
}

/// What the hook told Claude Code: the decision and the reason, or
/// nothing. It always ends with 0.
fn told(output: &Output) -> Option<(String, String)> {
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    if output.stdout.is_empty() {
        return None;
    }
    let said: Value = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("no JSON: {:?}", String::from_utf8_lossy(&output.stdout)));
    let specific = &said["hookSpecificOutput"];
    assert_eq!(specific["hookEventName"], "PreToolUse");
    Some((
        specific["permissionDecision"].as_str().unwrap().to_owned(),
        specific["permissionDecisionReason"]
            .as_str()
            .unwrap()
            .to_owned(),
    ))
}

/// The hook asked Claude Code to ask its user, for this rule.
fn asks(output: &Output, rule: &str) {
    let (decision, reason) = told(output).expect("a decision");
    assert_eq!(decision, "ask");
    assert!(reason.contains(rule), "{reason} does not name {rule}");
}

/// A core with its socket for hooks, its log and the user's own pattern of
/// the table, in a directory of the test.
struct Mimir {
    directory: tempfile::TempDir,
    socket: PathBuf,
    core: Option<Core>,
    _events: tokio::sync::mpsc::Receiver<mimir_proto::Event>,
}

impl Mimir {
    fn start() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let at = |name: &str| directory.path().join(name);
        for private in ["run", "data"] {
            std::fs::create_dir(at(private)).unwrap();
            std::fs::set_permissions(at(private), std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let table: Value = serde_json::from_str(CASES).unwrap();
        let store = Store::open(&at("data")).unwrap();
        for words in table["own"].as_array().unwrap() {
            store
                .put(
                    mimir_core::access::DANGER_KIND,
                    &Store::new_id().unwrap(),
                    &json!({ "words": words }),
                )
                .unwrap();
        }
        let socket = at("run").join("hook.sock");
        let hooks = HookListener::bind(&socket, &at("audit")).unwrap();
        let (core, events) = Core::start(CoreOptions {
            shell: "/bin/sh".into(),
            data: Some(at("data")),
            hooks: Some(hooks),
            ..CoreOptions::default()
        });
        Self {
            directory,
            socket,
            core: Some(core),
            _events: events,
        }
    }

    /// Every byte of every file below the directory of the logs.
    fn logs(&self) -> Vec<u8> {
        fn walk(path: &Path, into: &mut Vec<u8>) {
            let Ok(entries) = std::fs::read_dir(path) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, into);
                } else if let Ok(bytes) = std::fs::read(&path) {
                    into.extend_from_slice(&bytes);
                }
            }
        }
        let mut all = Vec::new();
        walk(&self.directory.path().join("audit"), &mut all);
        all
    }
}

impl Drop for Mimir {
    fn drop(&mut self) {
        if let Some(core) = self.core.take() {
            let runtime = tokio::runtime::Handle::try_current();
            if let Ok(runtime) = runtime {
                runtime.spawn(core.stop());
            }
        }
    }
}

/// A socket of the test in the place of Mimir: each connection is handed
/// to `serve` on a thread of its own.
fn fake_mimir(serve: fn(UnixStream)) -> (tempfile::TempDir, PathBuf) {
    let place = tempfile::tempdir().unwrap();
    std::fs::set_permissions(place.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = place.path().join("hook.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || serve(stream));
        }
    });
    (place, socket)
}

/// Reads the line of the hook.
fn read_line(stream: &UnixStream) -> Vec<u8> {
    let mut line = Vec::new();
    let _ = BufReader::new(stream).read_until(b'\n', &mut line);
    line
}

/// Sends one line to a socket and reads the answer, at most five seconds.
fn exchange(socket: &Path, line: &[u8]) -> Vec<u8> {
    let mut stream = UnixStream::connect(socket).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let _ = stream.write_all(line);
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let mut answer = Vec::new();
    let _ = stream.read_to_end(&mut answer);
    answer
}

/// The processes of this process group whose name starts with one of
/// these.
fn members(group: u32, names: &[&str]) -> Vec<i32> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir("/proc").unwrap().flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<i32>() else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        // `pid (comm) state ppid pgrp …`; the name may hold blanks.
        let (Some(open), Some(close)) = (stat.find('('), stat.rfind(')')) else {
            continue;
        };
        let name = &stat[open + 1..close];
        let rest: Vec<&str> = stat[close + 1..].split_whitespace().collect();
        if rest.get(2).and_then(|g| g.parse::<u32>().ok()) == Some(group)
            && names.iter().any(|wanted| name.starts_with(wanted))
        {
            found.push(pid);
        }
    }
    found
}

/// Whether this shell of the tests is on this machine; a missing one is
/// said as a skip (`/bin/sh` is always there and is not asked for).
#[track_caller]
fn shell_is_there(shell: &str) -> bool {
    let program = match shell {
        "/bin/sh" => return true,
        "/bin/dash" => "dash",
        "/bin/bash" => "bash",
        "/bin/busybox" => "busybox",
        other => panic!("a shell the tests do not know: {other}"),
    };
    // The list looks at more places than the one the tests start; the
    // shell counts only where it is at the path that is run here.
    let there = mimir_testkit::programs::find(program).is_some() && Path::new(shell).exists();
    if !there {
        mimir_testkit::skip(&mimir_testkit::programs::missing(program));
    }
    there
}

/// A socket that answers every check with this line, in the place of Mimir.
fn answers(directory: &Path, line: &'static [u8]) -> PathBuf {
    let path = directory.join("hook.sock");
    let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else {
                return;
            };
            let mut asked = Vec::new();
            let _ = std::io::Read::read_to_end(&mut stream, &mut asked);
            let _ = stream.write_all(line);
        }
    });
    path
}
