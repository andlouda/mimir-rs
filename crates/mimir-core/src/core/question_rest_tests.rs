//! Whose rest ends a question of Mimir's hook or a doubt about one, and what a
//! key, a second process, a start and the settings of a host leave of it
//! (`docs/SPEC.md`, "Der Agent fragt gerade selbst etwas"; [`crate::core`],
//! `question_doubt`): findings L1 to L5 and L7 of the review of
//! `9d07e04f..0f95595d`.

use super::*;

/// Two Claude Code processes in one pane.
const FIRST: Option<u32> = Some(50);
const SECOND: Option<u32> = Some(60);

impl Setup {
    /// An event of the session that is kept, from this process.
    async fn process_says(&self, sender: Option<u32>, name: E, reason: Option<&str>) {
        let event = HookEvent {
            session_id: Some(SESSION.to_owned()),
            reason: reason.map(str::to_owned),
            ..HookEvent::named(name)
        };
        let told = Envelope::HookEvent {
            pane: self.pane,
            mark: mark(),
            event: event.neutral(),
            at_ms: hook_server::now_ms(),
            sender,
        };
        assert!(self.core.envelopes.send(told).await.is_ok());
    }
}

/// Finding L5: a client types `claude -p --resume <the same id> hi` in another
/// window of the session. That process names the same session, and its `Stop`
/// says that nothing runs on (seen with 2.1.358). The production change this
/// fails for: the rest of any process counting that names the kept session.
#[tokio::test]
async fn the_rest_of_another_process_with_the_same_session_ends_nothing() {
    let setup = Setup::new().await;
    setup.verdict(Verdict::NONE).await;
    setup.process_says(FIRST, E::SessionStart, None).await;
    setup.came_back().await;
    setup.hook(E::PreToolUse, Some("t1")).await;
    setup.user_enters().await;
    setup.process_says(FIRST, E::UserPromptSubmit, None).await;
    for name in [E::SessionStart, E::UserPromptSubmit] {
        setup.process_says(SECOND, name, None).await;
    }
    for sender in [SECOND, None] {
        setup.process_says(sender, E::Stop, Some("at_rest")).await;
        assert!(setup.is_the_users().await, "{sender:?}");
    }
    setup.process_says(FIRST, E::Stop, Some("at_rest")).await;
    assert!(!setup.is_the_users().await);
}

/// Finding L2: the user typed a line before the dialog was told. The production
/// change this fails for: a `Stop` that says "nothing runs" ending a question
/// while the core knows that its dialog is open.
#[tokio::test]
async fn rest_ends_nothing_while_a_dialog_is_known_to_be_open() {
    let setup = Setup::new().await;
    setup.works().await;
    setup.of_a_subagent("a1", E::SubagentStart, None).await;
    setup.of_a_subagent("a1", E::PreToolUse, Some("t1")).await;
    setup.hook_asked_about("t1").await;
    setup.user_prompts().await;
    setup.of_a_subagent("a1", E::PermissionRequest, None).await;
    setup.rests().await;
    assert!(setup.asking().await, "its dialog is open");
    setup.of_a_subagent("a1", E::SubagentStop, None).await;
    setup.rests().await;
    assert!(!setup.is_the_users().await, "the subagent is over");
}

/// Finding L3: a doubt from before the user's last prompt stands, a question
/// comes, and the session ends with it. The production change this fails for:
/// the question going into the older doubt with the older moment, so that the
/// prompt from before it is enough for the next rest.
#[tokio::test]
async fn a_question_that_becomes_a_doubt_keeps_its_own_moment() {
    const NEXT: &str = "9c1d7e2f-5a43-4f0e-9d2a-6c1e8f3b2a11";
    let setup = Setup::new().await;
    setup.works().await;
    setup.came_back().await;
    tokio::time::sleep(Duration::from_millis(5)).await;
    setup.user_prompts().await;
    setup.verdict(Verdict::ask("rm")).await;
    setup.hook(E::SessionEnd, None).await;
    setup.hook_of(NEXT, E::SessionStart, None).await;
    assert!(!setup.asking().await);
    setup.rests_in(NEXT).await;
    assert!(setup.is_the_users().await, "that prompt is older");
    setup.user_enters().await;
    setup.hook_of(NEXT, E::UserPromptSubmit, None).await;
    setup.rests_in(NEXT).await;
    assert!(!setup.is_the_users().await);
}

/// Finding L4: a call runs, or the pane came back, and then the checking is
/// taken out on that host. The dialog that stands there stands on. The
/// production change this fails for: the settings of this moment deciding about
/// what began before; or a pane that came back staying in doubt where nobody
/// ever saw a checking hook.
#[tokio::test]
async fn switching_the_checks_of_a_host_off_ends_no_doubt_that_stands() {
    for came_back in [false, true] {
        let setup = Setup::new().await;
        let there = host(true, Some(false));
        setup.on_host(Arc::clone(&there)).await;
        setup.remote_of(THERE, E::SessionStart, None, None).await;
        if came_back {
            setup.came_back().await;
        } else {
            setup
                .remote_of(THERE, E::PreToolUse, Some("t1"), None)
                .await;
        }
        assert!(setup.is_the_users().await);
        there.switch_check(false);
        assert!(!there.may_check());
        assert!(setup.is_the_users().await, "came back: {came_back}");
        let write = setup.takes_a_write_for(AgentProgram::ClaudeCode).await;
        assert!(!write, "came back: {came_back}");
        if came_back {
            setup.user_has_an_answer_there(THERE).await;
        } else {
            setup
                .remote_of(THERE, E::PostToolUse, Some("t1"), None)
                .await;
        }
        assert!(!setup.is_the_users().await, "came back: {came_back}");
        // What begins from here on is under no checking hook.
        setup
            .remote_of(THERE, E::PreToolUse, Some("t2"), None)
            .await;
        assert!(!setup.is_the_users().await);
    }
    // Nobody could say, and then the file of the host was read.
    let setup = Setup::new().await;
    let there = host(false, None);
    setup.on_host(Arc::clone(&there)).await;
    setup.came_back().await;
    assert!(setup.is_the_users().await);
    there.note_checks(&HostSettings {
        home: "/home/agent".to_owned(),
        claude_found: true,
        file: HostFile::Missing,
        backup: HostFile::Missing,
    });
    assert!(!setup.is_the_users().await, "no hook of Mimir's there");
}

/// The agent's call stands with the dialog of Mimir's hook.
async fn a_dialog(setup: &Setup) {
    setup.works().await;
    setup.hook(E::PreToolUse, Some("t1")).await;
    setup.hook_asked_about("t1").await;
    setup.hook(E::PermissionRequest, None).await;
}

/// Finding L7: "No" by its digit, which Claude Code tells of by no event, and
/// then the next prompt. The production change this fails for: the Enter of that
/// prompt being taken for the answer to the dialog that is gone, so that the
/// user has to send a second one; or the digit counting where it may not have
/// been the answer to every question that is open.
#[tokio::test]
async fn a_digit_may_have_answered_the_one_dialog_that_is_known() {
    let setup = Setup::new().await;
    a_dialog(&setup).await;
    setup.input(Stamp::now(InputSource::User), b"2").await;
    assert!(setup.asking().await, "a digit ends nothing by itself");
    setup.user_has_an_answer().await;
    assert!(!setup.is_the_users().await, "one prompt is enough");

    // The digit of a client, another dialog since, or a second one beside it.
    for what in ["client", "told since", "two"] {
        let setup = Setup::new().await;
        a_dialog(&setup).await;
        if what == "two" {
            setup.of_a_subagent("a1", E::SubagentStart, None).await;
            setup.of_a_subagent("a1", E::PreToolUse, Some("t2")).await;
            setup.of_a_subagent("a1", E::PermissionRequest, None).await;
        }
        let source = match what {
            "client" => InputSource::Client,
            _ => InputSource::User,
        };
        setup.input(Stamp::now(source), b"2").await;
        if what == "told since" {
            setup.hook(E::PermissionRequest, None).await;
        }
        setup.user_has_an_answer().await;
        assert!(setup.is_the_users().await, "{what}");
    }
}

/// Two dialogs of the agent itself: the digit answers the first, the Enter the
/// second, and a prompt the agent planned for itself comes behind it. The
/// production change this fails for: that Enter passing for the one of a prompt.
#[tokio::test]
async fn a_digit_says_nothing_of_the_second_dialog() {
    let setup = Setup::new().await;
    a_dialog(&setup).await;
    setup.hook(E::PreToolUse, Some("t2")).await;
    setup.hook(E::PermissionRequest, None).await;
    setup.input(Stamp::now(InputSource::User), b"2").await;
    setup.user_has_an_answer().await;
    assert!(setup.is_the_users().await);
}

/// The places of the hooks were looked at while a hook was heard, whose session
/// is over again. The production change this fails for: what was found without
/// it counting all the same.
#[tokio::test]
async fn a_hook_heard_during_the_look_keeps_the_doubt() {
    for heard_since in [false, true] {
        let setup = Setup::new().await;
        setup.came_back().await;
        if heard_since {
            setup.works().await;
            setup.hook(E::SessionEnd, None).await;
        }
        assert!(setup.is_the_users().await, "and the core has all of it");
        let told = Envelope::NoHookTells {
            pane: setup.pane,
            at: std::time::Instant::now(),
            heard: crate::core::hooks_here::Heard::default(),
        };
        assert!(setup.core.envelopes.send(told).await.is_ok());
        assert_eq!(setup.is_the_users().await, heard_since);
    }
}

/// Finding L1: no state of the hooks is kept once the session ended, and the
/// settings hold no hook (they were taken out). The production change this
/// fails for: "nothing is kept just now" passing for "never heard in this run".
#[tokio::test]
async fn an_enter_ends_no_doubt_in_a_pane_whose_hooks_were_heard() {
    for was_heard in [false, true] {
        let setup = Setup::with_settings("{}").await;
        if was_heard {
            setup.works().await;
            setup.hook(E::SessionEnd, None).await;
        }
        setup.came_back().await;
        setup.user_enters().await;
        for _ in 0..50 {
            if !setup.is_the_users().await {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(setup.is_the_users().await, was_heard);
    }
}

/// The same mistake in another place: a checking hook stands on the host that
/// nothing can be heard of, and then it is taken out. What it asked before
/// stands on. The production change this fails for: the doubt ending with its
/// cause; or a host without such a hook leaving one behind.
#[tokio::test]
async fn what_a_hook_asked_that_was_never_heard_outlives_its_entry() {
    for stands in [true, false] {
        let setup = Setup::new().await;
        let there = host(false, Some(stands));
        there.switch_hooks(false);
        setup.on_host(Arc::clone(&there)).await;
        assert_eq!(setup.is_the_users().await, stands);
        let write = setup.takes_a_write_for(AgentProgram::ClaudeCode).await;
        assert_eq!(write, !stands);
        there.note_checks(&HostSettings {
            home: "/home/agent".to_owned(),
            claude_found: true,
            file: HostFile::Missing,
            backup: HostFile::Missing,
        });
        assert!(!there.checks_unheard());
        assert_eq!(setup.is_the_users().await, stands);
        there.switch_hooks(true);
        if stands {
            setup.remote_of(THERE, E::SessionStart, None, None).await;
            setup.user_has_an_answer_there(THERE).await;
        }
        assert!(!setup.is_the_users().await, "the agent was at rest");
    }
}
