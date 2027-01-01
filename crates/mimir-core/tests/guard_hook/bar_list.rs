//! The bar list in the scripts.

use super::*;

// ---- "Was der prüfende Hook auf einem Host tut": only the bar list ------

/// [`run_hook_for`] with a bar list in the entry.
fn run_hook_with_bar(
    checker: &HookSender,
    agents: HostAgents,
    socket: Option<&Path>,
    input: &[u8],
) -> Output {
    let bar = mimir_judge::bar::destructive();
    let command =
        remote_hooks::asking_check_command_with(checker, agents, NO_DIRECTORY, Some(&bar))
            .expect("a command for the checker");
    run_command("/bin/sh", &command, &[], socket, input).0
}

#[test]
fn the_scripts_bar_what_the_core_bars_while_mimir_is_away_and_whatever_a_socket_says() {
    let table: Value = serde_json::from_str(include_str!("../data/bar_cases.json")).unwrap();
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
