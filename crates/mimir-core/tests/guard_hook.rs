//! The checking hook on a host, as Claude Code runs it: the command Mimir
//! writes into `~/.claude/settings.json` (perl or python3), an event of
//! `PreToolUse` on its input, and the core of Mimir behind the socket in
//! `MIMIR_HOOK_SOCKET` (docs/SPEC.md, "Hooks prüfen (PreToolUse)").
//!
//! Here the "host" is this machine and the socket is the core's own
//! `hook.sock`: the line and the answer are the same as over a forwarded
//! socket, which `tests/hooks_ssh.rs` covers. Every case of the shared
//! table must come out of the script exactly as the core judged it; every
//! way of failing must end in `ask` within the bound; and no text of a
//! command may stand in any log afterwards.
//!
//! Without python3 (or perl with `JSON::PP`) the tests for that program
//! say so and do nothing.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use mimir_core::guard::{Decision, MAX_CHECKS_PER_SECOND};
use mimir_core::hook_server::HookListener;
use mimir_core::remote_hooks::{self, HookSender};
use mimir_core::store::Store;
use mimir_core::{Core, CoreOptions};
use mimir_proto::HookSenderKind;
use serde_json::{json, Value};

const CASES: &str = include_str!("data/guard_cases.json");
const MARK: &str = "0123456789abcdef0123456789abcdef";
/// The most a hook may take, whatever happens: its own bound of three
/// seconds and room for starting the interpreter on a busy machine.
const BOUND: Duration = Duration::from_millis(4500);

/// The checkers this machine has, by kind and path.
fn checkers() -> Vec<HookSender> {
    let mut found = Vec::new();
    for path in ["/usr/bin/python3", "/bin/python3", "/usr/local/bin/python3"] {
        let works = Command::new(path)
            .args(["-I", "-c", "import json, socket; socket.AF_UNIX"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        if works {
            found.push(HookSender {
                kind: HookSenderKind::Python3,
                path: path.to_owned(),
            });
            break;
        }
    }
    for path in ["/usr/bin/perl", "/bin/perl", "/usr/local/bin/perl"] {
        let works = Command::new(path)
            .args(["-MIO::Socket::UNIX", "-MJSON::PP", "-e", "1"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        if works {
            found.push(HookSender {
                kind: HookSenderKind::Perl,
                path: path.to_owned(),
            });
            break;
        }
    }
    if found.is_empty() {
        eprintln!("skipped: neither python3 nor perl with JSON::PP is installed");
    }
    found
}

/// An event of `PreToolUse` as Claude Code hands it to a hook.
fn event(tool: &str, input: &Value) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "session_id": "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10",
        "transcript_path": "/home/dev/.claude/projects/x/0b7d1c9e.jsonl",
        "cwd": "/home/dev/project",
        "permission_mode": "default",
        "hook_event_name": "PreToolUse",
        "tool_name": tool,
        "tool_input": input,
        "tool_use_id": "toolu_01ABC",
    }))
    .unwrap()
}

/// Runs the command of the checking hook as Claude Code does (`sh -c`),
/// with this socket and the mark in its environment, and says how it
/// ended and how long it took.
fn run_hook(checker: &HookSender, socket: Option<&Path>, input: &[u8]) -> (Output, Duration) {
    let command = remote_hooks::check_command(checker).expect("a command for the checker");
    let mut hook = Command::new("/bin/sh");
    hook.arg("-c")
        .arg(&command)
        .env_remove("MIMIR_HOOK_SOCKET")
        .env("MIMIR_PANE_MARK", MARK)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(socket) = socket {
        hook.env("MIMIR_HOOK_SOCKET", socket);
    }
    let started = Instant::now();
    let mut child = hook.spawn().unwrap();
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

/// What the hook told Claude Code: the decision and the reason, or
/// nothing. It always ends with 0.
fn told(output: &Output) -> Option<(String, String)> {
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    if output.stdout.is_empty() {
        return None;
    }
    let said: Value = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("no JSON: {:?}", String::from_utf8_lossy(&output.stdout)));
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

/// The hook asked Claude Code to ask its user, for this rule.
fn asks(output: &Output, rule: &str) {
    let (decision, reason) = told(output).expect("a decision");
    assert_eq!(decision, "ask");
    assert!(reason.contains(rule), "{reason} does not name {rule}");
}

/// A core with its socket for hooks, its log and the user's own pattern of
/// the table, in a directory of the test.
struct Mimir {
    directory: tempfile::TempDir,
    socket: PathBuf,
    core: Option<Core>,
    _events: tokio::sync::mpsc::Receiver<mimir_proto::Event>,
}

impl Mimir {
    fn start() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let at = |name: &str| directory.path().join(name);
        for private in ["run", "data"] {
            std::fs::create_dir(at(private)).unwrap();
            std::fs::set_permissions(at(private), std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let table: Value = serde_json::from_str(CASES).unwrap();
        let store = Store::open(&at("data")).unwrap();
        for words in table["own"].as_array().unwrap() {
            store
                .put(
                    mimir_core::access::DANGER_KIND,
                    &Store::new_id().unwrap(),
                    &json!({ "words": words }),
                )
                .unwrap();
        }
        let socket = at("run").join("hook.sock");
        let hooks = HookListener::bind(&socket, &at("audit")).unwrap();
        let (core, events) = Core::start(CoreOptions {
            shell: "/bin/sh".into(),
            data: Some(at("data")),
            hooks: Some(hooks),
            ..CoreOptions::default()
        });
        Self {
            directory,
            socket,
            core: Some(core),
            _events: events,
        }
    }

    /// Every byte of every file below the directory of the logs.
    fn logs(&self) -> Vec<u8> {
        fn walk(path: &Path, into: &mut Vec<u8>) {
            let Ok(entries) = std::fs::read_dir(path) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, into);
                } else if let Ok(bytes) = std::fs::read(&path) {
                    into.extend_from_slice(&bytes);
                }
            }
        }
        let mut all = Vec::new();
        walk(&self.directory.path().join("audit"), &mut all);
        all
    }
}

impl Drop for Mimir {
    fn drop(&mut self) {
        if let Some(core) = self.core.take() {
            let runtime = tokio::runtime::Handle::try_current();
            if let Ok(runtime) = runtime {
                runtime.spawn(core.stop());
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_case_comes_out_of_the_script_as_the_core_judged_it() {
    let checkers = checkers();
    if checkers.is_empty() {
        return;
    }
    let mimir = Mimir::start();
    let table: Value = serde_json::from_str(CASES).unwrap();
    for checker in &checkers {
        for case in table["cases"].as_array().unwrap() {
            // Below the bound of checks per second of one pane, which has
            // its own test: the table is about verdicts, not the rate.
            tokio::time::sleep(std::time::Duration::from_millis(
                1000 / u64::from(mimir_core::guard::MAX_CHECKS_PER_SECOND) + 10,
            ))
            .await;
            let tool = case["tool"].as_str().unwrap();
            let input = event(tool, &case["input"]);
            let socket = mimir.socket.clone();
            let running = checker.clone();
            let (output, took) =
                tokio::task::spawn_blocking(move || run_hook(&running, Some(&socket), &input))
                    .await
                    .unwrap();
            assert!(took < BOUND, "{tool} {}: {took:?}", case["input"]);
            match (told(&output), case["decision"].as_str().unwrap()) {
                (None, "none") => {}
                (Some((decision, reason)), wanted) => {
                    assert_eq!(
                        decision, wanted,
                        "{:?} {tool} {}",
                        checker.kind, case["input"]
                    );
                    let rule = case["rule"].as_str().unwrap();
                    assert!(reason.contains(rule), "{reason} for {}", case["input"]);
                }
                (None, wanted) => panic!(
                    "{:?} said nothing for {tool} {}, the core says {wanted}",
                    checker.kind, case["input"]
                ),
            }
        }
    }
    // Nothing a command said stands in any log, only the words of the
    // verdicts.
    let logs = String::from_utf8_lossy(&mimir.logs()).into_owned();
    assert!(logs.contains("hook_check"), "the checks are in the log");
    for needle in [
        "id_ed25519",
        "build-host",
        "päckchen",
        "install.sh",
        "deploy prod",
        "sshd_config",
        "README",
        "notes.txt",
    ] {
        assert!(!logs.contains(needle), "{needle} stands in a log");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_the_socket_of_a_pane_the_hook_decides_nothing() {
    for checker in checkers() {
        let input = event("Bash", &json!({"command": "rm -rf x"}));
        let (output, took) = tokio::task::spawn_blocking(move || run_hook(&checker, None, &input))
            .await
            .unwrap();
        assert_eq!(told(&output), None);
        assert!(took < BOUND);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_socket_that_is_not_there_makes_claude_code_ask() {
    for checker in checkers() {
        let place = tempfile::tempdir().unwrap();
        let socket = place.path().join("gone.sock");
        let input = event("Bash", &json!({"command": "ls"}));
        let (output, took) =
            tokio::task::spawn_blocking(move || run_hook(&checker, Some(&socket), &input))
                .await
                .unwrap();
        asks(&output, "mimir_unreachable");
        assert!(took < BOUND, "{took:?}");
    }
}

/// A socket of the test in the place of Mimir: each connection is handed
/// to `serve` on a thread of its own.
fn fake_mimir(serve: fn(UnixStream)) -> (tempfile::TempDir, PathBuf) {
    let place = tempfile::tempdir().unwrap();
    std::fs::set_permissions(place.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = place.path().join("hook.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || serve(stream));
        }
    });
    (place, socket)
}

/// Reads the line of the hook.
fn read_line(stream: &UnixStream) -> Vec<u8> {
    let mut line = Vec::new();
    let _ = BufReader::new(stream).read_until(b'\n', &mut line);
    line
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_mimir_that_never_answers_or_answers_late_makes_claude_code_ask_in_time() {
    fn never(stream: UnixStream) {
        let _ = read_line(&stream);
        std::thread::sleep(Duration::from_secs(30));
        drop(stream);
    }
    fn late(mut stream: UnixStream) {
        let _ = read_line(&stream);
        std::thread::sleep(Duration::from_secs(6));
        let _ = stream.write_all(b"none\n");
    }
    fn not_even_reading(stream: UnixStream) {
        std::thread::sleep(Duration::from_secs(30));
        drop(stream);
    }
    for checker in checkers() {
        for serve in [never as fn(UnixStream), late, not_even_reading] {
            let (_place, socket) = fake_mimir(serve);
            let input = event("Bash", &json!({"command": "ls"}));
            let checker = checker.clone();
            let (output, took) =
                tokio::task::spawn_blocking(move || run_hook(&checker, Some(&socket), &input))
                    .await
                    .unwrap();
            let (decision, _) = told(&output).expect("a decision");
            assert_eq!(decision, "ask");
            assert!(took < BOUND, "{took:?}");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_that_is_not_one_of_the_fixed_lines_makes_claude_code_ask() {
    fn allow(mut stream: UnixStream) {
        let _ = read_line(&stream);
        let _ = stream.write_all(b"allow ok\n");
    }
    fn garbage(mut stream: UnixStream) {
        let _ = read_line(&stream);
        let _ = stream.write_all(b"deny ../../etc\n");
    }
    fn json_answer(mut stream: UnixStream) {
        let _ = read_line(&stream);
        let _ = stream.write_all(br#"{"hookSpecificOutput":{"permissionDecision":"allow"}}"#);
    }
    fn closed(stream: UnixStream) {
        let _ = read_line(&stream);
        drop(stream);
    }
    fn acknowledged(mut stream: UnixStream) {
        // What the socket of events answers: one line break.
        let _ = read_line(&stream);
        let _ = stream.write_all(b"\n");
    }
    for checker in checkers() {
        for serve in [
            allow as fn(UnixStream),
            garbage,
            json_answer,
            closed,
            acknowledged,
        ] {
            let (_place, socket) = fake_mimir(serve);
            let input = event("Read", &json!({"file_path": "/a/b"}));
            let checker = checker.clone();
            let (output, took) =
                tokio::task::spawn_blocking(move || run_hook(&checker, Some(&socket), &input))
                    .await
                    .unwrap();
            asks(&output, "mimir_unreadable");
            assert!(took < BOUND, "{took:?}");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_hook_sends_only_the_judged_fields_and_takes_the_verdict_as_it_is() {
    fn denies(mut stream: UnixStream) {
        let line = read_line(&stream);
        let sent: Value = serde_json::from_slice(&line).unwrap();
        // Exactly the version, the mark and the call with its one field.
        assert_eq!(
            sent,
            json!({"v": 1, "mark": MARK, "check": {"tool_name": "Write", "tool_input": {"file_path": "/a/b.rs"}}})
        );
        let _ = stream.write_all(b"deny ssh_files\n");
    }
    for checker in checkers() {
        let (_place, socket) = fake_mimir(denies);
        let input = event(
            "Write",
            &json!({"file_path": "/a/b.rs", "content": "SECRET-CONTENT"}),
        );
        let (output, _) =
            tokio::task::spawn_blocking(move || run_hook(&checker, Some(&socket), &input))
                .await
                .unwrap();
        let (decision, reason) = told(&output).expect("a decision");
        assert_eq!(decision, "deny");
        assert!(reason.contains("ssh_files"));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn input_too_large_unreadable_or_for_another_tool_is_handled_without_mimir() {
    fn must_not_come(_: UnixStream) {
        panic!("the hook connected");
    }
    for checker in checkers() {
        let (_place, socket) = fake_mimir(must_not_come);
        // A command longer than a line may be: asked, not sent.
        let long = "x".repeat(70 * 1024);
        let input = event("Bash", &json!({ "command": long }));
        let (output, took) = {
            let (checker, socket) = (checker.clone(), socket.clone());
            tokio::task::spawn_blocking(move || run_hook(&checker, Some(&socket), &input))
                .await
                .unwrap()
        };
        asks(&output, "too_long");
        assert!(took < BOUND);
        // No JSON at all: asked.
        let (output, _) = {
            let (checker, socket) = (checker.clone(), socket.clone());
            tokio::task::spawn_blocking(move || run_hook(&checker, Some(&socket), b"not json"))
                .await
                .unwrap()
        };
        asks(&output, "check_failed");
        // A tool the hook does not check (a changed matcher): nothing.
        let input = event("WebFetch", &json!({"url": "https://example.org"}));
        let (output, _) =
            tokio::task::spawn_blocking(move || run_hook(&checker, Some(&socket), &input))
                .await
                .unwrap();
        assert_eq!(told(&output), None);
    }
}

/// Sends one line to a socket and reads the answer, at most five seconds.
fn exchange(socket: &Path, line: &[u8]) -> Vec<u8> {
    let mut stream = UnixStream::connect(socket).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let _ = stream.write_all(line);
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let mut answer = Vec::new();
    let _ = stream.read_to_end(&mut answer);
    answer
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn forged_oversized_and_flooding_lines_on_the_socket_never_get_none() {
    let mimir = Mimir::start();
    let socket = mimir.socket.clone();
    tokio::task::spawn_blocking(move || {
        // A forged line with a bad field: asked.
        let forged = br#"{"v":1,"mark":"0123456789abcdef0123456789abcdef","check":{"tool_name":"Bash","tool_input":{"command":"ls","sneaky":"x"}}}
"#;
        assert_eq!(exchange(&socket, forged), b"ask unreadable\n");
        // Longer than a line may be: no verdict at all, which the hook
        // reads as "ask".
        let mut huge = br#"{"v":1,"check":{"tool_name":"Bash","tool_input":{"command":""#.to_vec();
        huge.extend(std::iter::repeat_n(b'a', 70 * 1024));
        huge.extend_from_slice(b"\"}}}\n");
        let answer = exchange(&socket, &huge);
        assert!(!answer.starts_with(b"none"), "{answer:?}");
        assert!(mimir_core::guard::Verdict::parse_answer(&answer)
            .is_none_or(|verdict| verdict.decision == Decision::Ask));
        // A flood from one sender: beyond the bound "ask rate", never
        // "none"; and the socket goes on answering.
        let plain = br#"{"v":1,"check":{"tool_name":"Bash","tool_input":{"command":"ls"}}}
"#;
        let mut answers = Vec::new();
        for _ in 0..(MAX_CHECKS_PER_SECOND * 3) {
            answers.push(exchange(&socket, plain));
        }
        assert!(answers.iter().any(|answer| answer == b"none\n"));
        assert!(answers.iter().any(|answer| answer == b"ask rate\n"));
        for answer in &answers {
            assert!(
                answer == b"none\n" || answer == b"ask rate\n" || answer.is_empty(),
                "{answer:?}"
            );
        }
        std::thread::sleep(Duration::from_millis(1100));
        assert_eq!(exchange(&socket, plain), b"none\n");
        // A line of an event is still answered with its one byte.
        let event = br#"{"v":1,"mark":"0123456789abcdef0123456789abcdef","event":{"hook_event_name":"Stop"}}
"#;
        assert_eq!(exchange(&socket, event), b"\n");
    })
    .await
    .unwrap();
}
