//! The two scripts of the checking hook on a host (python3 and perl) held
//! to the findings of the review of the second pass (K1 to K14, 24 December
//! 2026). `tests/guard_scripts.rs` holds them to the shared lists of the
//! reviews before; this file starts no core either.
//!
//! Without python3 (or perl with `JSON::PP`) the tests for that program
//! say so and do nothing.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use mimir_core::remote_hooks::{self, HookSender};
use mimir_proto::ssh::HostAgents;
use mimir_proto::HookSenderKind;
use serde_json::{json, Value};

const FORMS: &str = include_str!("data/ssh_file_forms.json");
const MARK: &str = "0123456789abcdef0123456789abcdef";
/// A directory of Mimir's sockets that is not there.
const NO_DIRECTORY: &str = "/nonexistent/mimir-test/.mimir-rs";
/// How long a run may take before the test gives it up.
const BOUND: Duration = Duration::from_secs(10);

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

/// An event of `PreToolUse` as Claude Code hands it to a hook; without a
/// directory the event names none.
fn event(directory: Option<&str>, tool: &str, input: &Value) -> Vec<u8> {
    let mut event = json!({
        "session_id": "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10",
        "hook_event_name": "PreToolUse",
        "tool_name": tool,
        "tool_input": input,
    });
    if let Some(directory) = directory {
        event["cwd"] = json!(directory);
    }
    serde_json::to_vec(&event).unwrap()
}

/// Runs the command of the checking hook as Claude Code does (`sh -c`),
/// for agents of this kind, with this bar list in the entry (none: an
/// entry without one) and a socket in its environment that nobody listens
/// on: Mimir is away.
fn run_away(
    checker: &HookSender,
    agents: HostAgents,
    bar: Option<&[Vec<String>]>,
    gone: &Path,
    input: &[u8],
) -> Output {
    // The entry that asks (see `run_hook_in` of `guard_hook.rs`).
    let command = remote_hooks::asking_check_command_with(checker, agents, NO_DIRECTORY, bar)
        .expect("a command for the checker");
    let mut child = Command::new("/bin/sh")
        .arg("-c")
        .arg(command)
        .env("MIMIR_HOOK_SOCKET", gone)
        .env("MIMIR_PANE_MARK", MARK)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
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

/// Finding K4: in the scripts "not read to the end" stood in front of
/// "changes the hook's files", and on an autonomous host with a bar list
/// the first is no decision. A tail that runs over a bound of the script
/// (`; ls a@(@(…))`) turned the denial for the settings file into nothing.
/// What a script finds it now collects and returns by rank (`RK`).
///
/// The production change this fails for: `vd` (or `vd_`) keeping the first
/// thing it found instead of the strongest, or `undecided` moved up in the
/// rank.
#[test]
fn a_tail_that_is_not_read_hides_no_denial_on_a_host_with_only_a_bar_list() {
    let place = tempfile::tempdir().unwrap();
    let gone = place.path().join("gone.sock");
    let bar = [vec!["terraform".to_owned()]];
    let all: Value = serde_json::from_str(FORMS).unwrap();
    let cases = all["only_bar"].as_array().expect("the list");
    assert!(cases.len() >= 5);
    for checker in checkers() {
        for case in cases {
            let input = event(
                case["cwd"].as_str(),
                "Bash",
                &json!({ "command": case["command"] }),
            );
            let output = run_away(
                &checker,
                HostAgents::Autonomous,
                Some(&bar[..]),
                &gone,
                &input,
            );
            match told(&output) {
                None => assert_eq!(case["decision"], "none", "{:?} {case}", checker.kind),
                Some((decision, reason)) => {
                    assert_eq!(case["decision"], decision, "{:?} {case}", checker.kind);
                    let rule = format!("(rule {})", case["rule"].as_str().unwrap());
                    assert!(
                        reason.contains(&rule),
                        "{:?} {case}: {reason}",
                        checker.kind
                    );
                }
            }
        }
        // The same across the fields of a file tool.
        let input = event(
            Some("/home/dev/project"),
            "Glob",
            &json!({"pattern": "{a,b}{a,b}{a,b}{a,b}{a,b}{a,b}{a,b}", "path": "~/.*/config"}),
        );
        let output = run_away(
            &checker,
            HostAgents::Autonomous,
            Some(&bar[..]),
            &gone,
            &input,
        );
        let (decision, reason) = told(&output).expect("a decision");
        assert_eq!(decision, "deny", "{:?}", checker.kind);
        assert!(reason.contains("(rule hidden_glob)"), "{reason}");
    }
}

/// Finding K11: a working directory the script does not accept (an agent
/// brings one about with `mkdir` and `cd` into a name with a tab) ended
/// the script with `ask unreadable` before its rule had read the call.
/// What the rule denies without a name written out was a question, and so
/// was what the bar list of the host denies.
///
/// The production change this fails for: asking for the directory before
/// `off` has read the call.
#[test]
fn a_working_directory_that_is_none_is_asked_about_after_the_rule_has_read_the_call() {
    let place = tempfile::tempdir().unwrap();
    let gone = place.path().join("gone.sock");
    let bar = [vec!["terraform".to_owned()]];
    for checker in checkers() {
        for directory in ["/a\tb", "relative/place", ""] {
            for (command, with_bar, decision, rule) in [
                ("ls", false, "ask", "unreadable"),
                ("cat ~/.s?h/id*", false, "deny", "ssh_files"),
                ("cat ~/.*/config", false, "ask", "hidden_glob"),
                ("ls", true, "ask", "unreadable"),
                ("terraform destroy", true, "deny", "bar"),
                (
                    "sed -i d ~/.claude/settings.json",
                    true,
                    "deny",
                    "hook_files",
                ),
            ] {
                let input = event(Some(directory), "Bash", &json!({ "command": command }));
                let output = run_away(
                    &checker,
                    HostAgents::Autonomous,
                    with_bar.then_some(&bar[..]),
                    &gone,
                    &input,
                );
                let (said, reason) = told(&output).expect("a decision");
                let case = format!("{:?} {directory:?} {command}", checker.kind);
                assert_eq!(said, decision, "{case}");
                assert!(
                    reason.contains(&format!("(rule {rule})")),
                    "{case}: {reason}"
                );
            }
        }
    }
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

/// Finding K10: `bin/*` in a project is every file of its `bin`, not the
/// program of the checking hook; on a host there is no `mimir-hook` at
/// all. The scripts asked for `chmod +x bin/*` and, on an autonomous host
/// with a bar list, denied it with "do not look for another way".
///
/// The production change this fails for: `hn` taking any glob in any
/// directory `bin` for the program (`hp`), or no longer taking one in a
/// directory programs are installed in.
#[test]
fn the_scripts_take_no_wildcard_in_a_bin_of_a_project_for_the_program_of_the_hook() {
    let place = tempfile::tempdir().unwrap();
    let gone = place.path().join("gone.sock");
    let bar = [vec!["terraform".to_owned()]];
    for checker in checkers() {
        for (section, wanted) in [
            ("not_hook_files_beside", None),
            ("hook_files_beside", Some("ask")),
        ] {
            let all = forms(section);
            assert!(all.len() >= 3, "{section}");
            for command in all {
                let input = event(
                    Some("/home/dev/project"),
                    "Bash",
                    &json!({ "command": command }),
                );
                let output = run_away(&checker, HostAgents::Autonomous, None, &gone, &input);
                assert_eq!(
                    told(&output)
                        .as_ref()
                        .map(|(decision, _)| decision.as_str()),
                    wanted,
                    "{:?} {command}",
                    checker.kind
                );
                // With only a bar list and nobody there: nothing, or a
                // denial by the rule for the hook's files.
                let output = run_away(
                    &checker,
                    HostAgents::Autonomous,
                    Some(&bar[..]),
                    &gone,
                    &input,
                );
                match (wanted, told(&output)) {
                    (None, said) => assert_eq!(said, None, "{:?} {command}", checker.kind),
                    (Some(_), Some((decision, reason))) => {
                        assert_eq!(decision, "deny", "{:?} {command}", checker.kind);
                        assert!(reason.contains("(rule hook_files)"), "{reason}");
                    }
                    (Some(_), None) => panic!("{:?} said nothing: {command}", checker.kind),
                }
            }
        }
    }
}

/// Findings L1 and S1 to S3 of the reviews of 24 December 2026: the
/// program of a command. The scripts read a command a second time, as a
/// shell splits it (`sx`), follow it to its programs by one routine (`wk`)
/// and deny, on a host that decides only its bar list, a command whose
/// program is not written out. The same list holds the judge
/// (`mimir-judge/tests/program.rs`).
///
/// The production change this fails for: `pw` taking a word with a
/// variable, a wildcard, braces or a backslash for a program; `wk` not
/// following a wrapper; `sx` taking a comment, a here-document, arithmetic
/// or the pattern of a `case` for a command; or `off` returning
/// `program_unreadable` behind a word that is no denial.
#[test]
fn a_program_that_is_not_written_out_is_denied_where_only_the_bar_decides() {
    let place = tempfile::tempdir().unwrap();
    let gone = place.path().join("gone.sock");
    let bar = mimir_judge::bar::destructive();
    let all: Value = serde_json::from_str(include_str!("data/bar_cases.json")).unwrap();
    let unreadable = all["unreadable"].as_array().expect("the list");
    let readable = all["readable"].as_array().expect("the list");
    assert!(unreadable.len() >= 40 && readable.len() >= 40);
    for checker in checkers() {
        for agents in [HostAgents::Personal, HostAgents::Autonomous] {
            for command in unreadable {
                let input = event(
                    Some("/home/dev/project"),
                    "Bash",
                    &json!({ "command": command }),
                );
                let output = run_away(&checker, agents, Some(&bar[..]), &gone, &input);
                let (decision, reason) =
                    told(&output).unwrap_or_else(|| panic!("{:?} {command}", checker.kind));
                assert_eq!(decision, "deny", "{:?} {command}", checker.kind);
                assert!(
                    reason.contains("(rule program_unreadable)"),
                    "{command}: {reason}"
                );
                assert_eq!(
                    reason,
                    mimir_core::guard::reason(&mimir_core::guard::Verdict::deny(
                        "program_unreadable"
                    ))
                );
            }
            for command in readable {
                let input = event(
                    Some("/home/dev/project"),
                    "Bash",
                    &json!({ "command": command }),
                );
                let output = run_away(&checker, agents, Some(&bar[..]), &gone, &input);
                assert_eq!(told(&output), None, "{:?} {command}", checker.kind);
            }
        }
        // With a usual entry a personal host asks by that rule, and an
        // autonomous one, which has no rule for any program, as before.
        for command in unreadable {
            let input = event(
                Some("/home/dev/project"),
                "Bash",
                &json!({ "command": command }),
            );
            let output = run_away(&checker, HostAgents::Personal, None, &gone, &input);
            let (decision, reason) = told(&output).expect("a decision");
            assert_eq!(decision, "ask", "{:?} {command}", checker.kind);
            assert!(
                reason.contains("(rule program_unreadable)"),
                "{command}: {reason}"
            );
        }
    }
}

/// Finding L2: one bound for a judged field in the judge and in both
/// scripts; beyond it a host that decides only its bar list denies, and
/// every other one asks. Before, the scripts read no pattern beyond 16 KiB
/// and said "no decision" on an autonomous host with a bar list.
///
/// The production change this fails for: a script reading on beyond the
/// bound, another bound in one of them, or `too_long` answered with
/// nothing where nobody is there.
#[test]
fn a_command_over_the_bound_of_a_field_is_never_no_decision_in_the_scripts() {
    let place = tempfile::tempdir().unwrap();
    let gone = place.path().join("gone.sock");
    let bar = [vec!["terraform".to_owned()]];
    let all: Value = serde_json::from_str(FORMS).unwrap();
    let cases = all["too_long"].as_array().expect("the list");
    assert!(cases.len() >= 6);
    for checker in checkers() {
        for case in cases {
            let pad = usize::try_from(case["pad"].as_u64().unwrap()).unwrap();
            let command = format!(
                ": {}; {}",
                "x".repeat(pad),
                case["command"].as_str().unwrap()
            );
            let input = event(case["cwd"].as_str(), "Bash", &json!({ "command": command }));
            for agents in [HostAgents::Personal, HostAgents::Autonomous] {
                let output = run_away(&checker, agents, Some(&bar[..]), &gone, &input);
                match told(&output) {
                    None => assert_eq!(case["decision"], "none", "{:?} {case}", checker.kind),
                    Some((decision, reason)) => {
                        assert_eq!(case["decision"], decision, "{:?} {case}", checker.kind);
                        let rule = format!("(rule {})", case["rule"].as_str().unwrap());
                        assert!(
                            reason.contains(&rule),
                            "{:?} {case}: {reason}",
                            checker.kind
                        );
                    }
                }
            }
            // A usual entry on an autonomous host: asked about, where
            // before nothing was said.
            if case["rule"] == "too_long" {
                let output = run_away(&checker, HostAgents::Autonomous, None, &gone, &input);
                let (decision, reason) = told(&output).expect("a decision");
                assert_eq!(decision, "ask", "{:?} {case}", checker.kind);
                assert!(reason.contains("(rule too_long)"), "{reason}");
            }
        }
    }
}
