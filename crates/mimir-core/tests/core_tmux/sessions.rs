//! A pane shows a session of tmux.

use super::*;

#[tokio::test]
async fn a_pane_in_a_session_shows_output_and_takes_input() {
    let Some(server) = Server::start() else {
        return;
    };
    let (core, events) = server.core();
    drain(events);
    let script = r#"stty -echo; printf ready; read line; printf ' got:%s.' "$line"; sleep 600"#;
    let pane = open(&core, "pane-1", script).await;
    screen_shows(&core, pane, "ready").await;

    let response = core
        .request(Request::Input {
            pane,
            bytes: b"hi\n".to_vec(),
        })
        .await;

    assert_eq!(response, Response::Done);
    assert_eq!(screen_shows(&core, pane, "got:hi.").await, "ready got:hi.");
    assert_eq!(sessions(&core).await, ["pane-1"]);
}

#[tokio::test]
async fn closing_the_pane_ends_the_session() {
    let Some(server) = Server::start() else {
        return;
    };
    let (core, events) = server.core();
    drain(events);
    let pane = open(&core, "pane-1", "printf ready; sleep 600").await;
    screen_shows(&core, pane, "ready").await;

    let response = timeout(PATIENCE, core.request(Request::ClosePane { pane }))
        .await
        .expect("closes in time");

    assert_eq!(response, Response::Done);
    assert_eq!(sessions(&core).await, Vec::<String>::new());
}

#[tokio::test]
async fn stopping_the_core_leaves_the_session_and_a_later_core_shows_it_again() {
    let Some(server) = Server::start() else {
        return;
    };
    let script =
        r#"stty -echo; printf 'before the stop'; read line; printf ' got:%s.' "$line"; sleep 600"#;
    let (core, events) = server.core();
    drain(events);
    let pane = open(&core, "pane-7", script).await;
    screen_shows(&core, pane, "before the stop").await;

    timeout(PATIENCE, core.stop()).await.expect("stops in time");

    let (core, events) = server.core();
    drain(events);
    assert_eq!(sessions(&core).await, ["pane-7"]);
    // The command is not started again: the session has its program.
    let pane = open(&core, "pane-7", "printf 'a second program'; sleep 600").await;
    let screen = screen_shows(&core, pane, "before the stop").await;
    assert!(!screen.contains("a second program"), "{screen:?}");
    core.request(Request::Input {
        pane,
        bytes: b"still here\n".to_vec(),
    })
    .await;
    screen_shows(&core, pane, "got:still here.").await;
}

#[tokio::test]
async fn a_query_of_a_program_in_a_session_gets_exactly_one_answer() {
    let Some(server) = Server::start() else {
        return;
    };
    let (core, events) = server.core();
    drain(events);
    // Asks for the cursor position, prints the six bytes of the answer and
    // then whatever else arrives within half a second. tmux is the terminal
    // of the program and answers; an answer of Mimir on top would follow.
    let script = "stty raw -echo; printf 'ab\\033[6n'; \
        first=$(head -c 6 | od -An -c | tr -d ' \\n'); stty min 0 time 5; \
        more=$(head -c 6 | od -An -c | tr -d ' \\n'); \
        printf ' first:%s more:[%s].' \"$first\" \"$more\"; sleep 600";
    let pane = open(&core, "pane-1", script).await;

    let screen = screen_shows(&core, pane, "more:[").await;

    assert!(screen.contains("first:033[1;3R more:[]."), "{screen:?}");
}

#[tokio::test]
async fn a_session_is_shown_by_one_pane_at_a_time() {
    let Some(server) = Server::start() else {
        return;
    };
    let (core, events) = server.core();
    drain(events);
    let pane = open(&core, "pane-1", "printf ready; sleep 600").await;
    screen_shows(&core, pane, "ready").await;

    let second = core.request(open_request("pane-1", "true")).await;

    assert!(is_error(&second, ErrorCode::Invalid), "{second:?}");
    // Once the pane is closed the name is free again.
    core.request(Request::ClosePane { pane }).await;
    let again = open(&core, "pane-1", "printf again; sleep 600").await;
    screen_shows(&core, again, "again").await;
}

#[tokio::test]
async fn a_session_name_that_tmux_would_misread_is_refused() {
    let Some(server) = Server::start() else {
        return;
    };
    let (core, events) = server.core();
    drain(events);

    for name in ["", "a b", "a:b", "a.b", "-x", "$(id)", "#{pane_id}"] {
        let response = core.request(open_request(name, "true")).await;
        assert!(
            is_error(&response, ErrorCode::Invalid),
            "{name:?}: {response:?}"
        );
    }
    assert_eq!(sessions(&core).await, Vec::<String>::new());
}

#[tokio::test]
async fn without_tmux_a_session_is_an_error_and_there_are_no_sessions() {
    let directory = tempfile::tempdir().unwrap();
    let (core, events) = Core::start(CoreOptions {
        tmux: TmuxServer {
            program: "/nonexistent/mimir-test-tmux".into(),
            socket: TmuxSocket::Path(directory.path().join("tmux.socket")),
        },
        ..CoreOptions::default()
    });
    drain(events);

    let response = core.request(open_request("pane-1", "true")).await;

    assert!(is_error(&response, ErrorCode::Spawn), "{response:?}");
    assert_eq!(sessions(&core).await, Vec::<String>::new());
    let panes = core.request(Request::ListPanes {}).await;
    assert_eq!(panes, Response::Panes { panes: Vec::new() });
}

#[tokio::test]
async fn a_server_that_was_never_started_has_no_sessions() {
    let Some(server) = Server::start() else {
        return;
    };
    let (core, events) = server.core();
    drain(events);

    assert_eq!(sessions(&core).await, Vec::<String>::new());
}

#[tokio::test]
async fn the_core_says_what_its_host_is_called_and_can_do() {
    let Some(server) = Server::start() else {
        return;
    };
    let (core, events) = server.core();
    drain(events);

    match core.request(Request::Host {}).await {
        Response::Host { name, capabilities } => {
            assert!(!name.trim().is_empty());
            assert!(
                capabilities.resume,
                "tmux is installed: sessions can be kept"
            );
            assert!(!capabilities.hooks && !capabilities.upload);
        }
        other => panic!("no host: {other:?}"),
    }
}
