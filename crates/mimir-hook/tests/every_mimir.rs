//! Whom `mimir-hook check` asks beside the Mimir of its pane, what it
//! hands them and what it takes from them (findings R20 and R21 of the
//! seventh review, findings J9 and J16 of the review of 24 December 2026,
//! finding K1 of the review of the second pass; `docs/SPEC.md`, "Hooks
//! prüfen (PreToolUse)").
//!
//! The listeners of these tests need not be anybody: no listener has to
//! prove that it is Mimir (K1: the proof of J9 could not be passed by a
//! Mimir that is not dumpable, which every Mimir is). What is held here is
//! the bounds on what a listener gets and can do.
//!
//! The program under test is a build with debug assertions: only such a
//! build reads the switches these tests use (`--runtime`, `--fallback`, `--home`,
//! `--slow-judge`, `--slow-home`). With `cargo test --release` they do not exist, and
//! this file has no tests.
#![cfg(debug_assertions)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const MARK: &str = "0123456789abcdef0123456789abcdef";
/// The most the program may take, with room for a busy machine.
const BOUND: Duration = Duration::from_millis(4500);
/// Never: longer than any run.
const NEVER: Duration = Duration::from_secs(30);

/// A socket in a directory of its own below `place` that answers every
/// connection with this line after this long, and hands on what it was
/// sent (nothing for a connection that only looked who listens).
fn listens(
    place: &Path,
    name: &str,
    answer: &'static [u8],
    after: Duration,
) -> (PathBuf, Receiver<Vec<u8>>) {
    let directory = place.join(name);
    std::fs::create_dir(&directory).unwrap();
    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = directory.join("hook.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600)).unwrap();
    let (sender, seen) = mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let sender = sender.clone();
            std::thread::spawn(move || {
                let mut line = Vec::new();
                let _ = BufReader::new(&stream).read_until(b'\n', &mut line);
                if !line.is_empty() {
                    let _ = sender.send(line);
                }
                std::thread::sleep(after);
                let mut stream = stream;
                let _ = stream.write_all(answer);
            });
        }
    });
    (socket, seen)
}

fn event_in(directory: &str, command: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "session_id": "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10",
        "transcript_path": "/home/dev/.claude/projects/x/s.jsonl",
        "cwd": directory,
        "permission_mode": "default",
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
        "tool_use_id": "toolu_01ABC",
    }))
    .unwrap()
}

fn event(command: &str) -> Vec<u8> {
    event_in("/home/dev/project", command)
}

/// Runs `mimir-hook check` where the runtime directories of every Mimir of
/// this user lie in `runtime`, with this socket in the variable of the
/// pane (or without the variable), and these switches more.
fn check_with(
    runtime: &Path,
    socket: Option<&Path>,
    more: &[&str],
    input: &[u8],
) -> (Output, Duration) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mimir-hook"));
    command
        .args(["check", "--runtime"])
        .arg(runtime)
        .args(more)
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
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(child.wait_with_output());
    });
    let output = receiver
        .recv_timeout(BOUND + Duration::from_secs(5))
        .expect("the hook ends")
        .unwrap();
    (output, started.elapsed())
}

fn check(runtime: &Path, socket: Option<&Path>, input: &[u8]) -> (Output, Duration) {
    check_with(runtime, socket, &[], input)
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

/// A line a listener was sent, as JSON.
fn sent(seen: &Receiver<Vec<u8>>) -> Value {
    let line = seen
        .recv_timeout(Duration::from_secs(2))
        .expect("the listener is asked");
    assert!(line.ends_with(b"\n"));
    serde_json::from_slice(&line).unwrap()
}

/// Finding R20 of the seventh review: with a socket in the variable only
/// that one was asked. An agent that starts another agent with a socket of
/// its own, which answers `none`, kept the call from the real Mimir: the
/// user's own patterns did not count, and nothing stood in its log.
/// Finding J9: the repair handed the call with the mark of the pane to
/// every socket in a directory of Mimir's name.
///
/// The production change this fails for: asking only the socket the
/// variable names; handing the mark of the pane to anybody but that one;
/// or waiting for the slowest before an answer that came counts.
#[test]
fn a_socket_in_the_variable_does_not_keep_the_call_from_the_real_mimir() {
    let now = Duration::ZERO;
    let forged_place = tempfile::tempdir().unwrap();
    let runtime = tempfile::tempdir().unwrap();
    let (forged, forged_saw) = listens(forged_place.path(), "x", b"none\n", now);
    // The real one knows a pattern of the user's that this command fits.
    let (_, real_saw) = listens(runtime.path(), "mimir-rs", b"ask own\n", now);
    let (output, took) = check(runtime.path(), Some(&forged), &event("make deploy"));
    let (decision, reason) = told(&output).expect("a decision");
    assert_eq!(decision, "ask");
    assert!(reason.contains("(rule own)"), "{reason}");
    assert!(took < BOUND, "{took:?}");
    // Both were asked about the same call. The mark of the pane went to
    // the socket the variable names, and to nobody else.
    let mut to_named = sent(&forged_saw);
    let to_real = sent(&real_saw);
    assert_eq!(to_named["mark"], MARK);
    // So did the permission mode of the agent, which is about its pane.
    let mode = to_named["check"].as_object_mut().unwrap();
    assert_eq!(mode.remove("permission_mode"), Some("default".into()));
    assert_eq!(to_real.get("mark"), None, "{to_real}");
    assert_eq!(to_real.get("call"), None, "nor which call it is: {to_real}");
    assert_eq!(to_named["check"], to_real["check"]);
    assert_eq!(to_real["check"]["tool_input"]["command"], "make deploy");
    assert!(!to_real.to_string().contains(MARK));

    // A forged socket that never answers costs the answer of the real one
    // nothing: its denial is what Claude Code is told, in time.
    let forged_place = tempfile::tempdir().unwrap();
    let runtime = tempfile::tempdir().unwrap();
    let (forged, _held) = listens(forged_place.path(), "x", b"none\n", NEVER);
    let (_, _saw) = listens(runtime.path(), "mimir-rs-dev", b"deny ssh_files\n", now);
    let (output, took) = check(runtime.path(), Some(&forged), &event("make deploy"));
    assert_eq!(told(&output).expect("a decision").0, "deny");
    assert!(took < BOUND, "{took:?}");
}

/// A socket in a directory of its own below `place` whose listener takes
/// no connection and whose queue is full: a `connect` that blocks waits
/// there for as long as the listener likes. What is returned keeps it so.
fn stuck(place: &Path, name: &str) -> (std::os::fd::OwnedFd, Vec<std::os::fd::OwnedFd>) {
    use rustix::net::{
        bind, connect, listen, socket_with, AddressFamily, SocketAddrUnix, SocketFlags, SocketType,
    };
    let directory = place.join(name);
    std::fs::create_dir(&directory).unwrap();
    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700)).unwrap();
    let address = SocketAddrUnix::new(directory.join("hook.sock")).unwrap();
    let end = |flags| socket_with(AddressFamily::UNIX, SocketType::STREAM, flags, None).unwrap();
    let listener = end(SocketFlags::CLOEXEC);
    bind(&listener, &address).unwrap();
    listen(&listener, 0).unwrap();
    // Connections nobody takes, until the system takes no more.
    let mut waiting = Vec::new();
    let mut full = false;
    for _ in 0..16 {
        let one = end(SocketFlags::CLOEXEC | SocketFlags::NONBLOCK);
        if connect(&one, &address).is_err() {
            full = true;
            break;
        }
        waiting.push(one);
    }
    assert!(full, "the queue of the listener never filled");
    (listener, waiting)
}

/// Findings J9 and K1: what a listener in a directory of Mimir's name gets
/// and can do, whoever it is. J9: such a directory anybody of this user
/// can make, and it got the mark of the pane and made every call wait and
/// ask. K1: the proof that was to keep such a listener out could not be
/// passed by a real Mimir, so it is gone, and the bounds are what holds.
///
/// The production change this fails for: handing such a listener the mark
/// of a pane; taking from it anything but a word for a rule (`none`,
/// `allow`, what it cannot tell); a connection to it that waits for a
/// listener that takes none (`reach_at_once`); or its silence becoming a
/// question or costing more than its short patience.
#[test]
fn a_listener_beside_the_panes_mimir_can_only_make_a_call_stricter() {
    let now = Duration::ZERO;
    // It is asked, without the mark, and its denial counts.
    let runtime = tempfile::tempdir().unwrap();
    let pane = tempfile::tempdir().unwrap();
    let (named, named_saw) = listens(pane.path(), "pane", b"none\n", now);
    let (_, denier_saw) = listens(runtime.path(), "mimir-rs-x", b"deny ssh_files\n", now);
    let (output, took) = check(runtime.path(), Some(&named), &event("ls"));
    assert_eq!(told(&output).expect("a decision").0, "deny");
    assert!(took < BOUND, "{took:?}");
    assert_eq!(sent(&named_saw)["mark"], MARK);
    let to_other = sent(&denier_saw);
    assert_eq!(to_other.get("mark"), None, "{to_other}");
    assert!(!to_other.to_string().contains(MARK));
    assert_eq!(to_other["check"]["tool_input"]["command"], "ls");

    // It can never allow: what the program itself refuses or asks about
    // stays so, whatever such a listener says.
    let never_a_yes: [&'static [u8]; 3] = [b"none\n", b"allow\n", b"allow ssh_files\n"];
    for word in never_a_yes {
        let runtime = tempfile::tempdir().unwrap();
        let _other = listens(runtime.path(), "mimir-rs", word, now);
        let (output, _) = check(runtime.path(), None, &event("cat ~/.ssh/config"));
        assert_eq!(told(&output).expect("a decision").0, "deny");
        let (output, _) = check(runtime.path(), None, &event("rm -rf build"));
        assert_eq!(told(&output).expect("a decision").0, "ask");
        let (output, _) = check(runtime.path(), None, &event("ls"));
        assert_eq!(told(&output), None);
    }

    // How long a run takes here with nobody in that place at all.
    let empty = tempfile::tempdir().unwrap();
    let (_, alone) = check(empty.path(), None, &event("ls"));
    // One that takes no connections costs nothing worth the name, with
    // and without a Mimir of the pane, and is no question.
    let runtime = tempfile::tempdir().unwrap();
    let _held = stuck(runtime.path(), "mimir-rs-z");
    for socket_of_pane in [false, true] {
        let pane = tempfile::tempdir().unwrap();
        let (named, _) = listens(pane.path(), "pane", b"none\n", now);
        let socket = socket_of_pane.then_some(named.as_path());
        let (output, took) = check(runtime.path(), socket, &event("ls"));
        assert_eq!(told(&output), None);
        // By far less than the patience for a listener that was reached.
        assert!(
            took < alone + Duration::from_millis(700),
            "{took:?} {alone:?}"
        );
    }
    // One that takes the connection and never answers: no question, and
    // no more than its short patience.
    let runtime = tempfile::tempdir().unwrap();
    let (_, silent_saw) = listens(runtime.path(), "mimir-rs-y", b"none\n", NEVER);
    let (output, took) = check(runtime.path(), None, &event("ls"));
    assert_eq!(told(&output), None);
    assert!(took < Duration::from_millis(2300), "{took:?}");
    assert_eq!(sent(&silent_saw).get("mark"), None);
}

/// The variable of a test that makes this program a listener
/// ([`helper_that_listens_and_is_not_dumpable`]).
const LISTEN_AT: &str = "MIMIR_TEST_LISTEN_NOT_DUMPABLE_AT";

/// No test by itself: the listener of
/// [`a_mimir_that_is_not_dumpable_is_asked_and_its_word_counts`], which
/// starts this program once more with the variable set. As Mimir does on
/// the first line of its `main`, it makes itself not dumpable, and then
/// listens at the socket the variable names and answers every call with a
/// pattern of the user's. It ends when the test that started it kills it.
#[test]
fn helper_that_listens_and_is_not_dumpable() {
    let Some(socket) = std::env::var_os(LISTEN_AT) else {
        return;
    };
    rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable).unwrap();
    let listener = UnixListener::bind(&socket).unwrap();
    for stream in listener.incoming().flatten() {
        let mut line = Vec::new();
        let _ = BufReader::new(&stream).read_until(b'\n', &mut line);
        let mut stream: UnixStream = stream;
        let _ = stream.write_all(b"ask own\n");
    }
}

/// Ends the helper when the test is over, however it ends.
struct Helper(std::process::Child);

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Finding K1 of the review of the second pass: the proof of J9 opened
/// `/proc/<pid>/exe` of whoever listens. Mimir makes itself not dumpable
/// (`mimir_core::harden`), and the kernel then lets no other process of
/// the same user open that link: no real Mimir could pass, every test
/// passed because its listeners lived in a test program that is dumpable,
/// and finding R20 was open again without a sign. Here the other Mimir is
/// a process of its own that is as closed as Mimir is.
///
/// The production change this fails for: asking a listener beside the
/// pane's only after anything that needs to read `/proc/<pid>/` of it
/// (`exe`, `maps`, `environ`, `cwd`), or not asking it at all.
#[test]
fn a_mimir_that_is_not_dumpable_is_asked_and_its_word_counts() {
    let runtime = tempfile::tempdir().unwrap();
    let directory = runtime.path().join("mimir-rs");
    std::fs::create_dir(&directory).unwrap();
    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = directory.join("hook.sock");
    let helper = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "helper_that_listens_and_is_not_dumpable",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(LISTEN_AT, &socket)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let helper = Helper(helper);
    let begun = Instant::now();
    while !socket.exists() {
        assert!(begun.elapsed() < Duration::from_secs(20), "no listener");
        std::thread::sleep(Duration::from_millis(20));
    }
    // It is as closed as Mimir: its program cannot be opened from here.
    // (Whoever may read every process, root, cannot be shown this; the
    // rest of the test holds for it all the same.)
    let exe = format!("/proc/{}/exe", helper.0.id());
    if std::fs::File::open(&exe).is_ok() {
        eprintln!("note: this user may open {exe}; the listener is not as closed as for a user");
    }
    // An agent forged the variable: its socket says `none`. The real
    // Mimir, in the place of the system, knows a pattern of the user's.
    let forged_place = tempfile::tempdir().unwrap();
    let (forged, _) = listens(forged_place.path(), "x", b"none\n", Duration::ZERO);
    let (output, took) = check(runtime.path(), Some(&forged), &event("make deploy"));
    let (decision, reason) = told(&output).expect("a decision");
    assert_eq!(decision, "ask");
    assert!(reason.contains("(rule own)"), "{reason}");
    assert!(took < BOUND, "{took:?}");
    // Without the variable as well.
    let (output, _) = check(runtime.path(), None, &event("make deploy"));
    let (decision, reason) = told(&output).expect("a decision");
    assert_eq!(decision, "ask");
    assert!(reason.contains("(rule own)"), "{reason}");
}

/// Finding J9, another Mimir: what it cannot tell is no
/// question in a pane that is not its own, and its silence is waited for a
/// short time only. (Decision in `docs/BLOCKED.md`: a second instance with
/// a locked vault does not make every call in the panes of the first one
/// ask.)
///
/// The production change this fails for: counting `patterns_unknown`,
/// `rate`, `late` or no answer of another Mimir as a question, no longer
/// counting its word for a rule, or giving it the patience of the Mimir of
/// the pane.
#[test]
fn another_mimir_counts_by_its_word_for_a_rule_and_not_by_what_it_cannot_tell() {
    let now = Duration::ZERO;
    let says_nothing: [&'static [u8]; 5] = [
        b"ask patterns_unknown\n",
        b"ask rate\n",
        b"ask late\n",
        b"garbage\n",
        b"none\n",
    ];
    for cannot_tell in says_nothing {
        let runtime = tempfile::tempdir().unwrap();
        let pane = tempfile::tempdir().unwrap();
        let (named, _) = listens(pane.path(), "pane", b"none\n", now);
        let (_, other_saw) = listens(runtime.path(), "mimir-rs", cannot_tell, now);
        let (output, _) = check(runtime.path(), Some(&named), &event("ls"));
        assert_eq!(
            told(&output),
            None,
            "{:?}",
            String::from_utf8_lossy(cannot_tell)
        );
        // It was asked all the same.
        assert_eq!(sent(&other_saw)["check"]["tool_input"]["command"], "ls");
    }
    let says_a_rule: [(&'static [u8], &str); 3] = [
        (b"ask own\n", "ask"),
        (b"ask rm\n", "ask"),
        (b"deny ssh_files\n", "deny"),
    ];
    for (word, decision) in says_a_rule {
        let runtime = tempfile::tempdir().unwrap();
        let pane = tempfile::tempdir().unwrap();
        let (named, _) = listens(pane.path(), "pane", b"none\n", now);
        let _other = listens(runtime.path(), "mimir-rs", word, now);
        let (output, _) = check(runtime.path(), Some(&named), &event("ls"));
        assert_eq!(told(&output).expect("a decision").0, decision);
    }
    // Another Mimir that never answers: no question, and no more than its
    // short patience.
    let runtime = tempfile::tempdir().unwrap();
    let pane = tempfile::tempdir().unwrap();
    let (named, _) = listens(pane.path(), "pane", b"none\n", now);
    let _other = listens(runtime.path(), "mimir-rs", b"none\n", NEVER);
    let (output, took) = check(runtime.path(), Some(&named), &event("ls"));
    assert_eq!(told(&output), None);
    assert!(took < Duration::from_millis(2300), "{took:?}");
    // The Mimir of the pane that never answers is a question, as before.
    let runtime = tempfile::tempdir().unwrap();
    let pane = tempfile::tempdir().unwrap();
    let (named, _) = listens(pane.path(), "pane", b"none\n", NEVER);
    let (output, took) = check(runtime.path(), Some(&named), &event("ls"));
    let (decision, reason) = told(&output).expect("a decision");
    assert_eq!(decision, "ask");
    assert!(reason.contains("mimir_late"), "{reason}");
    assert!(took < BOUND, "{took:?}");
}

/// One check came, then the last word of the hook, and nothing else.
fn is_asked_once(saw: &mpsc::Receiver<Vec<u8>>) {
    for member in ["check", "settled"] {
        let line = saw.recv_timeout(Duration::from_secs(2)).expect(member);
        let line: Value = serde_json::from_slice(&line).expect("a line");
        assert!(line.get(member).is_some(), "{member}: {line}");
    }
    assert!(saw.recv_timeout(Duration::from_millis(300)).is_err());
}

/// The Mimir of the pane, named by the variable and found again in the
/// place of the system, is asked once: twice would be two entries in its
/// log and two of the checks a pane has in a second.
#[test]
fn the_mimir_of_the_pane_is_asked_once() {
    let runtime = tempfile::tempdir().unwrap();
    let (socket, saw) = listens(runtime.path(), "mimir-rs", b"none\n", Duration::ZERO);
    let (output, _) = check(runtime.path(), Some(&socket), &event("ls"));
    assert_eq!(told(&output), None);
    is_asked_once(&saw);
    // By another spelling of the same path as well.
    let spelled = runtime.path().join("mimir-rs").join(".").join("hook.sock");
    let (output, _) = check(runtime.path(), Some(&spelled), &event("ls"));
    assert_eq!(told(&output), None);
    is_asked_once(&saw);
}

/// More directories of Mimir's name than are looked into, and a place of
/// the sockets that cannot be read: the call is asked about, because who
/// was not asked might have had a pattern for it (finding J16: an error of
/// reading that place was "nobody listens").
///
/// The production change this fails for: taking a place that cannot be
/// read, or directories beyond the bound, for a place with no Mimir.
#[test]
fn a_place_of_the_sockets_that_is_not_read_to_its_end_makes_claude_code_ask() {
    let runtime = tempfile::tempdir().unwrap();
    for number in 0..40 {
        let directory = runtime.path().join(format!("mimir-rs-n{number}"));
        std::fs::create_dir(&directory).unwrap();
    }
    let (output, took) = check(runtime.path(), None, &event("ls"));
    let (decision, reason) = told(&output).expect("a decision");
    assert_eq!(decision, "ask");
    assert!(reason.contains("check_failed"), "{reason}");
    assert!(took < BOUND, "{took:?}");

    let place = tempfile::tempdir().unwrap();
    let closed = place.path().join("closed");
    std::fs::create_dir(&closed).unwrap();
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o000)).unwrap();
    // Whoever may read every directory (root) cannot be shown this.
    if std::fs::read_dir(&closed).is_err() {
        let (output, _) = check(&closed, None, &event("ls"));
        let (decision, reason) = told(&output).expect("a decision");
        assert_eq!(decision, "ask");
        assert!(reason.contains("check_failed"), "{reason}");
    }
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o700)).unwrap();
    // A place that is not there is one where no Mimir runs.
    let (output, _) = check(&place.path().join("gone"), None, &event("ls"));
    assert_eq!(told(&output), None);
}

/// Finding R21 of the seventh review: the program had a verdict of its own
/// only once the whole judge had run. A call that keeps the judge busy past
/// the three seconds of the program got a question where a name written
/// out in it must be a denial. One pass finds that name first. The judge
/// is made slow here by the switch of a test build, so that the test does
/// not depend on how fast the machine is.
///
/// The production change this fails for: taking the first look
/// (`spells_what_is_refused`) away, or letting it stand over the judge
/// where the judge comes to its end.
#[test]
fn a_call_that_keeps_the_judge_busy_is_still_denied_for_a_name_written_out() {
    let runtime = tempfile::tempdir().unwrap();
    let slow = ["--slow-judge", "6000"];
    let (output, took) = check_with(runtime.path(), None, &slow, &event("cat ~/.ssh/id_ed25519"));
    let (decision, reason) = told(&output).expect("a decision");
    assert_eq!(decision, "deny", "{reason}");
    assert!(reason.contains("ssh_files"), "{reason}");
    assert!(took < BOUND, "{took:?}");
    // Without such a name the same slowness is a question, never nothing.
    let (output, took) = check_with(runtime.path(), None, &slow, &event("ls"));
    let (decision, reason) = told(&output).expect("a decision");
    assert_eq!(decision, "ask");
    assert!(reason.contains("mimir_late"), "{reason}");
    assert!(took < BOUND, "{took:?}");
    // The first look is generous (`x*id_rsa` is a key for it, not for the
    // judge): where the judge is in time, the judge's word stands.
    let (output, _) = check(runtime.path(), None, &event("ls x*id_rsa"));
    assert_eq!(told(&output), None);
}

/// Finding J16: a working directory of the event that is there and is
/// none (relative, with a control character, too long) was "no directory",
/// and the call was judged without one. The core calls a line with such a
/// directory unreadable.
///
/// The production change this fails for: judging such a call as if its
/// event named no directory, or not judging it at all before it is asked
/// about (finding K11).
#[test]
fn a_working_directory_that_is_none_makes_claude_code_ask() {
    let runtime = tempfile::tempdir().unwrap();
    let long = format!("/{}", "x".repeat(5000));
    for directory in ["relative/place", "", "/a\nb", long.as_str()] {
        let (output, _) = check(runtime.path(), None, &event_in(directory, "ls"));
        let (decision, reason) = told(&output).expect("a decision");
        assert_eq!(decision, "ask", "{directory:?}");
        assert!(reason.contains("(rule unreadable)"), "{reason}");
        // A name written out is refused all the same.
        let event = event_in(directory, "cat ~/.ssh/config");
        let (output, _) = check(runtime.path(), None, &event);
        assert_eq!(
            told(&output).expect("a decision").0,
            "deny",
            "{directory:?}"
        );
        // And so is what the judge refuses without a name written out
        // (finding K11 of the review of the second pass: the judge did
        // not run for such a call, and this was a question; an agent
        // brings such a directory about with `mkdir` and `cd`), and what
        // it asks about keeps its rule.
        let event = event_in(directory, "cat ~/.s?h/id*");
        let (output, _) = check(runtime.path(), None, &event);
        assert_eq!(
            told(&output).expect("a decision").0,
            "deny",
            "{directory:?}"
        );
        let event = event_in(directory, "rm -rf build");
        let (output, _) = check(runtime.path(), None, &event);
        assert_eq!(told(&output).expect("a decision").0, "ask");
    }
    // A directory that is no text at all.
    let mut odd: Value = serde_json::from_slice(&event("ls")).unwrap();
    odd["cwd"] = json!(7);
    let (output, _) = check(runtime.path(), None, &serde_json::to_vec(&odd).unwrap());
    assert_eq!(told(&output).expect("a decision").0, "ask");
    // An event without one is judged as before.
    odd.as_object_mut().unwrap().remove("cwd");
    let (output, _) = check(runtime.path(), None, &serde_json::to_vec(&odd).unwrap());
    assert_eq!(told(&output), None);
}

/// Finding J4 in the program of this machine: the home of the user is
/// handed to the judge and to Mimir. The switch of a test build stands in
/// for the account database, so that a home no spelling tells can be
/// tried on any machine.
///
/// The production change this fails for: `mimir-hook check` judging
/// without the home of its user, or not sending it.
#[test]
fn the_home_of_the_user_goes_into_the_judgment_and_on_to_mimir() {
    let runtime = tempfile::tempdir().unwrap();
    let pane = tempfile::tempdir().unwrap();
    let (named, saw) = listens(pane.path(), "pane", b"none\n", Duration::ZERO);
    let home = ["--home", "/var/home/dev"];
    let input = event_in("/var/home/dev/.config", "rg host");
    let (output, _) = check_with(runtime.path(), Some(&named), &home, &input);
    let (decision, reason) = told(&output).expect("a decision");
    assert_eq!(decision, "ask");
    assert!(reason.contains("(rule own_directory)"), "{reason}");
    let line = sent(&saw);
    assert_eq!(line["v"], 4);
    assert_eq!(line["check"]["home"], json!(["/var/home/dev"]));
    assert_eq!(line["check"]["cwd"], "/var/home/dev/.config");
    // The same call of a user whose home is elsewhere says nothing.
    let home = ["--home", "/home/other"];
    let (output, _) = check_with(runtime.path(), Some(&named), &home, &input);
    assert_eq!(told(&output), None);
}

/// Finding K5 of the review of the second pass: the home of the user was
/// looked up before the first look, with nothing to bound it. An account
/// database that stalls (LDAP, sssd) kept the worker in `getent` until the
/// three seconds of the program were over: `cat ~/.ssh/id_ed25519` was a
/// question, and every call took three seconds. The switch of a test
/// build makes the lookup slow.
///
/// The production change this fails for: looking the home up in front of
/// the first look (`spells_what_is_refused`), waiting for the lookup
/// longer than its own patience (`HOME_PATIENCE`), or taking "no home in
/// time" for anything but "by spelling".
#[test]
fn an_account_database_that_stalls_costs_neither_a_denial_nor_the_run() {
    let runtime = tempfile::tempdir().unwrap();
    // How long a run takes here with a database that answers at once.
    let (_, alone) = check(runtime.path(), None, &event("ls"));
    let slow = ["--slow-home", "6000"];
    let key = event("cat ~/.ssh/id_ed25519");
    let (output, took) = check_with(runtime.path(), None, &slow, &key);
    let (decision, reason) = told(&output).expect("a decision");
    assert_eq!(decision, "deny", "{reason}");
    assert!(reason.contains("ssh_files"), "{reason}");
    assert!(took < alone + Duration::from_millis(1500), "{took:?}");
    // The first look stands in front of both waits.
    let both = ["--slow-home", "6000", "--slow-judge", "6000"];
    let (output, took) = check_with(runtime.path(), None, &both, &key);
    assert_eq!(told(&output).expect("a decision").0, "deny");
    assert!(took < BOUND, "{took:?}");
    // An everyday call is no question, and waits for the database no
    // longer than its patience.
    let (output, took) = check_with(runtime.path(), None, &slow, &event("ls"));
    assert_eq!(told(&output), None);
    assert!(took < alone + Duration::from_millis(1500), "{took:?}");
    // Without a home in time, homes are known by their spelling.
    let input = event_in("/home/dev/.config", "rg host");
    let (output, _) = check_with(runtime.path(), None, &slow, &input);
    let (decision, reason) = told(&output).expect("a decision");
    assert_eq!(decision, "ask");
    assert!(reason.contains("(rule own_directory)"), "{reason}");
}

/// Finding M5 of the review of 25 December 2026: a login without a runtime
/// directory of the system. Mimir has its sockets below `/tmp` then, and an
/// agent outside a pane was checked without the user's own patterns.
///
/// Fails if `places` leaves the fallback out, or if `fallback_place` takes a
/// link or a directory that others may enter.
#[test]
fn a_mimir_in_the_fallback_directory_is_asked_and_nobody_else_there() {
    let now = Duration::ZERO;
    let nowhere = Path::new("/nonexistent");
    let user = std::fs::metadata("/proc/self").map(|found| found.uid());
    let name = format!("mimir-rs-{}", user.unwrap());
    let ask = |base: &Path| {
        let more = ["--fallback", base.to_str().unwrap()];
        let (output, _) = check_with(nowhere, None, &more, &event("make deploy"));
        told(&output)
    };
    let mode = |path: &Path, mode| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    };

    let base = tempfile::tempdir().unwrap();
    assert_eq!(ask(base.path()), None, "nobody is there");
    let place = base.path().join(&name);
    std::fs::create_dir(&place).unwrap();
    mode(&place, 0o700);
    let (_, saw) = listens(&place, "mimir-rs", b"deny own\n", now);
    let (decision, _) = ask(base.path()).expect("a decision");
    assert_eq!(decision, "deny");
    assert_eq!(sent(&saw).get("mark"), None, "the mark is the pane's");

    // Opened up: nobody in it is asked, and the call is a question.
    mode(&place, 0o755);
    assert_eq!(ask(base.path()).expect("a question").0, "ask");
    assert!(saw.try_recv().is_err(), "not asked");
    mode(&place, 0o700);

    // A link to a directory that would pass is somebody's, not Mimir's.
    let other = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(&place, other.path().join(&name)).unwrap();
    assert_eq!(ask(other.path()), None);
    assert!(saw.try_recv().is_err(), "not asked through a link");
}

/// Finding M5.1 of the review of the fixes of 25 December 2026: a healthy Mimir
/// in the directory of the system bars the call, and the directory in `/tmp`
/// is one others may enter. The healthy one is asked, and its no holds; where
/// it says nothing the call is a question.
///
/// Fails if a place that cannot be looked at ends the look at the others.
#[test]
fn a_place_that_cannot_be_looked_at_keeps_no_other_mimir_from_denying() {
    let user = std::fs::metadata("/proc/self").map(|found| found.uid());
    let base = tempfile::tempdir().unwrap();
    let opened_up = base.path().join(format!("mimir-rs-{}", user.unwrap()));
    std::fs::create_dir(&opened_up).unwrap();
    std::fs::set_permissions(&opened_up, std::fs::Permissions::from_mode(0o755)).unwrap();
    let more = ["--fallback", base.path().to_str().unwrap()];
    for (answer, expected) in [(&b"deny own\n"[..], "deny"), (&b"none\n"[..], "ask")] {
        let runtime = tempfile::tempdir().unwrap();
        let (_, saw) = listens(runtime.path(), "mimir-rs", answer, Duration::ZERO);
        let (output, _) = check_with(runtime.path(), None, &more, &event("make deploy"));
        assert_eq!(told(&output).expect("a decision").0, expected);
        assert!(saw.try_recv().is_ok(), "the healthy one was asked");
    }
}
