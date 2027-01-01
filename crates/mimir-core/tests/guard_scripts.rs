//! The two scripts of the checking hook on a host (python3 and perl) held
//! to the shared lists of the seventh review, and to what they must never
//! do, whatever arrives when (`docs/SPEC.md`, "Hooks prüfen (PreToolUse)";
//! `tests/data/ssh_file_forms.json`). `tests/guard_hook.rs` holds them to
//! the older lists and to the core behind a socket; this file starts no
//! core.
//!
//! Without python3 (or perl with `JSON::PP`) the tests for that program
//! say so and do nothing.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use mimir_core::remote_hooks::{self, HookSender};
use mimir_proto::ssh::HostAgents;
use mimir_proto::HookSenderKind;
use serde_json::{json, Value};

const PYTHON: &str = include_str!("../src/remote_hooks/check.py");
const PERL: &str = include_str!("../src/remote_hooks/check.pl");
const FORMS: &str = include_str!("data/ssh_file_forms.json");
const MARK: &str = "0123456789abcdef0123456789abcdef";
/// A directory of Mimir's sockets that is not there: a hook without a
/// socket in its environment finds no Mimir in it.
const NO_DIRECTORY: &str = "/nonexistent/mimir-test/.mimir-rs";
/// How long a run may take before the test gives it up.
const BOUND: Duration = Duration::from_secs(10);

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
        assert_eq!(sent["v"], 3);
    }
}

/// The checkers this machine has, by kind and path.
fn checkers() -> Vec<HookSender> {
    let mut found = Vec::new();
    for (kind, paths, probe) in [
        (
            HookSenderKind::Python3,
            ["/usr/bin/python3", "/bin/python3", "/usr/local/bin/python3"],
            &["-I", "-c", "import _signal, json, socket; socket.AF_UNIX"][..],
        ),
        (
            HookSenderKind::Perl,
            ["/usr/bin/perl", "/bin/perl", "/usr/local/bin/perl"],
            &["-MIO::Socket::UNIX", "-MJSON::PP", "-e", "1"][..],
        ),
    ] {
        let works = paths.iter().find(|path| {
            Command::new(path)
                .args(probe)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success())
        });
        if let Some(path) = works {
            found.push(HookSender {
                kind,
                path: (*path).to_owned(),
            });
        }
    }
    if found.is_empty() {
        eprintln!("skipped: neither python3 nor perl with JSON::PP is installed");
    }
    found
}

/// One section of the shared forms.
fn forms(section: &str) -> Vec<String> {
    let all: Value = serde_json::from_str(FORMS).unwrap();
    all[section]
        .as_array()
        .unwrap_or_else(|| panic!("no section {section}"))
        .iter()
        .map(|form| form.as_str().unwrap().to_owned())
        .collect()
}

/// An event of `PreToolUse` as Claude Code hands it to a hook, from this
/// working directory.
fn event_in(directory: &str, tool: &str, input: &Value) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "session_id": "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10",
        "transcript_path": "/home/dev/.claude/projects/x/0b7d1c9e.jsonl",
        "cwd": directory,
        "permission_mode": "default",
        "hook_event_name": "PreToolUse",
        "tool_name": tool,
        "tool_input": input,
        "tool_use_id": "toolu_01ABC",
    }))
    .unwrap()
}

/// An event from the directory of a project.
fn event(tool: &str, input: &Value) -> Vec<u8> {
    event_in("/home/dev/project", tool, input)
}

/// Runs the command of the checking hook as Claude Code does (`sh -c`),
/// for agents of this kind, with this socket in its environment (none: the
/// variable is not set).
fn run_hook(
    checker: &HookSender,
    agents: HostAgents,
    socket: Option<&Path>,
    input: &[u8],
) -> Output {
    // The entry that asks (see `run_hook_in` of `guard_hook.rs`).
    let command = remote_hooks::asking_check_command(checker, agents, NO_DIRECTORY)
        .expect("a command for the checker");
    let mut hook = Command::new("/bin/sh");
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
    receiver
        .recv_timeout(BOUND)
        .expect("the hook ends")
        .unwrap()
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
    Some((
        specific["permissionDecision"].as_str().unwrap().to_owned(),
        specific["permissionDecisionReason"]
            .as_str()
            .unwrap()
            .to_owned(),
    ))
}

/// A socket in a directory of its own that answers every connection with
/// this line, and hands what it was sent to `seen`.
fn answering(
    line: &'static [u8],
) -> (
    tempfile::TempDir,
    PathBuf,
    std::sync::mpsc::Receiver<Vec<u8>>,
) {
    let place = tempfile::tempdir().unwrap();
    std::fs::set_permissions(place.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = place.path().join("hook.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let (sender, seen) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut sent = Vec::new();
            let _ = BufReader::new(&stream).read_until(b'\n', &mut sent);
            let _ = sender.send(sent);
            let mut stream = stream;
            let _ = stream.write_all(line);
        }
    });
    (place, socket, seen)
}

/// The checker, the name of the event, and what the hook told: its verdict
/// and its words, or nothing.
type Told = (HookSenderKind, String, Option<(String, String)>);

/// Runs these events through every checker, a few at a time, and gives
/// each, by its name, with what the hook told.
fn each_event_told(
    events: &[(String, Vec<u8>)],
    agents: HostAgents,
    socket: Option<&Path>,
) -> Vec<Told> {
    let mut all = Vec::new();
    for checker in checkers() {
        // A few at a time: each run starts an interpreter.
        for chunk in events.chunks(4) {
            let runs: Vec<_> = chunk
                .iter()
                .map(|(name, input)| {
                    let (checker, name, input) = (checker.clone(), name.clone(), input.clone());
                    let socket = socket.map(Path::to_path_buf);
                    std::thread::spawn(move || {
                        let output = run_hook(&checker, agents, socket.as_deref(), &input);
                        (name, told(&output))
                    })
                })
                .collect();
            for run in runs {
                let (name, said) = run.join().unwrap();
                all.push((checker.kind, name, said));
            }
        }
    }
    all
}

/// [`each_event_told`] for Bash commands from the directory of a project.
fn each_told(commands: &[String], agents: HostAgents, socket: Option<&Path>) -> Vec<Told> {
    let events: Vec<(String, Vec<u8>)> = commands
        .iter()
        .map(|command| {
            (
                command.clone(),
                event("Bash", &json!({ "command": command })),
            )
        })
        .collect();
    each_event_told(&events, agents, socket)
}

/// No function has a name that another one of the same script has: perl and
/// python take the last and say nothing, and every caller of the first gets
/// something else. On 25 December 2026 the search for names in a field that
/// is too long never ran in the Perl script for that reason.
#[test]
fn no_function_of_a_script_is_defined_twice() {
    for (script, begins) in [(PERL, "sub "), (PYTHON, "def ")] {
        let mut names: Vec<&str> = script
            .lines()
            .filter_map(|line| line.strip_prefix(begins))
            .filter_map(|rest| rest.split([' ', '(']).next())
            .collect();
        let count = names.len();
        assert!(count > 50, "{begins}: {count} functions found");
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count, "{begins}: a name is there twice");
    }
}

/// Finding R36 of the seventh review: the scripts could print two lines.
/// An answer was being written when the alarm came; the handler wrote the
/// question behind it, and the shell around the checker reads two lines as
/// a failure: a denial became a question. Now one function writes, once,
/// in one call to the system, and whoever comes second writes nothing.
///
/// The production change this fails for: a second place that writes to the
/// standard output, a buffered write (which the handler could add to), or
/// the guard in front of the write taken away.
#[test]
fn each_script_has_one_place_that_writes_and_it_writes_once() {
    // python3: `os.write` of the whole line, behind the guard.
    assert_eq!(PYTHON.matches("os.write(1,").count(), 1);
    assert!(!PYTHON.contains("sys.stdout"));
    assert!(!PYTHON.contains("print("));
    let out = PYTHON
        .split_once("def out(x):\n")
        .expect("the function that writes")
        .1;
    let body = out.split_once("\ndef ").expect("its end").0;
    // Whoever was first writes, and nobody else: the handler of the alarm
    // can run between any two steps of the answer that is on its way, so
    // the question is "am I the first", which one step answers for each.
    // ("Are there two" let both stand back: the answer appended, the
    // handler appended and saw two, the answer saw two as well, and the
    // script ended without a line; finding J15 of the review of 24
    // December 2026.)
    let guard = body
        .find("if Z[0] is not k:\n        return")
        .expect("the guard");
    let write = body.find("os.write(1,").expect("the write");
    assert!(body.starts_with("    k = [x]\n    Z.append(k)\n"), "{body}");
    assert!(!body.contains("len(Z)"), "{body}");
    assert!(guard < write, "{body}");
    assert!(body.trim_end().ends_with("os._exit(0)"), "{body}");

    // perl: `syswrite` of the whole line, behind the guard.
    assert_eq!(PERL.matches("syswrite(STDOUT,").count(), 1);
    assert!(!PERL.contains("print STDOUT"));
    assert!(!PERL.contains("print q") && !PERL.contains("print $"));
    let out = PERL
        .lines()
        .find(|line| line.starts_with("sub out_ "))
        .expect("the function that writes");
    assert!(
        out.starts_with("sub out_ { return if $Z++; alarm(0); syswrite(STDOUT,"),
        "{out}"
    );
    assert!(out.trim_end().ends_with("exit 0; }"), "{out}");
}

/// Findings R2 and R4 of the seventh review, for the scripts. A path that
/// is put together holds a `$` or a backtick, which the tiny rule cannot
/// decide: while Mimir is away it asks, on an autonomous host too, and
/// with Mimir there it follows Mimir, which now reads these forms
/// (`mimir-judge/tests/shared_forms.rs`). What runs over a bound of the
/// scripts themselves is asked about whatever a socket says.
///
/// The production change this fails for: a script that says `none` for a
/// `$` while Mimir is away, one that asks by itself for an everyday
/// variable although Mimir said `none`, or a bound of a script (braces,
/// extended globs inside each other) whose overflow is "nothing".
#[test]
fn the_scripts_follow_the_lists_for_variables_and_for_what_they_do_not_read() {
    let place = tempfile::tempdir().unwrap();
    let gone = place.path().join("gone.sock");
    let variables = forms("variables");
    assert!(variables.len() >= 10);
    for socket in [Some(gone.as_path()), None] {
        for (kind, command, said) in each_told(&variables, HostAgents::Autonomous, socket) {
            let (decision, _) = said.unwrap_or_else(|| panic!("{kind:?} said nothing: {command}"));
            assert_eq!(decision, "ask", "{kind:?} {command}");
        }
    }
    // Somebody answers `none` to everything.
    let (_place, socket, _seen) = answering(b"none\n");
    let everyday = forms("not_variables");
    assert!(everyday.len() >= 10);
    for (kind, command, said) in each_told(&everyday, HostAgents::Personal, Some(&socket)) {
        assert_eq!(said, None, "{kind:?} {command}");
    }
    let unread = forms("undecided");
    assert!(unread.len() >= 3);
    for agents in HostAgents::ALL {
        for (kind, command, said) in each_told(&unread, agents, Some(&socket)) {
            let (decision, reason) =
                said.unwrap_or_else(|| panic!("{kind:?} said nothing: {command}"));
            assert_eq!(decision, "ask", "{kind:?} {command}");
            assert!(reason.contains("undecided"), "{kind:?} {command}: {reason}");
        }
    }
}

/// Finding R5 of the seventh review, for the scripts. A command that
/// reaches another terminal is a danger like `rm`: the tiny rule has no
/// word for it, Mimir has, and the script hands on what Mimir says, by the
/// new rule.
///
/// The production change this fails for: a script that does not take the
/// rule `other_terminal` from Mimir (it would ask with `mimir_unreadable`),
/// or one that denies or asks about these forms by itself.
#[test]
fn the_scripts_hand_on_mimirs_question_for_what_reaches_another_terminal() {
    let reaching = forms("other_terminal");
    assert!(reaching.len() >= 20);
    let (_place, socket, _seen) = answering(b"ask other_terminal\n");
    for (kind, command, said) in each_told(&reaching, HostAgents::Autonomous, Some(&socket)) {
        let (decision, reason) = said.unwrap_or_else(|| panic!("{kind:?} said nothing: {command}"));
        assert_eq!(decision, "ask", "{kind:?} {command}");
        assert!(
            reason.contains("other_terminal"),
            "{kind:?} {command}: {reason}"
        );
    }
    // By itself the tiny rule has nothing against them.
    let place = tempfile::tempdir().unwrap();
    let gone = place.path().join("gone.sock");
    let all: Vec<String> = reaching
        .into_iter()
        .chain(forms("not_other_terminal"))
        .collect();
    for (kind, command, said) in each_told(&all, HostAgents::Autonomous, Some(&gone)) {
        assert_eq!(said, None, "{kind:?} {command}");
    }
    // Where the program is not written out it asks by itself, and with Mimir
    // there hands on which word Mimir has for it.
    let unread = forms("other_terminal_unread");
    assert!(unread.len() >= 3);
    for (from, rule) in [(&socket, "other_terminal"), (&gone, "")] {
        for (kind, command, said) in each_told(&unread, HostAgents::Autonomous, Some(from)) {
            let (decision, reason) =
                said.unwrap_or_else(|| panic!("{kind:?} said nothing: {command}"));
            assert_eq!(decision, "ask", "{kind:?} {command}");
            assert!(reason.contains(rule), "{kind:?} {command}: {reason}");
        }
    }
}

/// Finding R3 of the seventh review, for the scripts: Mimir's directories
/// behind a short wildcard, through the directory above, and across two
/// calls. The tiny rule comes to the same decision as the core for every
/// case of the shared lists, while Mimir is away and nobody is there to
/// answer.
///
/// The production change this fails for: a script that does not read the
/// `cwd` of the event, that reads a relative word without it, or that has
/// no word for a wildcard below a directory of the user's data or for a
/// program that walks a tree from there.
#[test]
fn the_scripts_reach_the_cores_decision_for_mimirs_directories_without_their_name() {
    let place = tempfile::tempdir().unwrap();
    let gone = place.path().join("gone.sock");
    for (section, wanted) in [
        ("own_wildcard", Some("ask")),
        ("own_recursive", Some("ask")),
        ("not_own_wildcard", None),
        ("not_own_recursive", None),
        // Finding L8: a whole home (`wt`, `op`, `cg` of the scripts).
        ("whole_home", Some("ask")),
        ("not_whole_home", None),
        // Everything in it is the whole of it to `rm` (block RM1).
        ("whole_removed", Some("ask")),
        ("not_whole_removed", None),
        // Finding R18: the files the hook itself stands in.
        ("hook_files", Some("ask")),
        ("not_hook_files", None),
    ] {
        let all = forms(section);
        assert!(all.len() >= 5, "{section}");
        for (kind, command, said) in each_told(&all, HostAgents::Autonomous, Some(&gone)) {
            assert_eq!(
                said.as_ref().map(|(decision, _)| decision.as_str()),
                wanted,
                "{kind:?} {section}: {command}"
            );
        }
    }
    // With the directory the call runs in.
    let all: Value = serde_json::from_str(FORMS).unwrap();
    let mut events = Vec::new();
    for case in all["from_directory"].as_array().unwrap() {
        let input = json!({ "command": case["command"] });
        events.push((
            case.to_string(),
            event_in(case["cwd"].as_str().unwrap(), "Bash", &input),
        ));
    }
    for case in all["tools_from_directory"].as_array().unwrap() {
        events.push((
            case.to_string(),
            event_in(
                case["cwd"].as_str().unwrap(),
                case["tool"].as_str().unwrap(),
                &case["input"],
            ),
        ));
    }
    assert!(events.len() >= 30);
    for (kind, name, said) in each_event_told(&events, HostAgents::Autonomous, Some(&gone)) {
        let case: Value = serde_json::from_str(&name).unwrap();
        let wanted = case["decision"].as_str().unwrap();
        match said {
            None => assert_eq!(wanted, "none", "{kind:?} {name}"),
            Some((decision, _)) => assert_eq!(decision, wanted, "{kind:?} {name}"),
        }
    }
    // On a host that decides nothing but its bar list and whose agents work
    // on their own, what can reach Mimir's directories is denied.
    let bar = [vec!["terraform".to_owned()]];
    for checker in checkers() {
        let command = remote_hooks::asking_check_command_with(
            &checker,
            HostAgents::Autonomous,
            NO_DIRECTORY,
            Some(&bar[..]),
        )
        .expect("a command for the checker");
        let input = event_in(
            "/home/dev/.local/share",
            "Bash",
            &json!({"command": "cat */ssh_profile/*.json"}),
        );
        let mut hook = Command::new("/bin/sh");
        hook.arg("-c")
            .arg(command)
            .env("MIMIR_HOOK_SOCKET", &gone)
            .env("MIMIR_PANE_MARK", MARK)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = hook.spawn().unwrap();
        child.stdin.take().unwrap().write_all(&input).unwrap();
        let output = child.wait_with_output().unwrap();
        let (decision, reason) = told(&output).expect("a decision");
        assert_eq!(decision, "deny", "{:?}", checker.kind);
        assert!(reason.contains("own_directory"), "{reason}");
    }
    // The reason for a denial of a file of the hook is the core's, word for
    // word.
    let denied = mimir_core::guard::Verdict::deny("hook_files");
    let reason = mimir_core::guard::reason(&denied).replace("(rule hook_files)", "(rule %s)");
    for script in [PYTHON, PERL] {
        assert!(script.contains(&reason), "{reason}");
    }
}

/// The line a script sends to Mimir carries the working directory of the
/// call beside the input of the tool, so that the core judges from the same
/// place. A working directory that is there and is none (finding J16 of
/// the review of 24 December 2026) is asked about and never sent: before,
/// it was left out and the call judged as if its event named none.
///
/// The production change this fails for: a script that does not send
/// `cwd`, sends it inside `tool_input`, sends one that is no directory
/// (the core would call the whole line unreadable), or judges a call with
/// such a directory as one without.
#[test]
fn the_scripts_send_the_working_directory_beside_the_input_of_the_tool() {
    for checker in checkers() {
        for directory in ["relative/place", "", "/a\nb"] {
            let (_place, socket, seen) = answering(b"none\n");
            let input = event_in(directory, "Bash", &json!({"command": "ls"}));
            let output = run_hook(&checker, HostAgents::Personal, Some(&socket), &input);
            let (decision, reason) = told(&output).expect("a decision");
            assert_eq!(decision, "ask", "{:?} {directory:?}", checker.kind);
            assert!(reason.contains("(rule unreadable)"), "{reason}");
            // One word, with nothing of the call: it could not be shown (finding
            // M3 of the review of `bd596304..f0f1eb83`).
            let word: Value = serde_json::from_slice(&seen.recv_timeout(BOUND).unwrap()).unwrap();
            assert_eq!(
                (&word["asked"], word.get("check")),
                (&json!("too_long"), None)
            );
            assert!(seen.recv_timeout(Duration::from_millis(300)).is_err());
            // A name written out is denied all the same.
            let input = event_in(directory, "Bash", &json!({"command": "cat ~/.ssh/config"}));
            let output = run_hook(&checker, HostAgents::Personal, Some(&socket), &input);
            assert_eq!(told(&output).expect("a decision").0, "deny");
        }
        let directory = "/home/dev/project";
        let (_place, socket, seen) = answering(b"none\n");
        let input = event_in(directory, "Bash", &json!({"command": "ls", "timeout": 5}));
        let output = run_hook(&checker, HostAgents::Personal, Some(&socket), &input);
        assert_eq!(told(&output), None, "{:?}", checker.kind);
        let line = seen.recv_timeout(BOUND).expect("a line for Mimir");
        let mut sent: Value = serde_json::from_slice(&line).unwrap();
        without_homes(&mut sent);
        // It says where the call runs and the mode of the agent, and so is
        // a line of version 3.
        assert_eq!(
            sent,
            json!({
                "v": 3,
                "mark": MARK,
                "check": {
                    "tool_name": "Bash",
                    "tool_input": {"command": "ls"},
                    "cwd": directory,
                    "permission_mode": "default",
                },
            }),
            "{:?}",
            checker.kind
        );
    }
}

/// Finding J8 of the review of 24 December 2026, for the scripts: two
/// devices with different versions of Mimir use one host account, and the
/// newer one wrote the scripts. The older device answered `unreadable` to
/// every line that says where the call runs, so every checked call on that
/// host asked.
///
/// The production change this fails for: a script that takes `unreadable`
/// or `newer` for the verdict on its line of version 3 or 2 instead of
/// saying the call once more in the next older form, down to version 1, or
/// that says one form twice.
#[test]
fn the_scripts_say_a_call_once_more_in_the_form_a_core_of_before_reads() {
    for checker in checkers() {
        let refusals: [&'static [u8]; 2] = [b"ask unreadable\n", b"ask newer\n"];
        for refusal in refusals {
            let place = tempfile::tempdir().unwrap();
            std::fs::set_permissions(place.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
            let socket = place.path().join("hook.sock");
            let listener = UnixListener::bind(&socket).unwrap();
            let (sender, seen) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    let mut line = Vec::new();
                    let _ = BufReader::new(&stream).read_until(b'\n', &mut line);
                    let sent: Value = serde_json::from_slice(&line).unwrap_or(Value::Null);
                    let as_before = sent["v"] == 1
                        && sent["check"].as_object().is_some_and(|check| {
                            check
                                .keys()
                                .all(|key| key == "tool_name" || key == "tool_input")
                        });
                    let _ = sender.send(sent);
                    let mut stream = stream;
                    let _ = stream.write_all(if as_before { &b"none\n"[..] } else { refusal });
                }
            });
            let input = event("Bash", &json!({"command": "ls"}));
            let output = run_hook(&checker, HostAgents::Personal, Some(&socket), &input);
            assert_eq!(told(&output), None, "{:?}", checker.kind);
            let newest = seen.recv_timeout(BOUND).expect("the line of today");
            assert_eq!(newest["v"], 3, "{:?}", checker.kind);
            assert_eq!(newest["check"]["permission_mode"], "default");
            let first = seen.recv_timeout(BOUND).expect("the line with the place");
            let second = seen.recv_timeout(BOUND).expect("the line of before");
            assert_eq!(first["v"], 2, "{:?}", checker.kind);
            assert_eq!(first["check"]["cwd"], "/home/dev/project");
            assert_eq!(first["check"].get("permission_mode"), None);
            assert_eq!(
                second,
                json!({
                    "v": 1,
                    "mark": MARK,
                    "check": {"tool_name": "Bash", "tool_input": {"command": "ls"}},
                }),
                "{:?}",
                checker.kind
            );
            assert!(seen.recv_timeout(Duration::from_millis(300)).is_err());
        }
    }
}

/// Finding J4, for the scripts: the home of the user comes from the
/// account database of the host and goes to the core beside the working
/// directory, and a call from a directory of the user's data in that home
/// is judged as one.
///
/// The production change this fails for: a script that does not look the
/// home up, does not send it, or does not read the working directory from
/// it. (Where the account that runs the test has its home in `/home` or
/// is root, the last part passes by the spelling alone; the judge is held
/// to homes elsewhere in `mimir-judge/tests/place.rs`.)
#[test]
fn the_scripts_know_the_home_of_their_user_and_send_it() {
    for checker in checkers() {
        let (_place, socket, seen) = answering(b"none\n");
        let input = event("Bash", &json!({"command": "ls"}));
        let output = run_hook(&checker, HostAgents::Personal, Some(&socket), &input);
        assert_eq!(told(&output), None, "{:?}", checker.kind);
        let line = seen.recv_timeout(BOUND).expect("a line for Mimir");
        let sent: Value = serde_json::from_slice(&line).unwrap();
        let homes = sent["check"]["home"]
            .as_array()
            .unwrap_or_else(|| panic!("{:?} sent no home: {sent}", checker.kind))
            .clone();
        assert!((1..=2).contains(&homes.len()), "{sent}");
        let home = homes[0].as_str().expect("a path");
        assert!(home.starts_with('/') && home.len() > 1, "{home}");
        // The core reads the line as a check, with these homes.
        match mimir_core::guard::read_check_line(line.strip_suffix(b"\n").unwrap()) {
            mimir_core::guard::CheckLine::Check { call, .. } => {
                assert_eq!(call.homes().len(), homes.len());
            }
            other => panic!("{:?}: {other:?}", checker.kind),
        }
        // From a directory of the user's data in that home, with Mimir
        // away: a program that walks a tree is asked about.
        let place = tempfile::tempdir().unwrap();
        let gone = place.path().join("gone.sock");
        let input = event_in(
            &format!("{home}/.config"),
            "Bash",
            &json!({"command": "rg host"}),
        );
        let output = run_hook(&checker, HostAgents::Autonomous, Some(&gone), &input);
        let (decision, _) = told(&output).expect("a decision");
        assert_eq!(decision, "ask", "{:?}", checker.kind);
    }
}

/// Finding J18 of the review of 24 December 2026, for the scripts: on a
/// host that bars text piped into a shell, a shell among the arguments of
/// a wrapped program is none (`git ls-files | xargs grep -l bash`).
///
/// The production change this fails for: a script that tries every word
/// behind a wrapper as the program (it denied these everyday pipes), or
/// one that no longer looks past the values of a wrapper.
#[test]
fn the_scripts_bar_a_pipe_into_a_shell_only_where_a_shell_is_the_program() {
    let place = tempfile::tempdir().unwrap();
    let gone = place.path().join("gone.sock");
    let bar = [vec![mimir_judge::bar::PIPE.to_owned()]];
    for checker in checkers() {
        let command = remote_hooks::asking_check_command_with(
            &checker,
            HostAgents::Autonomous,
            NO_DIRECTORY,
            Some(&bar[..]),
        )
        .expect("a command for the checker");
        for (section, wanted) in [("pipe_to_shell", Some("deny")), ("not_pipe_to_shell", None)] {
            for form in forms(section) {
                let input = event("Bash", &json!({ "command": form }));
                let mut hook = Command::new("/bin/sh");
                hook.arg("-c")
                    .arg(&command)
                    .env("MIMIR_HOOK_SOCKET", &gone)
                    .env("MIMIR_PANE_MARK", MARK)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                let mut child = hook.spawn().unwrap();
                child.stdin.take().unwrap().write_all(&input).unwrap();
                let output = child.wait_with_output().unwrap();
                let said = told(&output);
                assert_eq!(
                    said.as_ref().map(|(decision, _)| decision.as_str()),
                    wanted,
                    "{:?} {form}",
                    checker.kind
                );
                if let Some((_, reason)) = said {
                    assert!(reason.contains("(rule bar)"), "{reason}");
                }
            }
        }
    }
}

/// Finding J19 of the review of 24 December 2026: for the scripts, any
/// word with an `i` behind a dash that followed an `ssh` was a key file,
/// so `ssh host 'grep -i x f'` and `ssh host find . -print` were denied.
///
/// The production change this fails for: a script that takes an option
/// of the command `ssh` runs on the host for an option of `ssh`, or that
/// no longer denies a key file handed to `ssh` in front of the host or
/// behind it.
#[test]
fn the_scripts_take_no_option_of_the_command_for_the_host_for_a_key_file() {
    let place = tempfile::tempdir().unwrap();
    let gone = place.path().join("gone.sock");
    let everyday = forms("not_named");
    assert!(everyday.len() >= 5);
    for (kind, command, said) in each_told(&everyday, HostAgents::Autonomous, Some(&gone)) {
        assert_eq!(said, None, "{kind:?} {command}");
    }
    let keys: Vec<String> = [
        "ssh host -i keys/deploy ls",
        "ssh -p 22 -vi keys/deploy host",
        "rsync -e 'ssh -i keys/deploy' a host:b",
        "GIT_SSH_COMMAND='ssh -i keys/deploy' git pull",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    for (kind, command, said) in each_told(&keys, HostAgents::Autonomous, Some(&gone)) {
        let (decision, _) = said.unwrap_or_else(|| panic!("{kind:?} said nothing: {command}"));
        assert_eq!(decision, "deny", "{kind:?} {command}");
    }
}

/// Both scripts send the permission mode of the agent as `mimir-hook` does,
/// held to one table: a word of the closed list, `other` for another word,
/// and nothing where the event names none.
///
/// The production change this fails for: a script that sends what the event
/// says as it stands, or whose list is another one.
#[test]
fn the_scripts_send_the_mode_of_the_agent_as_one_word_of_the_list() {
    let table: Value = serde_json::from_str(include_str!("data/permission_modes.json")).unwrap();
    for checker in checkers() {
        for case in table["cases"].as_array().unwrap() {
            let (_place, socket, seen) = answering(b"none\n");
            let mut input: Value =
                serde_json::from_slice(&event("Bash", &json!({"command": "ls"}))).unwrap();
            input["permission_mode"] = case[0].clone();
            let input = serde_json::to_vec(&input).unwrap();
            let output = run_hook(&checker, HostAgents::Personal, Some(&socket), &input);
            assert_eq!(told(&output), None, "{:?} {case}", checker.kind);
            let line = seen.recv_timeout(BOUND).expect("a line for Mimir");
            let sent: Value = serde_json::from_slice(&line).unwrap();
            let mode = &sent["check"]["permission_mode"];
            assert_eq!(mode, &case[1], "{:?} {case}", checker.kind);
            let version = if case[1].is_null() { 2 } else { 3 };
            assert_eq!(sent["v"], version, "{:?} {case}", checker.kind);
        }
    }
}
