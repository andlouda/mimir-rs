//! What is reported about the agent of one pane.

use super::*;

#[tokio::test]
async fn the_agent_of_a_pane_is_reported_with_what_its_session_says() {
    let host = with_an_agent();
    let (core, pane) = core_with_a_pane(&host).await;

    let report = report_of(&core, pane)
        .await
        .expect("an agent runs in the pane");
    assert_eq!(report.kind, AgentKind::ClaudeCode);
    // The directory of the agent, not that of the shell above it.
    assert_eq!(report.directory.as_deref(), Some("/home/u/proj"));
    let session = report.session.expect("its session was found");
    assert_eq!(
        session.stamp,
        AgentStamp {
            file: SESSION.to_owned(),
            size: WORKING.len() as u64,
            modified_ms: 5_000,
        }
    );
    // It called a tool and has its result: it works on.
    assert_eq!(session.state, AgentState::Working);
    assert_eq!(session.damaged, 0);
    assert_eq!(session.turns.len(), 2);
    assert!(session.turns[0].from_user);
    assert_eq!(session.turns[0].time_ms, Some(1_789_466_400_000));
    match session.turns[0].parts.as_slice() {
        [AgentPart::Text { text }] => assert_eq!(text.as_str(), "find the bug"),
        other => panic!("{other:?}"),
    }
    assert!(!session.turns[1].from_user);
    match session.turns[1].parts.as_slice() {
        [AgentPart::Text { text }, AgentPart::Tool { name, on }] => {
            assert_eq!(text.as_str(), "Looking at `parser.rs`.");
            assert_eq!(name, "Bash");
            assert_eq!(on.as_str(), "cargo test");
        }
        other => panic!("{other:?}"),
    }
    core.stop().await;
}

#[tokio::test]
async fn a_pane_with_a_shell_and_nothing_else_has_no_agent() {
    let host = with_an_agent();
    // Another agent runs on the host (77), but not below this pane.
    host.set(|script| script.listing = "1 0 init\n40 1 -bash\n77 1 opencode\n".to_owned());
    let (core, pane) = core_with_a_pane(&host).await;
    assert_eq!(report_of(&core, pane).await, None);
    core.stop().await;
}

#[tokio::test]
async fn a_session_that_the_host_does_not_know_has_no_agent() {
    let host = with_an_agent();
    host.set(|script| script.sessions.clear());
    let (core, pane) = core_with_a_pane(&host).await;
    assert_eq!(report_of(&core, pane).await, None);
    core.stop().await;
}

#[tokio::test]
async fn who_knows_the_state_of_the_session_is_not_sent_it_again() {
    let host = with_an_agent();
    let (core, pane) = core_with_a_pane(&host).await;
    let stamp = report_of(&core, pane)
        .await
        .and_then(|report| report.session)
        .map(|session| session.stamp)
        .expect("a session");
    let read_before = host.read.load(Ordering::SeqCst);

    // The same state: nothing is read and nothing is sent.
    let again = agent_of(&core, pane, Some(stamp.clone())).await;
    assert_eq!(again, Response::AgentUnchanged);
    assert_eq!(host.read.load(Ordering::SeqCst), read_before);

    // The file has grown: it is read again.
    host.set(|script| {
        script.files.insert(
            names(&PROJECT),
            vec![file(SESSION, 6_000, WORKING.len() + 1)],
        );
    });
    match agent_of(&core, pane, Some(stamp)).await {
        Response::Agent {
            agent: Some(report),
        } => {
            assert_eq!(report.session.expect("a session").stamp.modified_ms, 6_000);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(host.read.load(Ordering::SeqCst), read_before + 1);

    // And once the agent is gone, a stamp does not keep it alive.
    host.set(|script| script.listing = "40 1 -bash\n".to_owned());
    let stamp = AgentStamp {
        file: SESSION.to_owned(),
        size: WORKING.len() as u64 + 1,
        modified_ms: 6_000,
    };
    assert_eq!(
        agent_of(&core, pane, Some(stamp)).await,
        Response::Agent { agent: None }
    );
    core.stop().await;
}

#[tokio::test]
async fn the_newest_session_of_the_directory_is_the_one_that_is_read() {
    let host = with_an_agent();
    let other = "11111111-2222-4333-8444-555555555555.jsonl";
    let answer = r#"{"type":"assistant","message":{"id":"m9","stop_reason":"end_turn","content":[{"type":"text","text":"Done."}]}}
"#;
    host.set(|script| {
        script.files.insert(
            names(&PROJECT),
            vec![
                file(SESSION, 5_000, WORKING.len()),
                file(other, 9_000, answer.len()),
                // Not sessions, whatever their time says: a subagent's
                // file, and a name that is no plain file name.
                file("agent-a1b2c3.jsonl", 99_000, 10),
                file("../../etc/x.jsonl", 99_000, 10),
            ],
        );
        let mut place = names(&PROJECT);
        place.push(other.to_owned());
        script.contents.insert(place, answer.as_bytes().to_vec());
    });
    let (core, pane) = core_with_a_pane(&host).await;
    let session = report_of(&core, pane)
        .await
        .and_then(|report| report.session)
        .expect("a session");
    assert_eq!(session.stamp.file, other);
    assert_eq!(session.state, AgentState::Done);
    core.stop().await;
}

#[tokio::test]
async fn an_agent_without_a_session_to_read_is_reported_without_one() {
    // No directory of sessions for where it works.
    let host = with_an_agent();
    host.set(|script| script.files.clear());
    let (core, pane) = core_with_a_pane(&host).await;
    let report = report_of(&core, pane).await.expect("the agent is there");
    assert_eq!(report.kind, AgentKind::ClaudeCode);
    assert_eq!(report.directory.as_deref(), Some("/home/u/proj"));
    assert_eq!(report.session, None);
    core.stop().await;

    // The host does not say where it works.
    let host = with_an_agent();
    host.set(|script| script.directories.clear());
    let (core, pane) = core_with_a_pane(&host).await;
    let report = report_of(&core, pane).await.expect("the agent is there");
    assert_eq!((report.directory, report.session), (None, None));
    core.stop().await;

    // The file went away between the listing and the reading.
    let host = with_an_agent();
    host.set(|script| script.contents.clear());
    let (core, pane) = core_with_a_pane(&host).await;
    let report = report_of(&core, pane).await.expect("the agent is there");
    assert_eq!(report.session, None);
    core.stop().await;

    // It works in a directory whose name is longer than a file name can
    // be: there is no place to look in.
    let host = with_an_agent();
    host.set(|script| {
        script
            .directories
            .insert(41, format!("/{}", "d".repeat(300)));
    });
    let (core, pane) = core_with_a_pane(&host).await;
    let report = report_of(&core, pane).await.expect("the agent is there");
    assert_eq!(report.session, None);
    assert_eq!(host.read.load(Ordering::SeqCst), 0);
    core.stop().await;
}

#[tokio::test]
async fn an_agent_whose_sessions_mimir_cannot_read_is_reported_without_one() {
    let host = with_an_agent();
    host.set(|script| {
        script.listing = "40 1 -bash\n41 40 opencode\n".to_owned();
    });
    let (core, pane) = core_with_a_pane(&host).await;
    let report = report_of(&core, pane).await.expect("the agent is there");
    assert_eq!(report.kind, AgentKind::OpenCode);
    assert_eq!(report.session, None);
    // Nothing of Claude Code's was read for it.
    assert_eq!(host.read.load(Ordering::SeqCst), 0);
    core.stop().await;
}

#[tokio::test]
async fn a_host_that_cannot_say_what_runs_on_it_is_an_answer_and_not_a_guess() {
    let host = with_an_agent();
    host.set(|script| script.cannot = true);
    let (core, pane) = core_with_a_pane(&host).await;
    match agent_of(&core, pane, None).await {
        Response::Error { code, .. } => assert_eq!(code, ErrorCode::Unavailable),
        other => panic!("{other:?}"),
    }
    core.stop().await;
}

#[tokio::test]
async fn a_pane_that_is_not_there_has_no_agent_to_ask_for() {
    let host = with_an_agent();
    let (core, pane) = core_with_a_pane(&host).await;
    match agent_of(&core, PaneId(pane.0 + 100), None).await {
        Response::Error { code, .. } => assert_eq!(code, ErrorCode::UnknownPane),
        other => panic!("{other:?}"),
    }
    core.stop().await;
}

#[tokio::test]
async fn a_damaged_session_is_read_as_far_as_it_goes_and_says_how_much_is_damaged() {
    let host = with_an_agent();
    let damaged = format!("not json\n{WORKING}{{\"type\":\"user\",\"message\":\n");
    host.set(|script| {
        script
            .files
            .insert(names(&PROJECT), vec![file(SESSION, 7_000, damaged.len())]);
        let mut place = names(&PROJECT);
        place.push(SESSION.to_owned());
        script.contents.insert(place, damaged.clone().into_bytes());
    });
    let (core, pane) = core_with_a_pane(&host).await;
    let session = report_of(&core, pane)
        .await
        .and_then(|report| report.session)
        .expect("a session");
    assert_eq!(session.turns.len(), 2);
    assert_eq!(session.damaged, 2);
    core.stop().await;
}

#[tokio::test]
async fn nothing_of_a_session_shows_when_an_answer_is_printed() {
    let host = with_an_agent();
    let (core, pane) = core_with_a_pane(&host).await;
    let printed = format!("{:?}", agent_of(&core, pane, None).await);
    for said in ["find the bug", "parser.rs", "cargo test"] {
        assert!(!printed.contains(said), "{said} in {printed}");
    }
    // What it is made of is still to be seen: the kind, the file, the
    // state.
    assert!(printed.contains("ClaudeCode"), "{printed}");
    assert!(printed.contains(SESSION), "{printed}");
    core.stop().await;
}

#[tokio::test]
async fn a_pane_without_a_session_is_asked_about_by_the_program_the_core_started() {
    // A program of the test that is called like the agent, as the program
    // of the pane itself, in a directory of the test. The processes and
    // where they work are the real ones of this machine; the session file
    // is the script's.
    let place = tempfile::tempdir().unwrap();
    let directory = std::fs::canonicalize(place.path()).unwrap();
    let program = directory.join("claude");
    std::fs::write(&program, format!("{WATCHDOG}sleep 600\n")).unwrap();
    let project = mimir_agents::project_directory_name(directory.to_str().unwrap());

    let host = Scripted::new();
    host.set(|script| {
        script.of_this_machine = true;
        let place = names(&[".claude", "projects", &project]);
        script
            .files
            .insert(place.clone(), vec![file(SESSION, 5_000, WORKING.len())]);
        let mut session = place;
        session.push(SESSION.to_owned());
        script.contents.insert(session, WORKING.as_bytes().to_vec());
    });
    let options = CoreOptions {
        shell: "/bin/sh".into(),
        ..CoreOptions::default()
    };
    let (core, mut events) = Core::start_on(options, host.clone());
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    let opened = core
        .request(Request::OpenPane {
            // Through the shell by name, not by running the file itself: a
            // file that was just written cannot always be run at once.
            command: Some(vec!["/bin/sh".into(), program.to_str().unwrap().to_owned()]),
            directory: Some(directory.to_str().unwrap().to_owned()),
            session: None,
            columns: 80,
            rows: 24,
        })
        .await;
    let Response::PaneOpened { pane } = opened else {
        panic!("no pane: {opened:?}");
    };

    // The program is there a moment after it was started.
    let mut report = None;
    for _ in 0..100 {
        report = report_of(&core, pane).await;
        if report.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let report = report.expect("the program of the pane is found as the agent");
    assert_eq!(report.kind, AgentKind::ClaudeCode);
    assert_eq!(report.directory.as_deref(), directory.to_str());
    assert_eq!(
        report.session.map(|session| session.stamp.file),
        Some(SESSION.to_owned())
    );
    // The question about all panes finds it the same way.
    assert_eq!(
        agents_of(&core).await,
        [PaneAgent {
            pane,
            kind: AgentKind::ClaudeCode,
            directory: directory.to_str().map(str::to_owned),
            state: AgentState::Working,
            running: None,
            from_hooks: false,
            subagents: 0,
            waits_for: None,
        }]
    );

    // Once the pane is closed there is nothing to ask about.
    core.request(Request::ClosePane { pane }).await;
    match agent_of(&core, pane, None).await {
        Response::Error { code, .. } => assert_eq!(code, ErrorCode::UnknownPane),
        other => panic!("{other:?}"),
    }
    assert_eq!(agents_of(&core).await, Vec::<PaneAgent>::new());
    core.stop().await;
}
