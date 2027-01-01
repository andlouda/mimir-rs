//! The hook program as Claude Code runs it: an event on standard input,
//! the variables of a Mimir pane in its environment, and a socket that
//! the test listens on in the place of Mimir.
//!
//! Whatever happens, the program ends with code 0, writes nothing to
//! standard output or standard error, and is over within a few seconds.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const MARK: &str = "0123456789abcdef0123456789abcdef";
/// Stands in every text an agent or the user said. It must never reach the
/// socket.
const SECRET: &str = "SAID-BY-THE-AGENT-4711";
const SESSION: &str = "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10";

/// A directory of the test, closed to everybody else, with the place of
/// the socket in it.
struct Place {
    _directory: tempfile::TempDir,
    socket: PathBuf,
}

fn private_place() -> Place {
    let directory = tempfile::tempdir().unwrap();
    std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = directory.path().join("hook.sock");
    Place {
        _directory: directory,
        socket,
    }
}

/// A listener at the place that does not wait in `accept`.
fn listen(socket: &Path) -> UnixListener {
    let listener = UnixListener::bind(socket).unwrap();
    std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600)).unwrap();
    listener.set_nonblocking(true).unwrap();
    listener
}

/// The hook with the variables of a pane, or without them. Whatever the
/// environment of the test holds of a Mimir around it is taken away.
fn hook(socket: Option<&Path>, mark: Option<&str>) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mimir-hook"));
    command
        .env_remove("MIMIR_HOOK_SOCKET")
        .env_remove("MIMIR_PANE_MARK")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(socket) = socket {
        command.env("MIMIR_HOOK_SOCKET", socket);
    }
    if let Some(mark) = mark {
        command.env("MIMIR_PANE_MARK", mark);
    }
    command
}

/// Starts the hook and writes `input` into it on a thread of its own, so
/// that a hook that stops reading does not hold up the test.
fn start(mut command: Command, input: Vec<u8>) -> Child {
    let mut child = command.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    std::thread::spawn(move || {
        // A hook that reads no more closes the pipe: that is no failure.
        let _ = stdin.write_all(&input);
    });
    child
}

/// Waits for the hook to end, at most `most`, and says how it ended.
fn finish(child: Child, most: Duration) -> (Output, Duration) {
    let started = Instant::now();
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(child.wait_with_output());
    });
    let output = receiver
        .recv_timeout(most)
        .expect("the hook ended in time")
        .unwrap();
    (output, started.elapsed())
}

/// The hook ended well and said nothing.
fn silent(output: &Output) {
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stdout.is_empty(), "{:?}", output.stdout);
    assert!(output.stderr.is_empty(), "{:?}", output.stderr);
}

/// Waits for the hook to connect, at most `most`.
fn accept(listener: &UnixListener, most: Duration) -> Option<UnixStream> {
    let until = Instant::now() + most;
    while Instant::now() < until {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false).unwrap();
                return Some(stream);
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => panic!("{error}"),
        }
    }
    None
}

/// Nobody has connected (and nobody waits to be accepted).
fn nobody_came(listener: &UnixListener) {
    match listener.accept() {
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
        Ok(_) => panic!("the hook connected"),
        Err(error) => panic!("{error}"),
    }
}

/// Reads all the hook sent (it closes its side after its line).
fn read_all(stream: &mut UnixStream) -> Vec<u8> {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut sent = Vec::new();
    stream.read_to_end(&mut sent).unwrap();
    sent
}

/// An event as Claude Code sends it, with texts of the agent and the user
/// in every field that may carry them.
fn event(name: &str) -> Value {
    json!({
        "session_id": SESSION,
        "transcript_path": format!("/home/u/.claude/projects/-home-u-proj/{SESSION}.jsonl"),
        "cwd": format!("/home/u/{SECRET}"),
        "permission_mode": "default",
        "hook_event_name": name,
        "prompt": format!("please {SECRET}"),
        "message": format!("Claude needs {SECRET}"),
        "title": SECRET,
        "notification_type": "permission_prompt",
        "tool_name": "Bash",
        "tool_input": {"command": format!("echo {SECRET}")},
        "tool_use_id": "toolu_01ABCdef-_9",
        "tool_response": {"stdout": SECRET},
        "last_assistant_message": SECRET,
        "agent_id": "agent-7_x",
        "agent_type": SECRET,
        "source": "startup",
        "reason": "prompt_input_exit",
    })
}

fn bytes(value: &Value) -> Vec<u8> {
    serde_json::to_vec(value).unwrap()
}

#[test]
fn without_the_variables_of_a_pane_the_hook_ends_at_once_and_reads_nothing() {
    let place = private_place();
    let _listener = listen(&place.socket);
    for (socket, mark) in [
        (None, None),
        (Some(place.socket.as_path()), None),
        (None, Some(MARK)),
        // A mark of another form is no mark.
        (
            Some(place.socket.as_path()),
            Some("0123456789ABCDEF0123456789abcdef"),
        ),
        (Some(place.socket.as_path()), Some("$(reboot)")),
    ] {
        // Its input never ends: a hook that read it would wait.
        let mut child = hook(socket, mark).spawn().unwrap();
        let stdin = child.stdin.take().unwrap();
        let (output, took) = finish(child, Duration::from_secs(10));
        drop(stdin);
        silent(&output);
        assert!(took < Duration::from_secs(1), "{took:?}");
    }
}

#[test]
fn a_socket_that_is_not_there_ends_the_hook_quickly_and_silently() {
    let place = private_place();
    let child = start(hook(Some(&place.socket), Some(MARK)), bytes(&event("Stop")));
    let (output, took) = finish(child, Duration::from_secs(10));
    silent(&output);
    assert!(took < Duration::from_secs(1), "{took:?}");

    // A path that is not absolute is not looked at.
    let child = start(
        hook(Some(Path::new("hook.sock")), Some(MARK)),
        bytes(&event("Stop")),
    );
    let (output, _) = finish(child, Duration::from_secs(10));
    silent(&output);
}

#[test]
fn the_hook_sends_one_line_with_the_plain_fields_and_nothing_anybody_said() {
    let place = private_place();
    let listener = listen(&place.socket);
    let child = start(
        hook(Some(&place.socket), Some(MARK)),
        bytes(&event("PreToolUse")),
    );
    let mut stream = accept(&listener, Duration::from_secs(5)).expect("the hook connected");
    let sent = read_all(&mut stream);
    // The line is taken: the hook ends right after.
    stream.write_all(b"\n").unwrap();
    let (output, took) = finish(child, Duration::from_secs(10));
    silent(&output);
    assert!(took < Duration::from_secs(1), "{took:?}");

    assert!(sent.len() <= 4096);
    assert_eq!(sent.iter().filter(|byte| **byte == b'\n').count(), 1);
    assert!(sent.ends_with(b"\n"));
    let text = String::from_utf8(sent.clone()).unwrap();
    assert!(!text.contains(SECRET), "{text}");
    let line: Value = serde_json::from_slice(&sent).unwrap();
    assert_eq!(
        line,
        json!({
            "v": 1,
            "mark": MARK,
            "event": {
                "hook_event_name": "PreToolUse",
                "session_id": SESSION,
                "transcript_path": format!("/home/u/.claude/projects/-home-u-proj/{SESSION}.jsonl"),
                "tool_name": "Bash",
                "tool_use_id": "toolu_01ABCdef-_9",
                "agent_id": "agent-7_x",
                "notification_type": "permission_prompt",
                "source": "startup",
                "reason": "prompt_input_exit",
            }
        })
    );
    // Nobody else connected.
    nobody_came(&listener);
}

#[test]
fn a_field_of_another_form_is_left_out_and_the_rest_goes() {
    let place = private_place();
    let listener = listen(&place.socket);
    let input = json!({
        "hook_event_name": "Notification",
        // A blank in the id, a name too long, a word with capitals, a
        // path that is not absolute, a number where a text belongs.
        "session_id": "0b7d1c9e 5a43",
        "tool_name": "x".repeat(49),
        "notification_type": "Permission_Prompt",
        "transcript_path": "relative/path.jsonl",
        "tool_use_id": 7,
        "agent_id": "a".repeat(65),
        "source": "x".repeat(33),
        "reason": "",
    });
    let child = start(hook(Some(&place.socket), Some(MARK)), bytes(&input));
    let mut stream = accept(&listener, Duration::from_secs(5)).expect("the hook connected");
    let sent = read_all(&mut stream);
    stream.write_all(b"\n").unwrap();
    let (output, _) = finish(child, Duration::from_secs(10));
    silent(&output);
    let line: Value = serde_json::from_slice(&sent).unwrap();
    assert_eq!(
        line,
        json!({"v": 1, "mark": MARK, "event": {"hook_event_name": "Notification"}})
    );

    // A control character in a path keeps the path out as well.
    let listener_two = listener;
    let input = json!({
        "hook_event_name": "Stop",
        "transcript_path": "/home/u/a\u{1b}[2Jb.jsonl",
        "tool_name": "Bash",
    });
    let child = start(hook(Some(&place.socket), Some(MARK)), bytes(&input));
    let mut stream = accept(&listener_two, Duration::from_secs(5)).expect("the hook connected");
    let sent = read_all(&mut stream);
    stream.write_all(b"\n").unwrap();
    let (output, _) = finish(child, Duration::from_secs(10));
    silent(&output);
    let line: Value = serde_json::from_slice(&sent).unwrap();
    assert_eq!(
        line,
        json!({"v": 1, "mark": MARK, "event": {"hook_event_name": "Stop", "tool_name": "Bash"}})
    );
}

#[test]
fn an_event_that_is_not_in_the_list_is_not_sent() {
    let place = private_place();
    let listener = listen(&place.socket);
    for name in ["Bogus", "stop", "", "PreToolUse "] {
        let child = start(hook(Some(&place.socket), Some(MARK)), bytes(&event(name)));
        let (output, took) = finish(child, Duration::from_secs(10));
        silent(&output);
        assert!(took < Duration::from_secs(1), "{name:?}: {took:?}");
        nobody_came(&listener);
    }
    // No name at all.
    let child = start(
        hook(Some(&place.socket), Some(MARK)),
        bytes(&json!({"session_id": SESSION})),
    );
    let (output, _) = finish(child, Duration::from_secs(10));
    silent(&output);
    nobody_came(&listener);
}

#[test]
fn input_that_is_no_event_or_too_large_is_dropped_silently() {
    let place = private_place();
    let listener = listen(&place.socket);
    // More than 1 MiB, of an event that would be sent if it were smaller.
    let mut huge = event("Stop");
    huge["prompt"] = Value::String("x".repeat(2 << 20));
    let inputs: Vec<Vec<u8>> = vec![
        Vec::new(),
        b"garbage".to_vec(),
        b"\xff\xfe\x00".to_vec(),
        b"[\"Stop\"]".to_vec(),
        b"{\"hook_event_name\":\"Stop\"".to_vec(),
        // The same key twice.
        b"{\"hook_event_name\":\"Stop\",\"hook_event_name\":\"Stop\"}".to_vec(),
        "[".repeat(10_000).into_bytes(),
        bytes(&huge),
    ];
    for input in inputs {
        let child = start(hook(Some(&place.socket), Some(MARK)), input);
        let (output, took) = finish(child, Duration::from_secs(10));
        silent(&output);
        assert!(took < Duration::from_secs(3), "{took:?}");
        nobody_came(&listener);
    }
}

#[test]
fn a_mimir_that_never_answers_does_not_hold_up_the_agent() {
    let place = private_place();
    let listener = listen(&place.socket);
    let started = Instant::now();
    let child = start(hook(Some(&place.socket), Some(MARK)), bytes(&event("Stop")));
    let mut stream = accept(&listener, Duration::from_secs(5)).expect("the hook connected");
    // The line is read, and no answer ever comes.
    let mut line = String::new();
    BufReader::new(&mut stream).read_line(&mut line).unwrap();
    assert!(line.ends_with('\n'), "{line:?}");
    let (output, _) = finish(child, Duration::from_secs(10));
    silent(&output);
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "{:?}",
        started.elapsed()
    );
    drop(stream);
}

#[test]
fn input_that_never_ends_does_not_hold_up_the_agent() {
    let place = private_place();
    let listener = listen(&place.socket);
    let mut child = hook(Some(&place.socket), Some(MARK)).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(b"{\"hook_event_name\":").unwrap();
    let (output, took) = finish(child, Duration::from_secs(10));
    drop(stdin);
    silent(&output);
    assert!(took < Duration::from_secs(3), "{took:?}");
    nobody_came(&listener);
}

#[test]
fn a_socket_that_others_could_reach_is_not_used() {
    // The directory is open to others.
    let place = private_place();
    let listener = listen(&place.socket);
    let directory = place.socket.parent().unwrap().to_owned();
    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o755)).unwrap();
    let child = start(hook(Some(&place.socket), Some(MARK)), bytes(&event("Stop")));
    let (output, _) = finish(child, Duration::from_secs(10));
    silent(&output);
    nobody_came(&listener);
    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700)).unwrap();

    // Something that is no socket at the path.
    let place = private_place();
    std::fs::write(&place.socket, b"").unwrap();
    let child = start(hook(Some(&place.socket), Some(MARK)), bytes(&event("Stop")));
    let (output, took) = finish(child, Duration::from_secs(10));
    silent(&output);
    assert!(took < Duration::from_secs(1), "{took:?}");

    // A link to a socket is not followed.
    let place = private_place();
    let real = place.socket.with_file_name("real.sock");
    let listener = listen(&real);
    std::os::unix::fs::symlink(&real, &place.socket).unwrap();
    let child = start(hook(Some(&place.socket), Some(MARK)), bytes(&event("Stop")));
    let (output, _) = finish(child, Duration::from_secs(10));
    silent(&output);
    nobody_came(&listener);
}

/// Two instances of Mimir can have their hooks in one settings file
/// (`docs/SPEC.md`, "Instanzen"): the reporting and the recording hook tell
/// only the one that set them up, so nothing arrives twice. The check asks
/// the Mimir of the pane whoever set it up.
#[test]
fn a_hook_tells_only_the_instance_that_set_it_up_and_the_check_asks_in_any_pane() {
    let event = json!({"hook_event_name": "PostToolUse", "tool_name": "Bash",
        "tool_input": {"command": "ls"}});
    let told = |directory: &str, words: &[&str]| {
        let base = tempfile::tempdir().unwrap();
        let directory = base.path().join(directory);
        std::fs::create_dir(&directory).unwrap();
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700)).unwrap();
        let socket = directory.join("hook.sock");
        let listener = listen(&socket);
        let mut command = hook(Some(&socket), Some(MARK));
        command.args(words);
        let child = start(command, bytes(&event));
        let (_output, _) = finish(child, Duration::from_secs(10));
        // It connected before it ended, or never did.
        listener.accept().is_ok()
    };
    for words in [&[][..], &["record", "actions"]] {
        let devs: Vec<&str> = ["--instance", "dev"].iter().chain(words).copied().collect();
        assert!(told("mimir-rs", words), "{words:?}");
        assert!(!told("mimir-rs-dev", words), "{words:?}");
        assert!(told("mimir-rs-dev", &devs), "{devs:?}");
        assert!(!told("mimir-rs", &devs), "{devs:?}");
        assert!(!told("mimir-rs-dev-2", &devs), "{devs:?}");
    }
    for directory in ["mimir-rs", "mimir-rs-dev"] {
        assert!(told(directory, &["check"]));
        assert!(told(directory, &["--instance", "dev", "check"]));
    }
}

/// What the hook says itself of two events (`docs/SPEC.md`, "Der Agent fragt
/// gerade selbst etwas"), from what Claude Code 2.1.358 was seen to send. The
/// production change this fails for: a turn called at rest while a subagent
/// runs, where Claude Code says nothing of it, or where something runs that
/// Mimir does not know; a reason of somebody else's standing for the word; or
/// a word of the prompt, or of a task, leaving the program.
#[test]
fn the_hook_says_whether_the_agent_is_at_rest_and_who_made_the_prompt() {
    let place = private_place();
    let listener = listen(&place.socket);
    let task =
        |kind: &str| json!({"id": "a1", "type": kind, "status": "running", "description": SECRET});
    let note = format!("<task-notification>\n<task-id>{SECRET}</task-id>\n</task-notification>");
    for (event, field, value, word) in [
        ("Stop", "background_tasks", json!([]), Some("at_rest")),
        (
            "Stop",
            "background_tasks",
            json!([task("shell")]),
            Some("at_rest"),
        ),
        ("Stop", "background_tasks", json!([task("subagent")]), None),
        (
            "Stop",
            "background_tasks",
            json!([task("shell"), task("subagent")]),
            None,
        ),
        ("Stop", "background_tasks", json!([task("teammate")]), None),
        ("Stop", "background_tasks", json!([{"id": "a1"}]), None),
        ("Stop", "background_tasks", json!(null), None),
        ("Stop", "background_tasks", json!({}), None),
        ("Stop", "another", json!([]), None),
        ("SubagentStop", "background_tasks", json!([]), Some("given")),
        ("UserPromptSubmit", "prompt", json!(note), Some("self_made")),
        (
            "UserPromptSubmit",
            "prompt",
            json!(format!("\n{note}")),
            Some("self_made"),
        ),
        (
            "UserPromptSubmit",
            "prompt",
            json!(format!("look: {note}")),
            None,
        ),
        ("UserPromptSubmit", "prompt", json!(7), None),
    ] {
        let mut input = json!({"hook_event_name": event, "reason": "given"});
        input[field] = value.clone();
        let child = start(hook(Some(&place.socket), Some(MARK)), bytes(&input));
        let mut stream = accept(&listener, Duration::from_secs(5)).expect("the hook connected");
        let sent = read_all(&mut stream);
        stream.write_all(b"\n").unwrap();
        let (output, _) = finish(child, Duration::from_secs(10));
        silent(&output);
        let mut told = json!({"hook_event_name": event});
        if let Some(word) = word {
            told["reason"] = json!(word);
        }
        let line: Value = serde_json::from_slice(&sent).unwrap();
        assert_eq!(
            line,
            json!({"v": 1, "mark": MARK, "event": told}),
            "{event} {value}"
        );
    }
}
