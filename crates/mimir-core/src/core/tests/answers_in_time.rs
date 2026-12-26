//! What a round and an input change of the state the hooks told, through a
//! core that runs: an answer of a host that is older than a question to the
//! user, and a key that no program took. (The rules alone are tested in
//! `hooks/bound_tests.rs`, `hooks/reconcile_tests.rs` and
//! `hooks/calls_tests.rs`.)

use super::*;

/// The time of the machine, as the core takes it for an event.
fn now() -> u64 {
    crate::hook_server::now_ms()
}

/// A round is asked for whose answer the machine gives late: with the
/// processes it saw when it was asked. Meanwhile Claude Code asks for a
/// permission; what the round then lists of the pane.
async fn listed_after_a_question_overtook_the_answer(
    core: &Core,
    pane: PaneId,
    machine: &Machine,
) -> Option<PaneAgent> {
    machine.late.store(true, Ordering::SeqCst);
    let (agent, ()) = tokio::join!(listed(core, pane), async {
        machine.asked.notified().await;
        // The events are younger than the question to the host.
        tokio::time::sleep(Duration::from_millis(20)).await;
        machine.claude_gone.store(false, Ordering::SeqCst);
        for name in [
            HookEventName::SessionStart,
            HookEventName::UserPromptSubmit,
            HookEventName::PermissionRequest,
        ] {
            hook_says_at(core, pane, name, now()).await;
        }
        machine.answer.notify_one();
    });
    machine.late.store(false, Ordering::SeqCst);
    agent
}

fn waits_for_the_permission(agent: Option<&PaneAgent>) -> bool {
    agent.is_some_and(|agent| {
        agent.from_hooks
            && agent.state == AgentState::Waiting
            && agent.waits_for == Some(WaitsFor::Permission)
    })
}

// Review finding AS2-3. Fails if `agents_found` forgets
// `answered_too_early`: the answer saw no agent, the hook state went, and
// the dialog that is open was shown by nobody.
#[tokio::test]
async fn an_answer_that_saw_no_agent_does_not_take_a_question_asked_since() {
    let (core, _events, pane, machine) = with_a_pane_in_a_session().await;
    machine.claude_gone.store(true, Ordering::SeqCst);
    assert_eq!(listed(&core, pane).await, None);

    let agent = listed_after_a_question_overtook_the_answer(&core, pane, &machine).await;

    assert!(waits_for_the_permission(agent.as_ref()), "{agent:?}");
    // And the next answer, which sees it, leaves it as it is.
    let agent = listed(&core, pane).await;
    assert!(waits_for_the_permission(agent.as_ref()), "{agent:?}");
}

// Review finding AS-1. Fails if `round_found` does not tell the hooks as
// they are now: the answer says what the session said when it was asked.
#[tokio::test]
async fn an_answer_from_before_a_question_does_not_hide_it() {
    let (core, _events, pane, machine) = with_a_pane_in_a_session().await;
    let agent = listed(&core, pane).await.expect("Claude Code runs");
    assert!(!agent.from_hooks, "{agent:?}");

    let agent = listed_after_a_question_overtook_the_answer(&core, pane, &machine).await;

    assert!(waits_for_the_permission(agent.as_ref()), "{agent:?}");
}

// Review finding AS-5. Fails if the wait ends when the key is sent and not
// when the pane has taken it: a pane that takes no input has answered
// nothing.
#[tokio::test]
async fn a_key_the_pane_did_not_take_answers_nothing() {
    let (core, _events, pane, machine) = with_a_pane_in_a_session().await;
    for name in [
        HookEventName::UserPromptSubmit,
        HookEventName::PermissionRequest,
    ] {
        hook_says_at(&core, pane, name, now()).await;
    }
    let enter = || Request::Input {
        pane,
        bytes: b"\r".to_vec(),
    };

    // The program of the pane has not begun: nothing reads.
    let refused = core.request(enter()).await;
    assert!(matches!(refused, Response::Error { .. }), "{refused:?}");
    // Whatever the refusal set off is behind this answer of the core.
    let agent = listed(&core, pane).await;
    assert!(waits_for_the_permission(agent.as_ref()), "{agent:?}");

    // It begins, and takes the key: the question is answered.
    let (program, _output) = crate::pty::Pty::spawn(
        crate::pty::PtyCommand::new("/bin/cat"),
        PtySize {
            columns: 80,
            rows: 24,
        },
    )
    .expect("a program");
    {
        let kept = machine.kept.lock().unwrap();
        assert!(kept[0].0.go_on(Backend::Pty(program)));
    }
    let in_time = async {
        while waits_for_the_permission(listed(&core, pane).await.as_ref()) {
            // Whoever types on after a refusal is held out until they pause
            // (`input_latch::QUIET`).
            tokio::time::sleep(crate::input_latch::QUIET + Duration::from_millis(100)).await;
            let _ = core.request(enter()).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(60), in_time)
        .await
        .expect("the key the pane took ends the wait");
}
