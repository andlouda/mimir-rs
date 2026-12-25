//! The tiny rule of the scripts, held to the core form by form.

use super::*;

/// Every form in which the core refuses a command for naming SSH files or
/// Mimir's own directories (`tests/data/ssh_file_forms.json`, which
/// `tests/command.rs` holds the core to) is denied by the tiny rule of
/// both scripts while Mimir is away and outside a pane of Mimir, every form
/// it asks about for a hidden glob is asked about, and the forms that only
/// look alike are neither (finding H2 of the review of 22 December 2026:
/// globs, braces, quotes, backslashes and escapes went through offline;
/// finding P4 of the fifth review: names written in classes).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_form_the_core_refuses_is_denied_offline_and_no_other() {
    let forms: Value = serde_json::from_str(FORMS).unwrap();
    let section = |name: &str| -> Vec<String> {
        forms[name]
            .as_array()
            .unwrap()
            .iter()
            .map(|form| form.as_str().unwrap().to_owned())
            .collect()
    };
    let mut cases = Vec::new();
    for name in ["named", "globs", "hidden", "own"] {
        cases.extend(section(name).into_iter().map(|form| (form, Some("deny"))));
    }
    cases.extend(section("asked").into_iter().map(|form| (form, Some("ask"))));
    for name in ["not_globs", "not_own", "not_dot_globs"] {
        cases.extend(section(name).into_iter().map(|form| (form, None)));
    }
    // Named in two steps, or with a wildcard that is made to stand for
    // dotted names, the core asks by a rule of its own, and the scripts say
    // that they cannot decide (findings Q6 and Q12 of the sixth review).
    let in_steps = section("own_in_steps");
    let dot_globs = section("dot_globs");
    assert!(!in_steps.is_empty() && !dot_globs.is_empty());
    cases.extend(
        in_steps
            .iter()
            .chain(&dot_globs)
            .cloned()
            .map(|form| (form, Some("ask"))),
    );
    // The core judges them so: deny, ask by the rule of the hidden glob,
    // and neither.
    for (form, wanted) in &cases {
        let call = mimir_core::guard::Call {
            tool: "Bash",
            fields: vec![("command", form.clone())],
        };
        let verdict = mimir_core::guard::verdict(&call, &[]);
        assert_eq!(
            verdict.decision == Decision::Deny,
            *wanted == Some("deny"),
            "core: {form}"
        );
        let is_in_steps = in_steps.contains(form);
        assert_eq!(verdict.rule == "own_directory", is_in_steps, "core: {form}");
        let is_dot_glob = dot_globs.contains(form);
        assert_eq!(verdict.rule == "dot_globs", is_dot_glob, "core: {form}");
        assert_eq!(
            verdict.rule == "hidden_glob",
            *wanted == Some("ask") && !is_in_steps && !is_dot_glob,
            "core: {form}"
        );
    }
    let place = tempfile::tempdir().unwrap();
    let gone = place.path().join("gone.sock");
    for checker in checkers() {
        // A few at a time: each run starts an interpreter.
        for chunk in cases.chunks(4) {
            let mut runs = Vec::new();
            for (form, wanted) in chunk.iter().cloned() {
                for socket in [Some(gone.clone()), None] {
                    let running = checker.clone();
                    let input = event("Bash", &json!({ "command": form }));
                    runs.push((
                        form.clone(),
                        wanted,
                        socket.is_some(),
                        tokio::task::spawn_blocking(move || {
                            run_hook_for(
                                &running,
                                HostAgents::Autonomous,
                                socket.as_deref(),
                                &input,
                            )
                        }),
                    ));
                }
            }
            for (form, wanted, away, run) in runs {
                let (output, took) = run.await.unwrap();
                assert!(took < BOUND, "{form}: {took:?}");
                let said = told(&output);
                // On an autonomous host nothing but the tiny rule speaks
                // while Mimir is away.
                assert_eq!(
                    said.as_ref().map(|(decision, _)| decision.as_str()),
                    wanted,
                    "{:?} away={away}: {form}",
                    checker.kind
                );
                if wanted == Some("ask") {
                    let rule = if in_steps.contains(&form) || dot_globs.contains(&form) {
                        "mimir_unreachable"
                    } else {
                        "hidden_glob"
                    };
                    let (_, reason) = said.unwrap();
                    assert!(reason.contains(rule), "{form}: {reason}");
                }
            }
        }
    }
}

/// What the tiny rule cannot decide it does not pass while Mimir is away:
/// a variable or a command substitution in a command, or braces with too
/// many words, are asked on an autonomous host too, also outside a pane of
/// Mimir (since finding N3 of the fourth review the same as away).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_the_tiny_rule_cannot_decide_is_asked_while_mimir_is_away() {
    let place = tempfile::tempdir().unwrap();
    let gone = place.path().join("gone.sock");
    for checker in checkers() {
        for command in [
            "cat ~/$D/config",
            "cat \"$(printf x)\"/id",
            "cat `cat where`",
            "echo {a,b}{a,b}{a,b}{a,b}{a,b}{a,b}{a,b}",
        ] {
            for (socket, wanted) in [(Some(gone.clone()), Some("ask")), (None, Some("ask"))] {
                let running = checker.clone();
                let input = event("Bash", &json!({ "command": command }));
                let (output, _) = tokio::task::spawn_blocking(move || {
                    run_hook_for(&running, HostAgents::Autonomous, socket.as_deref(), &input)
                })
                .await
                .unwrap();
                assert_eq!(
                    told(&output).map(|(decision, _)| decision).as_deref(),
                    wanted,
                    "{:?} {command}",
                    checker.kind
                );
            }
        }
    }
}
