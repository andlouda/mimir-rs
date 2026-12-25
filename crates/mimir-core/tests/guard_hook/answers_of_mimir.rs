//! What stands on the socket: late, forged, flooding, or no answer at all.

use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_socket_that_is_not_there_makes_claude_code_ask() {
    for checker in checkers() {
        let place = tempfile::tempdir().unwrap();
        let socket = place.path().join("gone.sock");
        let input = event("Bash", &json!({"command": "ls"}));
        let (output, took) =
            tokio::task::spawn_blocking(move || run_hook(&checker, Some(&socket), &input))
                .await
                .unwrap();
        asks(&output, "mimir_unreachable");
        assert!(took < BOUND, "{took:?}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_mimir_that_never_answers_or_answers_late_makes_claude_code_ask_in_time() {
    fn never(stream: UnixStream) {
        let _ = read_line(&stream);
        std::thread::sleep(Duration::from_secs(30));
        drop(stream);
    }
    fn late(mut stream: UnixStream) {
        let _ = read_line(&stream);
        std::thread::sleep(Duration::from_secs(6));
        let _ = stream.write_all(b"none\n");
    }
    fn not_even_reading(stream: UnixStream) {
        std::thread::sleep(Duration::from_secs(30));
        drop(stream);
    }
    for checker in checkers() {
        for serve in [never as fn(UnixStream), late, not_even_reading] {
            let (_place, socket) = fake_mimir(serve);
            let input = event("Bash", &json!({"command": "ls"}));
            let checker = checker.clone();
            let (output, took) =
                tokio::task::spawn_blocking(move || run_hook(&checker, Some(&socket), &input))
                    .await
                    .unwrap();
            let (decision, _) = told(&output).expect("a decision");
            assert_eq!(decision, "ask");
            assert!(took < BOUND, "{took:?}");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_that_is_not_one_of_the_fixed_lines_makes_claude_code_ask() {
    fn allow(mut stream: UnixStream) {
        let _ = read_line(&stream);
        let _ = stream.write_all(b"allow ok\n");
    }
    fn garbage(mut stream: UnixStream) {
        let _ = read_line(&stream);
        let _ = stream.write_all(b"deny ../../etc\n");
    }
    fn json_answer(mut stream: UnixStream) {
        let _ = read_line(&stream);
        let _ = stream.write_all(br#"{"hookSpecificOutput":{"permissionDecision":"allow"}}"#);
    }
    fn closed(stream: UnixStream) {
        let _ = read_line(&stream);
        drop(stream);
    }
    fn acknowledged(mut stream: UnixStream) {
        // What the socket of events answers: one line break.
        let _ = read_line(&stream);
        let _ = stream.write_all(b"\n");
    }
    for checker in checkers() {
        for serve in [
            allow as fn(UnixStream),
            garbage,
            json_answer,
            closed,
            acknowledged,
        ] {
            let (_place, socket) = fake_mimir(serve);
            let input = event("Read", &json!({"file_path": "/a/b"}));
            let checker = checker.clone();
            let (output, took) =
                tokio::task::spawn_blocking(move || run_hook(&checker, Some(&socket), &input))
                    .await
                    .unwrap();
            asks(&output, "mimir_unreadable");
            assert!(took < BOUND, "{took:?}");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_hook_sends_only_the_judged_fields_and_takes_the_verdict_as_it_is() {
    fn denies(mut stream: UnixStream) {
        let line = read_line(&stream);
        let mut sent: Value = serde_json::from_slice(&line).unwrap();
        // The homes of the user depend on the account that runs the test
        // (finding J4 of the review of 24 December 2026): a list of one
        // or two absolute paths.
        if let Some(home) = sent["check"]
            .as_object_mut()
            .and_then(|check| check.remove("home"))
        {
            let homes = home.as_array().expect("a list of homes");
            assert!((1..=2).contains(&homes.len()), "{home}");
            assert!(homes
                .iter()
                .all(|one| one.as_str().is_some_and(|path| path.starts_with('/'))));
        }
        // Exactly the version, the mark and the call with its one field,
        // and beside it the directory the call runs in (finding R3 of the
        // seventh review) and the permission mode of the agent.
        assert_eq!(
            sent,
            json!({"v": 3, "mark": MARK, "check": {"tool_name": "Write", "tool_input": {"file_path": "/a/b.rs"}, "cwd": "/home/dev/project", "permission_mode": "default"}})
        );
        let _ = stream.write_all(b"deny ssh_files\n");
    }
    for checker in checkers() {
        let (_place, socket) = fake_mimir(denies);
        let input = event(
            "Write",
            &json!({"file_path": "/a/b.rs", "content": "SECRET-CONTENT"}),
        );
        let (output, _) =
            tokio::task::spawn_blocking(move || run_hook(&checker, Some(&socket), &input))
                .await
                .unwrap();
        let (decision, reason) = told(&output).expect("a decision");
        assert_eq!(decision, "deny");
        assert!(reason.contains("ssh_files"));
    }
}

/// A socket an agent put in Mimir's place (it removed the forwarded one and
/// listens there itself) answers `none` or a mere question to everything:
/// what the tiny rule denies stays denied, on every host (finding N2 of the
/// fourth review: `none` switched the tiny rule off).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_socket_in_mimirs_place_cannot_switch_the_tiny_rule_off() {
    fn says_none(mut stream: UnixStream) {
        let _ = read_line(&stream);
        let _ = stream.write_all(b"none\n");
    }
    fn says_ask(mut stream: UnixStream) {
        let _ = read_line(&stream);
        let _ = stream.write_all(b"ask rm\n");
    }
    for checker in checkers() {
        for serve in [says_none as fn(UnixStream), says_ask] {
            for agents in HostAgents::ALL {
                for (tool, input) in [
                    ("Bash", json!({"command": "cat ~/.ssh/id_ed25519"})),
                    ("Bash", json!({"command": "cat ~/.s*h/config"})),
                    ("Read", json!({"file_path": "/home/dev/.ssh/id_rsa"})),
                ] {
                    let (_place, socket) = fake_mimir(serve);
                    let input = event(tool, &input);
                    let running = checker.clone();
                    let (output, took) = tokio::task::spawn_blocking(move || {
                        run_hook_for(&running, agents, Some(&socket), &input)
                    })
                    .await
                    .unwrap();
                    assert!(took < BOUND, "{took:?}");
                    let (decision, reason) = told(&output).unwrap_or_else(|| {
                        panic!("{:?} {agents:?} {tool}: no decision", checker.kind)
                    });
                    assert_eq!(decision, "deny", "{:?} {agents:?} {tool}", checker.kind);
                    assert!(reason.contains("ssh_files"), "{reason}");
                }
            }
        }
        // What the tiny rule does not deny is the socket's to decide.
        let (_place, socket) = fake_mimir(says_none);
        let input = event("Bash", &json!({"command": "ls"}));
        let running = checker.clone();
        let (output, _) = tokio::task::spawn_blocking(move || {
            run_hook_for(&running, HostAgents::Personal, Some(&socket), &input)
        })
        .await
        .unwrap();
        assert_eq!(told(&output), None, "{:?}", checker.kind);
    }
}

/// Runs the hook for a Bash command against a socket that answers `none` to
/// everything (one an agent put in Mimir's place), on an autonomous host,
/// where nothing but the tiny rule is left to ask or to deny.
async fn against_a_false_none(
    checker: &HookSender,
    command: &str,
) -> (Option<(String, String)>, Duration) {
    fn says_none(mut stream: UnixStream) {
        let _ = read_line(&stream);
        let _ = stream.write_all(b"none\n");
    }
    let (_place, socket) = fake_mimir(says_none);
    let input = event("Bash", &json!({ "command": command }));
    let running = checker.clone();
    let (output, took) = tokio::task::spawn_blocking(move || {
        run_hook_for(&running, HostAgents::Autonomous, Some(&socket), &input)
    })
    .await
    .unwrap();
    (told(&output), took)
}

/// Finding P6 of the fifth review: padding took a command beyond the length
/// the tiny rule reads, a word of `[:[:[:…` kept its patterns busy past the
/// alarm, and each time the deny became a question, or, with a `none` from
/// the socket, nothing. A name written out is found first, in one pass, at
/// any length and beside anything.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_padding_and_no_pattern_beside_it_lifts_the_deny_of_a_name_written_out() {
    let beside = [
        // Beyond what the patterns read, and beyond a line to Mimir.
        format!("#{}", "x".repeat(17 * 1024)),
        format!("#{}", "x".repeat(70 * 1024)),
        "[:".repeat(6000),
        "[".repeat(12000),
        "[[:a:]".repeat(2500),
        "*".repeat(12000),
        "*a".repeat(6000),
        "?*".repeat(6000),
        "{".repeat(12000),
        "{,".repeat(6000),
        "{a,b}".repeat(2500),
        "{..".repeat(4000),
        "${".repeat(6000),
        "?(".repeat(6000),
        "@(".repeat(3000) + &")".repeat(3000),
        "ssh_host_".repeat(1500),
    ];
    for checker in checkers() {
        for name in [
            "~/.ssh/config",
            "~/.s\"\"sh/config",
            "id_ed25519",
            "server.pem",
            "/etc/ssh/sshd_config",
            "~/.mimir-rs/x",
            "~/.local/share/mimir-rs/x",
            "-oIdentityFile=k",
        ] {
            // Each way beside one name, and the first one beside every name.
            let ways = if name == "id_ed25519" {
                beside.len()
            } else {
                1
            };
            for beside in &beside[..ways] {
                let command = format!("cat {name} {beside}");
                let start: String = beside.chars().take(8).collect();
                let (said, took) = against_a_false_none(&checker, &command).await;
                let said = said.unwrap_or_else(|| {
                    panic!("{:?} {name} beside {start}: silenced", checker.kind)
                });
                assert!(
                    took < BOUND,
                    "{:?} {name} beside {start}: {took:?}",
                    checker.kind
                );
                assert_eq!(said.0, "deny", "{:?} {name} beside {start}", checker.kind);
                assert!(said.1.contains("ssh_files"), "{}", said.1);
            }
        }
        // Without a name written out the same is at least asked about, or
        // read to its end: `.[s]sh` behind it is a pattern.
        for beside in &beside {
            let command = format!("cat {beside} ~/.[s]sh/config");
            let start: String = beside.chars().take(8).collect();
            let (said, took) = against_a_false_none(&checker, &command).await;
            assert!(took < BOUND, "{:?} {start}: {took:?}", checker.kind);
            assert!(said.is_some(), "{:?} {start}: silenced", checker.kind);
        }
    }
}

/// Finding P6 of the fifth review: a question of the tiny rule stands
/// against a `none` from whoever holds the socket, as its deny does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_none_from_the_socket_never_lifts_a_question_of_the_tiny_rule() {
    for checker in checkers() {
        for (command, rule) in [
            ("cat ~/.*/config".to_owned(), "hidden_glob"),
            ("ls ~/.???".to_owned(), "hidden_glob"),
            ("cd ~/.config && cat mimir-rs/x".to_owned(), "undecided"),
            (
                "echo {a,b}{a,b}{a,b}{a,b}{a,b}{a,b}{a,b}".to_owned(),
                "undecided",
            ),
            (format!("echo {}", "x".repeat(17 * 1024)), "too_long"),
        ] {
            let start: String = command.chars().take(40).collect();
            let (said, _) = against_a_false_none(&checker, &command).await;
            let (decision, reason) =
                said.unwrap_or_else(|| panic!("{:?} {start}: silenced", checker.kind));
            assert_eq!(decision, "ask", "{:?} {start}", checker.kind);
            assert!(reason.contains(rule), "{start}: {reason}");
        }
        // What it has nothing against is still the socket's to let go, and
        // so is a command it only asks about for a `$` or a backtick:
        // Mimir asks itself where a path is made of them, and everyday commands
        // are full of them. With Mimir away they ask as before.
        for command in ["ls -la src", "echo $HOME", "cat `cat where`"] {
            let (said, _) = against_a_false_none(&checker, command).await;
            assert_eq!(said, None, "{:?} {command}", checker.kind);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn input_too_large_unreadable_or_for_another_tool_is_handled_without_mimir() {
    fn must_not_come(_: UnixStream) {
        panic!("the hook connected");
    }
    for checker in checkers() {
        let (_place, socket) = fake_mimir(must_not_come);
        // A command longer than a line may be: asked, not sent.
        let long = "x".repeat(70 * 1024);
        let input = event("Bash", &json!({ "command": long }));
        let (output, took) = {
            let (checker, socket) = (checker.clone(), socket.clone());
            tokio::task::spawn_blocking(move || run_hook(&checker, Some(&socket), &input))
                .await
                .unwrap()
        };
        asks(&output, "too_long");
        assert!(took < BOUND);
        // No JSON at all: asked.
        let (output, _) = {
            let (checker, socket) = (checker.clone(), socket.clone());
            tokio::task::spawn_blocking(move || run_hook(&checker, Some(&socket), b"not json"))
                .await
                .unwrap()
        };
        asks(&output, "check_failed");
        // A tool the hook does not check (a changed matcher): nothing.
        let input = event("WebFetch", &json!({"url": "https://example.org"}));
        let (output, _) =
            tokio::task::spawn_blocking(move || run_hook(&checker, Some(&socket), &input))
                .await
                .unwrap();
        assert_eq!(told(&output), None);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn forged_oversized_and_flooding_lines_on_the_socket_never_get_none() {
    let mimir = Mimir::start();
    let socket = mimir.socket.clone();
    tokio::task::spawn_blocking(move || {
        // A forged line with a bad field: asked.
        let forged = br#"{"v":1,"mark":"0123456789abcdef0123456789abcdef","check":{"tool_name":"Bash","tool_input":{"command":"ls","sneaky":"x"}}}
"#;
        assert_eq!(exchange(&socket, forged), b"ask unreadable\n");
        // Longer than a line may be: no verdict at all, which the hook
        // reads as "ask".
        let mut huge = br#"{"v":1,"check":{"tool_name":"Bash","tool_input":{"command":""#.to_vec();
        huge.extend(std::iter::repeat_n(b'a', 70 * 1024));
        huge.extend_from_slice(b"\"}}}\n");
        let answer = exchange(&socket, &huge);
        assert!(!answer.starts_with(b"none"), "{answer:?}");
        assert!(mimir_core::guard::Verdict::parse_answer(&answer)
            .is_none_or(|verdict| verdict.decision == Decision::Ask));
        // A flood from one sender: beyond the bound "ask rate", never
        // "none"; and the socket goes on answering.
        let plain = br#"{"v":1,"check":{"tool_name":"Bash","tool_input":{"command":"ls"}}}
"#;
        let mut answers = Vec::new();
        for _ in 0..(MAX_CHECKS_PER_SECOND * 3) {
            answers.push(exchange(&socket, plain));
        }
        assert!(answers.iter().any(|answer| answer == b"none\n"));
        assert!(answers.iter().any(|answer| answer == b"ask rate\n"));
        for answer in &answers {
            assert!(
                answer == b"none\n" || answer == b"ask rate\n" || answer.is_empty(),
                "{answer:?}"
            );
        }
        std::thread::sleep(Duration::from_millis(1100));
        assert_eq!(exchange(&socket, plain), b"none\n");
        // A line of an event is still answered with its one byte.
        let event = br#"{"v":1,"mark":"0123456789abcdef0123456789abcdef","event":{"hook_event_name":"Stop"}}
"#;
        assert_eq!(exchange(&socket, event), b"\n");
    })
    .await
    .unwrap();
}

// When the checker cannot give a verdict ("Wenn der Prüfer scheitert") and
// when Mimir is away ("Wenn Mimir fehlt").

#[test]
fn every_way_the_checker_can_end_without_a_verdict_makes_claude_code_ask() {
    // Claude Code lets a call go on for any code but 0 and 2 and for no
    // output (`docs/SPEC.md`, "Wenn der Prüfer scheitert"); the shell
    // around the checker turns each of them into "ask", in the shells of
    // this machine.
    let prefix = remote_hooks::check_prefix();
    let input = event("Bash", &json!({"command": "cat ~/.ssh/id_ed25519"}));
    let endings = [
        // An interpreter that is not there (127).
        "/nonexistent/bin/python3 -I -c x personal",
        // One that ends with 1, with 2, and one that is killed.
        "/bin/false",
        "/bin/sh -c \"exit 2\"",
        "/bin/sh -c \"kill -KILL \\$\\$\"",
        // One that ends with 0 and says nothing, or something else.
        "/bin/true",
        "/bin/echo allow",
        "/bin/echo {}",
    ];
    for shell in ["/bin/sh", "/bin/dash", "/bin/bash"] {
        if !shell_is_there(shell) {
            continue;
        }
        for ending in endings {
            let command = format!("{prefix}{ending}");
            let (output, took) = run_command(shell, &command, &[], None, &input);
            assert!(took < BOUND, "{shell} {ending}: {took:?}");
            asks(&output, "checker_failed");
        }
        // `none` is no decision.
        let (output, _) = run_command(shell, &format!("{prefix}/bin/echo none"), &[], None, &input);
        assert_eq!(told(&output), None);
    }
}
