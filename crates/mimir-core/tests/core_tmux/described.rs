//! What a session without a pane is described with.

use super::*;

// What runs in a session of this machine without a pane, and since when.

async fn described_without_pane(core: &Core) -> Vec<mimir_proto::SessionOnHost> {
    match core.request(Request::DescribeSessionsWithoutPane {}).await {
        Response::SessionsOnHostDescribed {
            connected: true,
            sessions,
        } => sessions,
        other => panic!("no description: {other:?}"),
    }
}

#[tokio::test]
async fn a_session_of_this_machine_without_a_pane_says_what_runs_in_it_and_since_when() {
    let Some(server) = Server::start() else {
        return;
    };
    // The user's own session on Mimir's server is never described.
    make_session(&server.socket(), "work");
    let (core, events) = server.core();
    drain(events);
    let shown = open(&core, "pane-1", "printf shown; sleep 600").await;
    let detached = open(&core, "pane-2", "printf detached; sleep 600").await;
    screen_shows(&core, shown, "shown").await;
    screen_shows(&core, detached, "detached").await;
    let response = timeout(
        PATIENCE,
        core.request(Request::DetachPane { pane: detached }),
    )
    .await
    .expect("detaches in time");
    assert_eq!(response, Response::Done);

    let described = described_without_pane(&core).await;

    // The session a pane shows is not without one.
    assert_eq!(described.len(), 1, "{described:?}");
    let one = &described[0];
    assert_eq!(one.session, "pane-2");
    assert_eq!(one.program.as_deref(), Some("sleep"));
    let age = one.age_seconds.expect("the age is told");
    assert!(age < 600, "{age}");
    // The names are the same as without a description.
    assert_eq!(without_pane(&core).await, ["pane-2"]);
}

#[tokio::test]
async fn when_a_session_was_made_tells_it_from_a_later_one_of_the_same_name() {
    let Some(server) = Server::start() else {
        return;
    };
    let (core, events) = server.core();
    drain(events);
    let pane = open(&core, "pane-1", "exec sleep 60").await;
    let first = made(&core, pane).await;
    assert_eq!(first.0.as_deref(), Some("pane-1"));
    assert!(first.1.is_some(), "tmux says when");
    timeout(PATIENCE, core.stop()).await.expect("stops in time");

    // Mimir starts again: the pane has another number, the session is the
    // same one.
    let (core, events) = server.core();
    drain(events);
    let pane = open(&core, "pane-1", "true").await;
    assert_eq!(made(&core, pane).await, first);
    timeout(PATIENCE, core.stop()).await.expect("stops in time");

    // The machine starts again: the name is the same, the session is not.
    // tmux counts in whole seconds.
    restart_the_machine(&server);
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let (core, events) = server.core();
    drain(events);
    let pane = open(&core, "pane-1", "exec sleep 60").await;
    let later = made(&core, pane).await;
    assert_eq!(later.0, first.0);
    assert!(later.1 > first.1, "{later:?} after {first:?}");

    // A pane that is not there has no session.
    assert!(matches!(
        core.request(Request::SessionMade { pane: PaneId(999) })
            .await,
        Response::Error { .. }
    ));
}

#[tokio::test]
async fn a_server_that_is_not_there_describes_no_session() {
    let Some(server) = Server::start() else {
        return;
    };
    let (core, events) = server.core();
    drain(events);

    assert_eq!(
        described_without_pane(&core).await,
        Vec::<mimir_proto::SessionOnHost>::new()
    );
}
