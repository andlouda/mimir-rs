//! `mimir-hook record <level>`: the recording hook on this machine, as
//! Claude Code runs it ("Aufzeichnung der Agenten" in docs/SPEC.md).
//!
//! The test stands in for Mimir and takes the one line the program sends.
//! It must carry only what the level takes, never the output of a tool,
//! the environment or the directory, and the program never writes
//! anything and always ends with 0, quickly.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const MARK: &str = "0123456789abcdef0123456789abcdef";
const BOUND: Duration = Duration::from_millis(3000);

fn place() -> (tempfile::TempDir, PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = directory.path().join("hook.sock");
    (directory, socket)
}

fn listen(socket: &Path) -> Receiver<Vec<u8>> {
    let listener = UnixListener::bind(socket).unwrap();
    std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600)).unwrap();
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut line = Vec::new();
            let _ = BufReader::new(&stream).read_until(b'\n', &mut line);
            let _ = stream.write_all(b"\n");
            let _ = sender.send(line);
        }
    });
    receiver
}

/// Runs `mimir-hook record <level>` with the variables of a pane and this
/// input; it must end quietly with 0 within the bound.
fn run(level: &str, socket: Option<&Path>, input: &Value) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mimir-hook"));
    command
        .args(["record", level])
        .env_remove("MIMIR_HOOK_SOCKET")
        .env("MIMIR_PANE_MARK", MARK)
        .env("GITHUB_TOKEN", "env-secret-never-sent")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(socket) = socket {
        command.env("MIMIR_HOOK_SOCKET", socket);
    }
    let started = Instant::now();
    let mut child = command.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let input = serde_json::to_vec(input).unwrap();
    std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let output = child.wait_with_output().unwrap();
    assert!(started.elapsed() < BOUND, "{:?}", started.elapsed());
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stdout.is_empty());
    assert!(output.stderr.is_empty());
}

/// The record in a line the program sent.
fn record_of(line: &[u8]) -> Value {
    let message: Value = serde_json::from_slice(line).unwrap();
    assert_eq!(message["v"], 1);
    assert_eq!(message["mark"], MARK);
    assert_eq!(message.as_object().unwrap().len(), 3, "{message}");
    message["record"].clone()
}

#[test]
fn a_tool_call_is_sent_with_its_command_and_nothing_of_its_output() {
    let (_place, socket) = place();
    let lines = listen(&socket);
    run(
        "actions",
        Some(&socket),
        &json!({
            "session_id": "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10",
            "transcript_path": "/home/dev/.claude/projects/x/s.jsonl",
            "cwd": "/home/dev/project",
            "hook_event_name": "PostToolUse",
            "tool_name": "Write",
            "tool_input": {"file_path": "/home/dev/project/a.rs", "content": "content-never-sent"},
            "tool_response": {"success": true, "output": "output-never-sent"},
            "tool_use_id": "toolu_01ABC",
            "duration_ms": 7,
        }),
    );
    let line = lines.recv_timeout(BOUND).expect("a line");
    let text = String::from_utf8_lossy(&line).into_owned();
    for never in [
        "content-never-sent",
        "output-never-sent",
        "env-secret-never-sent",
        "transcript_path",
        "cwd",
    ] {
        assert!(!text.contains(never), "{never} in {text}");
    }
    assert_eq!(
        record_of(&line),
        json!({
            "event": "PostToolUse",
            "tool_name": "Write",
            "subject": "/home/dev/project/a.rs",
            "tool_use_id": "toolu_01ABC",
            "session_id": "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10",
            "duration_ms": 7,
        })
    );
}

#[test]
fn prompts_and_answers_go_only_at_their_level() {
    let prompt = json!({"hook_event_name": "UserPromptSubmit", "prompt": "secret-prompt"});
    let (_place, socket) = place();
    let lines = listen(&socket);
    run("actions", Some(&socket), &prompt);
    assert!(lines.recv_timeout(Duration::from_millis(500)).is_err());

    let (_place, socket) = place();
    let lines = listen(&socket);
    run("prompts", Some(&socket), &prompt);
    let record = record_of(&lines.recv_timeout(BOUND).expect("a line"));
    assert_eq!(record["text"], "secret-prompt");

    // The answer of a subagent: its text at the level of prompts only.
    let stop = json!({
        "hook_event_name": "SubagentStop",
        "agent_id": "agent_7",
        "agent_type": "Explore",
        "last_assistant_message": "secret-answer",
    });
    let (_place, socket) = place();
    let lines = listen(&socket);
    run("actions", Some(&socket), &stop);
    let record = record_of(&lines.recv_timeout(BOUND).expect("a line"));
    assert!(record.get("text").is_none(), "{record}");
    assert_eq!(record["agent_type"], "Explore");

    // A long text is cut to its characters.
    let (_place, socket) = place();
    let lines = listen(&socket);
    let long = json!({"hook_event_name": "Stop", "last_assistant_message": "ä".repeat(9000)});
    run("prompts", Some(&socket), &long);
    let record = record_of(&lines.recv_timeout(BOUND).expect("a line"));
    assert_eq!(record["text"].as_str().unwrap().chars().count(), 4096);
}

#[test]
fn without_a_socket_or_for_another_event_nothing_is_sent() {
    run(
        "actions",
        None,
        &json!({"hook_event_name": "PostToolUse", "tool_name": "Bash"}),
    );
    let (_place, socket) = place();
    let lines = listen(&socket);
    for input in [
        json!({"hook_event_name": "PreToolUse", "tool_name": "Bash"}),
        json!({"hook_event_name": "Notification", "message": "x"}),
        json!([1, 2, 3]),
        json!("PostToolUse"),
    ] {
        run("actions", Some(&socket), &input);
    }
    assert!(lines.recv_timeout(Duration::from_millis(500)).is_err());
}

#[test]
fn a_field_of_another_form_is_left_out_and_not_the_line() {
    let (_place, socket) = place();
    let lines = listen(&socket);
    run(
        "actions",
        Some(&socket),
        &json!({
            "hook_event_name": "SessionStart",
            "source": "Not A Word",
            "session_id": "has spaces in it",
            "tool_use_id": 42,
        }),
    );
    let record = record_of(&lines.recv_timeout(BOUND).expect("a line"));
    assert_eq!(record, json!({"event": "SessionStart"}));
}
