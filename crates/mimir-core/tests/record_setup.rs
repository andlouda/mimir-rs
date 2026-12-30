//! The record of the agents in the settings files of Claude Code
//! ("Aufzeichnung der Agenten" in docs/SPEC.md): what a setup writes for
//! each level, on a host and on this machine, that a removal gives every
//! file back byte for byte, and what the command on a host sends (perl or
//! python3, as Claude Code runs it): only the fields of its level, in the
//! form the core takes, never the environment or the output of a tool.
//!
//! Without python3 (or perl with `JSON::PP`) the tests of the command say
//! so and do nothing.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use mimir_core::claude_hooks;
use mimir_core::record::{self, read_record_line, RecordLine};
use mimir_core::remote_hooks::{
    self, plan_recorded, Checking, HookSender, HostFile, HostSettings, Recording,
};
use mimir_proto::{HookSenderKind, HostFileAfter, HostHooksChange, RecordLevel};
use serde_json::{json, Value};

const MARK: &str = "0123456789abcdef0123456789abcdef";
const PROFILE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const BOUND: Duration = Duration::from_millis(4500);

fn python() -> HookSender {
    HookSender {
        kind: HookSenderKind::Python3,
        path: "/usr/bin/python3".to_owned(),
    }
}

/// The settings file of a host as the core read it, without a backup.
fn host_file(bytes: Option<&[u8]>) -> HostSettings {
    with_backup(bytes, None)
}

fn with_backup(bytes: Option<&[u8]>, backup: Option<&[u8]>) -> HostSettings {
    let file = |bytes: Option<&[u8]>| match bytes {
        Some(bytes) => HostFile::Regular(bytes.to_vec()),
        None => HostFile::Missing,
    };
    HostSettings {
        home: "/home/dev".to_owned(),
        claude_found: true,
        file: file(bytes),
        backup: file(backup),
    }
}

fn recording_commands(hooks: &Value) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let Some(events) = hooks.as_object() else {
        return found;
    };
    for (event, groups) in events {
        for group in groups.as_array().into_iter().flatten() {
            for handler in group["hooks"].as_array().into_iter().flatten() {
                if remote_hooks::is_mimirs_record(handler) {
                    found.push((
                        event.clone(),
                        handler["command"].as_str().unwrap().to_owned(),
                    ));
                }
            }
        }
    }
    found.sort();
    found
}

#[test]
fn a_setup_writes_the_events_of_its_level_and_the_plan_says_so() {
    let reader = python();
    for (level, events) in [
        (
            RecordLevel::Actions,
            record::events_for(RecordLevel::Actions),
        ),
        (
            RecordLevel::Prompts,
            record::events_for(RecordLevel::Prompts),
        ),
    ] {
        let planned = plan_recorded(
            PROFILE,
            "token",
            HostHooksChange::SetUp,
            &host_file(None),
            Some(&python()),
            Checking::Off,
            Recording::With(&reader, level),
        )
        .expect("a plan");
        assert_eq!(planned.plan.recording, Some(level));
        assert!(!planned.plan.recording_impossible);
        let hooks: Value =
            serde_json::from_str(planned.plan.hooks_after.as_deref().unwrap()).unwrap();
        let written = recording_commands(&hooks);
        let mut expected: Vec<&str> = events.clone();
        expected.sort_unstable();
        assert_eq!(
            written
                .iter()
                .map(|(event, _)| event.as_str())
                .collect::<Vec<_>>(),
            expected
        );
        for (_, command) in &written {
            assert!(command.starts_with(&remote_hooks::record_prefix()));
            assert!(
                command.ends_with(&format!(" {}", level.word())),
                "{command}"
            );
        }
        assert_eq!(remote_hooks::recorded_level(&hooks), Some(level));
        // The reporting entries are there as always.
        for (event, notice) in remote_hooks::recommended_entries() {
            assert!(remote_hooks::is_on(&hooks, None, event, notice), "{event}");
        }
    }

    // Off: nothing of the record, and an earlier one goes.
    let with_record = plan_recorded(
        PROFILE,
        "token",
        HostHooksChange::SetUp,
        &host_file(None),
        Some(&python()),
        Checking::Off,
        Recording::With(&reader, RecordLevel::Prompts),
    )
    .unwrap();
    let before = with_record.after.clone().unwrap();
    let off = plan_recorded(
        PROFILE,
        "token",
        HostHooksChange::SetUp,
        &host_file(Some(&before)),
        Some(&python()),
        Checking::Off,
        Recording::Off,
    )
    .unwrap();
    assert_eq!(off.plan.recording, None);
    let hooks: Value = serde_json::from_str(off.plan.hooks_after.as_deref().unwrap()).unwrap();
    assert!(recording_commands(&hooks).is_empty());
    assert_eq!(remote_hooks::recorded_level(&hooks), None);

    // No reader on the host: the reporting is set up all the same, and the
    // plan says why there is no record.
    let none = plan_recorded(
        PROFILE,
        "token",
        HostHooksChange::SetUp,
        &host_file(None),
        Some(&python()),
        Checking::Off,
        Recording::NoReader,
    )
    .unwrap();
    assert!(none.plan.recording_impossible);
    assert_eq!(none.plan.recording, None);
    let hooks: Value = serde_json::from_str(none.plan.hooks_after.as_deref().unwrap()).unwrap();
    assert!(recording_commands(&hooks).is_empty());
}

#[test]
fn the_removal_takes_the_record_with_it_byte_for_byte() {
    let reader = python();
    let without_hooks = b"{\n    \"model\":   \"opus\"\n}\n".to_vec();
    let foreign = br#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"notify-send done"}]}]},"model":"opus"}"#.to_vec();
    for start in [None, Some(without_hooks), Some(foreign)] {
        let setup = plan_recorded(
            PROFILE,
            "token",
            HostHooksChange::SetUp,
            &host_file(start.as_deref()),
            Some(&python()),
            Checking::With(&reader, mimir_proto::ssh::HostAgents::Personal),
            Recording::With(&reader, RecordLevel::Prompts),
        )
        .unwrap();
        let written = setup.after.clone().unwrap();
        // The host keeps the file as it was as the backup, if there was one.
        let settings = with_backup(Some(&written), start.as_deref());
        let removal = plan_recorded(
            PROFILE,
            "token",
            HostHooksChange::Remove,
            &settings,
            Some(&python()),
            Checking::Off,
            Recording::Off,
        )
        .unwrap();
        match &start {
            None => {
                assert_eq!(removal.plan.file_after, HostFileAfter::Removed);
                assert_eq!(removal.after, None);
            }
            Some(bytes) => {
                assert_eq!(removal.plan.file_after, HostFileAfter::Restored);
                assert_eq!(removal.after.as_deref(), Some(bytes.as_slice()));
            }
        }
    }
}

#[test]
fn on_this_machine_the_record_comes_and_goes_with_its_own_entries() {
    let program = PathBuf::from("/opt/mimir/mimir-hook");
    let command = claude_hooks::hook_command(&program);
    let other =
        json!({"Stop": [{"hooks": [{"type": "command", "command": "/usr/local/bin/keep"}]}]});
    let reporting = claude_hooks::add_recommended(&other, &command).unwrap();

    assert_eq!(
        claude_hooks::record_command(&program, RecordLevel::Off),
        None
    );
    assert_eq!(
        claude_hooks::record_command(&program, RecordLevel::Prompts).as_deref(),
        Some("/opt/mimir/mimir-hook record prompts")
    );

    let actions = claude_hooks::add_recording(&reporting, &program, RecordLevel::Actions).unwrap();
    assert_eq!(
        claude_hooks::recorded_level(&actions, &program),
        Some(RecordLevel::Actions)
    );
    // Another level replaces it, and does not stand beside it.
    let prompts = claude_hooks::add_recording(&actions, &program, RecordLevel::Prompts).unwrap();
    assert_eq!(
        claude_hooks::recorded_level(&prompts, &program),
        Some(RecordLevel::Prompts)
    );
    let text = prompts.to_string();
    assert!(!text.contains("record actions"), "{text}");
    // Off takes it out.
    let off = claude_hooks::add_recording(&prompts, &program, RecordLevel::Off).unwrap();
    assert_eq!(off, reporting);
    // Taking it out leaves the reporting and the foreign hook as they were,
    // and taking the reporting out leaves the record.
    assert_eq!(
        claude_hooks::remove_recording(&prompts, &program),
        reporting
    );
    assert_eq!(
        claude_hooks::remove_recommended(
            &claude_hooks::remove_recording(&prompts, &program),
            &command
        ),
        other
    );
    let without_reporting = claude_hooks::remove_recommended(&prompts, &command);
    assert_eq!(
        claude_hooks::recorded_level(&without_reporting, &program),
        Some(RecordLevel::Prompts)
    );
    // The entries have the documented shape.
    assert!(!claude_hooks::has_errors(&claude_hooks::validate(&prompts)));
}

/// Fails if a chosen level the hooks do not send yet counts as holding, or one
/// that holds as missing (`claude_hooks::recording_gap`).
#[test]
fn a_chosen_level_is_held_against_what_the_entries_of_a_file_send() {
    use claude_hooks::RecordingGap::{SendsLess, SendsMore};
    use RecordLevel::{Actions, Off, Prompts};
    let program = PathBuf::from("/opt/mimir/mimir-hook");
    let command = claude_hooks::hook_command(&program);
    let none = json!({"Stop": [{"hooks": [{"type": "command", "command": "/bin/keep"}]}]});
    let reporting = claude_hooks::add_recommended(&none, &command).unwrap();
    let sends = |level| claude_hooks::add_recording(&reporting, &program, level).unwrap();
    let mut part = sends(Actions);
    part["PostToolUse"] = json!([]);
    for (hooks, chosen, expected) in [
        // Without Mimir's hooks there is nothing to set right.
        (&none, Prompts, None),
        (&reporting, Off, None),
        (&reporting, Actions, Some(SendsLess)),
        (&sends(Actions), Off, Some(SendsMore)),
        (&sends(Actions), Actions, None),
        (&sends(Actions), Prompts, Some(SendsLess)),
        (&sends(Prompts), Actions, Some(SendsMore)),
        (&sends(Prompts), Prompts, None),
        (&part, Actions, Some(SendsLess)),
    ] {
        let gap = claude_hooks::recording_gap(hooks, &program, chosen);
        assert_eq!(gap, expected, "{chosen:?} against {hooks}");
    }
}

// The command on a host, run as Claude Code runs it.

/// The readers this machine has, by kind and path: the interpreters at
/// the places the script on a host looks at (`ci/test-programs.txt`). A
/// missing one is said as a skip of its own (findings TQ-1 and TQ-2).
fn readers() -> Vec<HookSender> {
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

/// A listener in the place of Mimir: the one line the command sends, or
/// nothing within the bound.
fn listen(socket: &Path) -> std::sync::mpsc::Receiver<Vec<u8>> {
    let listener = UnixListener::bind(socket).unwrap();
    std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600)).unwrap();
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut line = Vec::new();
            let _ = BufReader::new(&stream).read_until(b'\n', &mut line);
            let _ = stream.write_all(b"\n");
            let _ = sender.send(line);
        }
    });
    receiver
}

/// Runs the recording command of a host at a level with this input, as
/// Claude Code runs a command hook, with a secret in the environment.
fn run(reader: &HookSender, level: RecordLevel, socket: Option<&Path>, input: &Value) -> Output {
    let command = remote_hooks::record_command(reader, level).expect("a command");
    let mut hook = Command::new("/bin/sh");
    hook.arg("-c")
        .arg(&command)
        .env_remove("MIMIR_HOOK_SOCKET")
        .env("MIMIR_PANE_MARK", MARK)
        .env("AWS_SECRET_ACCESS_KEY", "env-secret-never-sent")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(socket) = socket {
        hook.env("MIMIR_HOOK_SOCKET", socket);
    }
    let started = Instant::now();
    let mut child = hook.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let input = serde_json::to_vec(input).unwrap();
    std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let output = child.wait_with_output().unwrap();
    assert!(started.elapsed() < BOUND, "{:?}", started.elapsed());
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stdout.is_empty(), "{:?}", output.stdout);
    assert!(
        output.stderr.is_empty(),
        "{:?}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn place() -> (tempfile::TempDir, PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = directory.path().join("hook.sock");
    (directory, socket)
}

fn post_tool_use() -> Value {
    json!({
        "session_id": "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10",
        "transcript_path": "/home/dev/.claude/projects/x/s.jsonl",
        "cwd": "/home/dev/project",
        "hook_event_name": "PostToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": "cargo test", "description": "Run the tests"},
        "tool_response": {"stdout": "output-never-sent", "stderr": ""},
        "tool_use_id": "toolu_01ABC",
        "duration_ms": 1234,
    })
}

#[test]
fn the_command_on_a_host_sends_only_what_its_level_takes() {
    for reader in readers() {
        // A tool call: the command and the times, never the output, the
        // directory, the transcript or the environment.
        let (_place, socket) = place();
        let lines = listen(&socket);
        run(
            &reader,
            RecordLevel::Actions,
            Some(&socket),
            &post_tool_use(),
        );
        let line = lines.recv_timeout(BOUND).expect("a line");
        let text = String::from_utf8_lossy(&line).into_owned();
        for never in [
            "output-never-sent",
            "env-secret-never-sent",
            "/home/dev",
            "Run the tests",
        ] {
            assert!(!text.contains(never), "{never} in {text}");
        }
        let RecordLine::Record { mark, record } =
            read_record_line(line.strip_suffix(b"\n").unwrap())
        else {
            panic!("not a line the core takes: {text}");
        };
        assert_eq!(mark.as_str(), MARK);
        assert_eq!(record.event, "PostToolUse");
        assert_eq!(record.tool_name.as_deref(), Some("Bash"));
        assert_eq!(record.subject.as_deref(), Some("cargo test"));
        assert_eq!(record.duration_ms, Some(1234));
        assert_eq!(record.tool_use_id.as_deref(), Some("toolu_01ABC"));

        // A prompt at the level of what was done: nothing is sent.
        let (_place, socket) = place();
        let lines = listen(&socket);
        let prompt = json!({"hook_event_name": "UserPromptSubmit", "prompt": "secret-prompt"});
        run(&reader, RecordLevel::Actions, Some(&socket), &prompt);
        assert!(lines.recv_timeout(Duration::from_millis(500)).is_err());

        // With prompts: the prompt, cut to its length.
        let (_place, socket) = place();
        let lines = listen(&socket);
        let long = json!({"hook_event_name": "UserPromptSubmit", "prompt": "p".repeat(10_000)});
        run(&reader, RecordLevel::Prompts, Some(&socket), &long);
        let line = lines.recv_timeout(BOUND).expect("a line");
        let RecordLine::Record { record, .. } = read_record_line(line.strip_suffix(b"\n").unwrap())
        else {
            panic!("not a line the core takes");
        };
        assert_eq!(
            record.text.map(|text| text.chars().count()),
            Some(record::SENT_TEXT_CHARS)
        );

        // The answer of a subagent; a field of a form the core would not
        // take is left out, not the line.
        let (_place, socket) = place();
        let lines = listen(&socket);
        let stop = json!({
            "hook_event_name": "SubagentStop",
            "agent_id": "agent_7",
            "agent_type": "general-purpose",
            "agent_transcript_path": "/home/dev/.claude/x.jsonl",
            "last_assistant_message": "Found the bug.",
            "source": "Not A Word",
        });
        run(&reader, RecordLevel::Prompts, Some(&socket), &stop);
        let line = lines.recv_timeout(BOUND).expect("a line");
        let RecordLine::Record { record, .. } = read_record_line(line.strip_suffix(b"\n").unwrap())
        else {
            panic!("not a line the core takes");
        };
        assert_eq!(record.agent_type.as_deref(), Some("general-purpose"));
        assert_eq!(record.text.as_deref(), Some("Found the bug."));
        assert_eq!(record.source, None);

        // Without the socket, or for an event it does not take, it ends at
        // once and quietly.
        run(&reader, RecordLevel::Actions, None, &post_tool_use());
        let (_place, socket) = place();
        let lines = listen(&socket);
        run(
            &reader,
            RecordLevel::Actions,
            Some(&socket),
            &json!({"hook_event_name": "PreToolUse", "tool_name": "Bash"}),
        );
        assert!(lines.recv_timeout(Duration::from_millis(500)).is_err());
        // Input that is no event.
        let (_place, socket) = place();
        let _lines = listen(&socket);
        run(
            &reader,
            RecordLevel::Actions,
            Some(&socket),
            &json!([1, 2, 3]),
        );
    }
}

#[test]
fn the_commands_are_one_word_for_any_shell() {
    for kind in [HookSenderKind::Perl, HookSenderKind::Python3] {
        let reader = HookSender {
            kind,
            path: "/usr/bin/x".to_owned(),
        };
        for level in [RecordLevel::Actions, RecordLevel::Prompts] {
            let command = remote_hooks::record_command(&reader, level).unwrap();
            let script = command
                .split('\'')
                .nth(3)
                .expect("the script as the second quoted word");
            assert!(!script.contains('!'), "{kind:?}");
            assert!(remote_hooks::is_mimirs_record(
                &json!({"type": "command", "command": command})
            ));
            assert!(!remote_hooks::is_mimirs(
                &json!({"type": "command", "command": command})
            ));
            assert!(!remote_hooks::is_mimirs_check(
                &json!({"type": "command", "command": command})
            ));
        }
        assert_eq!(
            remote_hooks::record_command(&reader, RecordLevel::Off),
            None
        );
    }
    let strange = HookSender {
        kind: HookSenderKind::Python3,
        path: "/usr/bin/py thon".to_owned(),
    };
    assert_eq!(
        remote_hooks::record_command(&strange, RecordLevel::Actions),
        None
    );
}
