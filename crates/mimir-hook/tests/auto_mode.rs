//! What `mimir-hook check` would do in a pane in auto mode if the owner
//! switched that on (`docs/SPEC.md`, "Automodus eines Panes", "Hooks";
//! `mimir_judge::call::HOOKS_FOLLOW_AUTO_MODE` is off, and `tests/check.rs`
//! holds that): the word `auto` lifts two questions, and only from a listener
//! that can be the Mimir of the pane (`src/answerer.rs`).
//!
//! The switch `--auto-mode` is read by a build with debug assertions alone, as
//! the others are (`tests/every_mimir.rs`).
#![cfg(debug_assertions)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Value};

/// A listener in the directory `name` below `place` that answers every line
/// with this one. This test program listens, and it is the parent of the
/// program under test, as a Mimir is above the shell of its pane.
fn listens(place: &Path, name: &str, answer: &'static str) -> PathBuf {
    let directory = place.join(name);
    std::fs::create_dir(&directory).unwrap();
    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = directory.join("hook.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut line = Vec::new();
            let _ = BufReader::new(&stream).read_until(b'\n', &mut line);
            let mut stream = stream;
            let _ = stream.write_all(answer.as_bytes());
        }
    });
    socket
}

/// What the program decides about a command: `ask`, `deny` or `none`.
fn decided(runtime: &Path, socket: &Path, follows: bool, command: &str) -> String {
    let event = json!({
        "session_id": "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10",
        "cwd": "/home/dev/project",
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    let mut hook = Command::new(env!("CARGO_BIN_EXE_mimir-hook"));
    hook.args(["check", "--runtime"])
        .arg(runtime)
        .args(["--home", "/home/dev"]);
    if follows {
        hook.args(["--auto-mode", "follow"]);
    }
    let mut child = hook
        .env("MIMIR_HOOK_SOCKET", socket)
        .env("MIMIR_PANE_MARK", "0123456789abcdef0123456789abcdef")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin
        .write_all(&serde_json::to_vec(&event).unwrap())
        .unwrap();
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(0));
    if output.stdout == b"none\n" {
        return "none".to_owned();
    }
    let said: Value = serde_json::from_slice(&output.stdout).expect("a decision");
    said["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .expect("a word")
        .to_owned()
}

/// The production change this fails for: the word lifting a denial or a
/// question of the hard list, `none` lifting anything, or, switched on, the
/// word lifting nothing.
#[test]
fn switched_on_the_word_lifts_two_questions_and_no_more() {
    let place = tempfile::tempdir().unwrap();
    let auto = listens(place.path(), "mimir-rs", "auto\n");
    for (command, wanted) in [
        ("rm -rf build", "none"),
        ("ssh build@host uptime", "none"),
        ("rm -rf /", "ask"),
        ("rm -rf ../other", "ask"),
        ("cd / && rm -rf etc", "ask"),
        ("sudo ls", "ask"),
        ("ssh host 'rm -rf /'", "ask"),
        ("cat ~/.ssh/id_ed25519", "deny"),
    ] {
        let said = decided(place.path(), &auto, true, command);
        assert_eq!(said, wanted, "{command}");
    }
    let elsewhere = tempfile::tempdir().unwrap();
    let none = listens(elsewhere.path(), "mimir-rs", "none\n");
    assert_eq!(decided(elsewhere.path(), &none, true, "rm x"), "ask");
    // And off, as it is delivered.
    assert_eq!(decided(place.path(), &auto, false, "rm x"), "ask");
}

/// The production change this fails for: the word counting from a socket
/// that lies nowhere a Mimir makes one.
#[test]
fn switched_on_the_word_counts_only_from_the_place_of_mimirs_sockets() {
    let place = tempfile::tempdir().unwrap();
    let forged = tempfile::tempdir().unwrap();
    let elsewhere = listens(forged.path(), "mimir-rs", "auto\n");
    let misnamed = listens(place.path(), "somebody", "auto\n");
    for socket in [elsewhere, misnamed] {
        let said = decided(place.path(), &socket, true, "rm -rf build");
        assert_eq!(said, "ask", "{}", socket.display());
    }
}
