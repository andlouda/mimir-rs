//! The verdict of the core comes out of the script as it is.

use super::*;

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
