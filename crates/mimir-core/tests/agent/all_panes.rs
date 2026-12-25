//! The agents of all panes in one answer, and the rounds behind it.

use super::*;

/// Another session file than [`SESSION`].
const OTHER: &str = "11111111-2222-4333-8444-555555555555.jsonl";

/// The agent asked the user something and has no answer yet.
const WAITING: &str = r#"{"type":"user","timestamp":"2026-09-15T11:00:00Z","message":{"role":"user","content":"paint the fence"}}
{"type":"assistant","timestamp":"2026-09-15T11:00:05Z","message":{"id":"m2","stop_reason":"tool_use","content":[{"type":"tool_use","id":"t2","name":"AskUserQuestion","input":{"questions":[{"question":"Which colour is it to be?"}]}}]}}
"#;

/// The agent closed its answer: the next prompt is up to the user.
const DONE: &str = r#"{"type":"user","timestamp":"2026-09-15T12:00:00Z","message":{"role":"user","content":"say when you are through"}}
{"type":"assistant","timestamp":"2026-09-15T12:00:05Z","message":{"id":"m3","stop_reason":"end_turn","content":[{"type":"text","text":"All of it is through."}]}}
"#;

/// A host with six sessions, each with a shell in it:
///
/// - `pane-1`: Claude Code in `/home/u/proj`, in the middle of its work;
/// - `pane-2`: the shell and nothing else;
/// - `pane-3`: Claude Code in `/home/u/ask`, which asked the user something;
/// - `pane-4`: Claude Code in `/home/u/done`, which closed its answer;
/// - `pane-5`: OpenCode in `/home/u/open`, whose sessions Mimir cannot read;
/// - `pane-6`: Claude Code in `/home/u/new`, which has written no session.
fn with_many_agents() -> Arc<Scripted> {
    let host = Scripted::new();
    host.set(|script| {
        script.listing = "1 0 init\n".to_owned();
        for (number, shell) in [(1, 40), (2, 50), (3, 60), (4, 70), (5, 80), (6, 90)] {
            script.shell(&format!("pane-{number}"), shell);
        }
        script.program(40, "claude", "proj");
        // Started the way the package of Claude Code starts it.
        let packaged = "node /usr/lib/node_modules/@anthropic-ai/claude-code/cli.js";
        script.program(60, packaged, "ask");
        script.program(70, "claude --continue", "done");
        script.program(80, "opencode", "open");
        script.program(90, "claude", "new");
        script.session("proj", SESSION, WORKING, 5_000);
        script.session("ask", SESSION, WAITING, 6_000);
        script.session("done", SESSION, DONE, 7_000);
        // A session of Claude Code where OpenCode works is not OpenCode's.
        script.session("open", SESSION, WORKING, 8_000);
    });
    host
}

/// A core on the host of a test, without a pane. Nobody reads its events.
fn core_on(host: &Arc<Scripted>, options: CoreOptions) -> Core {
    let (core, mut events) = Core::start_on(options, host.clone());
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    core
}

/// The panes with an agent and what each agent does.
async fn states_of(core: &Core) -> Vec<(PaneId, AgentState)> {
    let agents = agents_of(core).await;
    agents
        .into_iter()
        .map(|agent| (agent.pane, agent.state))
        .collect()
}

/// The panes with an agent.
async fn panes_with_an_agent(core: &Core) -> Vec<PaneId> {
    let agents = agents_of(core).await;
    agents.into_iter().map(|agent| agent.pane).collect()
}

#[tokio::test]
async fn the_agents_of_all_panes_are_listed_in_order_each_with_what_it_does() {
    let host = with_many_agents();
    let core = core_on(&host, options());
    let mut panes = Vec::new();
    for number in 1..=6 {
        panes.push(pane_in(&core, &format!("pane-{number}")).await);
    }

    let agents = agents_of(&core).await;

    let agent = |number: usize, kind: AgentKind, project: &str, state: AgentState| PaneAgent {
        pane: panes[number - 1],
        kind,
        directory: Some(format!("/home/u/{project}")),
        state,
        running: None,
        from_hooks: false,
        subagents: 0,
        waits_for: None,
    };
    // Exactly the panes with an agent, in the order of their numbers. The
    // pane with nothing but a shell is not among them.
    assert_eq!(
        agents,
        [
            agent(1, AgentKind::ClaudeCode, "proj", AgentState::Working),
            agent(3, AgentKind::ClaudeCode, "ask", AgentState::Waiting),
            agent(4, AgentKind::ClaudeCode, "done", AgentState::Done),
            // An agent without a session Mimir can read is there all the
            // same; what it does is not known.
            agent(5, AgentKind::OpenCode, "open", AgentState::Unknown),
            agent(6, AgentKind::ClaudeCode, "new", AgentState::Unknown),
        ]
    );
    // Each of the three sessions was read once, and nothing was read for
    // the agent whose sessions are no files.
    assert_eq!(count(&host.read), 3);
    assert_eq!(count(&host.asked.list_files), 4);
    assert_eq!(count(&host.asked.working_directory), 5);
    core.stop().await;
}

#[tokio::test]
async fn a_round_lists_the_processes_of_a_host_once_however_many_panes_it_has() {
    let host = with_many_agents();
    let core = core_on(&host, options());

    // Without a pane there is nothing to ask a host.
    assert_eq!(agents_of(&core).await, Vec::<PaneAgent>::new());
    assert_eq!(count(&host.asked.processes), 0);
    assert_eq!(count(&host.asked.first_process), 0);

    pane_in(&core, "pane-1").await;
    assert_eq!(agents_of(&core).await.len(), 1);
    assert_eq!(count(&host.asked.processes), 1);
    assert_eq!(count(&host.asked.first_process), 1);

    // Five more panes: one more listing for the round, not five. Only the
    // first process is asked for pane by pane.
    for number in 2..=6 {
        pane_in(&core, &format!("pane-{number}")).await;
    }
    assert_eq!(agents_of(&core).await.len(), 5);
    assert_eq!(count(&host.asked.processes), 2);
    assert_eq!(count(&host.asked.first_process), 1 + 6);
    core.stop().await;
}

#[tokio::test]
async fn panes_whose_sessions_the_host_does_not_know_cost_no_listing() {
    let host = with_many_agents();
    host.set(|script| script.sessions.clear());
    let core = core_on(&host, options());
    pane_in(&core, "pane-1").await;
    pane_in(&core, "pane-3").await;

    // No pane has a first process to look below.
    assert_eq!(agents_of(&core).await, Vec::<PaneAgent>::new());
    assert_eq!(count(&host.asked.first_process), 2);
    assert_eq!(count(&host.asked.processes), 0);
    core.stop().await;
}

#[tokio::test]
async fn the_end_of_a_session_is_read_once_and_again_only_when_the_file_has_changed() {
    let host = with_an_agent();
    let (core, pane) = core_with_a_pane(&host).await;

    assert_eq!(states_of(&core).await, [(pane, AgentState::Working)]);
    assert_eq!(count(&host.read), 1);

    // The file is as it was: the directory is listed again, the file is
    // not read again, and the state is the one that was found.
    for _ in 0..3 {
        assert_eq!(states_of(&core).await, [(pane, AgentState::Working)]);
    }
    assert_eq!(count(&host.read), 1);
    assert_eq!(count(&host.asked.list_files), 4);

    // The agent closed its answer: the file is another, it is read, and
    // the state follows it.
    host.set(|script| script.session("proj", SESSION, DONE, 6_000));
    assert_eq!(states_of(&core).await, [(pane, AgentState::Done)]);
    assert_eq!(count(&host.read), 2);
    assert_eq!(states_of(&core).await, [(pane, AgentState::Done)]);
    assert_eq!(count(&host.read), 2);

    // Written again with the same length: the time alone says that it
    // changed.
    host.set(|script| script.session("proj", SESSION, DONE, 6_001));
    assert_eq!(states_of(&core).await, [(pane, AgentState::Done)]);
    assert_eq!(count(&host.read), 3);
    core.stop().await;
}

#[tokio::test]
async fn what_is_remembered_of_a_session_goes_when_another_file_is_the_newest() {
    let host = with_an_agent();
    let (core, pane) = core_with_a_pane(&host).await;
    assert_eq!(states_of(&core).await, [(pane, AgentState::Working)]);
    assert_eq!(count(&host.read), 1);

    // A newer session in the same directory: that one is the agent's now.
    host.set(|script| script.session("proj", OTHER, WAITING, 9_000));
    assert_eq!(states_of(&core).await, [(pane, AgentState::Waiting)]);
    assert_eq!(count(&host.read), 2);
    assert_eq!(states_of(&core).await, [(pane, AgentState::Waiting)]);
    assert_eq!(count(&host.read), 2);

    // The other one turns out to be the older: the first session is the
    // newest again, exactly as it was when it was read. It is read anew:
    // one file is remembered for a pane, not every file that ever was its
    // session.
    host.set(|script| script.session("proj", OTHER, WAITING, 1_000));
    assert_eq!(states_of(&core).await, [(pane, AgentState::Working)]);
    assert_eq!(count(&host.read), 3);
    core.stop().await;
}

#[tokio::test]
async fn an_agent_that_ended_is_gone_at_the_next_round_and_nothing_of_it_is_remembered() {
    let host = with_an_agent();
    let (core, pane) = core_with_a_pane(&host).await;
    assert_eq!(states_of(&core).await, [(pane, AgentState::Working)]);
    assert_eq!(count(&host.read), 1);

    // The agent ends; the shell it was started from stays.
    host.set(|script| script.listing = "1 0 init\n40 1 -bash\n".to_owned());
    assert_eq!(agents_of(&core).await, Vec::<PaneAgent>::new());

    // An agent is started in the pane again. Its session file is as the
    // one before left it, and it is read all the same: what was known of
    // the agent that ended went with it.
    host.set(|script| script.listing = "1 0 init\n40 1 -bash\n41 40 claude\n".to_owned());
    assert_eq!(states_of(&core).await, [(pane, AgentState::Working)]);
    assert_eq!(count(&host.read), 2);
    core.stop().await;
}

#[tokio::test]
async fn a_pane_that_is_closed_is_not_listed_even_by_a_round_that_was_under_way() {
    let host = with_many_agents();
    let core = core_on(&host, options());
    let works = pane_in(&core, "pane-1").await;
    let asks = pane_in(&core, "pane-3").await;
    assert_eq!(panes_with_an_agent(&core).await, [works, asks]);

    // Closed between two rounds. (For the host of the test the session is
    // still there: the core alone knows that its pane is not.)
    let closed = core.request(Request::ClosePane { pane: works }).await;
    assert_eq!(closed, Response::Done);
    assert_eq!(panes_with_an_agent(&core).await, [asks]);

    // Closed while a round asks the host about it: the round finds the
    // agent, and the core does not pass on what was found for a pane that
    // is gone.
    host.set(|script| script.slow = Some(Duration::from_millis(200)));
    let round = core.send(Request::Agents {});
    let closed = core.send(Request::ClosePane { pane: asks });
    assert_eq!(closed.await, Response::Done);
    assert_eq!(round.await, Response::Agents { agents: Vec::new() });
    core.stop().await;
}

#[tokio::test]
async fn a_host_that_cannot_say_what_runs_on_it_leaves_its_panes_out_of_the_list() {
    for way in ["not supported", "not connected", "failed"] {
        let host = with_an_agent();
        host.set(|script| match way {
            "not supported" => script.cannot = true,
            "not connected" => script.not_connected = true,
            _ => script.failing = true,
        });
        let (core, pane) = core_with_a_pane(&host).await;

        // An answer without the panes of that host, not a failure of the
        // whole question, and nothing of a session was looked at.
        let answer = core.request(Request::Agents {}).await;
        assert_eq!(answer, Response::Agents { agents: Vec::new() }, "{way}");
        assert_eq!(count(&host.asked.list_files), 0, "{way}");
        assert_eq!(count(&host.read), 0, "{way}");

        // Once the host answers again, its panes are back.
        host.set(|script| {
            script.cannot = false;
            script.not_connected = false;
            script.failing = false;
        });
        assert_eq!(agents_of(&core).await, [in_proj(pane, AgentState::Working)]);
        core.stop().await;
    }
}

#[tokio::test]
async fn an_agent_whose_session_the_host_cannot_read_is_listed_with_an_unknown_state() {
    let host = with_an_agent();
    host.set(|script| script.no_files = true);
    let (core, pane) = core_with_a_pane(&host).await;

    // The agent runs, and the list says so; what it does is not known.
    assert_eq!(agents_of(&core).await, [in_proj(pane, AgentState::Unknown)]);
    assert_eq!(agents_of(&core).await, [in_proj(pane, AgentState::Unknown)]);

    // Nothing was remembered of a session that could not be read.
    host.set(|script| script.no_files = false);
    assert_eq!(agents_of(&core).await, [in_proj(pane, AgentState::Working)]);
    assert_eq!(count(&host.read), 1);

    // The host does not tell where the agent works: no directory, and so
    // no session to look for.
    host.set(|script| script.directories.clear());
    let nowhere = PaneAgent {
        directory: None,
        ..in_proj(pane, AgentState::Unknown)
    };
    assert_eq!(agents_of(&core).await, [nowhere]);
    core.stop().await;
}

#[tokio::test]
async fn a_host_that_does_not_answer_in_time_is_left_out_and_holds_up_nothing_else() {
    let host = with_an_agent();
    // An hour for a listing: the test is over long before.
    host.set(|script| script.slow = Some(Duration::from_secs(3600)));
    let impatient = CoreOptions {
        agent_patience: Duration::from_millis(300),
        ..options()
    };
    let core = core_on(&host, impatient);
    let pane = pane_in(&core, "pane-1").await;

    let round = core.send(Request::Agents {});
    // While the host is silent the core answers everything else at once.
    let listed = timeout(PATIENCE, core.request(Request::ListPanes {})).await;
    let listed = listed.expect("the core is not held up");
    assert_eq!(listed, Response::Panes { panes: vec![pane] });
    // The round ends when the patience with the host does, without the
    // panes of that host.
    let answer = timeout(PATIENCE, round).await;
    let answer = answer.expect("the round does not wait for the host");
    assert_eq!(answer, Response::Agents { agents: Vec::new() });

    // The round that gave up is not in the way of the next one, and the
    // host is asked again as if nothing had been.
    host.set(|script| script.slow = None);
    let agents = timeout(PATIENCE, agents_of(&core)).await;
    let agents = agents.expect("a new round is answered");
    assert_eq!(agents, [in_proj(pane, AgentState::Working)]);
    core.stop().await;
}

#[tokio::test]
async fn who_asks_while_a_round_is_under_way_gets_the_answer_of_that_round() {
    let host = with_an_agent();
    host.set(|script| script.slow = Some(Duration::from_millis(200)));
    let (core, pane) = core_with_a_pane(&host).await;

    // Three ask at once.
    let first = core.send(Request::Agents {});
    let second = core.send(Request::Agents {});
    let third = core.send(Request::Agents {});
    let (first, second, third) = tokio::join!(first, second, third);

    let expected = Response::Agents {
        agents: vec![in_proj(pane, AgentState::Working)],
    };
    assert_eq!(first, expected);
    assert_eq!(second, expected);
    assert_eq!(third, expected);
    // One round answered the three: the host was asked once.
    assert_eq!(count(&host.asked.first_process), 1);
    assert_eq!(count(&host.asked.processes), 1);
    assert_eq!(count(&host.read), 1);

    // Who asks when that round is done starts one of its own.
    assert_eq!(core.request(Request::Agents {}).await, expected);
    assert_eq!(count(&host.asked.processes), 2);
    core.stop().await;
}

#[tokio::test]
async fn more_askers_than_one_round_answers_are_told_that_the_core_is_busy() {
    let host = with_an_agent();
    host.set(|script| script.slow = Some(Duration::from_millis(200)));
    let (core, pane) = core_with_a_pane(&host).await;

    // More than one round lets wait for it, fewer than the core takes in
    // at all. They are all queued before the core gets to the first.
    let asked: Vec<_> = (0..200).map(|_| core.send(Request::Agents {})).collect();
    let (mut answered, mut busy) = (0, 0);
    for response in asked {
        match response.await {
            Response::Agents { agents } => {
                assert_eq!(agents, [in_proj(pane, AgentState::Working)]);
                answered += 1;
            }
            Response::Error {
                code: ErrorCode::Busy,
                ..
            } => busy += 1,
            other => panic!("{other:?}"),
        }
    }
    assert!(answered > 1 && busy > 0, "{answered} answered, {busy} busy");
    assert_eq!(answered + busy, 200);
    // Whoever was answered was answered by the one round.
    assert_eq!(count(&host.asked.processes), 1);
    core.stop().await;
}

#[tokio::test]
async fn nothing_a_session_says_is_in_the_answer_about_all_panes() {
    let host = with_many_agents();
    let core = core_on(&host, options());
    for number in 1..=6 {
        pane_in(&core, &format!("pane-{number}")).await;
    }

    let answer = core.request(Request::Agents {}).await;

    // Neither printed nor as it travels: not what was typed to an agent,
    // not what it answered or ran, not the name of its session file.
    let printed = format!("{answer:?}");
    let sent = serde_json::to_string(&answer).unwrap();
    for said in [
        "find the bug",
        "parser.rs",
        "cargo test",
        "paint the fence",
        "Which colour",
        "through",
        SESSION,
    ] {
        assert!(!printed.contains(said), "{said} in {printed}");
        assert!(!sent.contains(said), "{said} in {sent}");
    }
    // What it is made of is to be seen: the kind, where the agent works,
    // what it does.
    for shown in ["ClaudeCode", "OpenCode", "/home/u/ask", "Waiting", "Done"] {
        assert!(printed.contains(shown), "{shown} not in {printed}");
    }

    // And there is no place in it for more: every agent is its pane, its
    // kind, where it works and one of four states.
    let sent: serde_json::Value = serde_json::from_str(&sent).unwrap();
    let agents = sent["agents"].as_array().expect("a list of agents");
    assert_eq!(agents.len(), 5);
    for agent in agents {
        let mut fields: Vec<&str> = agent
            .as_object()
            .expect("an object")
            .keys()
            .map(String::as_str)
            .collect();
        fields.sort_unstable();
        assert_eq!(fields, ["directory", "kind", "pane", "state"]);
        assert!(agent["pane"].is_u64(), "{agent}");
        let kind = agent["kind"].as_str().expect("a kind");
        assert!(["claude_code", "open_code"].contains(&kind), "{agent}");
        let state = agent["state"].as_str().expect("a state");
        let states = ["working", "waiting", "done", "unknown"];
        assert!(states.contains(&state), "{agent}");
    }
    core.stop().await;
}
