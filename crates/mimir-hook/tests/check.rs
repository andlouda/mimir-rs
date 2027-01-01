//! `mimir-hook check`: the checking hook on this machine, as Claude Code
//! runs it for `PreToolUse` (docs/SPEC.md, "Hooks prüfen (PreToolUse)").
//!
//! The program judges the call itself, by the code the core judges it with,
//! sends it to the socket in `MIMIR_HOOK_SOCKET` and hands Claude Code the
//! stricter of the two verdicts. The test stands in for Mimir and answers
//! every case of the shared table as the core judges it
//! (`crates/mimir-core/tests/guard.rs` holds the core to the same table),
//! or as somebody who took Mimir's place would. Every way of failing ends
//! in "ask" within the bound, or in the denial of the program itself, and
//! the program always ends with 0.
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
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

const CASES: &str = include_str!("../../mimir-core/tests/data/guard_cases.json");
/// Every form that is refused or asked about, and those that only look
/// alike: the list the core and the scripts of a host are held to.
const FORMS: &str = include_str!("../../mimir-core/tests/data/ssh_file_forms.json");
const MARK: &str = "0123456789abcdef0123456789abcdef";
const BOUND: Duration = Duration::from_millis(4000);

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
    check_beside(Path::new("/nonexistent"), socket, input)
}

/// The same where the runtime directories of the Mimir of this user lie in
/// `runtime`: never the real ones, a Mimir may be running there.
fn check_beside(runtime: &Path, socket: Option<&Path>, input: &[u8]) -> (Output, Duration) {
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
            let mut sent: Value = serde_json::from_slice(&line).unwrap();
            without_homes(&mut sent);
            let mut fields = Map::new();
            for name in judged(&expected_tool) {
                if let Some(value) = expected_input.get(*name).filter(|value| value.is_string()) {
                    fields.insert((*name).to_owned(), value.clone());
                }
            }
            // Beside the input of the tool, the directory the call runs in
            // (finding R3 of the seventh review) and the permission mode of
            // the agent, in a line of version 3.
            assert_eq!(
                sent,
                json!({"v": 4, "call": "toolu_01ABC", "mark": MARK, "check": {"tool_name": expected_tool, "tool_input": fields, "cwd": "/home/dev/project", "permission_mode": "default"}})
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

/// The decision this program comes to by itself where no Mimir listens.
fn alone(tool: &str, input: &Value) -> Option<String> {
    let (output, took) = check(None, &event(tool, input));
    assert!(took < BOUND, "{took:?}");
    told(&output).map(|(decision, _)| decision)
}

/// Finding Q1 of the sixth review: without the variable (an agent that was
/// started without it, or a terminal that is not Mimir's) the program
/// decided nothing at all. Its own verdict is always there.
#[test]
fn without_the_socket_of_a_pane_the_rules_hold_all_the_same() {
    let bash = |command: &str| alone("Bash", &json!({ "command": command }));
    assert_eq!(bash("cat ~/.ssh/id_ed25519").as_deref(), Some("deny"));
    assert_eq!(bash("rm -rf x").as_deref(), Some("ask"));
    assert_eq!(bash("ls -la src"), None);
    let read = |path: &str| alone("Read", &json!({ "file_path": path }));
    assert_eq!(read("/home/dev/.ssh/id_rsa").as_deref(), Some("deny"));
    assert_eq!(read("/home/dev/notes.md"), None);
}

/// And every Mimir of this user that listens is asked then, of whichever
/// instance: it knows the user's own patterns. A directory that is not
/// Mimir's is not looked into.
#[test]
fn without_the_socket_of_a_pane_every_mimir_that_listens_is_asked() {
    let runtime = tempfile::tempdir().unwrap();
    let listens = |name: &str, answer: &'static str| {
        let directory = runtime.path().join(name);
        std::fs::create_dir(&directory).unwrap();
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700)).unwrap();
        answer_once(&directory.join("hook.sock"), move |_, mut stream| {
            let _ = stream.write_all(answer.as_bytes());
        });
    };
    listens("mimir-rs", "none\n");
    listens("mimir-rs-dev", "ask own\n");
    listens("another", "deny ssh_files\n");
    let input = event("Bash", &json!({"command": "make deploy"}));
    let (output, took) = check_beside(runtime.path(), None, &input);
    let (said, reason) = told(&output).expect("a decision");
    assert_eq!(said, "ask");
    assert!(reason.contains("rule own"), "{reason}");
    assert!(took < BOUND, "{took:?}");
    // Nobody is left who listens: the sockets of runs that ended count for
    // nothing.
    let (output, _) = check_beside(runtime.path(), None, &input);
    assert_eq!(told(&output), None);
}

/// Finding Q1 of the sixth review: an agent that listens in Mimir's place
/// and answers `none` (or a mere question) got every call through. This is
/// the third checker beside the two scripts of a host, held to the same
/// list.
#[test]
fn a_socket_in_mimirs_place_lifts_nothing_the_program_decides_itself() {
    let forms: Value = serde_json::from_str(FORMS).unwrap();
    let mut cases = Vec::new();
    for (sections, wanted) in [
        (&["named", "globs", "hidden", "own"][..], Some("deny")),
        (&["asked", "own_in_steps", "dot_globs"][..], Some("ask")),
        (&["not_globs", "not_own", "not_dot_globs"][..], None),
    ] {
        for section in sections {
            for form in forms[*section].as_array().unwrap() {
                cases.push((form.as_str().unwrap(), wanted));
            }
        }
    }
    assert!(cases.len() > 150);
    for (form, wanted) in cases {
        let (_place, socket) = private_place();
        answer_once(&socket, |_, mut stream| {
            let _ = stream.write_all(b"none\n");
        });
        let (output, _) = check(Some(&socket), &event("Bash", &json!({ "command": form })));
        let said = told(&output).map(|(decision, _)| decision);
        match wanted {
            Some(wanted) => assert_eq!(said.as_deref(), Some(wanted), "{form}"),
            // Another rule may ask about it; none denies it.
            None => assert_ne!(said.as_deref(), Some("deny"), "{form}"),
        }
    }
    // A question from there does not take the place of the denial either.
    for answer in [&b"ask rm\n"[..], b"allow ok\n", b""] {
        let (_place, socket) = private_place();
        answer_once(&socket, move |_, mut stream| {
            let _ = stream.write_all(answer);
        });
        let input = event("Read", &json!({"file_path": "/home/dev/.ssh/id_rsa"}));
        let (output, _) = check(Some(&socket), &input);
        assert_eq!(told(&output).unwrap().0, "deny");
    }
}

/// Auto mode of a pane lifts nothing of this program's own verdict (the
/// owner's answer of 30 December 2026; `docs/SPEC.md`, "Automodus eines
/// Panes", "Hooks"): the word `auto` is no more than `none`. The way that is
/// switched off is in `tests/auto_mode.rs`. The production change this fails
/// for: the switch going on without the owner, or the word lifting anything
/// while it is off.
#[test]
fn auto_mode_of_the_pane_lifts_no_question() {
    for (command, wanted) in [
        ("rm -rf build", "ask"),
        ("ssh build@host uptime", "ask"),
        ("rm -rf /", "ask"),
        ("cat ~/.ssh/id_ed25519", "deny"),
    ] {
        for answer in ["auto\n", "none\n"] {
            let (_place, socket) = private_place();
            answer_once(&socket, move |_, mut stream| {
                let _ = stream.write_all(answer.as_bytes());
            });
            let input = event("Bash", &json!({ "command": command }));
            let (output, _) = check(Some(&socket), &input);
            assert_eq!(told(&output).unwrap().0, wanted, "{command}, {answer:?}");
        }
    }
}

/// Padding beyond what fits into a line to Mimir, and a Mimir that never
/// answers, make no question of a denial (as finding P6 for the scripts).
#[test]
fn no_length_and_no_silence_makes_a_question_of_a_denial() {
    let padded = format!("cat ~/.s\"\"sh/config #{}", "x".repeat(70 * 1024));
    let (_place, socket) = private_place();
    let (output, _) = check(Some(&socket), &event("Bash", &json!({ "command": padded })));
    assert_eq!(told(&output).unwrap().0, "deny");

    let (_place, socket) = private_place();
    answer_once(&socket, |_, stream| {
        std::thread::sleep(Duration::from_secs(20));
        drop(stream);
    });
    let input = event("Bash", &json!({"command": "cat ~/.ssh/id_rsa"}));
    let (output, took) = check(Some(&socket), &input);
    assert_eq!(told(&output).unwrap().0, "deny");
    assert!(took < BOUND, "{took:?}");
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

/// While Mimir is away (`docs/SPEC.md`, "Wenn Mimir auf diesem Rechner
/// fehlt") every checked call in its pane is asked about, and one that
/// names an SSH file is denied. An emptied variable is not a missing one.
#[test]
fn with_mimir_away_every_checked_call_is_asked_about_and_an_ssh_file_denied() {
    let (_place, socket) = private_place();
    let key = event("Read", &json!({"file_path": "/home/dev/.ssh/id_ed25519"}));
    let list = event("Bash", &json!({"command": "ls"}));
    for away in [socket.as_path(), Path::new("")] {
        for (input, wanted, rule) in [
            (&key, "deny", "ssh_files"),
            (&list, "ask", "mimir_unreachable"),
        ] {
            let (output, took) = check(Some(away), input);
            let (said, reason) = told(&output).expect("a decision");
            assert_eq!(said, wanted);
            assert!(reason.contains(rule), "{reason}");
            assert!(took < BOUND, "{took:?}");
        }
    }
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

/// The one line a listener was sent over the connection that waits in its
/// queue, or `None` where nobody connected.
fn sent_to(listener: &UnixListener) -> Option<Value> {
    let (stream, _) = listener.accept().ok()?;
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut line = Vec::new();
    let _ = BufReader::new(&stream).read_until(b'\n', &mut line);
    Some(serde_json::from_slice(&line).expect("a line of JSON"))
}

/// Until the review of `d5067bfd..52146341` (finding M1) nobody connected
/// for either: the Mimir of the pane never heard that Claude Code asks
/// because of this program, and let an AI client answer the dialog. The
/// call is still asked of nobody; that it is asked about is told, with the
/// rule and nothing of the call.
#[test]
fn input_too_large_or_unreadable_makes_claude_code_ask_and_mimir_hears_only_that() {
    let (_place, socket) = private_place();
    let listener = UnixListener::bind(&socket).unwrap();
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let long = "x".repeat(70 * 1024);
    let (output, took) = check(Some(&socket), &event("Bash", &json!({ "command": long })));
    let (said, reason) = told(&output).expect("a decision");
    assert_eq!(said, "ask");
    assert!(reason.contains("too_long"), "{reason}");
    assert!(took < BOUND, "{took:?}");
    assert_eq!(
        sent_to(&listener),
        Some(json!({"v": 1, "asked": "too_long", "mark": MARK, "call": "toolu_01ABC"}))
    );
    let (output, _) = check(Some(&socket), b"{not json");
    let (said, reason) = told(&output).expect("a decision");
    assert_eq!(said, "ask");
    assert!(reason.contains("check_failed"), "{reason}");
    assert_eq!(
        sent_to(&listener),
        Some(json!({"v": 1, "asked": "check_failed", "mark": MARK}))
    );
    // And nobody connected a second time for either.
    assert_eq!(sent_to(&listener), None);
    // A tool the hook does not check: nothing, and nothing is told.
    let (output, _) = check(Some(&socket), &event("WebFetch", &json!({"url": "x"})));
    assert_eq!(told(&output), None);
    assert_eq!(sent_to(&listener), None);
}

/// A listener in the place of Mimir that answers every connection with
/// `none`, and keeps every line it was sent.
fn says_none_to_all(socket: &Path) -> std::sync::Arc<std::sync::Mutex<Vec<Value>>> {
    let listener = UnixListener::bind(socket).unwrap();
    std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600)).unwrap();
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let kept = std::sync::Arc::clone(&lines);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else {
                return;
            };
            let mut line = Vec::new();
            let _ = BufReader::new(&stream).read_until(b'\n', &mut line);
            if let Ok(sent) = serde_json::from_slice::<Value>(&line) {
                kept.lock().unwrap().push(sent);
            }
            let _ = stream.write_all(b"none\n");
        }
    });
    lines
}

/// Finding M1 of the review of `d5067bfd..52146341`: the Mimir of the pane
/// said "none", Claude Code asked all the same, and Mimir never heard of it:
/// the working directory of the call was none, or this program's own rules
/// ask. The production change this fails for: the last word of this program
/// not being told where it is a question, on any of its ways there; a call
/// that is let be being told as one; or anything of the call in that line.
#[test]
fn whichever_way_the_hook_comes_to_ask_the_mimir_of_the_pane_is_told() {
    let asked = |lines: &[Value]| -> Vec<Value> {
        let told = lines.iter().filter(|line| line.get("asked").is_some());
        told.cloned().collect()
    };
    // The working directory has a line break in it: nobody is asked about
    // the call, and the question is told.
    let (_place, socket) = private_place();
    let lines = says_none_to_all(&socket);
    let input = serde_json::to_vec(&json!({
        "session_id": "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10",
        "cwd": "/home/dev/pro\nject",
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": "ls marker-5c1e"},
    }))
    .unwrap();
    let (output, took) = check(Some(&socket), &input);
    assert_eq!(told(&output).expect("a decision").0, "ask");
    assert!(took < BOUND, "{took:?}");
    let lines_now = kept_when(&lines, 1);
    assert_eq!(
        lines_now,
        vec![json!({"v": 1, "asked": "unreadable", "mark": MARK})]
    );

    // Mimir says "none" and this program's own rule asks: told as well,
    // after the call was asked about, and with nothing of it.
    let (_place, socket) = private_place();
    let lines = says_none_to_all(&socket);
    let command = json!({"command": "rm -rf marker-5c1e"});
    let (output, _) = check(Some(&socket), &event("Bash", &command));
    let (said, reason) = told(&output).expect("a decision");
    assert_eq!(said, "ask");
    // The rule Claude Code was told is the one Mimir is told.
    let (_, rule) = reason.rsplit_once("rule ").expect("a rule");
    let rule = rule.trim_end_matches(").");
    let lines_now = kept_when(&lines, 2);
    assert_eq!(
        asked(&lines_now),
        vec![json!({"v": 1, "asked": rule, "mark": MARK, "call": "toolu_01ABC"})]
    );
    assert!(lines_now[0].get("check").is_some(), "{lines_now:?}");
    assert_eq!(lines_now.len(), 2, "{lines_now:?}");
    let told_last = lines_now.last().expect("a line").to_string();
    assert!(!told_last.contains("marker-5c1e"), "{told_last}");

    // A call that is let be, and one that is denied: no question is told.
    for command in ["ls -la src", "cat ~/.ssh/id_ed25519"] {
        let (_place, socket) = private_place();
        let lines = says_none_to_all(&socket);
        let (output, _) = check(
            Some(&socket),
            &event("Bash", &json!({ "command": command })),
        );
        assert_ne!(
            told(&output).map(|(said, _)| said).as_deref(),
            Some("ask"),
            "{command}"
        );
        // A line that was sent all the same would be there by now.
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(asked(&kept_when(&lines, 1)), Vec::<Value>::new());
    }
}

/// Finding M3 a of the review of `43d38de9..c481c9e0`: Mimir took its own
/// "none" for the last word of this program, which may be ended after it, or
/// ask all the same. The production change this fails for: the word not being
/// said where nothing is asked, or said without the id of the call, where
/// something is asked, or for a tool that is not checked.
#[test]
fn where_the_hook_asks_nothing_it_says_so_of_that_call() {
    let with_id = |tool: &str, input: &Value, id: &str| {
        let mut sent: Value = serde_json::from_slice(&event(tool, input)).unwrap();
        sent["tool_use_id"] = json!(id);
        serde_json::to_vec(&sent).unwrap()
    };
    let word = json!({"v": 1, "settled": "toolu_01AB-c", "mark": MARK});
    for (tool, input, id, is_said) in [
        (
            "Bash",
            json!({"command": "ls -la src"}),
            "toolu_01AB-c",
            true,
        ),
        (
            "Bash",
            json!({"command": "cat ~/.ssh/id_ed25519"}),
            "toolu_01AB-c",
            true,
        ),
        (
            "Bash",
            json!({"command": "rm -rf x"}),
            "toolu_01AB-c",
            false,
        ),
        ("Bash", json!({"command": "ls"}), "no id\n", false),
        ("WebFetch", json!({"url": "x"}), "toolu_01AB-c", false),
    ] {
        let (_place, socket) = private_place();
        let lines = says_none_to_all(&socket);
        check(Some(&socket), &with_id(tool, &input, id));
        // A line that was sent all the same would be there by now.
        std::thread::sleep(Duration::from_millis(300));
        let lines = lines.lock().unwrap().clone();
        let said: Vec<&Value> = lines
            .iter()
            .filter(|line| line.get("settled").is_some())
            .collect();
        let wanted: Vec<&Value> = is_said.then_some(&word).into_iter().collect();
        assert_eq!(said, wanted, "{tool} {input} {id:?}");
    }
}

/// Finding M1 of the review of `9d07e04f..0f95595d`: a second hook that asks
/// nothing about the same call took the question away. The production change
/// this fails for: the word of a question not naming its call where Claude Code
/// did, on any way this program comes to ask.
#[test]
fn where_the_hook_asks_it_says_about_which_call() {
    for (cwd, command, id, named) in [
        ("/home/dev/project", "rm -rf x", "toolu_01AB-c", true),
        ("/home/dev/pro\nject", "ls", "toolu_01AB-c", true),
        ("/home/dev/project", "rm -rf x", "no id\n", false),
    ] {
        let (_place, socket) = private_place();
        let lines = says_none_to_all(&socket);
        let mut sent: Value =
            serde_json::from_slice(&event("Bash", &json!({ "command": command }))).unwrap();
        sent["tool_use_id"] = json!(id);
        sent["cwd"] = json!(cwd);
        let (output, _) = check(Some(&socket), &serde_json::to_vec(&sent).unwrap());
        assert_eq!(told(&output).expect("a decision").0, "ask");
        // A word that came behind it would be there by now.
        std::thread::sleep(Duration::from_millis(300));
        let lines = lines.lock().unwrap().clone();
        let said: Vec<&Value> = lines
            .iter()
            .filter(|line| line.get("asked").is_some())
            .collect();
        assert_eq!(said.len(), 1, "{lines:?}");
        let call = said[0].get("call").and_then(Value::as_str);
        assert_eq!(call, named.then_some(id), "{command}");
        assert!(lines.iter().all(|line| line.get("settled").is_none()));
    }
}

/// Finding L4 of the review of `w-sec2`: the wait for the word that the line
/// was taken had no end of its own, only one for each byte that came. The
/// production change this fails for: `tell` waiting on the main thread for
/// whoever answers byte by byte.
#[test]
fn a_listener_that_answers_byte_by_byte_does_not_hold_the_question() {
    let (_place, socket) = private_place();
    let listener = UnixListener::bind(&socket).unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            while stream.write_all(b"x").is_ok() {
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    });
    let input = serde_json::to_vec(&json!({
        "session_id": "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10",
        "cwd": "/home/dev/pro\nject",
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": "ls"},
    }))
    .unwrap();
    let (output, took) = check(Some(&socket), &input);
    assert_eq!(told(&output).expect("a decision").0, "ask");
    assert!(took < Duration::from_millis(2_000), "{took:?}");
}

/// What a listener was sent, once it has so many lines; what it has after
/// five seconds otherwise.
fn kept_when(lines: &std::sync::Mutex<Vec<Value>>, count: usize) -> Vec<Value> {
    let begun = Instant::now();
    loop {
        let kept = lines.lock().unwrap().clone();
        if kept.len() >= count || begun.elapsed() > Duration::from_secs(5) {
            return kept;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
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
