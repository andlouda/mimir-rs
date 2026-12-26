//! What Mimir's reporting command on a host sends when Claude Code hands it
//! an event (`docs/SPEC.md`, "Hooks über SSH", "Was den Host verlässt"):
//! the fixed words, and of the input only the ids of a fixed form. The
//! command runs here as it stands in the settings file of a host, with the
//! shell and the interpreters of this machine and a socket of the test; no
//! SSH and no host are needed for what it writes.
//!
//! Audit finding A1 and review finding AS-2: without ids the core cannot
//! tell which call asks for a permission when several are open.

use std::io::{Read, Write};
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use mimir_core::instance;
use mimir_core::remote_hooks::{self, HookSender};
use mimir_proto::HookSenderKind;
use serde_json::{json, Value};

const MARK: &str = "0123456789abcdef0123456789abcdef";

/// A word no line may hold: it stands in every field of the inputs below
/// that is not an id.
const SECRET: &str = "SECRET";

/// How long a command may take before the test gives up on it. The command
/// itself ends after two seconds at most.
const PATIENCE: Duration = Duration::from_secs(30);

/// The senders this machine has, by the paths the probe of a host asks
/// first.
fn senders() -> Vec<HookSender> {
    let mut found = Vec::new();
    for (kind, path, probe) in [
        (
            HookSenderKind::Perl,
            "/usr/bin/perl",
            &["-MIO::Socket::UNIX", "-MJSON::PP", "-e", "1"][..],
        ),
        (
            HookSenderKind::Python3,
            "/usr/bin/python3",
            &["-I", "-c", "import json, signal, socket, sys"][..],
        ),
    ] {
        let there = Command::new(path)
            .args(probe)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|ended| ended.success());
        if there {
            found.push(HookSender {
                kind,
                path: path.to_owned(),
            });
        } else {
            eprintln!("{path} is not installed or lacks its modules");
        }
    }
    found
}

/// The shells a host may have as its `/bin/sh`: the one of this machine,
/// and bash where it is installed (it reads a `case` differently, finding
/// HT-H1; `tests/host_commands_arrive.rs` has the whole list of shells and
/// holds that a line arrives, this file holds what the line says).
fn shells() -> Vec<&'static str> {
    let mut shells = vec!["/bin/sh"];
    if Path::new("/bin/bash").exists() {
        shells.push("/bin/bash");
    } else {
        eprintln!("bash is not installed");
    }
    shells
}

/// What a command did.
struct Ran {
    /// The line that arrived at the socket, if one did.
    line: Option<String>,
    /// What the command printed, on either stream.
    printed: Vec<u8>,
    ended_with_0: bool,
}

/// Runs `command` as Claude Code runs a hook (`sh -c <command>`), in a pane
/// whose hooks go to a socket in `directory`, with `input` as its input.
/// The command names `/bin/sh` for its script; to see what a host whose
/// `/bin/sh` is another shell does, that word is replaced by `shell`.
fn run(shell: &str, command: &str, directory: &Path, input: Vec<u8>) -> Ran {
    let command = if shell == "/bin/sh" {
        command.to_owned()
    } else {
        assert!(command.contains("/bin/sh -c '"), "{command}");
        command.replacen("/bin/sh -c '", &format!("{shell} -c '"), 1)
    };
    let _ = std::fs::create_dir(directory);
    let socket = directory.join("hook-0123.sock");
    let _ = std::fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket).expect("a socket of the test");
    listener.set_nonblocking(true).unwrap();
    let mut hook = Command::new("/bin/sh")
        .arg("-c")
        .arg(&command)
        .env("MIMIR_HOOK_SOCKET", &socket)
        .env("MIMIR_PANE_MARK", MARK)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("a shell");
    // The input is written beside the listening: a command that sends
    // before it has read everything must not wait for this test.
    let mut to_hook = hook.stdin.take().unwrap();
    let writer = std::thread::spawn(move || {
        let _ = to_hook.write_all(&input);
    });
    let take = |listener: &UnixListener| -> Option<String> {
        let (mut stream, _) = listener.accept().ok()?;
        stream.set_nonblocking(false).unwrap();
        stream.set_read_timeout(Some(PATIENCE)).unwrap();
        let mut line = String::new();
        let _ = stream.read_to_string(&mut line);
        let _ = stream.write_all(b"\n");
        Some(line)
    };
    let begun = Instant::now();
    let mut line = None;
    loop {
        if let Some(arrived) = take(&listener) {
            line = Some(arrived);
            break;
        }
        if hook.try_wait().unwrap().is_some() {
            // What it sent before it ended waits in the queue.
            line = take(&listener);
            break;
        }
        if begun.elapsed() > PATIENCE {
            let _ = hook.kill();
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let ended = hook.wait_with_output().expect("the command ends");
    let _ = writer.join();
    let mut printed = ended.stdout;
    printed.extend_from_slice(&ended.stderr);
    Ran {
        line,
        printed,
        ended_with_0: ended.status.success(),
    }
}

/// The line with these words behind the name of the event (each with its
/// comma in front, or nothing).
fn line(event: &str, rest: &str) -> String {
    format!("{{\"v\":1,\"mark\":\"{MARK}\",\"event\":{{\"hook_event_name\":\"{event}\"{rest}}}}}\n")
}

/// An input of Claude Code with these fields beside the ones every event
/// has, each of which holds [`SECRET`].
fn input(event: &str, fields: Value) -> Vec<u8> {
    let mut whole = json!({
        "hook_event_name": event,
        "transcript_path": format!("/home/dev/.claude/projects/{SECRET}/a.jsonl"),
        "cwd": format!("/home/dev/{SECRET}"),
        "permission_mode": "default",
        "tool_name": format!("mcp__{SECRET}__run"),
        "tool_input": {"command": format!("cat {SECRET}"), "file_path": format!("/{SECRET}")},
        "tool_response": {"stdout": SECRET},
        "prompt": format!("the {SECRET} plan"),
        "last_assistant_message": SECRET,
        "message": SECRET,
        "agent_type": SECRET,
        "reason": "other",
    });
    for (key, value) in fields.as_object().expect("fields") {
        whole[key] = value.clone();
    }
    whole.to_string().into_bytes()
}

/// One input and the line it must give.
struct Case {
    what: &'static str,
    event: &'static str,
    notice: Option<&'static str>,
    input: Vec<u8>,
    /// The words of the line behind the name of the event.
    rest: String,
}

fn cases() -> Vec<Case> {
    let session = "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10";
    let most = "a".repeat(64);
    let mut cases = vec![
        Case {
            what: "the three ids of a call, and none of its texts",
            event: "PreToolUse",
            notice: None,
            input: input(
                "PreToolUse",
                json!({"tool_use_id": "toolu_01AbC-x_9", "agent_id": "a1_b-2",
                    "session_id": session, "source": "startup"}),
            ),
            rest: format!(
                ",\"tool_use_id\":\"toolu_01AbC-x_9\",\"agent_id\":\"a1_b-2\",\
                 \"session_id\":\"{session}\""
            ),
        },
        Case {
            what: "the source of a start, for SessionStart only",
            event: "SessionStart",
            notice: None,
            input: input(
                "SessionStart",
                json!({"session_id": session, "source": "compact"}),
            ),
            rest: format!(",\"session_id\":\"{session}\",\"source\":\"compact\""),
        },
        Case {
            what: "the kind of a notice is the word of the entry, never the input's",
            event: "Notification",
            notice: Some("permission_prompt"),
            input: input(
                "Notification",
                json!({"session_id": "s-1", "notification_type": SECRET}),
            ),
            rest: ",\"notification_type\":\"permission_prompt\",\"session_id\":\"s-1\"".to_owned(),
        },
        Case {
            what: "an id that is too long or of other characters is left out, the rest stays",
            event: "PermissionRequest",
            notice: None,
            input: input(
                "PermissionRequest",
                json!({"tool_use_id": "a".repeat(65), "agent_id": most.as_str(),
                    "session_id": "s_1"}),
            ),
            rest: format!(",\"agent_id\":\"{most}\""),
        },
        Case {
            what: "a quote, a line break, a backslash or a letter outside ASCII is no id",
            event: "PostToolUse",
            notice: None,
            input: input(
                "PostToolUse",
                json!({"tool_use_id": "a\"b", "agent_id": "a\nb", "session_id": "ok\n",
                    "source": "a\\b"}),
            ),
            rest: String::new(),
        },
        Case {
            what: "letters and digits outside ASCII beside a good id",
            event: "PostToolUse",
            notice: None,
            input: input(
                "PostToolUse",
                json!({"tool_use_id": "t\u{e9}", "agent_id": "\u{661}\u{662}", "session_id": "s"}),
            ),
            rest: ",\"session_id\":\"s\"".to_owned(),
        },
        Case {
            what: "a number, a truth value, a list or nothing is no id",
            event: "SessionStart",
            notice: None,
            input: br#"{"tool_use_id":123,"agent_id":true,"session_id":["a"],"source":null}"#
                .to_vec(),
            rest: String::new(),
        },
        Case {
            what: "an empty id, and a source in capitals",
            event: "SessionStart",
            notice: None,
            input: br#"{"tool_use_id":"123","agent_id":"","session_id":"1e5","source":"UP"}"#
                .to_vec(),
            rest: ",\"tool_use_id\":\"123\",\"session_id\":\"1e5\"".to_owned(),
        },
        Case {
            what: "an input that is cut off",
            event: "Stop",
            notice: None,
            input: br#"{"tool_use_id":"t1","session_id":"s-1""#.to_vec(),
            rest: String::new(),
        },
        Case {
            what: "no input at all",
            event: "Stop",
            notice: None,
            input: Vec::new(),
            rest: String::new(),
        },
        Case {
            what: "an input that is no object",
            event: "Stop",
            notice: None,
            input: br#"["tool_use_id","t1"]"#.to_vec(),
            rest: String::new(),
        },
        Case {
            what: "an input that is no UTF-8",
            event: "Stop",
            notice: None,
            input: b"{\"tool_use_id\":\"t1\",\"x\":\"\xff\"}".to_vec(),
            rest: String::new(),
        },
        Case {
            what: "an input nested deeper than a parser goes",
            event: "Stop",
            notice: None,
            input: vec![b'['; 100_000],
            rest: String::new(),
        },
    ];
    // An input of valid JSON with good ids that is longer than the bound:
    // reported, without ids. And one well within it, with them.
    let over = remote_hooks::MAX_REPORT_INPUT + 4096;
    cases.push(Case {
        what: "an input over the bound",
        event: "PostToolUse",
        notice: None,
        input: json!({"tool_use_id": "t1", "session_id": "s-1", "tool_response": "x".repeat(over)})
            .to_string()
            .into_bytes(),
        rest: String::new(),
    });
    cases.push(Case {
        what: "an input of some size within the bound",
        event: "PostToolUse",
        notice: None,
        input:
            json!({"tool_response": "x".repeat(65536), "tool_use_id": "t1", "session_id": "s-1"})
                .to_string()
                .into_bytes(),
        rest: ",\"tool_use_id\":\"t1\",\"session_id\":\"s-1\"".to_owned(),
    });
    cases
}

/// Guards the fields and their forms in `remote_hooks/report.pl` and
/// `report.py`, and the bound there:
///
/// - with a form widened (the `{1,64}` of `tool_use_id` to `+`, or the
///   class of an id to `.`), the too long id or the one with a quote
///   arrives, and the line is no longer JSON the core reads;
/// - with a field of the input added to the list (`tool_name`), the secret
///   word arrives;
/// - with the bound taken out (`length($in) <= 1048576` /
///   `len(d) <= 1048576`), the input over the bound arrives with its ids;
/// - with the `eval`/`try` around the parse taken out, the inputs that are
///   no JSON give no line at all.
#[test]
fn the_command_sends_the_ids_of_a_fixed_form_and_nothing_else_of_the_input() {
    let senders = senders();
    if senders.is_empty() {
        eprintln!("neither perl nor python3: nothing to run");
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let directory = home.path().join(instance::current().host_directory());
    for sender in &senders {
        for shell in shells() {
            for case in cases() {
                let said = format!("{:?} in {shell}: {}", sender.kind, case.what);
                let command =
                    remote_hooks::hook_command(sender, case.event, case.notice).expect("a command");
                let ran = run(shell, &command, &directory, case.input);
                // It never fails the hook and never prints.
                assert!(ran.ended_with_0, "{said}");
                assert_eq!(String::from_utf8_lossy(&ran.printed), "", "{said}");
                let arrived = ran.line.unwrap_or_else(|| panic!("no line: {said}"));
                assert_eq!(arrived, line(case.event, &case.rest), "{said}");
                // One line of JSON, and nothing of what was said.
                assert!(!arrived.contains(SECRET), "{said}");
                let read: Value = serde_json::from_str(&arrived).expect("a line of JSON");
                assert_eq!(read["mark"], MARK, "{said}");
            }
        }
    }
}

/// Guards the `case` of `HOOK_SCRIPT` in its new place inside the `if`:
/// with `s=;;` behind the patterns of another instance taken out (or the
/// `case` dropped when the script was rewritten for the ids), a pane of
/// another instance gets this one's line as well, and every event arrives
/// twice. With the pattern of the own instance written as
/// `*/.mimir-rs"${0#mimir-hook}"/*` again (finding HT-H1), bash sends
/// nothing for the user's own Mimir. And whichever way it goes, nothing is
/// printed.
#[test]
fn the_command_reports_to_its_own_instance_in_every_shell_and_to_no_other() {
    let senders = senders();
    let Some(sender) = senders.first() else {
        eprintln!("neither perl nor python3: nothing to run");
        return;
    };
    let home = tempfile::tempdir().unwrap();
    let own = instance::current().host_directory();
    let command = remote_hooks::hook_command(sender, "Stop", None).expect("a command");
    for shell in shells() {
        let ran = run(shell, &command, &home.path().join(&own), b"{}".to_vec());
        assert!(ran.ended_with_0, "{shell}");
        assert_eq!(ran.line, Some(line("Stop", "")), "{shell}");
        // The directory of another instance, and of one whose name only
        // begins like this one's.
        for other in [format!("{own}-other"), format!("{own}-other-2")] {
            let ran = run(shell, &command, &home.path().join(&other), b"{}".to_vec());
            assert!(ran.ended_with_0, "{shell} {other}");
            assert_eq!(ran.line, None, "{shell} {other}");
            assert_eq!(String::from_utf8_lossy(&ran.printed), "", "{shell} {other}");
        }
    }
}

/// Guards the `else cat >/dev/null 2>&1` and the checks before it in
/// `HOOK_SCRIPT`: a command that is not for this pane (no mark, a mark of
/// another form, too few words) still reads its input away, ends with 0
/// and sends nothing. With `[ $# -ge 3 ]` taken out, the entry without its
/// words ends with the error of `shift` (2 in dash, which Claude Code
/// reads as "block").
#[test]
fn a_command_that_is_not_for_this_pane_sends_nothing_and_ends_with_0() {
    let senders = senders();
    let Some(sender) = senders.first() else {
        eprintln!("neither perl nor python3: nothing to run");
        return;
    };
    let home = tempfile::tempdir().unwrap();
    let directory = home.path().join(instance::current().host_directory());
    let command = remote_hooks::hook_command(sender, "Stop", None).expect("a command");
    // The script alone, without the event, the kind and the sender.
    let (script_and_name, _) = command
        .split_once(" Stop '' ")
        .expect("the words behind the name");
    let big = vec![b'x'; 300_000];
    for shell in shells() {
        let ran = run(shell, script_and_name, &directory, big.clone());
        assert!(ran.ended_with_0, "{shell}");
        assert_eq!(ran.line, None, "{shell}");
        assert_eq!(String::from_utf8_lossy(&ran.printed), "", "{shell}");
        // A mark of another form: the environment of the test names one
        // of 32 digits, so the command is given another in front.
        for mark in ["", "0123456789abcdef0123456789abcdeg", "0123"] {
            let other = format!("MIMIR_PANE_MARK={mark}; {command}");
            // `sh -c 'A=b; /bin/sh -c …'`: the shell of the script gets
            // the new mark because the variable is an exported one (it
            // came from the environment).
            let ran = run(shell, &other, &directory, big.clone());
            assert!(ran.ended_with_0, "{shell} {mark:?}");
            assert_eq!(ran.line, None, "{shell} {mark:?}");
            assert_eq!(
                String::from_utf8_lossy(&ran.printed),
                "",
                "{shell} {mark:?}"
            );
        }
    }
}
