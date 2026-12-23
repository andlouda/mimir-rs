//! `mimir-hook check`: the checking hook on this machine, as Claude Code
//! runs it for `PreToolUse` (docs/SPEC.md, "Hooks prüfen (PreToolUse)").
//!
//! The program sends the call to the socket in `MIMIR_HOOK_SOCKET` and
//! hands Claude Code exactly the verdict Mimir gives. The test stands in
//! for Mimir and answers every case of the shared table as the core judges
//! it (`crates/mimir-core/tests/guard.rs` holds the core to the same
//! table), so the two together say: what Claude Code is told is what the
//! core decided. Every way of failing ends in "ask" within the bound, and
//! the program always ends with 0.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

const CASES: &str = include_str!("../../mimir-core/tests/data/guard_cases.json");
const MARK: &str = "0123456789abcdef0123456789abcdef";
const BOUND: Duration = Duration::from_millis(4000);

/// The fields of each tool that are judged, and so sent.
fn judged(tool: &str) -> &'static [&'static str] {
    match tool {
        "Bash" => &["command"],
        "Read" | "Edit" | "Write" | "MultiEdit" => &["file_path"],
        "NotebookEdit" => &["notebook_path"],
        "Glob" => &["pattern", "path"],
        "Grep" => &["path", "glob"],
        _ => &[],
    }
}

fn private_place() -> (tempfile::TempDir, PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = directory.path().join("hook.sock");
    (directory, socket)
}

fn event(tool: &str, input: &Value) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "session_id": "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10",
        "transcript_path": "/home/dev/.claude/projects/x/s.jsonl",
        "cwd": "/home/dev/project",
        "permission_mode": "default",
        "hook_event_name": "PreToolUse",
        "tool_name": tool,
        "tool_input": input,
        "tool_use_id": "toolu_01ABC",
    }))
    .unwrap()
}

/// Runs `mimir-hook check` with the variables of a pane (or without the
/// socket) and this input; how it ended and how long it took.
fn check(socket: Option<&Path>, input: &[u8]) -> (Output, Duration) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mimir-hook"));
    command
        .arg("check")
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

/// The decision and the reason the program told Claude Code, or none.
fn told(output: &Output) -> Option<(String, String)> {
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stderr.is_empty(), "{:?}", output.stderr);
    // No decision is the one line `none`: the shell around the hook in the
    // settings takes no output at all for a failure (`docs/SPEC.md`, "Wenn
    // der Prüfer scheitert").
    if output.stdout == b"none\n" {
        return None;
    }
    let said: Value = serde_json::from_slice(&output.stdout).unwrap();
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

/// A listener in the place of Mimir that answers one connection.
fn answer_once(socket: &Path, answer: impl FnOnce(Vec<u8>, UnixStream) + Send + 'static) {
    let listener = UnixListener::bind(socket).unwrap();
    std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::thread::spawn(move || {
        if let Ok((stream, _)) = listener.accept() {
            let mut line = Vec::new();
            let _ = BufReader::new(&stream).read_until(b'\n', &mut line);
            answer(line, stream);
        }
    });
}

#[test]
fn every_case_of_the_table_reaches_claude_code_as_mimir_judged_it() {
    let table: Value = serde_json::from_str(CASES).unwrap();
    for case in table["cases"].as_array().unwrap() {
        let tool = case["tool"].as_str().unwrap().to_owned();
        let input = case["input"].clone();
        let decision = case["decision"].as_str().unwrap().to_owned();
        let rule = case["rule"].as_str().unwrap_or("").to_owned();
        let (_place, socket) = private_place();
        let (expected_tool, expected_input) = (tool.clone(), input.clone());
        let answer = if decision == "none" {
            "none\n".to_owned()
        } else {
            format!("{decision} {rule}\n")
        };
        answer_once(&socket, move |line, mut stream| {
            let sent: Value = serde_json::from_slice(&line).unwrap();
            let mut fields = Map::new();
            for name in judged(&expected_tool) {
                if let Some(value) = expected_input.get(*name).filter(|value| value.is_string()) {
                    fields.insert((*name).to_owned(), value.clone());
                }
            }
            assert_eq!(
                sent,
                json!({"v": 1, "mark": MARK, "check": {"tool_name": expected_tool, "tool_input": fields}})
            );
            let _ = stream.write_all(answer.as_bytes());
        });
        let (output, took) = check(Some(&socket), &event(&tool, &input));
        assert!(took < BOUND, "{took:?}");
        match told(&output) {
            None => assert_eq!(decision, "none", "{tool} {input}"),
            Some((said, reason)) => {
                assert_eq!(said, decision, "{tool} {input}");
                assert!(reason.contains(&rule), "{reason}");
            }
        }
    }
}

#[test]
fn without_the_socket_of_a_pane_nothing_is_decided() {
    let (output, took) = check(None, &event("Bash", &json!({"command": "rm -rf x"})));
    assert_eq!(told(&output), None);
    assert!(took < Duration::from_secs(2));
}

#[test]
fn a_socket_that_is_not_there_or_open_to_others_makes_claude_code_ask() {
    let (place, socket) = private_place();
    let (output, took) = check(Some(&socket), &event("Bash", &json!({"command": "ls"})));
    let (said, reason) = told(&output).expect("a decision");
    assert_eq!(said, "ask");
    assert!(reason.contains("mimir_unreachable"), "{reason}");
    assert!(took < BOUND);
    // A socket in a directory others may enter is not Mimir's.
    std::fs::set_permissions(place.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    let _listener = UnixListener::bind(&socket).unwrap();
    let (output, _) = check(Some(&socket), &event("Bash", &json!({"command": "ls"})));
    let (said, _) = told(&output).expect("a decision");
    assert_eq!(said, "ask");
}

/// This program has no rules of its own (`docs/SPEC.md`, "Wenn Mimir auf
/// diesem Rechner fehlt"): while Mimir is away it asks about every checked
/// call, an SSH file among them, and denies none by itself; outside a pane
/// of Mimir it decides nothing, whatever the call names. An emptied variable
/// is not a missing one.
#[test]
fn with_mimir_away_every_checked_call_is_asked_about_an_ssh_file_too() {
    let (_place, socket) = private_place();
    let key = event("Read", &json!({"file_path": "/home/dev/.ssh/id_ed25519"}));
    for away in [socket.as_path(), Path::new("")] {
        for input in [&key, &event("Bash", &json!({"command": "ls"}))] {
            let (output, took) = check(Some(away), input);
            let (said, reason) = told(&output).expect("a decision");
            assert_eq!(said, "ask");
            assert!(reason.contains("mimir_unreachable"), "{reason}");
            assert!(took < BOUND, "{took:?}");
        }
    }
    let (output, _) = check(None, &key);
    assert_eq!(told(&output), None);
}

#[test]
fn a_mimir_that_never_answers_makes_claude_code_ask_in_time() {
    let (_place, socket) = private_place();
    answer_once(&socket, |_, stream| {
        std::thread::sleep(Duration::from_secs(20));
        drop(stream);
    });
    let (output, took) = check(Some(&socket), &event("Bash", &json!({"command": "ls"})));
    let (said, _) = told(&output).expect("a decision");
    assert_eq!(said, "ask");
    assert!(took < BOUND, "{took:?}");
}

#[test]
fn an_answer_that_is_no_verdict_makes_claude_code_ask() {
    for answer in [
        &b"allow ok\n"[..],
        b"\n",
        b"deny ../x\n",
        b"ask rm and more\n",
        b"",
    ] {
        let (_place, socket) = private_place();
        let answer = answer.to_vec();
        answer_once(&socket, move |_, mut stream| {
            let _ = stream.write_all(&answer);
        });
        let (output, _) = check(Some(&socket), &event("Read", &json!({"file_path": "/a"})));
        let (said, reason) = told(&output).expect("a decision");
        assert_eq!(said, "ask");
        assert!(reason.contains("mimir_unreadable"), "{reason}");
    }
}

#[test]
fn input_too_large_or_unreadable_makes_claude_code_ask_without_asking_mimir() {
    let (_place, socket) = private_place();
    let listener = UnixListener::bind(&socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    let long = "x".repeat(70 * 1024);
    let (output, _) = check(Some(&socket), &event("Bash", &json!({ "command": long })));
    let (said, reason) = told(&output).expect("a decision");
    assert_eq!(said, "ask");
    assert!(reason.contains("too_long"), "{reason}");
    let (output, _) = check(Some(&socket), b"{not json");
    let (said, reason) = told(&output).expect("a decision");
    assert_eq!(said, "ask");
    assert!(reason.contains("check_failed"), "{reason}");
    // Nobody connected for either.
    assert!(listener.accept().is_err());
    // A tool the hook does not check: nothing.
    let (output, _) = check(Some(&socket), &event("WebFetch", &json!({"url": "x"})));
    assert_eq!(told(&output), None);
}

#[test]
fn input_that_never_ends_makes_claude_code_ask_in_time() {
    let (_place, socket) = private_place();
    let mut command = Command::new(env!("CARGO_BIN_EXE_mimir-hook"));
    command
        .arg("check")
        .env("MIMIR_HOOK_SOCKET", &socket)
        .env("MIMIR_PANE_MARK", MARK)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let started = Instant::now();
    let mut child = command.spawn().unwrap();
    // The input stays open and says nothing.
    let _stdin = child.stdin.take().unwrap();
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(child.wait_with_output());
    });
    let output = receiver
        .recv_timeout(BOUND + Duration::from_secs(5))
        .expect("the hook ends")
        .unwrap();
    assert!(started.elapsed() < BOUND);
    let (said, _) = told(&output).expect("a decision");
    assert_eq!(said, "ask");
}
