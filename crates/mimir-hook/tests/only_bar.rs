//! `mimir-hook check bar=…`: the hook of this machine decides nothing but a
//! bar list (`docs/SPEC.md`, "Nur sperren auf diesem Rechner").
//!
//! Only in a build with debug assertions, as `wire.rs`: the tests keep the
//! program away from the real place of Mimir's sockets by `--runtime`.
#![cfg(debug_assertions)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

/// What the program tells Claude Code of this command, with these words
/// behind `check`: the decision, or `None`.
fn told(bar: Option<&str>, socket: Option<&Path>, command: &str) -> Option<String> {
    let event = json!({
        "cwd": "/home/dev/project",
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    let mut hook = Command::new(env!("CARGO_BIN_EXE_mimir-hook"));
    hook.arg("check")
        .args(bar)
        .args(["--runtime", "/nonexistent", "--home", "/home/dev"])
        .env_remove("MIMIR_HOOK_SOCKET")
        .env_remove("MIMIR_PANE_MARK")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    if let Some(socket) = socket {
        hook.env("MIMIR_HOOK_SOCKET", socket);
    }
    let mut child = hook.spawn().unwrap();
    let input = serde_json::to_vec(&event).unwrap();
    child.stdin.take().unwrap().write_all(&input).unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(0));
    if output.stdout == b"none\n" {
        return None;
    }
    let said: Value = serde_json::from_slice(&output.stdout).unwrap();
    let decision = &said["hookSpecificOutput"]["permissionDecision"];
    Some(decision.as_str().unwrap().to_owned())
}

/// Fails if the word is not read, if the list lets a file through that is
/// always denied, or if a word that is no list switches the questions off.
#[test]
fn the_word_behind_check_is_the_bar_and_nothing_else_is_decided() {
    let bar = Some("bar=dd,git:push:-f");
    for (command, by_the_list, usual) in [
        ("dd if=/dev/zero of=/dev/sda", Some("deny"), Some("ask")),
        ("git push -f", Some("deny"), Some("ask")),
        ("rm -r build", None, Some("ask")),
        ("ls", None, None),
        ("cat ~/.ssh/id_ed25519", Some("deny"), Some("deny")),
    ] {
        assert_eq!(
            told(bar, None, command).as_deref(),
            by_the_list,
            "{command}"
        );
        for word in [None, Some("bar="), Some("bar=a;b")] {
            let said = told(word, None, command);
            assert_eq!(said.as_deref(), usual, "{word:?} {command}");
        }
    }
}

/// Fails if the word in the entry, which is as strong as the file it stands
/// in, takes a question away that the Mimir of the pane asks.
#[test]
fn a_mimir_that_goes_by_no_such_mode_still_has_it_asked() {
    let place = tempfile::tempdir().unwrap();
    std::fs::set_permissions(place.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = place.path().join("hook.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut line = Vec::new();
            let _ = BufReader::new(&stream).read_until(b'\n', &mut line);
            let mut stream = stream;
            let _ = stream.write_all(b"ask rm\n");
        }
    });
    let said = told(Some("bar=dd"), Some(&socket), "rm -r build");
    assert_eq!(said.as_deref(), Some("ask"));
}
