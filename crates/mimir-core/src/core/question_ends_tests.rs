//! What ends a question of Mimir's hook and a doubt about one, and what does
//! not (`docs/SPEC.md`, "Der Agent fragt gerade selbst etwas"; [`crate::core`],
//! `question_doubt`): findings M1 to M4 and L5 of the review of
//! `c481c9e0..9d07e04f`.

use super::*;

/// A settings file with these hooks of Mimir's.
fn settings(events: &[&str]) -> String {
    let entry = |event: &&str| {
        let command = match *event {
            "PreToolUse" => "/opt/mimir/mimir-hook check",
            _ => "/opt/mimir/mimir-hook",
        };
        format!(r#""{event}":[{{"hooks":[{{"type":"command","command":"{command}"}}]}}]"#)
    };
    let events: Vec<String> = events.iter().map(entry).collect();
    format!(r#"{{"hooks":{{{}}}}}"#, events.join(","))
}

/// Finding M1 of the review of `c481c9e0..9d07e04f`: two dialogs stand, Mimir
/// is started again, the user answers the first with Enter, and the next Enter
/// of a client is the yes to the second. That the core heard of no hook yet
/// says nothing right after a start: every pane is like that. The production
/// change this fails for: the Enter ending the doubt although a hook reports
/// here, or nobody can say; or a pane in which none does never getting out of
/// it (finding L1); or the Enter of a client counting there.
#[tokio::test]
async fn the_enter_alone_ends_a_doubt_only_where_the_settings_hold_no_reporting_hook() {
    let both = settings(&["PreToolUse", "UserPromptSubmit", "Stop"]);
    for (here, is_over) in [
        (Some(both.as_str()), false),
        (Some("no settings at all"), false),
        (None, false),
        (Some(settings(&["PreToolUse"]).as_str()), true),
        (Some("{}"), true),
    ] {
        for stamp in [Stamp::now(InputSource::User), Stamp::agreed()] {
            let setup = Setup::made(true, here).await;
            // It checks, which says nothing of whether it reports.
            setup.verdict(Verdict::NONE).await;
            setup.came_back().await;
            let client = Stamp::now(InputSource::Client);
            setup
                .input(client, b"\x05\x15tmux select-window -t 1\r")
                .await;
            assert!(setup.is_the_users().await, "{here:?}: a client's command");
            setup.input(stamp, b"\r").await;
            // The places of the hooks are looked at behind the Enter.
            for _ in 0..200 {
                if !is_over || !setup.is_the_users().await {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            assert_eq!(setup.is_the_users().await, !is_over, "{here:?}");
        }
    }
    // Until one was heard all the same.
    let setup = Setup::with_settings("{}").await;
    setup.works().await;
    setup.came_back().await;
    setup.user_enters().await;
    assert!(setup.is_the_users().await);
    setup.user_has_an_answer().await;
    assert!(!setup.is_the_users().await);
}

/// Finding M4: a run that could not bind the socket of the hooks. They find
/// nobody there and ask by their own rules. The production change this fails
/// for: nothing being in doubt where nothing can be heard.
#[tokio::test]
async fn a_run_without_the_socket_of_the_hooks_leaves_every_enter_to_the_user() {
    let setup = Setup::with(false).await;
    setup.enter_is_the_users("nobody hears the hooks").await;
    setup.user_has_an_answer().await;
    assert_eq!(setup.front().await, InFront::Unknown, "and nobody will");
}

/// A doubt is about the hook of Claude Code. The production change this fails
/// for: another agent that is proven in front being held for ever, for no hook
/// will tell that it is at rest; or not at all, before the user looked; or the
/// Enter that lets it go ending the doubt about Claude Code, which may sit in
/// another window of the same session.
#[tokio::test]
async fn a_doubt_holds_another_agent_until_the_user_entered() {
    let others = [AgentProgram::OpenCode, AgentProgram::Codex];
    for on_a_host in [false, true] {
        let setup = Setup::new().await;
        if on_a_host {
            setup.on_host(host(true, None)).await;
        }
        setup.came_back().await;
        for program in AgentProgram::ALL {
            assert!(!setup.takes_a_write_for(program).await, "{program:?}");
        }
        setup.user_enters().await;
        assert!(!setup.takes_a_write_for(AgentProgram::ClaudeCode).await);
        for program in others {
            assert!(setup.takes_a_write_for(program).await, "{program:?}");
        }
        // What came since is another matter.
        tokio::time::sleep(Duration::from_millis(5)).await;
        setup.came_back().await;
        for program in others {
            assert!(!setup.takes_a_write_for(program).await, "{program:?}");
        }
    }
    // Nor does a hook of this machine that is heard by nobody hold one.
    let setup = Setup::with(false).await;
    assert!(!setup.takes_a_write_for(AgentProgram::ClaudeCode).await);
    assert!(setup.takes_a_write_for(AgentProgram::Codex).await);
    // And a question the core knows of holds everybody.
    setup.verdict(Verdict::ask("rm")).await;
    assert!(!setup.takes_a_write_for(AgentProgram::Codex).await);
    // So does an open call, here and on a host.
    for on_a_host in [false, true] {
        let setup = Setup::new().await;
        setup.works().await;
        setup.verdict(Verdict::NONE).await;
        if on_a_host {
            setup.on_host(host(true, None)).await;
            setup
                .remote_of(THERE, E::PreToolUse, Some("t1"), None)
                .await;
        } else {
            setup.hook(E::PreToolUse, Some("t1")).await;
        }
        setup.user_enters().await;
        assert!(!setup.takes_a_write_for(AgentProgram::Codex).await);
    }
}

/// Finding M2: two subagents, two dialogs, on a host whose lines name nothing;
/// the user answers the first, its subagent is done, and Claude Code sends
/// itself a prompt. With names the same, and after a start of Mimir. The
/// production change this fails for: that prompt being the user's word, or the
/// answer to one dialog counting for both.
#[tokio::test]
async fn the_answer_to_one_of_two_dialogs_leaves_the_other_to_the_user() {
    for with_names in [false, true] {
        for after_a_start in [false, true] {
            let what = format!("names {with_names}, after a start {after_a_start}");
            let name = |name: &'static str| with_names.then_some(name);
            let session = if with_names { THERE } else { None };
            let setup = Setup::new().await;
            setup.on_host(host(true, None)).await;
            setup
                .remote_of(session, E::UserPromptSubmit, None, None)
                .await;
            for (agent, call) in [("a1", "t1"), ("a2", "t2")] {
                for (event, call) in [
                    (E::SubagentStart, None),
                    (E::PreToolUse, name(call)),
                    (E::PermissionRequest, None),
                ] {
                    setup.remote_of(session, event, call, name(agent)).await;
                }
            }
            setup.remote_of(session, E::Stop, None, None).await;
            if after_a_start {
                setup.forget_what_was_heard().await;
                setup.came_back().await;
            }
            assert!(setup.is_the_users().await, "{what}: both stand");
            setup.user_enters().await;
            setup
                .remote_of(session, E::SubagentStop, None, name("a1"))
                .await;
            setup
                .remote_of(session, E::UserPromptSubmit, None, None)
                .await;
            setup.remote_of(session, E::Stop, None, None).await;
            assert!(setup.is_the_users().await, "{what}: one stands");
            // The user types a prompt beside it, which goes in.
            setup.user_enters().await;
            setup
                .remote_of(session, E::UserPromptSubmit, None, None)
                .await;
            setup.remote_of(session, E::Stop, None, None).await;
            assert!(setup.is_the_users().await, "{what}: it stands on");
            // Answered as well: by name both calls are over then. Without, or
            // where nobody knows what stood there, the agent has to say that
            // it is idle.
            setup.user_enters().await;
            setup
                .remote_of(session, E::SubagentStop, None, name("a2"))
                .await;
            let is_known = with_names && !after_a_start;
            assert_eq!(setup.is_the_users().await, !is_known, "{what}: answered");
            setup.user_enters().await;
            setup
                .remote_of(session, E::UserPromptSubmit, None, None)
                .await;
            setup.idles_there(session).await;
            assert!(!setup.is_the_users().await, "{what}: over");
        }
    }
}

/// Finding M3: a client writes `/clear` while a subagent asks, and a hook of
/// the user's holds the two events of the session up until the dialog stands.
/// Or a program in the pane says that a session ended, naming none. The
/// production change this fails for: a session that begins or ends taking the
/// question with it; or that question never ending.
#[tokio::test]
async fn a_session_that_begins_or_ends_leaves_the_question_to_the_user() {
    const NEXT: &str = "9c1d7e2f-5a43-4f0e-9d2a-6c1e8f3b2a11";
    for forged in [false, true] {
        let setup = Setup::new().await;
        setup.works().await;
        setup.of_a_subagent("a1", E::SubagentStart, None).await;
        setup.verdict(Verdict::ask("rm")).await;
        setup.of_a_subagent("a1", E::PreToolUse, Some("t1")).await;
        setup.of_a_subagent("a1", E::PermissionRequest, None).await;
        if forged {
            setup.event(HookEvent::named(E::SessionEnd)).await;
            assert!(setup.is_the_users().await, "forged");
            // Nor does the call of another one, named by nobody it kept.
            setup.hook_of(NEXT, E::Stop, None).await;
            assert!(setup.is_the_users().await, "forged, and a turn behind it");
            continue;
        }
        setup.hook(E::SessionEnd, None).await;
        assert!(setup.is_the_users().await, "ended");
        setup.hook_of(NEXT, E::SessionStart, None).await;
        assert!(setup.is_the_users().await, "began");
        setup.user_enters().await;
        setup.hook_of(NEXT, E::UserPromptSubmit, None).await;
        setup.hook_of(NEXT, E::Stop, None).await;
        assert!(setup.is_the_users().await, "the subagent runs on");
        setup.rests_in(NEXT).await;
        assert!(!setup.is_the_users().await);
    }
}

/// The same with the question in no call the core knows, and with a session
/// that nobody had named before: a program below the agent can send such a
/// line. The production change this fails for: an event being asked whether it
/// is the kept session's after it took its place.
#[tokio::test]
async fn a_session_nobody_knew_speaks_for_no_question() {
    let other = "9c1d7e2f-5a43-4f0e-9d2a-6c1e8f3b2a11";
    let setup = Setup::new().await;
    setup.hook(E::SessionStart, None).await;
    setup.hook_asked("rm").await;
    setup.hook_of(other, E::Stop, None).await;
    assert!(setup.is_the_users().await);
    setup.hook_of(other, E::SessionStart, None).await;
    assert!(!setup.asking().await);
    assert!(setup.is_the_users().await, "a doubt in its place");
}

impl Setup {
    /// A round found the agent in this process.
    async fn round_finds(&self, process: u32) {
        let now = hook_server::now_ms();
        let agent = mimir_proto::PaneAgent {
            pane: self.pane,
            kind: mimir_proto::AgentKind::ClaudeCode,
            directory: None,
            state: mimir_proto::AgentState::Unknown,
            running: None,
            from_hooks: false,
            subagents: 0,
            waits_for: None,
        };
        let found = crate::agent::Round {
            found: vec![crate::agent::InPane {
                agent,
                remembered: None,
                seen: crate::hooks::bound::SeenAgent {
                    process,
                    alone: true,
                },
                asked_ms: now + 1,
            }],
            unanswered: Vec::new(),
            answered: vec![(self.pane, now + 1)],
            without_hand: Vec::new(),
        };
        let told = Envelope::AgentsFound(Some(found));
        assert!(self.core.envelopes.send(told).await.is_ok());
    }
}

/// A client can start a second agent in another window of the same session of
/// tmux, and the next round finds that one. The production change this fails
/// for: the open call of the first being forgotten with its process.
#[tokio::test]
async fn another_agent_found_in_the_pane_does_not_end_an_open_call() {
    let setup = Setup::new().await;
    setup.works().await;
    setup.verdict(Verdict::NONE).await;
    setup.round_finds(50).await;
    assert!(!setup.is_the_users().await);
    setup.hook(E::PreToolUse, Some("t1")).await;
    setup.round_finds(51).await;
    assert!(setup.is_the_users().await);
    setup.user_has_an_answer().await;
    assert!(!setup.is_the_users().await);
}

/// The production change this fails for: a program in the pane that says "at
/// rest" ending a question that came after the user's last prompt; or a hook
/// that was heard while the files were read not counting.
#[tokio::test]
async fn rest_ends_no_question_that_is_younger_than_the_prompt() {
    let setup = Setup::new().await;
    setup.works().await;
    // Only where something is held is an Enter kept.
    setup.came_back().await;
    setup.user_prompts().await;
    setup.hook(E::PreToolUse, Some("t1")).await;
    setup.hook_asked("rm").await;
    setup.rests().await;
    assert!(setup.asking().await);

    let setup = Setup::with_settings("{}").await;
    setup.works().await;
    setup.came_back().await;
    let told = Envelope::AnswerDelivered {
        pane: setup.pane,
        keys: mimir_agents::AnswerKeys::default(),
        is_the_users: true,
        enter: true,
    };
    assert!(setup.core.envelopes.send(told).await.is_ok());
    let told = Envelope::NoHookTells {
        pane: setup.pane,
        at: std::time::Instant::now(),
        heard: crate::core::hooks_here::Heard::default(),
    };
    assert!(setup.core.envelopes.send(told).await.is_ok());
    assert!(setup.is_the_users().await);
}

/// Finding L5 of the review of `c481c9e0..9d07e04f`. The production change this
/// fails for: a line with the mark of a pane here being nobody's, because the
/// program of that pane cannot be named just now.
#[tokio::test]
async fn a_line_that_names_a_pane_without_a_program_puts_that_pane_in_doubt() {
    let setup = Setup::new().await;
    let file = setup._place.path().join("mark");
    let script = format!("printf %s \"$MIMIR_PANE_MARK\" >'{}'", file.display());
    let opened = setup.core.request(Request::OpenPane {
        command: Some(vec!["/bin/sh".into(), "-c".into(), script]),
        directory: None,
        session: None,
        columns: 80,
        rows: 24,
    });
    let Response::PaneOpened { pane } = opened.await else {
        panic!("no pane");
    };
    let mut of = None;
    for _ in 0..500 {
        let (reply, answer) = oneshot::channel();
        let mark = PaneMark::parse(&read(&file));
        if let Some(mark) = mark {
            let asked = Envelope::HookCandidates { mark, reply };
            assert!(setup.core.envelopes.send(asked).await.is_ok());
            let candidates = answer.await.expect("an answer");
            if candidates.claimed == Some(pane) && candidates.panes.is_empty() {
                of = Some(read(&file));
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let mark = of.expect("the program of the pane has ended");
    setup.say(guard::settled_line(&mark, "t1")).await;
    let (reply, answer) = oneshot::channel();
    let asked = Envelope::IsTheUsers(pane, reply);
    assert!(setup.core.envelopes.send(asked).await.is_ok());
    assert!(answer.await.expect("an answer").0);
    assert!(!setup.is_the_users().await, "the pane beside it");
}

#[cfg(test)]
#[path = "question_rest_tests.rs"]
mod rest;

#[cfg(test)]
#[path = "question_two_hooks_tests.rs"]
mod two_hooks;
