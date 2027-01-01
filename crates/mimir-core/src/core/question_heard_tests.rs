//! How the core hears of a question of Mimir's hook, and which dialog is the
//! agent's own (`docs/SPEC.md`, "Der Agent fragt gerade selbst etwas", "Woher
//! der Kern von der Frage weiß"): finding M1 of the review of
//! `d5067bfd..52146341`, and M1 and L6 of that of `w-sec2`.

use super::*;

/// Finding M1 of the review of `d5067bfd..52146341`: the hook asked where
/// the core's own verdict was "none" or the core never heard of the call (a
/// working directory that is none, a call too long, a core that was late,
/// another Mimir's pattern, the hook's own path), and the Enter of a client
/// was the yes. The production change this fails for: the core going by its
/// own verdict alone, or a "none" for that call or one beside it wiping what
/// the hook said last.
#[tokio::test]
async fn what_the_hook_says_it_asked_is_the_users_whatever_the_core_judged() {
    for cores_own in [None, Some(Verdict::NONE)] {
        let setup = Setup::new().await;
        setup.works().await;
        if let Some(verdict) = cores_own {
            setup.verdict(verdict).await;
        }
        setup.hook_asked("unreadable").await;
        setup.enter_is_the_users("before the dialog").await;
        setup.verdict(Verdict::NONE).await;
        setup.hook(E::PreToolUse, Some("t1")).await;
        setup.hook(E::PermissionRequest, Some("t1")).await;
        setup.enter_is_the_users("the dialog").await;
        setup.hook(E::PostToolUse, Some("t1")).await;
        assert_eq!(setup.front().await, claude(), "it is over");
    }
}

/// The same where even that word did not come: the hook died, was ended or
/// never reached the core, and the shell around it asked. The production
/// change this fails for: a dialog about a checked tool being taken for the
/// agent's own where Mimir's hook checks and no verdict stands for the call;
/// a verdict for a call that is over long ago counting for it; or a "none"
/// being used for two dialogs.
#[tokio::test]
async fn a_dialog_the_core_heard_no_verdict_for_is_the_users_where_the_hook_checks() {
    let setup = Setup::new().await;
    setup.works().await;
    // A call that was let be, and is over: Mimir's hook checks here.
    setup.verdict(Verdict::NONE).await;
    setup.hook(E::PreToolUse, Some("t1")).await;
    setup.hook(E::PostToolUse, Some("t1")).await;
    assert_eq!(setup.front().await, claude());
    // The next one asks, and nobody told the core of a verdict.
    setup.hook(E::PreToolUse, Some("t2")).await;
    setup.hook(E::PermissionRequest, Some("t2")).await;
    setup.enter_is_the_users("no verdict").await;
    setup.hook(E::PostToolUse, Some("t2")).await;
    assert_eq!(setup.front().await, claude(), "it is over");

    // One word of the hook is one dialog of the agent's own, not two.
    setup.let_be("t3").await;
    setup.hook(E::PermissionRequest, Some("t3")).await;
    assert_eq!(setup.front().await, claude(), "the agent's own");
    setup.hook(E::PreToolUse, Some("t4")).await;
    setup.hook(E::PermissionRequest, Some("t4")).await;
    setup
        .enter_is_the_users("a second dialog on one verdict")
        .await;
}

/// The owner's word holds where it can: what the agent asks of its own goes
/// on being answered by a client. The production change this fails for: the
/// rule above holding a dialog back that Mimir's hook cannot have caused: one
/// about a tool it is not asked about, one in a pane where it never checked
/// anything, or the notice that tells the same dialog a second time.
#[tokio::test]
async fn a_dialog_mimirs_hook_cannot_have_caused_stays_the_agents_own() {
    // A tool the hook is not asked about, where it checks.
    let setup = Setup::new().await;
    setup.works().await;
    setup.verdict(Verdict::NONE).await;
    setup.hook(E::PreToolUse, Some("t1")).await;
    setup.hook(E::PostToolUse, Some("t1")).await;
    setup
        .hook_about(SESSION, "WebFetch", E::PermissionRequest, Some("t2"))
        .await;
    assert_eq!(setup.front().await, claude(), "a tool that is not checked");

    // A pane whose agent has no checking hook of Mimir's.
    let setup = Setup::new().await;
    setup.works().await;
    setup.hook(E::PreToolUse, Some("t1")).await;
    setup.hook(E::PermissionRequest, Some("t1")).await;
    assert_eq!(setup.front().await, claude(), "no checking hook");

    // The notice of the dialog, behind the dialog itself.
    let setup = Setup::new().await;
    setup.works().await;
    setup.let_be("t1").await;
    setup.hook(E::PermissionRequest, Some("t1")).await;
    let notice = HookEvent {
        session_id: Some(SESSION.to_owned()),
        notification_type: Some("permission_prompt".to_owned()),
        ..HookEvent::named(E::Notification)
    };
    let told = Envelope::HookEvent {
        pane: setup.pane,
        mark: PaneMark::parse("0123456789abcdef0123456789abcdef").expect("a mark"),
        event: notice.neutral(),
        at_ms: 1,
        sender: agent(),
    };
    assert!(setup.core.envelopes.send(told).await.is_ok());
    assert_eq!(
        setup.front().await,
        claude(),
        "the notice of the same dialog"
    );
}

/// Finding M1 of the review of `w-sec2`: an agent that was started again in
/// its pane is of another session than the one the pane is known for, for
/// minutes. The production change this fails for: the look at a dialog nobody
/// told of coming after the events of another session were sorted out.
#[tokio::test]
async fn a_dialog_of_another_session_in_the_pane_is_looked_at_too() {
    let setup = Setup::new().await;
    setup.works().await;
    setup.verdict(Verdict::NONE).await;
    setup.hook(E::PreToolUse, Some("t1")).await;
    setup.hook(E::PostToolUse, Some("t1")).await;
    assert_eq!(setup.front().await, claude());
    let other = "9c1d7e2f-5a43-4f0e-9d2a-6c1e8f3b2a11";
    setup.hook_of(other, E::PreToolUse, Some("t2")).await;
    setup.hook_of(other, E::PermissionRequest, Some("t2")).await;
    setup.enter_is_the_users("another session").await;
}

/// Finding L6 of the review of `w-sec2`. The production change this fails
/// for: a notice being passed over where the line of its dialog was lost.
#[tokio::test]
async fn a_notice_that_is_the_first_word_of_a_dialog_counts_like_it() {
    let setup = Setup::new().await;
    setup.works().await;
    setup.verdict(Verdict::NONE).await;
    setup.hook(E::PreToolUse, Some("t1")).await;
    setup.hook(E::PostToolUse, Some("t1")).await;
    setup.hook(E::PreToolUse, Some("t2")).await;
    let notice = HookEvent {
        session_id: Some(SESSION.to_owned()),
        notification_type: Some("permission_prompt".to_owned()),
        ..HookEvent::named(E::Notification)
    };
    let told = Envelope::HookEvent {
        pane: setup.pane,
        mark: mark(),
        event: notice.neutral(),
        at_ms: 1,
        sender: agent(),
    };
    assert!(setup.core.envelopes.send(told).await.is_ok());
    setup.enter_is_the_users("the notice alone").await;
}
