//! `mimir-hook check` beside a Mimir that reads the line of a check as it
//! was before the line said where the call runs (finding J8 of the review
//! of 24 December 2026; `docs/SPEC.md`, "Hooks prüfen (PreToolUse)", "Alt
//! und neu nebeneinander").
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
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use serde_json::{json, Value};

const MARK: &str = "0123456789abcdef0123456789abcdef";
const BOUND: Duration = Duration::from_secs(10);

/// A socket where a core of before listens: it answers `refusal` to every
/// line that is not exactly one of version 1 with the tool and its input,
/// and `answer` to one that is. It hands on every line it was sent.
fn core_of_before(
    refusal: &'static [u8],
    answer: &'static [u8],
) -> (tempfile::TempDir, PathBuf, Receiver<Value>) {
    let place = tempfile::tempdir().unwrap();
    std::fs::set_permissions(place.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = place.path().join("hook.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600)).unwrap();
    let (sender, seen) = mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut line = Vec::new();
            let _ = BufReader::new(&stream).read_until(b'\n', &mut line);
            let sent: Value = serde_json::from_slice(&line).unwrap_or(Value::Null);
            let check = sent["check"].as_object();
            let as_before = sent["v"] == 1
                && check.is_some_and(|check| {
                    check
                        .keys()
                        .all(|key| key == "tool_name" || key == "tool_input")
                });
            let _ = sender.send(sent);
            let mut stream = stream;
            let _ = stream.write_all(if as_before { answer } else { refusal });
        }
    });
    (place, socket, seen)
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
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(child.wait_with_output());
    });
    receiver
        .recv_timeout(BOUND)
        .expect("the hook ends")
        .unwrap()
}

/// The rule of the question the program told Claude Code, or none.
fn asked(output: &Output) -> Option<String> {
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stderr.is_empty(), "{:?}", output.stderr);
    if output.stdout == b"none\n" {
        return None;
    }
    let said: Value = serde_json::from_slice(&output.stdout).unwrap();
    let specific = &said["hookSpecificOutput"];
    assert_eq!(specific["permissionDecision"], "ask");
    Some(
        specific["permissionDecisionReason"]
            .as_str()
            .unwrap()
            .to_owned(),
    )
}

/// Finding J8: a new hook beside an older Mimir (the installed one, while
/// the one under development runs; or two devices on one host account)
/// sent a line the older core calls unreadable, for every call of every
/// pane: every checked call asked.
///
/// The production change this fails for: taking `unreadable` (or `newer`)
/// for the verdict on a line that said where the call runs or the mode of
/// the agent, instead of saying the call once more in the next older form,
/// down to version 1; or saying one form twice.
#[test]
fn a_core_of_before_is_asked_once_more_in_the_form_it_reads() {
    let refusals: [&'static [u8]; 2] = [b"ask unreadable\n", b"ask newer\n"];
    for refusal in refusals {
        let (_place, socket, seen) = core_of_before(refusal, b"none\n");
        assert_eq!(asked(&check(&socket, &event("ls"))), None);
        let newest = seen.recv_timeout(BOUND).expect("the line of today");
        assert_eq!(newest["v"], 4);
        assert_eq!(newest["call"], "toolu_01ABC");
        assert_eq!(newest["check"]["permission_mode"], "default");
        let moded = seen.recv_timeout(BOUND).expect("the line with the mode");
        assert_eq!(moded["v"], 3);
        assert_eq!(moded.get("call"), None);
        assert_eq!(moded["check"]["permission_mode"], "default");
        let first = seen.recv_timeout(BOUND).expect("the line with the place");
        let second = seen.recv_timeout(BOUND).expect("the line of before");
        assert_eq!(first["v"], 2);
        assert_eq!(first["check"]["cwd"], "/home/dev/project");
        assert_eq!(first["check"].get("permission_mode"), None);
        assert_eq!(
            second,
            json!({
                "v": 1,
                "mark": MARK,
                "check": {"tool_name": "Bash", "tool_input": {"command": "ls"}},
            })
        );
        // The one line after them is no call either: the hook asks nothing.
        let word = seen.recv_timeout(BOUND).expect("the last word");
        assert!(word.get("settled").is_some(), "{word}");
        assert!(seen.recv_timeout(Duration::from_millis(300)).is_err());
    }
    // What the older core says of the call in its own form is taken.
    let (_place, socket, _seen) = core_of_before(b"ask unreadable\n", b"ask own\n");
    let reason = asked(&check(&socket, &event("make deploy"))).expect("a question");
    assert!(reason.contains("(rule own)"), "{reason}");
    // A core that reads none of the four forms is asked four times and no
    // more, and its word stands.
    let (_place, socket, seen) = core_of_before(b"ask unreadable\n", b"ask unreadable\n");
    let reason = asked(&check(&socket, &event("ls"))).expect("a question");
    assert!(reason.contains("(rule unreadable)"), "{reason}");
    for _ in 0..4 {
        let line = seen.recv_timeout(BOUND).expect("the call once more");
        assert!(line.get("check").is_some(), "{line}");
    }
    // The one line after them is no call: it says that the user is asked
    // (docs/SPEC.md, "Woher der Kern von der Frage weiß").
    let last = seen.recv_timeout(BOUND).expect("the last word");
    let named = json!({"v": 1, "asked": "unreadable", "mark": MARK, "call": "toolu_01ABC"});
    assert_eq!(last, named);
    assert!(seen.recv_timeout(Duration::from_millis(300)).is_err());
}

/// The same for the word that the user is asked, which names its call since the
/// review of `9d07e04f..0f95595d`: a core of before takes the line for a lost
/// one. The production change this fails for: that core not hearing of the
/// question in the form it reads; or hearing it twice where it read the first.
#[test]
fn a_core_of_before_hears_of_a_question_without_the_name_of_its_call() {
    for (refusal, is_said_again) in [
        (&b"ask unreadable\n"[..], true),
        (b"\n", true),
        (b"", true),
        (b"ask rm\n", false),
    ] {
        let (_place, socket, seen) = core_of_before(refusal, b"none\n");
        let reason = asked(&check(&socket, &event("rm -rf x"))).expect("a question");
        assert!(reason.contains("(rule "), "{reason}");
        let mut words = Vec::new();
        while let Ok(line) = seen.recv_timeout(Duration::from_millis(400)) {
            if line.get("asked").is_some() {
                words.push(line);
            }
        }
        let names: Vec<Option<&str>> = words.iter().map(|word| word["call"].as_str()).collect();
        let wanted = [Some("toolu_01ABC"), None];
        let count = if is_said_again { 2 } else { 1 };
        assert_eq!(names, wanted[..count], "{words:?}");
    }
}

/// The program sends the permission mode of the agent as both scripts on a
/// host do, held to their table.
///
/// The production change this fails for: sending what the event says as it
/// stands, or another list of words.
#[test]
fn the_mode_of_the_agent_is_sent_as_one_word_of_the_list() {
    let table: Value = serde_json::from_str(include_str!(
        "../../mimir-core/tests/data/permission_modes.json"
    ))
    .unwrap();
    for case in table["cases"].as_array().unwrap() {
        // Every line is answered as it comes: the first one counts.
        let (_place, socket, seen) = core_of_before(b"none\n", b"none\n");
        let mut input: Value = serde_json::from_slice(&event("ls")).unwrap();
        input["permission_mode"] = case[0].clone();
        let input = serde_json::to_vec(&input).unwrap();
        assert_eq!(asked(&check(&socket, &input)), None, "{case}");
        let sent = seen.recv_timeout(BOUND).expect("a line");
        assert_eq!(sent["check"]["permission_mode"], case[1], "{case}");
        assert_eq!(sent["v"], 4, "{case}");
    }
}
