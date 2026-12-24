//! `mimir-hook check` against a socket that is not Mimir's, and against a
//! call that keeps the judge busy (findings R20 and R21 of the seventh
//! review; `docs/SPEC.md`, "Hooks prüfen (PreToolUse)").

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const MARK: &str = "0123456789abcdef0123456789abcdef";
/// The most the program may take, with room for a busy machine.
const BOUND: Duration = Duration::from_millis(4500);

/// A socket in a directory of its own below `place` that answers every
/// connection with this line after this long, and hands on what it was
/// sent.
fn listens(
    place: &Path,
    name: &str,
    answer: &'static [u8],
    after: Duration,
) -> (PathBuf, Receiver<Vec<u8>>) {
    let directory = place.join(name);
    std::fs::create_dir(&directory).unwrap();
    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = directory.join("hook.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600)).unwrap();
    let (sender, seen) = mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let sender = sender.clone();
            std::thread::spawn(move || {
                let mut line = Vec::new();
                let _ = BufReader::new(&stream).read_until(b'\n', &mut line);
                let _ = sender.send(line);
                std::thread::sleep(after);
                let mut stream = stream;
                let _ = stream.write_all(answer);
            });
        }
    });
    (socket, seen)
}

fn event(command: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "session_id": "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10",
        "transcript_path": "/home/dev/.claude/projects/x/s.jsonl",
        "cwd": "/home/dev/project",
        "permission_mode": "default",
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
        "tool_use_id": "toolu_01ABC",
    }))
    .unwrap()
}

/// Runs `mimir-hook check` where the runtime directories of every Mimir of
/// this user lie in `runtime`, with this socket in the variable of the
/// pane (or without the variable).
fn check(runtime: &Path, socket: Option<&Path>, input: &[u8]) -> (Output, Duration) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mimir-hook"));
    command
        .args(["check", "--runtime"])
        .arg(runtime)
        .env_remove("MIMIR_HOOK_SOCKET")
        .env("MIMIR_PANE_MARK", MARK)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(socket) = socket {
        command.env("MIMIR_HOOK_SOCKET", socket);
    }
    let started = Instant::now();
    let mut child = command.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let input = input.to_vec();
    std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(child.wait_with_output());
    });
    let output = receiver
        .recv_timeout(BOUND + Duration::from_secs(5))
        .expect("the hook ends")
        .unwrap();
    (output, started.elapsed())
}

/// The decision and the reason the program told Claude Code, or none.
fn told(output: &Output) -> Option<(String, String)> {
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stderr.is_empty(), "{:?}", output.stderr);
    if output.stdout == b"none\n" {
        return None;
    }
    let said: Value = serde_json::from_slice(&output.stdout).unwrap();
    let specific = &said["hookSpecificOutput"];
    Some((
        specific["permissionDecision"].as_str().unwrap().to_owned(),
        specific["permissionDecisionReason"]
            .as_str()
            .unwrap()
            .to_owned(),
    ))
}

/// Finding R20 of the seventh review: with a socket in the variable only
/// that one was asked. An agent that starts another agent with a socket of
/// its own, which answers `none`, kept the call from the real Mimir: the
/// user's own patterns did not count, and nothing stood in its log.
///
/// The production change this fails for: asking only the socket the
/// variable names, or asking the others one after another so that one
/// that never answers leaves them no time.
#[test]
fn a_socket_in_the_variable_does_not_keep_the_call_from_the_real_mimir() {
    let now = Duration::ZERO;
    let forged_place = tempfile::tempdir().unwrap();
    let runtime = tempfile::tempdir().unwrap();
    let (forged, forged_saw) = listens(forged_place.path(), "x", b"none\n", now);
    // The real one knows a pattern of the user's that this command fits.
    let (_, real_saw) = listens(runtime.path(), "mimir-rs", b"ask own\n", now);
    let (output, took) = check(runtime.path(), Some(&forged), &event("make deploy"));
    let (decision, reason) = told(&output).expect("a decision");
    assert_eq!(decision, "ask");
    assert!(reason.contains("(rule own)"), "{reason}");
    assert!(took < BOUND, "{took:?}");
    // Both were asked, with the same line.
    let wait = Duration::from_secs(2);
    let to_forged = forged_saw
        .recv_timeout(wait)
        .expect("the socket of the variable is asked");
    let to_real = real_saw
        .recv_timeout(wait)
        .expect("the real Mimir is asked");
    assert_eq!(to_forged, to_real);
    assert!(to_real.ends_with(b"\n"));

    // A forged socket that never answers costs the question of the real
    // one nothing: it is still the real one's rule that is told.
    let forged_place = tempfile::tempdir().unwrap();
    let runtime = tempfile::tempdir().unwrap();
    let (forged, _held) = listens(forged_place.path(), "x", b"none\n", Duration::from_secs(30));
    let (_, _saw) = listens(runtime.path(), "mimir-rs-dev", b"deny ssh_files\n", now);
    let (output, took) = check(runtime.path(), Some(&forged), &event("make deploy"));
    assert_eq!(told(&output).expect("a decision").0, "deny");
    assert!(took < BOUND, "{took:?}");
}

/// The Mimir of the pane, named by the variable and found again in the
/// place of the system, is asked once: twice would be two entries in its
/// log and two of the checks a pane has in a second.
#[test]
fn the_mimir_of_the_pane_is_asked_once() {
    let runtime = tempfile::tempdir().unwrap();
    let (socket, saw) = listens(runtime.path(), "mimir-rs", b"none\n", Duration::ZERO);
    let (output, _) = check(runtime.path(), Some(&socket), &event("ls"));
    assert_eq!(told(&output), None);
    assert!(saw.recv_timeout(Duration::from_secs(2)).is_ok());
    assert!(saw.recv_timeout(Duration::from_millis(300)).is_err());
    // By another spelling of the same path as well.
    let spelled = runtime.path().join("mimir-rs").join(".").join("hook.sock");
    let (output, _) = check(runtime.path(), Some(&spelled), &event("ls"));
    assert_eq!(told(&output), None);
    assert!(saw.recv_timeout(Duration::from_secs(2)).is_ok());
    assert!(saw.recv_timeout(Duration::from_millis(300)).is_err());
}

/// More directories of Mimir's name than are asked: the call is asked
/// about, because who was not asked might have had a pattern for it.
#[test]
fn more_mimirs_than_are_asked_make_claude_code_ask() {
    let runtime = tempfile::tempdir().unwrap();
    for number in 0..40 {
        let directory = runtime.path().join(format!("mimir-rs-n{number}"));
        std::fs::create_dir(&directory).unwrap();
    }
    let (output, took) = check(runtime.path(), None, &event("ls"));
    let (decision, reason) = told(&output).expect("a decision");
    assert_eq!(decision, "ask");
    assert!(reason.contains("check_failed"), "{reason}");
    assert!(took < BOUND, "{took:?}");
}

/// Finding R21 of the seventh review: the program had a verdict of its own
/// only once the whole judge had run. A call that keeps the judge busy past
/// the three seconds of the program got a question ("mimir_late") where a
/// name written out in it must be a denial. One pass finds that name
/// first.
///
/// The production change this fails for: taking the first look
/// (`spells_what_is_refused`) away, on a machine where the judge needs
/// longer than the program has for this command (a Raspberry Pi with an
/// unoptimised build does); on a fast machine the judge itself denies in
/// time.
#[test]
fn a_call_that_keeps_the_judge_busy_is_still_denied_for_a_name_written_out() {
    // Just under the length that is read to its end, of words that each
    // write out to 64, read in every form the judge has.
    let mut command = String::from("cat ~/.ssh/id_ed25519");
    let word = format!(" {}{}", "{a,b}".repeat(6), "x".repeat(24));
    while command.len() + word.len() <= 64 * 1024 {
        command.push_str(&word);
    }
    let runtime = tempfile::tempdir().unwrap();
    let (output, took) = check(runtime.path(), None, &event(&command));
    let (decision, reason) = told(&output).expect("a decision");
    assert_eq!(decision, "deny", "{reason}");
    assert!(reason.contains("ssh_files"), "{reason}");
    assert!(took < BOUND, "{took:?}");
}
