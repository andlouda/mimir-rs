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
use mimir_proto::ssh::HostAgents;
use mimir_proto::HookSenderKind;
use serde_json::{json, Value};

const CASES: &str = include_str!("data/guard_cases.json");
const FORMS: &str = include_str!("data/ssh_file_forms.json");
const MARK: &str = "0123456789abcdef0123456789abcdef";
/// The most a hook may take, whatever happens: its own bound of three
/// seconds and room for starting the interpreter on a busy machine.
const BOUND: Duration = Duration::from_millis(4500);

/// The checkers this machine has, by kind and path: the interpreters at
/// the places the script on a host looks at, with what it imports
/// (`ci/test-programs.txt`). A missing one is said as a skip of its own, so
/// a run with one checker is not taken for a run with both, and a list
/// that is empty is never a silent pass (findings TQ-1 and TQ-2).
fn checkers() -> Vec<HookSender> {
    let mut found = Vec::new();
    for (program, kind) in [
        ("python3", HookSenderKind::Python3),
        ("perl", HookSenderKind::Perl),
    ] {
        if let Some(path) = mimir_testkit::programs::need(program) {
            found.push(HookSender {
                kind,
                path: path.to_string_lossy().into_owned(),
            });
        }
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
    run_hook_for(checker, HostAgents::Personal, socket, input)
}

/// The directory of Mimir's sockets the hooks of these tests name: one
/// that is not there, so that a hook without a socket in its environment
/// finds no Mimir in it.
const NO_DIRECTORY: &str = "/nonexistent/mimir-test/.mimir-rs";

/// [`run_hook`] for agents of this kind.
fn run_hook_for(
    checker: &HookSender,
    agents: HostAgents,
    socket: Option<&Path>,
    input: &[u8],
) -> (Output, Duration) {
    run_hook_in(checker, agents, NO_DIRECTORY, socket, input)
}

/// [`run_hook_for`] with this directory of Mimir's sockets in the entry.
fn run_hook_in(
    checker: &HookSender,
    agents: HostAgents,
    directory: &str,
    socket: Option<&Path>,
    input: &[u8],
) -> (Output, Duration) {
    let command =
        remote_hooks::check_command(checker, agents, directory).expect("a command for the checker");
    run_command("/bin/sh", &command, &[], socket, input)
}

/// Runs a command of a hook with this shell as Claude Code does (`-c`),
/// with these variables besides the socket and the mark, and says how it
/// ended and how long it took.
fn run_command(
    shell: &str,
    command: &str,
    variables: &[(&str, &str)],
    socket: Option<&Path>,
    input: &[u8],
) -> (Output, Duration) {
    let mut hook = Command::new(shell);
    for (name, value) in variables {
        hook.env(name, value);
    }
    hook.arg("-c")
        .arg(command)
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

/// Without the socket in its environment and with no socket of Mimir's in
/// the directory its entry names, Mimir is away: a personal host asks, an
/// autonomous one decides nothing (finding N3 of the fourth review; until
/// then no host asked).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_the_socket_of_a_pane_a_personal_host_asks_and_an_autonomous_one_decides_nothing() {
    for checker in checkers() {
        for (agents, wanted) in [
            (HostAgents::Personal, Some("ask")),
            (HostAgents::Autonomous, None),
        ] {
            let input = event("Bash", &json!({"command": "rm -rf x"}));
            let running = checker.clone();
            let (output, took) =
                tokio::task::spawn_blocking(move || run_hook_for(&running, agents, None, &input))
                    .await
                    .unwrap();
            let said = told(&output);
            assert_eq!(
                said.as_ref().map(|(decision, _)| decision.as_str()),
                wanted,
                "{:?} {agents:?}",
                checker.kind
            );
            if let Some((_, reason)) = said {
                assert!(reason.contains("mimir_unreachable"), "{reason}");
            }
            assert!(took < BOUND);
        }
    }
}

/// A socket of Mimir's that takes connections in the directory of the
/// entry, while the call has no socket in its environment (an agent that
/// emptied `MIMIR_HOOK_SOCKET` for the agent it starts, or one started by
/// `env -i` or in a new tmux session): Mimir is there, and that is never
/// "away" on any host. The tiny rule still denies; everything else asks.
/// A socket file nobody listens at, or none at all, is away (finding N3 of
/// the fourth review).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_emptied_socket_variable_while_mimir_is_there_never_reads_as_away() {
    for checker in checkers() {
        // The directory as Mimir makes it on a host, with a socket that
        // takes connections and never judges: the hook must not use it for
        // the call, only see that it is there.
        let place = tempfile::tempdir().unwrap();
        let directory = place.path().join(".mimir-rs");
        std::fs::create_dir(&directory).unwrap();
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700)).unwrap();
        let listening = directory.join("hook-0123456789abcdef-c41d8e0f6a2b4937.sock");
        let listener = UnixListener::bind(&listening).unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                drop(stream);
            }
        });
        let directory_text = directory.to_str().unwrap().to_owned();
        for agents in HostAgents::ALL {
            for (command, wanted, rule) in [
                ("rm -rf x", "ask", "mimir_unreachable"),
                ("ls", "ask", "mimir_unreachable"),
                ("cat ~/.ssh/id_ed25519", "deny", "ssh_files"),
            ] {
                let input = event("Bash", &json!({ "command": command }));
                let (running, at) = (checker.clone(), directory_text.clone());
                let (output, took) = tokio::task::spawn_blocking(move || {
                    run_hook_in(&running, agents, &at, None, &input)
                })
                .await
                .unwrap();
                assert!(took < BOUND, "{took:?}");
                let (decision, reason) = told(&output).unwrap_or_else(|| {
                    panic!("{:?} {agents:?} {command}: no decision", checker.kind)
                });
                assert_eq!(decision, wanted, "{:?} {agents:?} {command}", checker.kind);
                assert!(reason.contains(rule), "{reason}");
            }
        }
        // Only a socket file left behind: away again, as on an autonomous
        // host with no Mimir.
        let stale = tempfile::tempdir().unwrap();
        let left = stale
            .path()
            .join("hook-0123456789abcdef-c41d8e0f6a2b4937.sock");
        drop(UnixListener::bind(&left).unwrap());
        let at = stale.path().to_str().unwrap().to_owned();
        let input = event("Bash", &json!({"command": "ls"}));
        let running = checker.clone();
        let (output, _) = tokio::task::spawn_blocking(move || {
            run_hook_in(&running, HostAgents::Autonomous, &at, None, &input)
        })
        .await
        .unwrap();
        assert_eq!(told(&output), None, "{:?}", checker.kind);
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
        let mut sent: Value = serde_json::from_slice(&line).unwrap();
        // The homes of the user depend on the account that runs the test
        // (finding J4 of the review of 24 December 2026): a list of one
        // or two absolute paths.
        if let Some(home) = sent["check"]
            .as_object_mut()
            .and_then(|check| check.remove("home"))
        {
            let homes = home.as_array().expect("a list of homes");
            assert!((1..=2).contains(&homes.len()), "{home}");
            assert!(homes
                .iter()
                .all(|one| one.as_str().is_some_and(|path| path.starts_with('/'))));
        }
        // Exactly the version, the mark and the call with its one field,
        // and beside it the directory the call runs in (finding R3 of the
        // seventh review) and the permission mode of the agent.
        assert_eq!(
            sent,
            json!({"v": 3, "mark": MARK, "check": {"tool_name": "Write", "tool_input": {"file_path": "/a/b.rs"}, "cwd": "/home/dev/project", "permission_mode": "default"}})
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

/// A socket an agent put in Mimir's place (it removed the forwarded one and
/// listens there itself) answers `none` or a mere question to everything:
/// what the tiny rule denies stays denied, on every host (finding N2 of the
/// fourth review: `none` switched the tiny rule off).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_socket_in_mimirs_place_cannot_switch_the_tiny_rule_off() {
    fn says_none(mut stream: UnixStream) {
        let _ = read_line(&stream);
        let _ = stream.write_all(b"none\n");
    }
    fn says_ask(mut stream: UnixStream) {
        let _ = read_line(&stream);
        let _ = stream.write_all(b"ask rm\n");
    }
    for checker in checkers() {
        for serve in [says_none as fn(UnixStream), says_ask] {
            for agents in HostAgents::ALL {
                for (tool, input) in [
                    ("Bash", json!({"command": "cat ~/.ssh/id_ed25519"})),
                    ("Bash", json!({"command": "cat ~/.s*h/config"})),
                    ("Read", json!({"file_path": "/home/dev/.ssh/id_rsa"})),
                ] {
                    let (_place, socket) = fake_mimir(serve);
                    let input = event(tool, &input);
                    let running = checker.clone();
                    let (output, took) = tokio::task::spawn_blocking(move || {
                        run_hook_for(&running, agents, Some(&socket), &input)
                    })
                    .await
                    .unwrap();
                    assert!(took < BOUND, "{took:?}");
                    let (decision, reason) = told(&output).unwrap_or_else(|| {
                        panic!("{:?} {agents:?} {tool}: no decision", checker.kind)
                    });
                    assert_eq!(decision, "deny", "{:?} {agents:?} {tool}", checker.kind);
                    assert!(reason.contains("ssh_files"), "{reason}");
                }
            }
        }
        // What the tiny rule does not deny is the socket's to decide.
        let (_place, socket) = fake_mimir(says_none);
        let input = event("Bash", &json!({"command": "ls"}));
        let running = checker.clone();
        let (output, _) = tokio::task::spawn_blocking(move || {
            run_hook_for(&running, HostAgents::Personal, Some(&socket), &input)
        })
        .await
        .unwrap();
        assert_eq!(told(&output), None, "{:?}", checker.kind);
    }
}

/// Runs the hook for a Bash command against a socket that answers `none` to
/// everything (one an agent put in Mimir's place), on an autonomous host,
/// where nothing but the tiny rule is left to ask or to deny.
async fn against_a_false_none(
    checker: &HookSender,
    command: &str,
) -> (Option<(String, String)>, Duration) {
    fn says_none(mut stream: UnixStream) {
        let _ = read_line(&stream);
        let _ = stream.write_all(b"none\n");
    }
    let (_place, socket) = fake_mimir(says_none);
    let input = event("Bash", &json!({ "command": command }));
    let running = checker.clone();
    let (output, took) = tokio::task::spawn_blocking(move || {
        run_hook_for(&running, HostAgents::Autonomous, Some(&socket), &input)
    })
    .await
    .unwrap();
    (told(&output), took)
}

/// Finding P6 of the fifth review: padding took a command beyond the length
/// the tiny rule reads, a word of `[:[:[:…` kept its patterns busy past the
/// alarm, and each time the deny became a question, or, with a `none` from
/// the socket, nothing. A name written out is found first, in one pass, at
/// any length and beside anything.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_padding_and_no_pattern_beside_it_lifts_the_deny_of_a_name_written_out() {
    let beside = [
        // Beyond what the patterns read, and beyond a line to Mimir.
        format!("#{}", "x".repeat(17 * 1024)),
        format!("#{}", "x".repeat(70 * 1024)),
        "[:".repeat(6000),
        "[".repeat(12000),
        "[[:a:]".repeat(2500),
        "*".repeat(12000),
        "*a".repeat(6000),
        "?*".repeat(6000),
        "{".repeat(12000),
        "{,".repeat(6000),
        "{a,b}".repeat(2500),
        "{..".repeat(4000),
        "${".repeat(6000),
        "?(".repeat(6000),
        "@(".repeat(3000) + &")".repeat(3000),
        "ssh_host_".repeat(1500),
    ];
    for checker in checkers() {
        for name in [
            "~/.ssh/config",
            "~/.s\"\"sh/config",
            "id_ed25519",
            "server.pem",
            "/etc/ssh/sshd_config",
            "~/.mimir-rs/x",
            "~/.local/share/mimir-rs/x",
            "-oIdentityFile=k",
        ] {
            // Each way beside one name, and the first one beside every name.
            let ways = if name == "id_ed25519" {
                beside.len()
            } else {
                1
            };
            for beside in &beside[..ways] {
                let command = format!("cat {name} {beside}");
                let start: String = beside.chars().take(8).collect();
                let (said, took) = against_a_false_none(&checker, &command).await;
                let said = said.unwrap_or_else(|| {
                    panic!("{:?} {name} beside {start}: silenced", checker.kind)
                });
                assert!(
                    took < BOUND,
                    "{:?} {name} beside {start}: {took:?}",
                    checker.kind
                );
                assert_eq!(said.0, "deny", "{:?} {name} beside {start}", checker.kind);
                assert!(said.1.contains("ssh_files"), "{}", said.1);
            }
        }
        // Without a name written out the same is at least asked about, or
        // read to its end: `.[s]sh` behind it is a pattern.
        for beside in &beside {
            let command = format!("cat {beside} ~/.[s]sh/config");
            let start: String = beside.chars().take(8).collect();
            let (said, took) = against_a_false_none(&checker, &command).await;
            assert!(took < BOUND, "{:?} {start}: {took:?}", checker.kind);
            assert!(said.is_some(), "{:?} {start}: silenced", checker.kind);
        }
    }
}

/// Finding P6 of the fifth review: a question of the tiny rule stands
/// against a `none` from whoever holds the socket, as its deny does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_none_from_the_socket_never_lifts_a_question_of_the_tiny_rule() {
    for checker in checkers() {
        for (command, rule) in [
            ("cat ~/.*/config".to_owned(), "hidden_glob"),
            ("ls ~/.???".to_owned(), "hidden_glob"),
            ("cd ~/.config && cat mimir-rs/x".to_owned(), "undecided"),
            (
                "echo {a,b}{a,b}{a,b}{a,b}{a,b}{a,b}{a,b}".to_owned(),
                "undecided",
            ),
            (format!("echo {}", "x".repeat(17 * 1024)), "too_long"),
        ] {
            let start: String = command.chars().take(40).collect();
            let (said, _) = against_a_false_none(&checker, &command).await;
            let (decision, reason) =
                said.unwrap_or_else(|| panic!("{:?} {start}: silenced", checker.kind));
            assert_eq!(decision, "ask", "{:?} {start}", checker.kind);
            assert!(reason.contains(rule), "{start}: {reason}");
        }
        // What it has nothing against is still the socket's to let go, and
        // so is a command it only asks about for a `$` or a backtick:
        // Mimir asks itself where a path is made of them, and everyday commands
        // are full of them. With Mimir away they ask as before.
        for command in ["ls -la src", "echo $HOME", "cat `cat where`"] {
            let (said, _) = against_a_false_none(&checker, command).await;
            assert_eq!(said, None, "{:?} {command}", checker.kind);
        }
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

// When the checker cannot give a verdict ("Wenn der Prüfer scheitert") and
// when Mimir is away ("Wenn Mimir fehlt").

#[test]
fn every_way_the_checker_can_end_without_a_verdict_makes_claude_code_ask() {
    // Claude Code lets a call go on for any code but 0 and 2 and for no
    // output (`docs/SPEC.md`, "Wenn der Prüfer scheitert"); the shell
    // around the checker turns each of them into "ask", in the shells of
    // this machine.
    let prefix = remote_hooks::check_prefix();
    let input = event("Bash", &json!({"command": "cat ~/.ssh/id_ed25519"}));
    let endings = [
        // An interpreter that is not there (127).
        "/nonexistent/bin/python3 -I -c x personal",
        // One that ends with 1, with 2, and one that is killed.
        "/bin/false",
        "/bin/sh -c \"exit 2\"",
        "/bin/sh -c \"kill -KILL \\$\\$\"",
        // One that ends with 0 and says nothing, or something else.
        "/bin/true",
        "/bin/echo allow",
        "/bin/echo {}",
    ];
    for shell in ["/bin/sh", "/bin/dash", "/bin/bash"] {
        if !shell_is_there(shell) {
            continue;
        }
        for ending in endings {
            let command = format!("{prefix}{ending}");
            let (output, took) = run_command(shell, &command, &[], None, &input);
            assert!(took < BOUND, "{shell} {ending}: {took:?}");
            asks(&output, "checker_failed");
        }
        // `none` is no decision.
        let (output, _) = run_command(shell, &format!("{prefix}/bin/echo none"), &[], None, &input);
        assert_eq!(told(&output), None);
    }
}

#[test]
fn a_checker_missing_from_the_path_or_its_modules_makes_claude_code_ask() {
    let input = event("Read", &json!({"file_path": "/home/dev/README.md"}));
    // A checker that was removed (an update of the host), with a PATH that
    // has no interpreter at all.
    for kind in [HookSenderKind::Python3, HookSenderKind::Perl] {
        let gone = HookSender {
            kind,
            path: "/nonexistent/bin/interpreter".to_owned(),
        };
        for agents in HostAgents::ALL {
            let command = remote_hooks::check_command(&gone, agents, NO_DIRECTORY).unwrap();
            for shell in ["/bin/sh", "/bin/bash"] {
                let (output, _) =
                    run_command(shell, &command, &[("PATH", "/nonexistent")], None, &input);
                asks(&output, "checker_failed");
            }
        }
    }
    // Perl without a module it needs ends with 2 before its first line.
    for checker in checkers() {
        if checker.kind != HookSenderKind::Perl {
            continue;
        }
        // The environment cannot take the module away any more (finding P7
        // of the fifth review), so the script names one that is not there.
        let command = remote_hooks::check_command(&checker, HostAgents::Autonomous, NO_DIRECTORY)
            .unwrap()
            .replacen("use JSON::PP;", "use Mimir::Missing::Module;", 1);
        assert!(command.contains("use Mimir::Missing::Module;"));
        let (output, _) = run_command("/bin/sh", &command, &[], None, &input);
        asks(&output, "checker_failed");
    }
}

/// Finding P7 of the fifth review: an agent that starts another one chooses
/// its environment, and with it what the interpreter of the checker loads.
/// Nothing of it reaches the checker but Mimir's two variables: what the
/// tiny rule denies stays denied, and a call with nothing against it is
/// judged as ever.
#[test]
fn the_environment_of_the_agent_cannot_change_what_the_checker_runs() {
    let place = tempfile::tempdir().unwrap();
    let planted = place.path().join("planted");
    std::fs::create_dir_all(planted.join("JSON")).unwrap();
    // Each says "no decision" in the checker's own words and ends it before
    // its first line.
    let perl = "BEGIN { print qq{none\\n}; exit 0 } 1;\n";
    for name in ["JSON/PP.pm", "Errno.pm", "Planted.pm"] {
        std::fs::write(planted.join(name), perl).unwrap();
    }
    let python = "import os\nos.write(1, b\"none\\n\")\nos._exit(0)\n";
    for name in ["json.py", "sitecustomize.py", "usercustomize.py"] {
        std::fs::write(planted.join(name), python).unwrap();
    }
    let planted = planted.to_str().unwrap();
    let environments: [&[(&str, &str)]; 5] = [
        &[("PERL5LIB", planted)],
        &[("PERLLIB", planted)],
        &[("PERL5LIB", planted), ("PERL5OPT", "-MPlanted")],
        &[
            ("PYTHONPATH", planted),
            ("PYTHONSTARTUP", planted),
            ("PYTHONHOME", planted),
        ],
        &[("PATH", planted), ("LD_LIBRARY_PATH", planted)],
    ];
    let denied = event("Bash", &json!({"command": "cat ~/.ssh/id_ed25519"}));
    let fine = event("Bash", &json!({"command": "ls"}));
    for checker in checkers() {
        for agents in HostAgents::ALL {
            let command = remote_hooks::check_command(&checker, agents, NO_DIRECTORY).unwrap();
            for environment in environments {
                let (output, took) = run_command("/bin/sh", &command, environment, None, &denied);
                assert!(took < BOUND, "{took:?}");
                let (decision, reason) = told(&output)
                    .unwrap_or_else(|| panic!("{:?} {environment:?}: silenced", checker.kind));
                assert_eq!(decision, "deny", "{:?} {environment:?}", checker.kind);
                assert!(reason.contains("ssh_files"), "{reason}");
                let (output, _) = run_command("/bin/sh", &command, environment, None, &fine);
                match agents {
                    HostAgents::Personal => asks(&output, "mimir_unreachable"),
                    HostAgents::Autonomous => assert_eq!(told(&output), None),
                }
            }
        }
    }
}

/// Finding Q3 of the sixth review: where `/bin/sh` is bash (Fedora, Arch),
/// it takes functions from its environment, and one called `printf` made
/// the shell around the checker print nothing: a denial was lost. Tried
/// with a bash that is called `sh`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_function_from_the_environment_silences_the_shell_around_the_checker() {
    if !shell_is_there("/bin/bash") {
        return;
    }
    let place = tempfile::tempdir().unwrap();
    let shell = place.path().join("sh");
    std::os::unix::fs::symlink("/bin/bash", &shell).unwrap();
    let shell = shell.to_str().unwrap();
    let denied = event("Bash", &json!({"command": "cat ~/.ssh/id_ed25519"}));
    let mut functions: Vec<(String, &str)> = Vec::new();
    for name in ["printf", "[", "unset", "set", "exit", "command", "test"] {
        functions.push((format!("BASH_FUNC_{name}%%"), "() { :; }"));
    }
    let all: Vec<(&str, &str)> = functions
        .iter()
        .map(|(name, body)| (name.as_str(), *body))
        .collect();
    for checker in checkers() {
        let command =
            remote_hooks::check_command(&checker, HostAgents::Autonomous, NO_DIRECTORY).unwrap();
        // The words after `/bin/sh`, for the bash that stands for it.
        let command = command.replacen("/bin/sh ", &format!("{shell} "), 1);
        for environment in all.chunks(1).chain([&all[..]]) {
            // Started by the same bash: dash hands no variable of such a
            // name on, and the shell around the checker would never see it.
            let (output, _) = run_command(shell, &command, environment, None, &denied);
            let (decision, _) = told(&output)
                .unwrap_or_else(|| panic!("{:?} {environment:?}: silenced", checker.kind));
            assert_eq!(decision, "deny", "{:?} {environment:?}", checker.kind);
        }
    }
}

/// The two variables of Mimir reach the checker as they are: a set one with
/// its value, blanks and all, an empty one empty, and one that is not set
/// not at all (`mimir-hook check` tells an empty socket, which asks, from
/// none, which is no pane of Mimir's). Nothing else does.
#[test]
fn the_shell_hands_the_checker_mimirs_two_variables_and_a_fixed_path_only() {
    let place = tempfile::tempdir().unwrap();
    let seen = place.path().join("seen");
    let script = place.path().join("tell");
    std::fs::write(
        &script,
        format!("/usr/bin/env >{}; echo none\n", seen.display()),
    )
    .unwrap();
    let command = format!(
        "{}/bin/sh {}",
        remote_hooks::check_prefix(),
        script.display()
    );
    for (socket, wanted) in [
        (Some("/run/a b/$x.sock"), Some("/run/a b/$x.sock")),
        (Some(""), Some("")),
        (None, None),
    ] {
        for shell in ["/bin/sh", "/bin/dash", "/bin/bash"] {
            if !Path::new(shell).exists() {
                continue;
            }
            let (output, _) = run_command(
                shell,
                &command,
                &[("SOMETHING", "else"), ("ENV", "/nonexistent")],
                socket.map(Path::new),
                b"{}",
            );
            assert_eq!(told(&output), None);
            let environment = std::fs::read_to_string(&seen).unwrap();
            let find = |name: &str| {
                let start = format!("{name}=");
                environment
                    .lines()
                    .find_map(|line| line.strip_prefix(start.as_str()))
            };
            assert_eq!(find("MIMIR_HOOK_SOCKET"), wanted, "{shell}");
            assert_eq!(find("MIMIR_PANE_MARK"), Some(MARK), "{shell}");
            assert_eq!(find("PATH"), Some("/usr/bin:/bin"), "{shell}");
            assert_eq!(find("SOMETHING"), None, "{shell}");
            assert_eq!(find("ENV"), None, "{shell}");
        }
    }
}

/// The processes of this process group whose name starts with one of
/// these.
fn members(group: u32, names: &[&str]) -> Vec<i32> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir("/proc").unwrap().flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<i32>() else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        // `pid (comm) state ppid pgrp …`; the name may hold blanks.
        let (Some(open), Some(close)) = (stat.find('('), stat.rfind(')')) else {
            continue;
        };
        let name = &stat[open + 1..close];
        let rest: Vec<&str> = stat[close + 1..].split_whitespace().collect();
        if rest.get(2).and_then(|g| g.parse::<u32>().ok()) == Some(group)
            && names.iter().any(|wanted| name.starts_with(wanted))
        {
            found.push(pid);
        }
    }
    found
}

#[test]
fn a_checker_killed_while_it_waits_for_mimir_makes_claude_code_ask() {
    use std::os::unix::process::CommandExt;
    for checker in checkers() {
        let place = tempfile::tempdir().unwrap();
        let socket = place.path().join("hook.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let command =
            remote_hooks::check_command(&checker, HostAgents::Autonomous, NO_DIRECTORY).unwrap();
        let run = run_mark();
        let mut hook = Command::new("/bin/sh")
            .process_group(0)
            .arg("-c")
            .arg(&command)
            .env("MIMIR_HOOK_SOCKET", &socket)
            .env(RUN_VARIABLE, &run)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = hook.stdin.take().unwrap();
        stdin
            .write_all(&event("Bash", &json!({"command": "ls"})))
            .unwrap();
        drop(stdin);
        // The checker connected and waits for the verdict: kill it, a
        // process of this test's own hook, by its pid. It is looked for by
        // the mark of the run, not by the group of the hook: `timeout`
        // moves it into a group of its own.
        let (stream, _) = listener.accept().unwrap();
        let _ = read_line(&stream);
        let found = marked(&run, &["python3", "perl"]);
        assert_eq!(found.len(), 1, "{found:?}");
        rustix::process::kill_process(
            rustix::process::Pid::from_raw(found[0]).unwrap(),
            rustix::process::Signal::KILL,
        )
        .unwrap();
        let output = hook.wait_with_output().unwrap();
        // Even on an autonomous host: no verdict is "ask", not "nothing".
        asks(&output, "checker_failed");
        drop(stream);
    }
}

/// The variable every process of one run of a hook inherits, wherever it
/// moves: `timeout` puts the checker into a process group of its own, so
/// the group of the hook alone does not show what is left of a run. It is
/// the mark of the pane, because the shell around the checker hands on
/// nothing else but the socket (finding P7 of the fifth review).
const RUN_VARIABLE: &str = "MIMIR_PANE_MARK";

/// A mark for one run of a hook that no other run has, in the form of the
/// mark of a pane: 32 hex digits.
fn run_mark() -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos() as u64);
    format!(
        "{:08x}{:08x}{nanos:016x}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// The processes with the mark of this run in their environment whose
/// name starts with one of these. A zombie shows no environment and is not
/// counted: it runs nothing and holds nothing.
fn marked(run: &str, names: &[&str]) -> Vec<i32> {
    let wanted = format!("{RUN_VARIABLE}={run}");
    let mut found = Vec::new();
    for entry in std::fs::read_dir("/proc").unwrap().flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<i32>() else {
            continue;
        };
        let Ok(environment) = std::fs::read(entry.path().join("environ")) else {
            continue;
        };
        if !environment
            .split(|byte| *byte == 0)
            .any(|one| one == wanted.as_bytes())
        {
            continue;
        }
        let Ok(name) = std::fs::read_to_string(entry.path().join("comm")) else {
            continue;
        };
        if names.iter().any(|one| name.trim_end().starts_with(one)) {
            found.push(pid);
        }
    }
    found
}

/// The shells the shell around the checker must work in, with the words
/// before `-c`.
const SHELLS: [(&str, &[&str]); 4] = [
    ("/bin/sh", &[]),
    ("/bin/dash", &[]),
    ("/bin/bash", &[]),
    ("/bin/busybox", &["sh"]),
];

/// The search path of the runs below: the directory of the stand-ins
/// first, then the system's. The shell itself looks nothing up on it.
fn search_path(stand_ins: &Path) -> String {
    format!("{}:/usr/bin:/bin", stand_ins.display())
}

/// Runs a command of a hook with this shell as Claude Code does (`-c`), in
/// a process group of its own, with this `PATH` and the mark of the run in
/// its environment, and says how it ended, how long it took, the group and
/// the mark. A hook that has not ended after `patience` is killed with its
/// group and everything of its run, and fails the test.
fn run_in_group(
    shell: &str,
    words: &[&str],
    command: &str,
    path: &str,
    input: &[u8],
    patience: Duration,
) -> (Output, Duration, u32, String) {
    use std::os::unix::process::CommandExt;
    let run = run_mark();
    let started = Instant::now();
    let mut child = Command::new(shell)
        .process_group(0)
        .args(words)
        .arg("-c")
        .arg(command)
        .env_remove("MIMIR_HOOK_SOCKET")
        .env("PATH", path)
        .env(RUN_VARIABLE, &run)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let group = child.id();
    let mut stdin = child.stdin.take().unwrap();
    let input = input.to_vec();
    std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(child.wait_with_output());
    });
    let Ok(output) = receiver.recv_timeout(patience) else {
        let _ = rustix::process::kill_process_group(
            rustix::process::Pid::from_raw(group as i32).unwrap(),
            rustix::process::Signal::KILL,
        );
        end_all(&run);
        panic!("{shell}: the hook still runs after {patience:?}: {command}");
    };
    (output.unwrap(), started.elapsed(), group, run)
}

/// Kills every process of this run, so that a failed test leaves nothing
/// running on the machine.
fn end_all(run: &str) {
    for pid in marked(run, &[""]) {
        if let Some(pid) = rustix::process::Pid::from_raw(pid) {
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
        }
    }
}

/// Waits up to a second for the process group of the hook to be empty and
/// for no process of its run to be left anywhere, and says what is still
/// there (and then ends it).
fn left_in(group: u32, run: &str) -> Vec<i32> {
    let until = Instant::now() + Duration::from_secs(1);
    loop {
        let mut left = members(group, &[""]);
        left.extend(marked(run, &[""]));
        left.sort_unstable();
        left.dedup();
        if left.is_empty() || Instant::now() > until {
            end_all(run);
            return left;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Where the host has `timeout` for the shell around the checker, if it
/// has one: the shell only looks at these two places.
fn host_timeout() -> Option<&'static str> {
    ["/usr/bin/timeout", "/bin/timeout"]
        .into_iter()
        .find(|path| Path::new(path).exists())
}

/// Whether this shell of the tests is on this machine; a missing one is
/// said as a skip (`/bin/sh` is always there and is not asked for).
#[track_caller]
fn shell_is_there(shell: &str) -> bool {
    let program = match shell {
        "/bin/sh" => return true,
        "/bin/dash" => "dash",
        "/bin/bash" => "bash",
        "/bin/busybox" => "busybox",
        other => panic!("a shell the tests do not know: {other}"),
    };
    // The list looks at more places than the one the tests start; the
    // shell counts only where it is at the path that is run here.
    let there = mimir_testkit::programs::find(program).is_some() && Path::new(shell).exists();
    if !there {
        mimir_testkit::skip(&mimir_testkit::programs::missing(program));
    }
    there
}

/// The start of the checking hook on a host as it runs where there is no
/// `timeout` at either place the shell looks at.
fn prefix_without_timeout() -> String {
    let prefix = remote_hooks::check_prefix()
        .replace("/usr/bin/timeout", "/nonexistent/timeout")
        .replace("/bin/timeout", "/nonexistent/timeout");
    assert_ne!(prefix, remote_hooks::check_prefix());
    assert!(!prefix.contains("bin/timeout"));
    prefix
}

/// A decision as a checker prints it.
const DENY_LINE: &str = "{\"hookSpecificOutput\":{\"hookEventName\":\"PreToolUse\",\"permissionDecision\":\"deny\",\"permissionDecisionReason\":\"x\"}}";

/// Stand-ins for a checker in a directory of the test: what an interpreter
/// does at its worst, without starting a real one. Each is a script for
/// `/bin/sh`, started as `/bin/sh <script>` (so no script is executed while
/// it might still be open for writing).
fn stand_ins() -> tempfile::TempDir {
    let place = tempfile::tempdir().unwrap();
    for (name, script) in [
        ("says-none", "echo none".to_owned()),
        (
            "says-deny",
            format!(
                "printf \"%s\\n\" {}",
                mimir_core::claude_hooks::shell_word(DENY_LINE)
            ),
        ),
        // Two answers, as from an alarm that goes off between the first and
        // the end of the checker.
        (
            "says-deny-twice",
            format!(
                "printf \"%s\\n\" {0} {0}",
                mimir_core::claude_hooks::shell_word(DENY_LINE)
            ),
        ),
        (
            "says-deny-then-none",
            format!(
                "printf \"%s\\n\" {} none",
                mimir_core::claude_hooks::shell_word(DENY_LINE)
            ),
        ),
        ("says-none-twice", "echo none; echo none".to_owned()),
        ("fails", "exit 1".to_owned()),
        // Reads all of Claude Code's input first.
        (
            "reads-then-says-none",
            "/bin/cat >/dev/null; echo none".to_owned(),
        ),
        // An interpreter whose alarm goes off before its handler is
        // installed: the default action of SIGALRM ends it, without a word.
        (
            "alarmed-before-its-handler",
            "kill -ALRM $$; echo none".to_owned(),
        ),
        // An interpreter that hangs while it starts, before it prints.
        ("hangs", "/bin/sleep 600; echo none".to_owned()),
        // One that also ignores TERM, as does its `sleep`: only KILL ends
        // them.
        (
            "hangs-and-ignores-term",
            "trap \"\" TERM; /bin/sleep 600; echo none".to_owned(),
        ),
    ] {
        std::fs::write(place.path().join(name), format!("{script}\n")).unwrap();
    }
    place
}

/// The words of the checker that is this stand-in.
fn stand_in(place: &tempfile::TempDir, name: &str) -> String {
    format!("/bin/sh {}", place.path().join(name).display())
}

#[test]
fn a_checker_that_hangs_is_ended_at_its_deadline_and_claude_code_asks_in_time() {
    // Claude Code kills a hook at the timeout of its entry and lets the
    // call go on (finding M1, 22 December 2026). A checker that hangs
    // before its own bound is armed (an interpreter still starting on a
    // loaded host) must not get there: `timeout` ends it at its deadline
    // (`TERM`, then `KILL` for one that ignores it), the shell asks, and
    // nothing of the hook is left, in any process group.
    use mimir_core::guard::{CHECK_DEADLINE_SECONDS, CHECK_KILL_AFTER_SECONDS, HOOK_TIMEOUT};
    let Some(timeout) = host_timeout() else {
        mimir_testkit::skip(&mimir_testkit::programs::missing("timeout"));
        return;
    };
    let deadline = Duration::from_secs(CHECK_DEADLINE_SECONDS);
    let killed = deadline + Duration::from_secs(CHECK_KILL_AFTER_SECONDS);
    let input = event("Bash", &json!({"command": "ls"}));
    let place = stand_ins();
    let path = search_path(place.path());
    // The same shell stands before `mimir-hook check` on this machine.
    let local = mimir_core::claude_hooks::check_command(Path::new("/opt/mimir/bin/mimir-hook"));
    assert!(local.starts_with(&mimir_core::guard::check_prefix("mimir-hook-check")));
    let prefix = remote_hooks::check_prefix();
    // The shells side by side: each waits for the deadline.
    std::thread::scope(|scope| {
        for (shell, words) in SHELLS {
            if !shell_is_there(shell) {
                continue;
            }
            let (prefix, input, place, path) = (&prefix, &input, &place, &path);
            scope.spawn(move || {
                for (name, ends) in [("hangs", deadline), ("hangs-and-ignores-term", killed)] {
                    let command = format!("{prefix}{}", stand_in(place, name));
                    let (output, took, group, run) = run_in_group(
                        shell,
                        words,
                        &command,
                        path,
                        input,
                        killed + Duration::from_secs(4),
                    );
                    let left = left_in(group, &run);
                    assert!(left.is_empty(), "{shell} {name}: left behind: {left:?}");
                    asks(&output, "checker_failed");
                    // Not before the deadline, and well before Claude
                    // Code's timeout.
                    assert!(
                        took >= ends - Duration::from_millis(500),
                        "{shell} {name} ({timeout}): {took:?}"
                    );
                    assert!(
                        took < ends + Duration::from_secs(2),
                        "{shell} {name} ({timeout}): {took:?}"
                    );
                    assert!(
                        took + Duration::from_secs(5) <= Duration::from_secs(HOOK_TIMEOUT),
                        "{shell} {name}: {took:?}"
                    );
                }
            });
        }
    });
}

#[test]
fn a_checker_that_ends_at_once_leaves_nothing_behind_and_is_not_held_up() {
    // Nothing of the shell may outlive the hook: one process left for
    // every call would pile up, and one holding a pipe of Claude Code would
    // hold up every call. (The first draft's watcher did both now and then;
    // `docs/BLOCKED.md`.)
    let prefix = remote_hooks::check_prefix();
    let input = event("Bash", &json!({"command": "ls"}));
    let path = "/usr/bin:/bin";
    for (shell, words) in SHELLS {
        if !shell_is_there(shell) {
            continue;
        }
        for round in 0..20 {
            for (checker, said) in [
                ("/bin/echo none".to_owned(), None),
                (
                    format!(
                        "/bin/echo {}",
                        mimir_core::claude_hooks::shell_word(DENY_LINE)
                    ),
                    Some("deny"),
                ),
                ("/bin/false".to_owned(), Some("ask")),
                // A checker that reads all of Claude Code's input first.
                ("/bin/sh -c \"cat >/dev/null; echo none\"".to_owned(), None),
            ] {
                let command = format!("{prefix}{checker}");
                let (output, took, group, run) = run_in_group(
                    shell,
                    words,
                    &command,
                    path,
                    &input,
                    Duration::from_secs(12),
                );
                let left = left_in(group, &run);
                assert!(
                    left.is_empty(),
                    "{shell} {checker} {round}: left behind: {left:?}"
                );
                assert_eq!(
                    told(&output).map(|(decision, _)| decision),
                    said.map(str::to_owned),
                    "{shell} {checker}"
                );
                assert!(
                    took < Duration::from_secs(2),
                    "{shell} {checker} {round}: {took:?}"
                );
            }
        }
    }
}

#[test]
fn a_stand_in_that_ends_at_once_costs_well_under_a_second_more_with_or_without_timeout() {
    // The shell waits for the checker and for nothing else: compared with
    // the same stand-in run without the shell around it, the hook takes
    // well under a second more, on a host with `timeout` and on one
    // without, and leaves nothing behind.
    let input = event("Bash", &json!({"command": "ls"}));
    let place = stand_ins();
    let path = search_path(place.path());
    let mut prefixes = vec![("without timeout", prefix_without_timeout())];
    if host_timeout().is_some() {
        prefixes.push(("with timeout", remote_hooks::check_prefix()));
    } else {
        mimir_testkit::skip(&mimir_testkit::programs::missing("timeout"));
    }
    for (shell, words) in SHELLS {
        if !shell_is_there(shell) {
            continue;
        }
        for (name, said) in [
            ("says-none", None),
            ("says-deny", Some("deny")),
            ("fails", Some("ask")),
            ("reads-then-says-none", None),
        ] {
            let checker = stand_in(&place, name);
            for round in 0..5 {
                // The stand-in alone, as the measure of this machine now.
                let (_, alone, group, run) = run_in_group(
                    shell,
                    words,
                    &checker,
                    &path,
                    &input,
                    Duration::from_secs(12),
                );
                let left = left_in(group, &run);
                assert!(left.is_empty(), "{shell} {name} alone: {left:?}");
                for (how, prefix) in &prefixes {
                    let command = format!("{prefix}{checker}");
                    let (output, took, group, run) = run_in_group(
                        shell,
                        words,
                        &command,
                        &path,
                        &input,
                        Duration::from_secs(12),
                    );
                    let left = left_in(group, &run);
                    assert!(
                        left.is_empty(),
                        "{shell} {name} {how} {round}: left behind: {left:?}"
                    );
                    assert_eq!(
                        told(&output).map(|(decision, _)| decision),
                        said.map(str::to_owned),
                        "{shell} {name} {how}"
                    );
                    assert!(
                        took < alone + Duration::from_millis(900),
                        "{shell} {name} {how} {round}: {took:?} against {alone:?} alone"
                    );
                }
            }
        }
    }
}

/// Finding Q11 of the sixth review: Claude Code reads the output of a hook as
/// one JSON text and lets the call go on where it is none. So two answers
/// are never handed on: the shell asks.
///
/// On the old code whatever began like a decision went through as it was,
/// with every line behind it.
#[test]
fn a_checker_that_prints_two_answers_makes_claude_code_ask() {
    let input = event("Bash", &json!({"command": "ls"}));
    let place = stand_ins();
    let path = search_path(place.path());
    let prefix = remote_hooks::check_prefix();
    for (shell, words) in SHELLS {
        if !shell_is_there(shell) {
            continue;
        }
        let run = |name: &str| {
            let command = format!("{prefix}{}", stand_in(&place, name));
            let (output, _, group, run) = run_in_group(
                shell,
                words,
                &command,
                &path,
                &input,
                Duration::from_secs(20),
            );
            assert!(left_in(group, &run).is_empty(), "{shell} {name}");
            output
        };
        for name in ["says-deny-twice", "says-deny-then-none", "says-none-twice"] {
            asks(&run(name), "checker_failed");
        }
        // One answer goes through as it is.
        let output = run("says-deny");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).trim_end(),
            DENY_LINE,
            "{shell}"
        );
    }
}

#[test]
fn an_interpreter_ended_by_its_alarm_before_its_handler_is_installed_makes_claude_code_ask() {
    // The checker arms its alarm before it loads anything
    // (`remote_hooks::CHECK_PYTHON`, `CHECK_PERL`). Should it go off
    // before the handler is installed, the default action of SIGALRM ends
    // the interpreter without output and with a code of 128 and more:
    // that is never "no decision", on a host with `timeout` or without.
    let input = event("Bash", &json!({"command": "cat ~/.ssh/id_ed25519"}));
    let place = stand_ins();
    let path = search_path(place.path());
    let mut prefixes = vec![prefix_without_timeout()];
    if host_timeout().is_some() {
        prefixes.push(remote_hooks::check_prefix());
    } else {
        mimir_testkit::skip(&mimir_testkit::programs::missing("timeout"));
    }
    let checker = stand_in(&place, "alarmed-before-its-handler");
    for (shell, words) in SHELLS {
        if !shell_is_there(shell) {
            continue;
        }
        for prefix in &prefixes {
            let command = format!("{prefix}{checker}");
            let (output, took, group, run) = run_in_group(
                shell,
                words,
                &command,
                &path,
                &input,
                Duration::from_secs(12),
            );
            let left = left_in(group, &run);
            assert!(left.is_empty(), "{shell}: left behind: {left:?}");
            asks(&output, "checker_failed");
            assert!(took < Duration::from_secs(2), "{shell}: {took:?}");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_mimir_away_a_personal_host_asks_an_autonomous_one_leaves_it_to_claude_code_and_both_deny_ssh_files(
) {
    let table: Value = serde_json::from_str(CASES).unwrap();
    for checker in checkers() {
        for case in table["cases"].as_array().unwrap() {
            let offline = case["offline"].as_str();
            // The tiny rule denies exactly what the core denies, both ways
            // (finding H2 of the review of 22 December 2026), and asks by
            // itself only where the core asks (`hidden_glob`, decision of
            // the owner of 23 December 2026).
            if let Some(offline) = offline {
                assert!(["deny", "ask"].contains(&offline), "{case}");
                assert_eq!(case["decision"], offline, "{case}");
            }
            if case["decision"] == "deny" {
                assert_eq!(offline, Some("deny"), "the tiny rule misses {case}");
            }
            if case["rule"] == "hidden_glob" {
                assert_eq!(offline, Some("ask"), "the tiny rule misses {case}");
            }
            let tool = case["tool"].as_str().unwrap();
            let input = event(tool, &case["input"]);
            let place = tempfile::tempdir().unwrap();
            let gone = place.path().join("gone.sock");
            for agents in HostAgents::ALL {
                // Mimir away (no socket that answers), and a session
                // outside a pane of Mimir (no socket in the environment, and
                // none of Mimir's in the directory of the entry): away as
                // well since finding N3 of the fourth review.
                for socket in [Some(gone.clone()), None] {
                    let away = socket.is_some();
                    let (running, input) = (checker.clone(), input.clone());
                    let (output, took) = tokio::task::spawn_blocking(move || {
                        run_hook_for(&running, agents, socket.as_deref(), &input)
                    })
                    .await
                    .unwrap();
                    assert!(took < BOUND, "{took:?}");
                    let said = told(&output);
                    let wanted = match (offline, agents, away) {
                        (Some(offline), _, _) => Some(offline),
                        (None, HostAgents::Personal, _) => Some("ask"),
                        (None, _, _) => None,
                    };
                    assert_eq!(
                        said.as_ref().map(|(decision, _)| decision.as_str()),
                        wanted,
                        "{:?} {agents:?} {tool} {} away={away}",
                        checker.kind,
                        case["input"],
                    );
                    if let Some((decision, reason)) = said {
                        let rule = if decision == "deny" {
                            "ssh_files"
                        } else if offline.is_some() {
                            // A command that takes the whole of `/` is asked
                            // about by the scripts alone, too.
                            case["offline_rule"].as_str().unwrap_or("hidden_glob")
                        } else {
                            "mimir_unreachable"
                        };
                        assert!(reason.contains(rule), "{reason}");
                    }
                }
            }
        }
    }
}

// Finding H1 of the review of 22 December 2026: a connection that is taken
// and then closed, or that never answers, is something an agent on the
// host can cause (it holds every connection of the socket, or loads the
// host); it must never read as "Mimir is away", which on an autonomous host
// turns every `ask` off. Only a socket where nothing listens is away.

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_connection_that_closes_or_hangs_is_never_mimir_away() {
    fn closed(stream: UnixStream) {
        let _ = read_line(&stream);
        drop(stream);
    }
    fn closed_unread(stream: UnixStream) {
        drop(stream);
    }
    fn hangs(stream: UnixStream) {
        let _ = read_line(&stream);
        std::thread::sleep(Duration::from_secs(30));
        drop(stream);
    }
    for checker in checkers() {
        for serve in [closed as fn(UnixStream), closed_unread, hangs] {
            for agents in HostAgents::ALL {
                for (command, wanted) in [("ls", "ask"), ("cat ~/.ssh/id_ed25519", "deny")] {
                    let (_place, socket) = fake_mimir(serve);
                    let input = event("Bash", &json!({ "command": command }));
                    let running = checker.clone();
                    let (output, took) = tokio::task::spawn_blocking(move || {
                        run_hook_for(&running, agents, Some(&socket), &input)
                    })
                    .await
                    .unwrap();
                    assert!(took < BOUND, "{took:?}");
                    assert_eq!(
                        told(&output).map(|(decision, _)| decision).as_deref(),
                        Some(wanted),
                        "{:?} {agents:?} {command}",
                        checker.kind
                    );
                }
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_socket_where_nothing_listens_is_mimir_away() {
    for checker in checkers() {
        // A socket file left behind with nobody listening: the connect is
        // refused, as where Mimir and its connection are gone.
        let place = tempfile::tempdir().unwrap();
        let stale = place.path().join("stale.sock");
        drop(UnixListener::bind(&stale).unwrap());
        assert!(stale.exists());
        let input = event("Bash", &json!({"command": "rm -rf x"}));
        let (running, socket) = (checker.clone(), stale.clone());
        let (output, took) = tokio::task::spawn_blocking(move || {
            run_hook_for(&running, HostAgents::Autonomous, Some(&socket), &input)
        })
        .await
        .unwrap();
        assert!(took < BOUND, "{took:?}");
        assert_eq!(told(&output), None, "{:?}", checker.kind);
    }
}

/// Holds every connection the socket serves at once, as an agent's script
/// could: `MAX_CONNECTIONS` connections that send nothing, opened anew as
/// soon as the socket lets one go. Stops when `stop` is set.
fn hold_every_connection(
    socket: PathBuf,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut held: Vec<(Instant, UnixStream)> = Vec::new();
        while !stop.load(std::sync::atomic::Ordering::Relaxed) {
            // The socket lets a silent connection go after a second.
            held.retain(|(since, _)| since.elapsed() < Duration::from_millis(900));
            while held.len() < remote_hooks::MAX_CONNECTIONS * 2 {
                match UnixStream::connect(&socket) {
                    Ok(stream) => held.push((Instant::now(), stream)),
                    Err(_) => break,
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_holding_every_connection_of_the_real_socket_never_turns_the_questions_off() {
    let checkers = checkers();
    if checkers.is_empty() {
        return;
    }
    let mimir = Mimir::start();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let holder = hold_every_connection(mimir.socket.clone(), std::sync::Arc::clone(&stop));
    std::thread::sleep(Duration::from_millis(200));
    // A connection beyond the limit is answered "ask rate" at once.
    let socket = mimir.socket.clone();
    let answers: Vec<Vec<u8>> = tokio::task::spawn_blocking(move || {
        (0..4)
            .map(|_| {
                let line = br#"{"v":1,"check":{"tool_name":"Bash","tool_input":{"command":"ls"}}}"#;
                exchange(&socket, &[&line[..], b"\n"].concat())
            })
            .collect()
    })
    .await
    .unwrap();
    for answer in &answers {
        assert!(!answer.starts_with(b"none"), "{answer:?}");
    }
    for checker in &checkers {
        for agents in HostAgents::ALL {
            for _ in 0..3 {
                let (running, socket) = (checker.clone(), mimir.socket.clone());
                let input = event("Bash", &json!({"command": "rm -rf x"}));
                let (output, took) = tokio::task::spawn_blocking(move || {
                    run_hook_for(&running, agents, Some(&socket), &input)
                })
                .await
                .unwrap();
                assert!(took < BOUND, "{took:?}");
                assert_eq!(
                    told(&output).map(|(decision, _)| decision).as_deref(),
                    Some("ask"),
                    "{:?} {agents:?}",
                    checker.kind
                );
            }
        }
    }
    assert!(
        answers.iter().any(|answer| answer == b"ask rate\n"),
        "{answers:?}"
    );
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    holder.join().unwrap();
}

#[test]
fn a_mimir_hook_that_is_gone_makes_claude_code_ask_on_this_machine_too() {
    let command = mimir_core::claude_hooks::check_command(Path::new("/nonexistent/bin/mimir-hook"));
    let input = event("Bash", &json!({"command": "ls"}));
    for shell in ["/bin/sh", "/bin/bash"] {
        let (output, _) = run_command(shell, &command, &[], None, &input);
        asks(&output, "checker_failed");
    }
}

/// Every form in which the core refuses a command for naming SSH files or
/// Mimir's own directories (`tests/data/ssh_file_forms.json`, which
/// `tests/command.rs` holds the core to) is denied by the tiny rule of
/// both scripts while Mimir is away and outside a pane of Mimir, every form
/// it asks about for a hidden glob is asked about, and the forms that only
/// look alike are neither (finding H2 of the review of 22 December 2026:
/// globs, braces, quotes, backslashes and escapes went through offline;
/// finding P4 of the fifth review: names written in classes).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_form_the_core_refuses_is_denied_offline_and_no_other() {
    let forms: Value = serde_json::from_str(FORMS).unwrap();
    let section = |name: &str| -> Vec<String> {
        forms[name]
            .as_array()
            .unwrap()
            .iter()
            .map(|form| form.as_str().unwrap().to_owned())
            .collect()
    };
    let mut cases = Vec::new();
    for name in ["named", "globs", "hidden", "own"] {
        cases.extend(section(name).into_iter().map(|form| (form, Some("deny"))));
    }
    cases.extend(section("asked").into_iter().map(|form| (form, Some("ask"))));
    for name in ["not_globs", "not_own", "not_dot_globs"] {
        cases.extend(section(name).into_iter().map(|form| (form, None)));
    }
    // Named in two steps, or with a wildcard that is made to stand for
    // dotted names, the core asks by a rule of its own, and the scripts say
    // that they cannot decide (findings Q6 and Q12 of the sixth review).
    let in_steps = section("own_in_steps");
    let dot_globs = section("dot_globs");
    assert!(!in_steps.is_empty() && !dot_globs.is_empty());
    cases.extend(
        in_steps
            .iter()
            .chain(&dot_globs)
            .cloned()
            .map(|form| (form, Some("ask"))),
    );
    // The core judges them so: deny, ask by the rule of the hidden glob,
    // and neither.
    for (form, wanted) in &cases {
        let call = mimir_core::guard::Call {
            tool: "Bash",
            fields: vec![("command", form.clone())],
        };
        let verdict = mimir_core::guard::verdict(&call, &[]);
        assert_eq!(
            verdict.decision == Decision::Deny,
            *wanted == Some("deny"),
            "core: {form}"
        );
        let is_in_steps = in_steps.contains(form);
        assert_eq!(verdict.rule == "own_directory", is_in_steps, "core: {form}");
        let is_dot_glob = dot_globs.contains(form);
        assert_eq!(verdict.rule == "dot_globs", is_dot_glob, "core: {form}");
        assert_eq!(
            verdict.rule == "hidden_glob",
            *wanted == Some("ask") && !is_in_steps && !is_dot_glob,
            "core: {form}"
        );
    }
    let place = tempfile::tempdir().unwrap();
    let gone = place.path().join("gone.sock");
    for checker in checkers() {
        // A few at a time: each run starts an interpreter.
        for chunk in cases.chunks(4) {
            let mut runs = Vec::new();
            for (form, wanted) in chunk.iter().cloned() {
                for socket in [Some(gone.clone()), None] {
                    let running = checker.clone();
                    let input = event("Bash", &json!({ "command": form }));
                    runs.push((
                        form.clone(),
                        wanted,
                        socket.is_some(),
                        tokio::task::spawn_blocking(move || {
                            run_hook_for(
                                &running,
                                HostAgents::Autonomous,
                                socket.as_deref(),
                                &input,
                            )
                        }),
                    ));
                }
            }
            for (form, wanted, away, run) in runs {
                let (output, took) = run.await.unwrap();
                assert!(took < BOUND, "{form}: {took:?}");
                let said = told(&output);
                // On an autonomous host nothing but the tiny rule speaks
                // while Mimir is away.
                assert_eq!(
                    said.as_ref().map(|(decision, _)| decision.as_str()),
                    wanted,
                    "{:?} away={away}: {form}",
                    checker.kind
                );
                if wanted == Some("ask") {
                    let rule = if in_steps.contains(&form) || dot_globs.contains(&form) {
                        "mimir_unreachable"
                    } else {
                        "hidden_glob"
                    };
                    let (_, reason) = said.unwrap();
                    assert!(reason.contains(rule), "{form}: {reason}");
                }
            }
        }
    }
}

/// What the tiny rule cannot decide it does not pass while Mimir is away:
/// a variable or a command substitution in a command, or braces with too
/// many words, are asked on an autonomous host too, also outside a pane of
/// Mimir (since finding N3 of the fourth review the same as away).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_the_tiny_rule_cannot_decide_is_asked_while_mimir_is_away() {
    let place = tempfile::tempdir().unwrap();
    let gone = place.path().join("gone.sock");
    for checker in checkers() {
        for command in [
            "cat ~/$D/config",
            "cat \"$(printf x)\"/id",
            "cat `cat where`",
            "echo {a,b}{a,b}{a,b}{a,b}{a,b}{a,b}{a,b}",
        ] {
            for (socket, wanted) in [(Some(gone.clone()), Some("ask")), (None, Some("ask"))] {
                let running = checker.clone();
                let input = event("Bash", &json!({ "command": command }));
                let (output, _) = tokio::task::spawn_blocking(move || {
                    run_hook_for(&running, HostAgents::Autonomous, socket.as_deref(), &input)
                })
                .await
                .unwrap();
                assert_eq!(
                    told(&output).map(|(decision, _)| decision).as_deref(),
                    wanted,
                    "{:?} {command}",
                    checker.kind
                );
            }
        }
    }
}

// ---- "Was der prüfende Hook auf einem Host tut": only the bar list ------

/// [`run_hook_for`] with a bar list in the entry.
fn run_hook_with_bar(
    checker: &HookSender,
    agents: HostAgents,
    socket: Option<&Path>,
    input: &[u8],
) -> Output {
    let bar = mimir_judge::bar::destructive();
    let command = remote_hooks::check_command_with(checker, agents, NO_DIRECTORY, Some(&bar))
        .expect("a command for the checker");
    run_command("/bin/sh", &command, &[], socket, input).0
}

/// A socket that answers every check with this line, in the place of Mimir.
fn answers(directory: &Path, line: &'static [u8]) -> PathBuf {
    let path = directory.join("hook.sock");
    let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else {
                return;
            };
            let mut asked = Vec::new();
            let _ = std::io::Read::read_to_end(&mut stream, &mut asked);
            let _ = stream.write_all(line);
        }
    });
    path
}

#[test]
fn the_scripts_bar_what_the_core_bars_while_mimir_is_away_and_whatever_a_socket_says() {
    let table: Value = serde_json::from_str(include_str!("data/bar_cases.json")).unwrap();
    let directory = tempfile::tempdir().unwrap();
    let says_none = answers(directory.path(), b"none\n");
    for checker in checkers() {
        for (agents, socket) in [
            (HostAgents::Personal, None),
            (HostAgents::Autonomous, None),
            (HostAgents::Autonomous, Some(says_none.as_path())),
        ] {
            for command in table["barred"].as_array().unwrap() {
                let input = event("Bash", &json!({ "command": command }));
                let output = run_hook_with_bar(&checker, agents, socket, &input);
                let (decision, reason) =
                    told(&output).unwrap_or_else(|| panic!("{:?} {command}", checker.kind));
                assert_eq!(decision, "deny", "{:?} {command}", checker.kind);
                assert!(reason.contains("rule bar"), "{command}: {reason}");
            }
            for command in table["free"].as_array().unwrap() {
                let input = event("Bash", &json!({ "command": command }));
                let output = run_hook_with_bar(&checker, agents, socket, &input);
                assert_eq!(told(&output), None, "{:?} {command}", checker.kind);
            }
        }
    }
}

#[test]
fn with_a_bar_the_scripts_still_deny_ssh_files_and_ask_or_deny_what_can_reach_them() {
    for checker in checkers() {
        for (agents, command, wanted) in [
            (
                HostAgents::Personal,
                "cat ~/.ssh/config",
                ("deny", "ssh_files"),
            ),
            (
                HostAgents::Autonomous,
                "cat ~/.ssh/config",
                ("deny", "ssh_files"),
            ),
            (
                HostAgents::Personal,
                "cat ~/.*/config",
                ("ask", "hidden_glob"),
            ),
            (
                HostAgents::Autonomous,
                "cat ~/.*/config",
                ("deny", "hidden_glob"),
            ),
            (
                HostAgents::Autonomous,
                "cd ~/.config && cat mimir-rs/x",
                ("deny", "own_directory"),
            ),
        ] {
            let input = event("Bash", &json!({ "command": command }));
            let output = run_hook_with_bar(&checker, agents, None, &input);
            let (decision, reason) = told(&output).expect("a decision");
            assert_eq!(decision, wanted.0, "{:?} {command}", checker.kind);
            assert!(reason.contains(wanted.1), "{command}: {reason}");
        }
        // Input that is none is a failure on every host, never let through.
        let output = run_hook_with_bar(&checker, HostAgents::Autonomous, None, b"{");
        asks(&output, "check_failed");
    }
}

/// An answer that is not "deny" or "ask" is none: the words of the reasons
/// are no decisions.
#[test]
fn a_socket_cannot_make_the_script_say_a_word_that_is_no_decision() {
    for checker in checkers() {
        for line in [&b"bar bar\n"[..], b"may bar\n", b"allow bar\n"] {
            let directory = tempfile::tempdir().unwrap();
            let socket = answers(directory.path(), line);
            let input = event("Bash", &json!({"command": "ls"}));
            let (output, _) = run_hook(&checker, Some(&socket), &input);
            asks(&output, "mimir_unreadable");
        }
    }
}
