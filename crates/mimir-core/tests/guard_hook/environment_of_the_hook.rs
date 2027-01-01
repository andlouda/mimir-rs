//! The environment of the agent does not decide what the checker runs.

use super::*;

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
            let command = remote_hooks::asking_check_command(&gone, agents, NO_DIRECTORY).unwrap();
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
        let command =
            remote_hooks::asking_check_command(&checker, HostAgents::Autonomous, NO_DIRECTORY)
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
            let command =
                remote_hooks::asking_check_command(&checker, agents, NO_DIRECTORY).unwrap();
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
            remote_hooks::asking_check_command(&checker, HostAgents::Autonomous, NO_DIRECTORY)
                .unwrap();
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
