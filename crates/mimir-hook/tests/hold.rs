//! `mimir-hook check` in an entry that holds (`docs/SPEC.md`, "Mimir fragt im
//! eigenen Fenster: halten statt fragen"): in a pane of Mimir a question
//! never reaches Claude Code. It is put to the Mimir of the pane; a yes is no
//! decision, everything else a denial.
//!
//! The test stands in for that Mimir: it listens in a directory of Mimir's
//! name in the place the switch `--runtime` names, and it is the parent of
//! the program under test, as a Mimir is above the shell of its pane. The
//! switches are read by a build with debug assertions alone
//! (`tests/check.rs`).
#![cfg(debug_assertions)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const MARK: &str = "0123456789abcdef0123456789abcdef";

/// What the stand-in does with a line that holds a call.
#[derive(Clone, Copy)]
enum Held {
    /// Answers with this line.
    Says(&'static str),
    /// Takes the line and says nothing, for as long as the hook waits.
    Silent,
    /// Ends the first connection without a word, and answers the next with
    /// this line: a Mimir that started anew.
    SecondTime(&'static str),
}

/// A Mimir in the directory `name` below `place`: every check is answered
/// `check`, every other line with the one byte of an event, and a line that
/// holds a call as `held` says. The lines that held a call are kept.
fn mimir(
    place: &Path,
    name: &str,
    check: &'static str,
    held: Held,
) -> (PathBuf, Arc<Mutex<Vec<Value>>>) {
    let directory = place.join(name);
    std::fs::create_dir(&directory).unwrap();
    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = directory.join("hook.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600)).unwrap();
    let kept = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&kept);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let seen = Arc::clone(&seen);
            std::thread::spawn(move || answer(stream, check, held, &seen));
        }
    });
    (socket, kept)
}

fn answer(stream: UnixStream, check: &str, held: Held, seen: &Mutex<Vec<Value>>) {
    let mut line = Vec::new();
    let _ = BufReader::new(&stream).read_until(b'\n', &mut line);
    let Ok(read) = serde_json::from_slice::<Value>(&line) else {
        return;
    };
    let mut stream = stream;
    if read.get("hold").is_some() {
        let earlier = {
            let mut seen = seen.lock().unwrap();
            seen.push(read);
            seen.len() - 1
        };
        match held {
            Held::Says(said) => {
                let _ = stream.write_all(said.as_bytes());
            }
            Held::Silent => std::thread::sleep(Duration::from_secs(30)),
            Held::SecondTime(_) if earlier == 0 => {}
            Held::SecondTime(said) => {
                let _ = stream.write_all(said.as_bytes());
            }
        }
    } else if read.get("check").is_some() {
        let _ = stream.write_all(check.as_bytes());
    } else {
        let _ = stream.write_all(b"\n");
    }
}

/// How a run is set up.
struct Run<'a> {
    runtime: &'a Path,
    socket: Option<&'a Path>,
    holds: bool,
    command: &'a str,
}

/// What the program told Claude Code about a command: the decision (`none`
/// for no decision) and its reason, and how long it took.
fn decided(run: &Run) -> (String, String, Duration) {
    let event = json!({
        "session_id": "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10",
        "cwd": "/home/dev/project",
        "permission_mode": "default",
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": run.command},
        "tool_use_id": "toolu_01ABC",
    });
    let mut hook = Command::new(env!("CARGO_BIN_EXE_mimir-hook"));
    hook.args(["check", "--runtime"])
        .arg(run.runtime)
        .args(["--home", "/home/dev"])
        .args(["--hold-patience", "1500", "--hold-unreached", "1200"])
        .env_remove("MIMIR_HOOK_SOCKET")
        .env_remove("MIMIR_HOLD")
        .env("MIMIR_PANE_MARK", MARK)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(socket) = run.socket {
        hook.env("MIMIR_HOOK_SOCKET", socket);
    }
    if run.holds {
        hook.env("MIMIR_HOLD", "1");
    }
    let started = Instant::now();
    let mut child = hook.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin
        .write_all(&serde_json::to_vec(&event).unwrap())
        .unwrap();
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    let took = started.elapsed();
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stderr.is_empty(), "{:?}", output.stderr);
    if output.stdout == b"none\n" {
        return ("none".to_owned(), String::new(), took);
    }
    let said: Value = serde_json::from_slice(&output.stdout).expect("a decision");
    let specific = &said["hookSpecificOutput"];
    (
        specific["permissionDecision"].as_str().unwrap().to_owned(),
        specific["permissionDecisionReason"]
            .as_str()
            .unwrap()
            .to_owned(),
        took,
    )
}

/// The production change this fails for: a yes of the Mimir of the pane not
/// allowing the call, or the question going to Claude Code all the same;
/// the line not saying what is asked.
#[test]
fn a_yes_in_the_window_allows_the_held_call() {
    let place = tempfile::tempdir().unwrap();
    let (socket, held) = mimir(place.path(), "mimir-rs", "ask rm\n", Held::Says("yes\n"));
    let run = Run {
        runtime: place.path(),
        socket: Some(&socket),
        holds: true,
        command: "rm -rf build",
    };
    let (said, reason, _) = decided(&run);
    assert_eq!(said, "allow");
    assert!(reason.contains("yes in Mimir"), "{reason}");
    let held = held.lock().unwrap();
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0]["hold"], json!({"rule": "rm", "id": "toolu_01ABC"}));
    assert_eq!(held[0]["mark"], MARK);
    assert_eq!(held[0]["check"]["tool_name"], "Bash");
    assert_eq!(held[0]["check"]["tool_input"]["command"], "rm -rf build");
    assert_eq!(held[0]["check"]["cwd"], "/home/dev/project");
}

/// The production change this fails for: any answer but a yes letting the
/// call run, or being handed to Claude Code as a question.
#[test]
fn everything_but_a_yes_is_a_denial_with_its_reason() {
    for (answer, why) in [
        (Held::Says("no refused\n"), "refused"),
        (Held::Says("no vault_locked\n"), "vault_locked"),
        (Held::Says("no busy\n"), "busy"),
        // The answer of a core that does not hold yet, and answers that are
        // none.
        (Held::Says("ask unreadable\n"), "mimir_unreadable"),
        (Held::Says("none\n"), "mimir_unreadable"),
        (Held::Says("allow\n"), "mimir_unreadable"),
        (Held::Says("yes"), "mimir_unreadable"),
        (Held::Says("yes\nyes\n"), "mimir_unreadable"),
        // Nobody answers in time.
        (Held::Silent, "time"),
    ] {
        let place = tempfile::tempdir().unwrap();
        let (socket, _) = mimir(place.path(), "mimir-rs", "ask rm\n", answer);
        let run = Run {
            runtime: place.path(),
            socket: Some(&socket),
            holds: true,
            command: "rm -rf build",
        };
        let (said, reason, took) = decided(&run);
        assert_eq!(said, "deny", "{why}");
        assert!(reason.contains(why), "{why}: {reason}");
        assert!(took < Duration::from_secs(12), "{why}: {took:?}");
    }
}

/// The production change this fails for: a question the hook asks only
/// because its Mimir is away being a question in the terminal, or no
/// decision, in an entry that holds.
#[test]
fn without_a_mimir_at_the_socket_the_call_is_denied_after_the_tries() {
    let place = tempfile::tempdir().unwrap();
    let nobody = place.path().join("mimir-rs").join("hook.sock");
    for command in ["rm -rf build", "ls"] {
        let run = Run {
            runtime: place.path(),
            socket: Some(&nobody),
            holds: true,
            command,
        };
        let (said, reason, took) = decided(&run);
        assert_eq!(said, "deny", "{command}");
        assert!(reason.contains("mimir_unreachable"), "{command}: {reason}");
        // It tried again for a while, and not for ever.
        assert!(took >= Duration::from_millis(1000), "{command}: {took:?}");
        assert!(took < Duration::from_secs(12), "{command}: {took:?}");
    }
}

/// The production change this fails for: a Mimir that started anew while a
/// call was held failing that call.
#[test]
fn a_mimir_that_comes_back_is_asked_again() {
    let place = tempfile::tempdir().unwrap();
    let back = Held::SecondTime("yes\n");
    let (socket, held) = mimir(place.path(), "mimir-rs", "ask rm\n", back);
    let run = Run {
        runtime: place.path(),
        socket: Some(&socket),
        holds: true,
        command: "rm -rf build",
    };
    let (said, _, _) = decided(&run);
    assert_eq!(said, "allow");
    assert_eq!(held.lock().unwrap().len(), 2);
}

/// The production change this fails for: a yes counting from a socket that
/// lies nowhere a Mimir makes one, or under another name.
#[test]
fn a_yes_counts_only_from_the_place_of_mimirs_sockets() {
    let place = tempfile::tempdir().unwrap();
    let forged = tempfile::tempdir().unwrap();
    let (elsewhere, _) = mimir(forged.path(), "mimir-rs", "none\n", Held::Says("yes\n"));
    let (misnamed, _) = mimir(place.path(), "somebody", "none\n", Held::Says("yes\n"));
    for socket in [elsewhere, misnamed] {
        let run = Run {
            runtime: place.path(),
            socket: Some(&socket),
            holds: true,
            command: "rm -rf build",
        };
        let (said, reason, _) = decided(&run);
        assert_eq!(said, "deny", "{}", socket.display());
        assert!(reason.contains("unproven"), "{reason}");
    }
}

/// The production change this fails for: a denial being held (and so
/// liftable by a yes), or a call that gets no decision being put to anybody.
#[test]
fn a_denial_and_no_decision_are_never_held() {
    let place = tempfile::tempdir().unwrap();
    let (socket, held) = mimir(place.path(), "mimir-rs", "none\n", Held::Says("yes\n"));
    let denied = Run {
        runtime: place.path(),
        socket: Some(&socket),
        holds: true,
        command: "cat ~/.ssh/id_ed25519",
    };
    let (said, reason, _) = decided(&denied);
    assert_eq!(said, "deny");
    assert!(reason.contains("ssh_files"), "{reason}");
    let harmless = Run {
        command: "ls -la",
        ..denied
    };
    let (said, _, _) = decided(&harmless);
    assert_eq!(said, "none");
    assert!(held.lock().unwrap().is_empty());
}

/// The production change this fails for: an entry that does not hold, or a
/// run outside of a pane, no longer asking as before: there is no window of
/// Mimir for that terminal.
#[test]
fn an_entry_that_does_not_hold_and_a_run_outside_a_pane_ask_as_before() {
    let place = tempfile::tempdir().unwrap();
    let (socket, held) = mimir(place.path(), "mimir-rs", "ask rm\n", Held::Says("yes\n"));
    let asks = Run {
        runtime: place.path(),
        socket: Some(&socket),
        holds: false,
        command: "rm -rf build",
    };
    let (said, reason, _) = decided(&asks);
    assert_eq!(said, "ask");
    assert!(reason.contains("rm"), "{reason}");
    // It holds, and there is no socket variable: no pane.
    let outside = Run {
        runtime: place.path(),
        socket: None,
        holds: true,
        command: "rm -rf build",
    };
    let (said, _, _) = decided(&outside);
    assert_eq!(said, "ask");
    assert!(held.lock().unwrap().is_empty());
}
