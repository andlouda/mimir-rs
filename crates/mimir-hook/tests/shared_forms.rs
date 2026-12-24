//! `mimir-hook check` held to the shared lists of the seventh review
//! (`mimir-core/tests/data/ssh_file_forms.json`), as the judge
//! (`mimir-judge/tests/shared_forms.rs`) and the two scripts of a host
//! (`mimir-core/tests/guard_scripts.rs`) are. Somebody stands in Mimir's
//! place and answers `none` to everything: what the program decides itself
//! must stand all the same.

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
    asked_by(&socket, &["other_terminal"], "other_terminal");
    not_asked_by(&socket, &["not_other_terminal"], "other_terminal");
    // Padding in front of a danger, beyond what is followed.
    let padded = format!("{}sudo rm -rf ~/work", ":;".repeat(4200));
    assert_eq!(said(&socket, &padded).expect("a decision").0, "ask");
    // Everyday commands with a variable stay silent.
    for command in ["echo $HOME", "for f in a b; do echo $f; done"] {
        assert_eq!(said(&socket, command), None, "{command}");
    }
}
