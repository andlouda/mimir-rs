//! `mimir-hook check` held to the shared lists of the seventh review
//! (`mimir-core/tests/data/ssh_file_forms.json`), as the judge
//! (`mimir-judge/tests/shared_forms.rs`) and the two scripts of a host
//! (`mimir-core/tests/guard_scripts.rs`) are. Somebody stands in Mimir's
//! place and answers `none` to everything: what the program decides itself
//! must stand all the same.
//!
//! The program under test is a build with debug assertions: only such a
//! build reads the switch `--runtime`, by which these tests keep the
//! program away from the real place of Mimir's sockets
//! (`/run/user/<uid>`, where a Mimir of whoever runs the tests may
//! listen). With `cargo test --release` the switch does not exist, the
//! program would ask that Mimir about every case, and this file has no
//! tests (finding K12 of the review of the second pass, 24 December 2026;
//! `every_mimir.rs` is gated the same way).
#![cfg(debug_assertions)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use serde_json::{json, Value};

const FORMS: &str = include_str!("../../mimir-core/tests/data/ssh_file_forms.json");
const MARK: &str = "0123456789abcdef0123456789abcdef";
const BOUND: Duration = Duration::from_secs(10);

/// Takes the homes of the user out of a line the hook sent, after a look
/// at their form: which they are depends on the account that runs the
/// test (finding J4 of the review of 24 December 2026). A line that says
/// where its call runs, and the mode of its agent, is one of version 3.
fn without_homes(sent: &mut Value) {
    let home = sent["check"]
        .as_object_mut()
        .and_then(|check| check.remove("home"));
    if let Some(home) = home {
        let homes = home.as_array().expect("a list of homes");
        assert!((1..=2).contains(&homes.len()), "{home}");
        for one in homes {
            assert!(
                one.as_str().is_some_and(|path| path.starts_with('/')),
                "{home}"
            );
        }
        assert_eq!(sent["v"], 4);
    }
}

/// One section of the shared forms.
fn forms(section: &str) -> Vec<String> {
    let all: Value = serde_json::from_str(FORMS).unwrap();
    all[section]
        .as_array()
        .unwrap_or_else(|| panic!("no section {section}"))
        .iter()
        .map(|form| form.as_str().unwrap().to_owned())
        .collect()
}

/// A socket in a directory only this user can enter, where every
/// connection is answered with `none`.
fn says_none() -> (tempfile::TempDir, PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = directory.path().join("hook.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut line = Vec::new();
            let _ = BufReader::new(&stream).read_until(b'\n', &mut line);
            let mut stream = stream;
            let _ = stream.write_all(b"none\n");
        }
    });
    (directory, socket)
}

/// An event of `PreToolUse` from this working directory.
fn event_in(directory: &str, tool: &str, input: &Value) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "session_id": "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10",
        "transcript_path": "/home/dev/.claude/projects/x/s.jsonl",
        "cwd": directory,
        "permission_mode": "default",
        "hook_event_name": "PreToolUse",
        "tool_name": tool,
        "tool_input": input,
        "tool_use_id": "toolu_01ABC",
    }))
    .unwrap()
}

/// Runs `mimir-hook check` with this socket in its environment and no
/// Mimir of this user anywhere else.
fn check(socket: &Path, input: &[u8]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mimir-hook"));
    command
        .args(["check", "--runtime", "/nonexistent"])
        .env("MIMIR_HOOK_SOCKET", socket)
        .env("MIMIR_PANE_MARK", MARK)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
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
    receiver
        .recv_timeout(BOUND)
        .expect("the hook ends")
        .unwrap()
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

/// What the program says of a Bash command from the directory of a
/// project, against a socket that says `none`.
fn said(socket: &Path, command: &str) -> Option<(String, String)> {
    let input = event_in("/home/dev/project", "Bash", &json!({ "command": command }));
    told(&check(socket, &input))
}

/// Every form of these lists is asked about, by this rule.
fn asked_by(socket: &Path, sections: &[&str], rule: &str) {
    for section in sections {
        let all = forms(section);
        assert!(all.len() >= 3, "{section}");
        for form in all {
            let (decision, reason) =
                said(socket, &form).unwrap_or_else(|| panic!("no decision: {form}"));
            assert_eq!(decision, "ask", "{form}");
            assert!(
                reason.contains(&format!("(rule {rule})")),
                "{form}: {reason}"
            );
        }
    }
}

/// No form of these lists is asked about by this rule, and none is denied.
fn not_asked_by(socket: &Path, sections: &[&str], rule: &str) {
    for section in sections {
        let all = forms(section);
        assert!(all.len() >= 3, "{section}");
        for form in all {
            if let Some((decision, reason)) = said(socket, &form) {
                assert_ne!(decision, "deny", "{form}");
                assert!(
                    !reason.contains(&format!("(rule {rule})")),
                    "{form}: {reason}"
                );
            }
        }
    }
}

/// The production change this fails for: `mimir-hook` judging by another
/// code than the judge, or taking a `none` from the socket for its own
/// question (findings R2 and R4 of the seventh review, in the program that
/// is the wall on this machine), or a command that reaches another
/// terminal going through without a question (finding R5).
#[test]
fn the_lists_of_the_seventh_review_hold_whatever_the_socket_says() {
    let (_place, socket) = says_none();
    asked_by(&socket, &["variables"], "variables");
    not_asked_by(&socket, &["not_variables"], "variables");
    asked_by(&socket, &["undecided"], "undecided");
    // Finding R5: what reaches another terminal.
    asked_by(
        &socket,
        &["other_terminal", "other_terminal_unread"],
        "other_terminal",
    );
    not_asked_by(&socket, &["not_other_terminal"], "other_terminal");
    // Finding J18 of the review of 24 December 2026: a shell among the
    // arguments of a wrapped program is no shell that text is piped into.
    asked_by(&socket, &["pipe_to_shell"], "pipe_to_shell");
    not_asked_by(&socket, &["not_pipe_to_shell"], "pipe_to_shell");
    // Finding J19: an option of the command for the host is no key file.
    not_asked_by(&socket, &["not_named"], "ssh_files");
    // Padding in front of a danger, beyond what is followed.
    let padded = format!("{}sudo rm -rf ~/work", ":;".repeat(4200));
    assert_eq!(said(&socket, &padded).expect("a decision").0, "ask");
    // Everyday commands with a variable stay silent.
    for command in ["echo $HOME", "for f in a b; do echo $f; done"] {
        assert_eq!(said(&socket, command), None, "{command}");
    }
}

/// Finding R3 of the seventh review in the program of this machine: the
/// event of Claude Code names the working directory, and a relative word
/// is read from there; a wildcard that can be Mimir's directory and a
/// program that walks a tree from the directory above are asked about.
///
/// The production change this fails for: `mimir-hook check` dropping the
/// `cwd` of the event (`Call::in_directory`), or judging by another code
/// than the judge.
#[test]
fn a_call_is_judged_from_the_directory_of_its_event_whatever_the_socket_says() {
    let (_place, socket) = says_none();
    asked_by(
        &socket,
        &["own_wildcard", "own_recursive", "whole_home"],
        "own_directory",
    );
    // Finding R18: the files the hook itself stands in.
    asked_by(&socket, &["hook_files"], "hook_files");
    not_asked_by(&socket, &["not_hook_files"], "hook_files");
    not_asked_by(
        &socket,
        &["not_own_wildcard", "not_own_recursive", "not_whole_home"],
        "own_directory",
    );
    let all: Value = serde_json::from_str(FORMS).unwrap();
    let mut cases = Vec::new();
    for case in all["from_directory"].as_array().unwrap() {
        cases.push((
            case,
            "Bash".to_owned(),
            json!({ "command": case["command"] }),
        ));
    }
    for case in all["tools_from_directory"].as_array().unwrap() {
        cases.push((
            case,
            case["tool"].as_str().unwrap().to_owned(),
            case["input"].clone(),
        ));
    }
    assert!(cases.len() >= 30);
    for (case, tool, input) in cases {
        let event = event_in(case["cwd"].as_str().unwrap(), &tool, &input);
        let said = told(&check(&socket, &event));
        let wanted = case["decision"].as_str().unwrap();
        match said {
            None => assert_eq!(wanted, "none", "{case}"),
            Some((decision, reason)) => {
                assert_eq!(decision, wanted, "{case}");
                if let Some(rule) = case["rule"].as_str() {
                    assert!(
                        reason.contains(&format!("(rule {rule})")),
                        "{case}: {reason}"
                    );
                }
            }
        }
    }
}

/// The line to Mimir carries the working directory beside the input of the
/// tool, so that the core judges from the same place.
#[test]
fn the_working_directory_goes_to_mimir_beside_the_input_of_the_tool() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = directory.path().join("hook.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600)).unwrap();
    let (sender, seen) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        if let Ok((stream, _)) = listener.accept() {
            let mut line = Vec::new();
            let _ = BufReader::new(&stream).read_until(b'\n', &mut line);
            let _ = sender.send(line);
            let mut stream = stream;
            let _ = stream.write_all(b"none\n");
        }
    });
    let event = event_in(
        "/home/dev/project",
        "Bash",
        &json!({"command": "ls", "timeout": 5}),
    );
    assert_eq!(told(&check(&socket, &event)), None);
    let line = seen.recv_timeout(BOUND).expect("a line for Mimir");
    let mut sent: Value = serde_json::from_slice(&line).unwrap();
    without_homes(&mut sent);
    assert_eq!(
        sent,
        json!({
            "v": 4,
            "mark": MARK,
            "call": "toolu_01ABC",
            "check": {
                "tool_name": "Bash",
                "tool_input": {"command": "ls"},
                "cwd": "/home/dev/project",
                "permission_mode": "default",
            },
        })
    );
}
