//! A checking hook that never spoke, and who it is that rests (`docs/SPEC.md`,
//! "Der Agent fragt gerade selbst etwas"; [`crate::core`], `checking_entries`,
//! `checked_calls`, `question_doubt`): findings M1, L1, L2, L5 and L6 of the
//! review of `0f95595d..bd596304`, and the question of a call that was held.

use super::rest::second;
use super::*;

/// One of two checking entries speaks.
fn one_of_two() -> Speaker {
    Speaker {
        entries: Some(2),
        ..speaker()
    }
}

/// Finding M1, way A, seen with Claude Code 2.1.358 on 1 January 2027: two
/// Mimirs are set up, and the program of one is gone. The shell around its hook
/// has Claude Code ask, and no line of it comes. The production change this
/// fails for: the dialog passing for the agent's own because the hook of the
/// other one said that it asks nothing.
#[tokio::test]
async fn a_dialog_belongs_to_the_user_while_an_entry_has_not_spoken() {
    for entries in [Some(2), None] {
        let by = Speaker {
            entries,
            ..speaker()
        };
        let setup = Setup::new().await;
        setup.works().await;
        setup.hook(E::PreToolUse, Some("t1")).await;
        setup.verdict_about(Some("t1"), Verdict::NONE).await;
        setup.hook_settled_by("t1", by).await;
        setup.hook(E::PermissionRequest, None).await;
        setup.enter_is_the_users("one has not spoken").await;
        setup.hook(E::PostToolUse, Some("t1")).await;
        assert_eq!(setup.front().await, claude(), "{entries:?}: it is over");
    }
    // Both spoke: it is the agent's own.
    let setup = Setup::new().await;
    setup.works().await;
    setup.hook(E::PreToolUse, Some("t1")).await;
    for _ in 0..2 {
        setup.verdict_about(Some("t1"), Verdict::NONE).await;
        setup.hook_settled_by("t1", one_of_two()).await;
    }
    setup.hook(E::PermissionRequest, None).await;
    assert_eq!(setup.front().await, claude());
}

/// Finding M1, way B, seen the same day: one entry, and its program is gone,
/// which is the one that reports as well. Claude Code asks about every call,
/// and nobody tells of anything. The production change this fails for: the core
/// not looking at the entries of the Claude Code in the pane.
#[tokio::test]
async fn a_checking_entry_without_its_program_leaves_every_enter_to_the_user() {
    let place = tempfile::tempdir().expect("a place");
    let home = place.path().join("home");
    std::fs::create_dir_all(home.join(".claude")).expect("a home");
    std::os::unix::fs::symlink("/bin/sleep", place.path().join("claude")).expect("an agent");
    let hook = place.path().join("mimir-hook");
    let entry = crate::claude_hooks::asking_check_command(&hook);
    let handler = serde_json::json!({"type": "command", "command": entry});
    let settings = serde_json::json!({"hooks": {"PreToolUse": [
        {"matcher": "Bash", "hooks": [handler]}
    ]}});
    std::fs::write(home.join(".claude/settings.json"), settings.to_string()).expect("settings");

    let setup = Setup::new().await;
    let script = format!(
        "cd '{0}'; HOME='{0}/home' ./claude 300 & exec cat",
        place.path().display()
    );
    let open = || async {
        let opened = setup.core.request(Request::OpenPane {
            command: Some(vec!["/bin/sh".into(), "-c".into(), script.clone()]),
            directory: None,
            session: None,
            columns: 80,
            rows: 24,
        });
        let Response::PaneOpened { pane } = opened.await else {
            panic!("no pane");
        };
        pane
    };
    let pane = open().await;
    let front_of = |pane| {
        let core = &setup.core;
        async move {
            let asked = Request::AgentInFront { pane };
            match core.request(asked).await {
                Response::AgentInFront { front } => front,
                other => panic!("no answer about the agent: {other:?}"),
            }
        }
    };
    let front = || front_of(pane);
    let becomes = |wanted: InFront| async move {
        for _ in 0..500 {
            if front().await == wanted {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        false
    };
    // The agent has to run before anything can be seen of it.
    assert!(becomes(InFront::Unknown).await, "its program is gone");
    std::fs::write(&hook, "#!/bin/sh\n").expect("a program");
    std::fs::set_permissions(&hook, Permissions::from_mode(0o644)).expect("its mode");
    assert_eq!(front().await, InFront::Unknown, "not to be run");
    // It is back, and what it asked before stands on: until the agent was at
    // rest after a prompt of the user's (the fake one never tells).
    std::fs::set_permissions(&hook, Permissions::from_mode(0o755)).expect("its mode");
    assert_eq!(
        front().await,
        InFront::Unknown,
        "a dialog outlives its return"
    );
    let _ = setup.core.request(Request::ClosePane { pane }).await;
    // An agent that began under the program as it is has no such dialog.
    tokio::time::sleep(Duration::from_millis(50)).await;
    let pane = open().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(front_of(pane).await, claude());
    let _ = setup.core.request(Request::ClosePane { pane }).await;
}

/// The program is back, or was exchanged, and nobody looked meanwhile. The
/// production change this fails for: the state of this moment deciding about a
/// dialog from before; or the doubt never ending, or coming again for the same
/// change once the agent was at rest.
#[tokio::test]
async fn what_a_silent_hook_asked_is_over_once_the_agent_was_at_rest() {
    let setup = Setup::new().await;
    setup.works().await;
    let changed = std::time::Instant::now();
    let silent = |ago: Duration| {
        let (reply, answer) = oneshot::channel();
        let told = Envelope::CheckerWasSilent {
            pane: setup.pane,
            ago,
            reply,
        };
        let core = &setup.core;
        async move {
            assert!(core.envelopes.send(told).await.is_ok());
            answer.await.expect("an answer")
        }
    };
    assert!(silent(changed.elapsed()).await);
    assert!(setup.is_the_users().await);
    setup.hook(E::Stop, None).await;
    assert!(setup.is_the_users().await, "no prompt of the user's");
    setup.user_has_an_answer().await;
    assert!(!setup.is_the_users().await);
    assert!(!silent(changed.elapsed()).await, "the same change");
    assert!(!setup.is_the_users().await);
    assert!(silent(Duration::ZERO).await, "it is away now");
    assert!(setup.is_the_users().await);
}

/// Finding L2: a start of Mimir with two dialogs, and a Claude Code that is
/// started again and again in another window says "prompt" within the five
/// seconds after the user's Enter, which answered the first dialog. The
/// production change this fails for: whoever says "prompt" first being taken
/// for the one that got the Enter.
#[tokio::test]
async fn a_prompt_counts_only_of_the_agent_that_got_the_enter() {
    let setup = Setup::new().await;
    setup.works().await;
    setup.came_back().await;
    setup.user_enters().await;
    setup
        .process_says(second(), E::UserPromptSubmit, None)
        .await;
    setup.process_says(second(), E::Stop, Some("at_rest")).await;
    assert!(setup.is_the_users().await, "the second dialog stands");
    // And one nobody can name is nobody's.
    setup.user_enters().await;
    setup.process_says(None, E::UserPromptSubmit, None).await;
    setup.process_says(None, E::Stop, Some("at_rest")).await;
    assert!(setup.is_the_users().await, "by nobody");
    setup.user_has_an_answer().await;
    assert!(!setup.is_the_users().await, "the agent in front");
}

/// Finding L3: the number of the process that took the prompt was given to
/// another one since. The production change this fails for: the number alone
/// being compared.
#[tokio::test]
async fn a_number_that_was_given_again_is_another_agent() {
    let setup = Setup::new().await;
    setup.works().await;
    setup.came_back().await;
    setup.user_enters().await;
    let earlier = agent().map(ProcessId::an_earlier_one);
    setup.process_says(earlier, E::UserPromptSubmit, None).await;
    setup.rests().await;
    assert!(setup.is_the_users().await);
    setup.user_has_an_answer().await;
    assert!(!setup.is_the_users().await);
}

/// Finding L5: the agent starts another Claude Code by its shell, which calls
/// `rm`. Its events are not the pane's, so nobody tells of the end of that
/// call. The production change this fails for: the call holding the pane after
/// that process is gone; or being dropped while it runs.
#[tokio::test]
async fn a_call_of_a_claude_code_that_is_gone_holds_nothing() {
    let setup = Setup::new().await;
    setup.works().await;
    setup.let_be("t1").await;
    let mut inner = std::process::Command::new("/bin/sleep")
        .arg("300")
        .spawn()
        .expect("a process");
    let about = About {
        call: Some("t9".to_owned()),
        by: Speaker {
            agent: ProcessId::of(inner.id()),
            entries: Some(1),
        },
    };
    setup.link().hook_asked(setup.pane, "rm", about).await;
    setup.hook(E::Stop, None).await;
    assert!(setup.is_the_users().await, "it may show a dialog");
    inner.kill().expect("ended");
    inner.wait().expect("gone");
    setup.hook(E::PostToolUse, Some("t1")).await;
    setup.hook(E::Stop, None).await;
    assert!(!setup.is_the_users().await);
}

/// Finding L6: a program in the pane says that the agent rests, after a prompt
/// of the user's and while the agent's own dialog stands. The production change
/// this fails for: the open dialog being asked about after that very event took
/// it out of the book.
#[tokio::test]
async fn a_rest_that_is_told_beside_the_agents_dialog_ends_nothing() {
    let setup = Setup::new().await;
    setup.works().await;
    setup.hook(E::PreToolUse, Some("t1")).await;
    setup.hook_asked_about("t1").await;
    setup.user_prompts().await;
    setup.hook(E::PermissionRequest, None).await;
    setup.rests().await;
    assert!(setup.is_the_users().await, "its dialog was open");
}

/// The core judged "ask", the hook had the call held, and it was answered in
/// the window: the hook then says that it asks nothing. The production change
/// this fails for: the pane going on to say that Mimir asks, and every Enter of
/// a client being put to the user until their next prompt; or that word ending
/// a question that was not held, or one another hook asks.
#[tokio::test]
async fn the_question_of_a_held_call_ends_with_the_last_word_of_its_hook() {
    for (held, another_asks) in [(true, false), (false, false), (true, true)] {
        let what = format!("held {held}, another asks {another_asks}");
        let setup = Setup::new().await;
        setup.works().await;
        setup.hook(E::PreToolUse, Some("t1")).await;
        setup.verdict_about(Some("t1"), Verdict::ask("rm")).await;
        if held {
            let link = setup.link();
            link.hook_holds(setup.pane, "t1".to_owned()).await;
        }
        setup.enter_is_the_users("while it is held").await;
        if another_asks {
            setup.hook_asked_about("t1").await;
        }
        setup.hook_settled("t1").await;
        let is_over = held && !another_asks;
        assert_eq!(setup.asking().await, !is_over, "{what}");
        assert_eq!(setup.is_the_users().await, !is_over, "{what}");
    }
}
