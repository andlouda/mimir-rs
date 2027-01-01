//! When Mimir counts as away, and when it does not.

use super::*;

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
    // The entry that asks; the one that holds denies in a pane
    // (`guard_hook/held.rs`).
    let command =
        mimir_core::claude_hooks::asking_check_command(Path::new("/nonexistent/bin/mimir-hook"));
    let input = event("Bash", &json!({"command": "ls"}));
    for shell in ["/bin/sh", "/bin/bash"] {
        let (output, _) = run_command(shell, &command, &[], None, &input);
        asks(&output, "checker_failed");
    }
}
