//! Sessions without a pane.

use super::*;

#[tokio::test]
async fn detaching_a_pane_leaves_its_session_running_and_listed() {
    let Some(server) = Server::start() else {
        return;
    };
    let (core, events) = server.core();
    drain(events);
    let script = r#"stty -echo; printf 'before the detach'; read line; printf ' got:%s.' "$line"; sleep 600"#;
    let pane = open(&core, "pane-3", script).await;
    screen_shows(&core, pane, "before the detach").await;

    let response = timeout(PATIENCE, core.request(Request::DetachPane { pane }))
        .await
        .expect("detaches in time");

    assert_eq!(response, Response::Done);
    // The pane is gone, the session is not.
    assert_eq!(panes(&core).await, Vec::<PaneId>::new());
    assert_eq!(sessions(&core).await, ["pane-3"]);
    // A pane for it later finds the program that ran on.
    let again = open(&core, "pane-3", "printf 'a second program'; sleep 600").await;
    let screen = screen_shows(&core, again, "before the detach").await;
    assert!(!screen.contains("a second program"), "{screen:?}");
    core.request(Request::Input {
        pane: again,
        bytes: b"still here\n".to_vec(),
    })
    .await;
    screen_shows(&core, again, "got:still here.").await;
}

#[tokio::test]
async fn a_pane_without_a_session_is_not_detached_and_stays() {
    let Some(server) = Server::start() else {
        return;
    };
    let (core, events) = server.core();
    drain(events);
    let opened = core
        .request(Request::OpenPane {
            command: Some(vec![
                "/bin/sh".into(),
                "-c".into(),
                format!("{WATCHDOG}printf ready; sleep 600"),
            ]),
            directory: None,
            session: None,
            columns: 80,
            rows: 24,
        })
        .await;
    let pane = match opened {
        Response::PaneOpened { pane } => pane,
        other => panic!("the pane did not open: {other:?}"),
    };
    screen_shows(&core, pane, "ready").await;

    let response = core.request(Request::DetachPane { pane }).await;

    // Its program would end with it: nothing is closed.
    assert!(is_error(&response, ErrorCode::Invalid), "{response:?}");
    assert_eq!(panes(&core).await, [pane]);
    screen_shows(&core, pane, "ready").await;
    // A pane that is not there is not there.
    let unknown = core
        .request(Request::DetachPane { pane: PaneId(999) })
        .await;
    assert!(is_error(&unknown, ErrorCode::UnknownPane), "{unknown:?}");
}

/// Whether the tmux server at this socket has a session of this name.
fn has_session(socket: &std::path::Path, name: &str) -> bool {
    std::process::Command::new("tmux")
        .arg("-S")
        .arg(socket)
        .args(["-f", "/dev/null", "has-session", "-t"])
        .arg(format!("={name}"))
        .env_remove("TMUX")
        .output()
        .is_ok_and(|output| output.status.success())
}

#[tokio::test]
async fn a_detached_session_is_listed_as_one_without_a_pane() {
    let Some(server) = Server::start() else {
        return;
    };
    let (core, events) = server.core();
    drain(events);
    let shown = open(&core, "pane-2", "printf shown; sleep 600").await;
    let detached = open(&core, "pane-3", "printf detached; sleep 600").await;
    screen_shows(&core, shown, "shown").await;
    screen_shows(&core, detached, "detached").await;
    // A session that a pane shows has a pane.
    assert_eq!(without_pane(&core).await, Vec::<String>::new());

    let response = timeout(
        PATIENCE,
        core.request(Request::DetachPane { pane: detached }),
    )
    .await
    .expect("detaches in time");

    assert_eq!(response, Response::Done);
    assert_eq!(without_pane(&core).await, ["pane-3"]);
    // A pane for it takes it off the list again.
    let again = open(&core, "pane-3", "true").await;
    screen_shows(&core, again, "detached").await;
    assert_eq!(without_pane(&core).await, Vec::<String>::new());
}

#[tokio::test]
async fn only_sessions_of_mimirs_making_on_its_own_server_are_listed() {
    let Some(server) = Server::start() else {
        return;
    };
    let Some(other) = Server::start() else {
        return;
    };
    // Sessions of the user's own naming on Mimir's server, a name that
    // only looks like Mimir's, and one of Mimir's naming on another server.
    make_session(&server.socket(), "work");
    make_session(&server.socket(), "pane-07");
    make_session(&server.socket(), "pane-5");
    make_session(&other.socket(), "pane-6");
    let (core, events) = server.core();
    drain(events);

    assert_eq!(without_pane(&core).await, ["pane-5"]);
    // The list of all sessions still has them all: it is the server's.
    assert_eq!(sessions(&core).await, ["pane-07", "pane-5", "work"]);
}

#[tokio::test]
async fn a_session_without_a_pane_is_ended_but_never_one_of_the_user_or_one_a_pane_shows() {
    let Some(server) = Server::start() else {
        return;
    };
    make_session(&server.socket(), "work");
    make_session(&server.socket(), "pane-4");
    let (core, events) = server.core();
    drain(events);
    let shown = open(&core, "pane-1", "printf shown; sleep 600").await;
    screen_shows(&core, shown, "shown").await;

    // The user's session is not Mimir's to end.
    let refused = core
        .request(Request::EndSession {
            session: "work".into(),
        })
        .await;
    assert!(is_error(&refused, ErrorCode::Invalid), "{refused:?}");
    assert!(has_session(&server.socket(), "work"));
    // A session a pane shows is ended by closing the pane.
    let refused = core
        .request(Request::EndSession {
            session: "pane-1".into(),
        })
        .await;
    assert!(is_error(&refused, ErrorCode::Invalid), "{refused:?}");
    assert!(has_session(&server.socket(), "pane-1"));
    screen_shows(&core, shown, "shown").await;

    let ended = timeout(
        PATIENCE,
        core.request(Request::EndSession {
            session: "pane-4".into(),
        }),
    )
    .await
    .expect("ends in time");

    assert_eq!(ended, Response::Done);
    assert!(!has_session(&server.socket(), "pane-4"));
    assert_eq!(without_pane(&core).await, Vec::<String>::new());
    assert_eq!(sessions(&core).await, ["pane-1", "work"]);
}
