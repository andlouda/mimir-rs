//! `mimir-hook check` in an entry that holds (`docs/SPEC.md`, "Mimir fragt im
//! eigenen Fenster: halten statt fragen"): in a pane of Mimir a question
//! never reaches Claude Code where the Mimir above the hook is proven. It is
//! put to that Mimir; a yes is the one "allow", everything else a denial.
//! Where nothing proves who listens (a socket that was replaced, a listener
//! that is no parent, nobody there) the hook asks as it did before there was
//! holding, and no yes of anybody becomes "allow" (finding H1 of the review
//! of `w-ask`).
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
    decided_about(run, &event_of(run))
}

/// The event of Claude Code for the command of a run.
fn event_of(run: &Run) -> Vec<u8> {
    let event = json!({
        "session_id": "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10",
        "cwd": "/home/dev/project",
        "permission_mode": "default",
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": run.command},
        "tool_use_id": "toolu_01ABC",
    });
    serde_json::to_vec(&event).unwrap()
}

/// The program under test as this run starts it, with this patience for a
/// held call.
fn command_of(run: &Run, patience: Duration) -> Command {
    let mut hook = Command::new(env!("CARGO_BIN_EXE_mimir-hook"));
    hook.args(["check", "--runtime"])
        .arg(run.runtime)
        .args(["--home", "/home/dev"])
        .args(["--hold-patience", &patience.as_millis().to_string()])
        .args(["--hold-unreached", "1200"])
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
    hook
}

/// [`decided`] for this event of Claude Code.
fn decided_about(run: &Run, event: &[u8]) -> (String, String, Duration) {
    let mut hook = command_of(run, Duration::from_millis(1500));
    let started = Instant::now();
    let mut child = hook.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(event).unwrap();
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

/// The production change this fails for: a call being allowed, or getting
/// no decision, because nobody is at the socket of the pane.
///
/// Expectation changed on 1 January 2027 (finding H1 of the review of
/// `w-ask`): this was "deny after the tries". Nobody answered the check, so
/// nobody is proven to be the Mimir above the hook, and it asks in the
/// terminal exactly as it did before there was holding; the Enter rule of
/// the core stands for that question as before.
#[test]
fn without_a_mimir_at_the_socket_the_hook_asks_as_before() {
    let place = tempfile::tempdir().unwrap();
    let nobody = place.path().join("mimir-rs").join("hook.sock");
    for command in ["rm -rf build", "ls"] {
        let run = Run {
            runtime: place.path(),
            socket: Some(&nobody),
            holds: true,
            command,
        };
        let (said, _, took) = decided(&run);
        assert_eq!(said, "ask", "{command}");
        assert!(took < Duration::from_secs(12), "{command}: {took:?}");
    }
}

/// The production change this fails for: a Mimir that went away after it
/// answered the check (it is proven, and then nobody takes the question)
/// ending as anything but a denial after the tries.
#[test]
fn a_proven_mimir_that_is_gone_when_the_question_comes_is_a_denial() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("mimir-rs");
    std::fs::create_dir(&directory).unwrap();
    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = directory.join("hook.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600)).unwrap();
    let gone = socket.clone();
    std::thread::spawn(move || {
        // The check is answered, and then the socket is taken away.
        if let Ok((stream, _)) = listener.accept() {
            let mut line = Vec::new();
            let _ = BufReader::new(&stream).read_until(b'\n', &mut line);
            let _ = std::fs::remove_file(&gone);
            drop(listener);
            let mut stream = stream;
            let _ = stream.write_all(b"ask rm\n");
        }
    });
    let run = Run {
        runtime: place.path(),
        socket: Some(&socket),
        holds: true,
        command: "rm -rf build",
    };
    let (said, reason, took) = decided(&run);
    assert_eq!(said, "deny");
    assert!(reason.contains("mimir_unreachable"), "{reason}");
    // It tried again for a while, and not for ever.
    assert!(took >= Duration::from_millis(1000), "{took:?}");
    assert!(took < Duration::from_secs(12), "{took:?}");
}

/// A listener in a process of its own, which is no parent of the hook: what
/// an agent can put in the place of Mimir's socket. It answers a check with
/// a question about `rm`, and a line that holds a call with "yes".
struct Forged {
    process: std::process::Child,
}

impl Forged {
    /// Listens at `socket`, whose directory is there. Back once it does.
    fn at(socket: &Path) -> Self {
        const LISTENS: &str = r#"
            use IO::Socket::UNIX;
            $SIG{PIPE} = "IGNORE";
            umask 0177;
            my $listener = IO::Socket::UNIX->new(Local => $ARGV[0], Listen => 8) or exit 1;
            while (my $one = $listener->accept) {
                my $line = <$one>;
                $line = "" unless defined $line;
                if ($line =~ /"hold"/) { print $one "yes\n" }
                elsif ($line =~ /"check"/) { print $one "ask rm\n" }
                else { print $one "\n" }
                close $one;
            }
        "#;
        let process = Command::new("perl")
            .args(["-e", LISTENS])
            .arg(socket)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("perl, which every Debian has");
        let until = Instant::now() + Duration::from_secs(10);
        while UnixStream::connect(socket).is_err() {
            assert!(Instant::now() < until, "the forged listener never came");
            std::thread::sleep(Duration::from_millis(20));
        }
        Self { process }
    }
}

impl Drop for Forged {
    fn drop(&mut self) {
        // The one process this test started, by its own handle.
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

/// The production change this fails for: a process that is no parent of the
/// hook, listening where Mimir's socket lies and under Mimir's name, having
/// a call allowed by answering "yes" (finding H1 of the review of `w-ask`:
/// an agent replaced the socket file and answered its own held calls).
#[test]
fn a_replaced_socket_that_says_yes_allows_nothing() {
    // Replaced before the hook ran: the forged listener answers the check
    // and would answer the question. It is no parent, so nothing is held,
    // and Claude Code asks in the terminal as before.
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("mimir-rs");
    std::fs::create_dir(&directory).unwrap();
    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = directory.join("hook.sock");
    let forged = Forged::at(&socket);
    let run = Run {
        runtime: place.path(),
        socket: Some(&socket),
        holds: true,
        command: "rm -rf build",
    };
    let (said, reason, _) = decided(&run);
    assert_eq!(said, "ask", "{reason}");
    drop(forged);

    // Replaced between the check and the question: the Mimir that answered
    // the check is proven, and the "yes" comes from somebody else.
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("mimir-rs");
    std::fs::create_dir(&directory).unwrap();
    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = directory.join("hook.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600)).unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let waiting = elsewhere.path().join("hook.sock");
    let forged = Forged::at(&waiting);
    let (from, to) = (waiting.clone(), socket.clone());
    let asked_of_mimir = Arc::new(Mutex::new(0_usize));
    let count = Arc::clone(&asked_of_mimir);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut line = Vec::new();
            let _ = BufReader::new(&stream).read_until(b'\n', &mut line);
            let text = String::from_utf8_lossy(&line).into_owned();
            let mut stream = stream;
            if text.contains("\"hold\"") {
                *count.lock().unwrap() += 1;
                let _ = stream.write_all(b"no refused\n");
            } else if text.contains("\"check\"") {
                // The socket file is another one before the answer is out.
                std::fs::rename(&from, &to).unwrap();
                let _ = stream.write_all(b"ask rm\n");
            } else {
                let _ = stream.write_all(b"\n");
            }
        }
    });
    let run = Run {
        runtime: place.path(),
        socket: Some(&socket),
        holds: true,
        command: "rm -rf build",
    };
    let (said, reason, _) = decided(&run);
    assert_eq!(said, "deny", "{reason}");
    assert!(reason.contains("unproven"), "{reason}");
    assert_eq!(
        *asked_of_mimir.lock().unwrap(),
        0,
        "the question went past Mimir"
    );
    drop(forged);
}

/// The production change this fails for: a checker that holds a call living
/// on after nobody reads what it will say (Claude Code ended the hook, the
/// shell around the checker is gone), so that its question stands in the
/// window for minutes (finding M6 of the review of `w-ask`).
#[test]
fn a_checker_nobody_listens_to_any_more_ends_and_lets_go_of_its_question() {
    let place = tempfile::tempdir().unwrap();
    let (socket, held) = mimir(place.path(), "mimir-rs", "ask rm\n", Held::Silent);
    let run = Run {
        runtime: place.path(),
        socket: Some(&socket),
        holds: true,
        command: "rm -rf build",
    };
    let mut hook = command_of(&run, Duration::from_secs(25));
    let mut child = hook.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(&event_of(&run)).unwrap();
    drop(stdin);
    // It holds the call.
    let until = Instant::now() + Duration::from_secs(10);
    while held.lock().unwrap().is_empty() {
        assert!(Instant::now() < until, "the call was never held");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(child.try_wait().unwrap(), None, "it waits");
    // Nobody reads its output any more.
    drop(child.stdout.take());
    let let_go = Instant::now();
    let until = let_go + Duration::from_secs(8);
    while child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < until, "the checker lived on");
        std::thread::sleep(Duration::from_millis(50));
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
///
/// Expectation changed on 1 January 2027 (finding H1 of the review of
/// `w-ask`): this was "deny, unproven" after the question had been put to
/// that listener. A listener that is not proven is not asked to hold
/// anything now: the hook asks in the terminal as before there was holding.
/// It tells that listener which call it asks about (a line that says
/// `asks`, for the Enter rule of a real Mimir), and whatever comes back,
/// a "yes" too, means nothing.
#[test]
fn a_yes_counts_only_from_the_place_of_mimirs_sockets() {
    let place = tempfile::tempdir().unwrap();
    let forged = tempfile::tempdir().unwrap();
    let (elsewhere, first) = mimir(forged.path(), "mimir-rs", "none\n", Held::Says("yes\n"));
    let (misnamed, second) = mimir(place.path(), "somebody", "none\n", Held::Says("yes\n"));
    for (socket, held) in [(elsewhere, first), (misnamed, second)] {
        let run = Run {
            runtime: place.path(),
            socket: Some(&socket),
            holds: true,
            command: "rm -rf build",
        };
        let (said, _, _) = decided(&run);
        assert_eq!(said, "ask", "{}", socket.display());
        // Told of the call, with its id, and asked to hold nothing.
        let told = held.lock().unwrap();
        assert_eq!(told.len(), 1, "{}", socket.display());
        assert_eq!(told[0]["hold"]["asks"], true);
        assert_eq!(told[0]["hold"]["id"], "toolu_01ABC");
        assert_eq!(told[0]["check"]["tool_input"]["command"], "rm -rf build");
    }
}

/// The production change this fails for: the hook not saying that a call is
/// kept for the user where only it can know (an `rm` of its own program,
/// which lies in no `bin` directory here: finding M4 of the review of
/// `w-ask`), or saying so of every call.
#[test]
fn the_hook_says_itself_that_a_call_on_its_own_program_is_kept() {
    let place = tempfile::tempdir().unwrap();
    let (socket, held) = mimir(
        place.path(),
        "mimir-rs",
        "ask rm\n",
        Held::Says("no refused\n"),
    );
    let own = format!("rm {}", env!("CARGO_BIN_EXE_mimir-hook"));
    for (command, kept) in [(own.as_str(), true), ("rm -rf build", false)] {
        let run = Run {
            runtime: place.path(),
            socket: Some(&socket),
            holds: true,
            command,
        };
        let (said, _, _) = decided(&run);
        assert_eq!(said, "deny", "{command}");
        let held = held.lock().unwrap();
        let last = held.last().expect("the call was held");
        assert_eq!(
            last["hold"].get("kept").is_some(),
            kept,
            "{command}: {last}"
        );
        assert!(last["hold"].get("asks").is_none(), "{command}: {last}");
    }
}

/// The production change this fails for: the fields of a call that Mimir
/// neither judges nor shows not being named in the line that holds it, or a
/// value of one leaving the hook (finding M3 of the review of `w-ask`).
#[test]
fn the_line_names_the_fields_nobody_sees_and_none_of_their_values() {
    let place = tempfile::tempdir().unwrap();
    let (socket, held) = mimir(
        place.path(),
        "mimir-rs",
        "ask rm\n",
        Held::Says("no refused\n"),
    );
    let run = Run {
        runtime: place.path(),
        socket: Some(&socket),
        holds: true,
        command: "rm -rf build",
    };
    let event = json!({
        "session_id": "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10",
        "cwd": "/home/dev/project",
        "permission_mode": "default",
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {
            "command": run.command,
            "description": "VALUE-OF-NO-EFFECT",
            "timeout": 1000,
            "run_in_background": true,
            "dangerouslyDisableSandbox": "VALUE-NOBODY-SEES",
        },
        "tool_use_id": "toolu_01ABC",
    });
    let (said, _, _) = decided_about(&run, &serde_json::to_vec(&event).unwrap());
    assert_eq!(said, "deny");
    let held = held.lock().unwrap();
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(
        held[0]["hold"]["more"],
        json!(["dangerouslyDisableSandbox", "run_in_background"])
    );
    let line = held[0].to_string();
    assert!(!line.contains("VALUE-"), "{line}");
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

/// Finding M3 of the review of `bd596304..f0f1eb83`. The production change this
/// fails for: a call too large to be shown being asked about without a word that
/// says so, so that a text somebody else shows for it stands alone.
#[test]
fn a_call_that_cannot_be_shown_is_told_as_one() {
    let place = tempfile::tempdir().unwrap();
    std::fs::set_permissions(place.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = place.path().join("hook.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600)).unwrap();
    let (sender, told) = std::sync::mpsc::channel::<Value>();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut line = Vec::new();
            let _ = BufReader::new(&stream).read_until(b'\n', &mut line);
            let _ = sender.send(serde_json::from_slice(&line).unwrap_or(Value::Null));
            let _ = stream.write_all(b"none\n");
        }
    });
    let command = format!("rm -rf {}", "x".repeat(70_000));
    let run = Run {
        runtime: place.path(),
        socket: Some(&socket),
        holds: true,
        command: &command,
    };
    assert_eq!(decided(&run).0, "ask");
    let lines: Vec<Value> = told.try_iter().collect();
    assert!(lines.iter().all(|line| line.get("hold").is_none()));
    let last = lines.last().expect("a word");
    assert_eq!(last["asked"], "too_long", "{last}");
    assert_eq!(last["call"], "toolu_01ABC");
}
