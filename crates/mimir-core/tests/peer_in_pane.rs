//! A program that runs inside an isolated pane is no client: the look at
//! the process at the other end of a connection, as the program gives it
//! to the server of the control interface, against real panes
//! (`mimir_core::peer_lineage::LineageCheck`; `docs/SPEC.md`, "Isolation:
//! was über ein Terminal hinaus gilt", T10; finding IK-6 of the review).
//!
//! A pane of its own terminal, and one in a session of tmux (a real tmux
//! on a socket of its own in a temporary directory; without tmux on the
//! machine that part says so and does nothing). In each a child runs
//! inside the pane, and one beside it.
//!
//! Fails if `State::is_process_of_isolated_pane` answers "not inside" for a child
//! of the pane's shell, turns a program beside the pane away, or says
//! nothing to the window and the log.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mimir_core::audit::AuditLog;
use mimir_core::isolated_panes::pane_records::KIND;
use mimir_core::peer_lineage::{IsolationSeen, LineageCheck, PeerCheck, LOOKS_AT_ONCE};
use mimir_core::store::Store;
use mimir_core::{Core, CoreOptions, TmuxServer, TmuxSocket};
use mimir_proto::{Event, IsolatedHow, PaneId, ReadScope, Request, Response};
use tokio::sync::mpsc::Receiver;
use tokio::time::timeout;

const PATIENCE: Duration = Duration::from_secs(20);
/// Starts a child, says its number, and stays. Ends itself and the child
/// after ten minutes, in case a test run is interrupted.
const SCRIPT: &str = "(sleep 600; kill -HUP 0) >/dev/null 2>&1 & \
     sleep 500 & printf 'child:%s.\\n' \"$!\"; wait";

/// Takes the events so that the panes never wait for their client, and
/// keeps them, without the output.
fn kept(mut events: Receiver<Event>) -> Arc<Mutex<Vec<Event>>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let keeping = Arc::clone(&seen);
    tokio::spawn(async move {
        while let Some(event) = events.recv().await {
            if !matches!(event, Event::Output { .. }) {
                keeping.lock().unwrap().push(event);
            }
        }
    });
    seen
}

/// Opens a pane with the script, in a session if one is named, and gives
/// the number of the child that runs inside it.
async fn pane_with_a_child(core: &Core, session: Option<&str>) -> (PaneId, u32) {
    let request = Request::OpenPane {
        command: Some(vec!["/bin/sh".into(), "-c".into(), SCRIPT.into()]),
        directory: None,
        session: session.map(str::to_owned),
        columns: 80,
        rows: 24,
    };
    let pane = match timeout(PATIENCE, core.request(request)).await {
        Ok(Response::PaneOpened { pane }) => pane,
        other => panic!("the pane did not open: {other:?}"),
    };
    for _ in 0..400 {
        let read = Request::ReadPane {
            pane,
            scope: ReadScope::Screen,
            lines: None,
            since: None,
        };
        if let Response::PaneContent { text, .. } = core.request(read).await {
            let said = text
                .split("child:")
                .nth(1)
                .and_then(|rest| rest.split('.').next());
            if let Some(child) = said.and_then(|number| number.trim().parse().ok()) {
                return (pane, child);
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the pane never said the number of its child");
}

async fn isolation(core: &Core, pane: PaneId, isolated: bool) {
    let request = Request::SealRecord {
        pane,
        isolated,
        how: IsolatedHow::User,
    };
    assert_eq!(core.request(request).await, Response::Done);
}

/// Everything the log of a test holds, as text.
fn logged(directory: &Path) -> String {
    let mut all = String::new();
    for file in std::fs::read_dir(directory).unwrap() {
        let path = file.unwrap().path();
        if path.is_file() {
            all.push_str(&String::from_utf8_lossy(&std::fs::read(path).unwrap()));
        }
    }
    all
}

/// The whole look, for one pane of a core.
async fn looked_at(core: Core, events: Receiver<Event>, session: Option<&str>) {
    let seen_events = kept(events);
    let log_place = tempfile::tempdir().unwrap();
    let log = Arc::new(AuditLog::open(log_place.path()).expect("a log"));
    let seen = Arc::new(IsolationSeen::default());
    let check = LineageCheck::new(core.clone(), Arc::clone(&seen), log);
    let (pane, inside) = pane_with_a_child(&core, session).await;
    // A program beside the pane: a child of this test, as an agent in
    // another terminal would be.
    let mut beside = std::process::Command::new("sleep")
        .arg("500")
        .spawn()
        .expect("sleep starts");

    // Nothing is isolated: nobody is turned away, and nobody is asked.
    assert!(!check.turns_away(Some(inside)).await);

    isolation(&core, pane, true).await;
    seen.isolated();
    assert!(check.turns_away(Some(inside)).await, "inside the pane");
    assert!(
        !check.turns_away(Some(beside.id())).await,
        "beside the pane"
    );
    assert!(!check.turns_away(Some(std::process::id())).await);
    // A process the system does not name, and one that is not there.
    assert!(check.turns_away(None).await);
    assert!(check.turns_away(Some(0)).await);

    // The window was told of each, and the log has their lines; nothing
    // was said of the two that stayed.
    {
        let told: Vec<bool> = seen_events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|event| match event {
                Event::ClientTurnedAway { placed } => Some(*placed),
                _ => None,
            })
            .collect();
        // Once for each reason, however many came (finding M4 of the review
        // of 27 December 2026).
        assert_eq!(told, [true, false]);
    }
    let logged = logged(log_place.path());
    assert_eq!(
        logged.matches("peer_in_isolated_pane").count(),
        1,
        "{logged}"
    );
    assert_eq!(logged.matches("peer_not_placed").count(), 1, "{logged}");

    // Lifted: the program inside is a client like any other again.
    isolation(&core, pane, false).await;
    assert!(!check.turns_away(Some(inside)).await);

    let _ = beside.kill();
    let _ = beside.wait();
    let closed = timeout(PATIENCE, core.request(Request::ClosePane { pane })).await;
    assert_eq!(closed.expect("closes in time"), Response::Done);
}

#[tokio::test]
async fn a_child_of_an_isolated_pane_is_turned_away_and_one_beside_it_is_not() {
    let (core, events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        ..CoreOptions::default()
    });
    looked_at(core, events, None).await;
}

#[tokio::test]
async fn the_same_for_a_pane_that_is_held_in_a_session_of_tmux() {
    if mimir_testkit::programs::need("tmux").is_none() {
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("tmux.socket");
    // Dropped before the directory: it ends the server of this test.
    let _tmux = mimir_testkit::tmux::Guard::at(&socket);
    let (core, events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        tmux: TmuxServer {
            socket: TmuxSocket::Path(socket),
            ..TmuxServer::default()
        },
        ..CoreOptions::default()
    });
    looked_at(core, events, Some("pane-7")).await;
}

/// Finding M4 of the review of 27 December 2026: a program in an isolated
/// pane that connects in a loop, with no key, wrote a line each time and
/// pushed the record of what AI clients did out of the log. Fails if every
/// one gets a line, or if the number of the others is not written.
#[tokio::test]
async fn a_crowd_that_is_turned_away_is_two_lines_with_its_number() {
    let (core, events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        ..CoreOptions::default()
    });
    let _seen = kept(events);
    let place = tempfile::tempdir().unwrap();
    let log = Arc::new(AuditLog::open(place.path()).expect("a log"));
    let every = Duration::from_secs(2);
    let check = LineageCheck::pausing(core.clone(), Arc::default(), log, every);
    let (pane, inside) = pane_with_a_child(&core, None).await;
    isolation(&core, pane, true).await;
    for _ in 0..40 {
        assert!(check.turns_away(Some(inside)).await);
    }
    assert_eq!(
        logged(place.path())
            .matches("peer_in_isolated_pane")
            .count(),
        1
    );
    let mut said = String::new();
    for _ in 0..200 {
        said = logged(place.path());
        if said.matches("peer_in_isolated_pane").count() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        said.contains(r#""tool":"peer_in_isolated_pane","count":39"#),
        "{said}"
    );
    core.stop().await;
}

/// Finding N8 of the second review of that day: every connection that said a
/// hello started a look of its own, without a bound, and a loop in any program
/// could use up what Mimir may open. Nothing is isolated here, so a look that
/// is carried out lets everybody in: whoever is turned away was one too many.
/// Fails if there is no bound (`LineageCheck::looked_at` without its room),
/// if the first one goes for the crowd (`Knocks::next_to_go` without the look
/// at whose they are): that would be the user's client; and if those that go
/// are not in the log, once with their number.
///
/// All of them ask before the core answers the first: one thread, and the
/// core's task is woken behind them.
#[tokio::test]
async fn a_crowd_of_one_program_sends_away_only_its_own_and_is_told_once() {
    let (core, events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        ..CoreOptions::default()
    });
    let _seen = kept(events);
    let place = tempfile::tempdir().unwrap();
    let log = Arc::new(AuditLog::open(place.path()).expect("a log"));
    let every = Duration::from_millis(500);
    let check = Arc::new(LineageCheck::pausing(
        core.clone(),
        Arc::default(),
        log,
        every,
    ));
    let asks = |pid: u32| {
        let check = Arc::clone(&check);
        tokio::spawn(async move { check.turns_away(Some(pid)).await })
    };
    let own = std::process::id();
    let client = asks(own);
    let crowd: Vec<_> = (0..40).map(|_| asks(1)).collect();
    assert!(!client.await.unwrap(), "the client goes for a crowd");
    let mut away = 0;
    for one in crowd {
        away += usize::from(one.await.unwrap());
    }
    // One place is the client's.
    assert_eq!(away, 40 - (LOOKS_AT_ONCE - 1));

    let mut said = String::new();
    for _ in 0..200 {
        said = logged(place.path());
        if said.matches("peer_not_placed").count() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let others = format!(r#""tool":"peer_not_placed","count":{}"#, away - 1);
    assert!(said.contains(&others), "{said}");

    // A client that was let in does not stand in that room: no crowd without
    // a key ends its connection.
    let admitted: Vec<_> = (0..40)
        .map(|_| {
            let check = Arc::clone(&check);
            tokio::spawn(async move { check.turns_away_admitted(Some(own)).await })
        })
        .collect();
    for one in admitted {
        assert!(!one.await.unwrap());
    }
    // Everybody has left the room again.
    assert!(!check.turns_away(Some(own)).await);
    core.stop().await;
}

/// Finding N7 of the second review of that day: no program is turned away in
/// silence, also while the log takes nothing. Fails if a line that could not
/// be written is not counted (`Lines::turned_away`), or if the number is
/// gone with the attempt to write it (`Lines::tells_the_number`).
#[tokio::test]
async fn those_the_log_could_not_take_are_in_the_number_it_takes_later() {
    let (core, events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        ..CoreOptions::default()
    });
    let _seen = kept(events);
    let place = tempfile::tempdir().unwrap();
    let log = Arc::new(AuditLog::open(place.path()).expect("a log"));
    let every = Duration::from_millis(500);
    let check = LineageCheck::pausing(core.clone(), Arc::default(), log, every);
    let (pane, inside) = pane_with_a_child(&core, None).await;
    isolation(&core, pane, true).await;

    // A directory in the place of the log: nothing is written there.
    let file = place.path().join("audit.log");
    let _ = std::fs::remove_file(&file);
    std::fs::create_dir(&file).unwrap();
    for _ in 0..3 {
        assert!(check.turns_away(Some(inside)).await);
    }
    // At least one attempt to write the number fails as well.
    tokio::time::sleep(every * 3).await;
    std::fs::remove_dir(&file).unwrap();
    let mut said = String::new();
    for _ in 0..200 {
        said = logged(place.path());
        if said.contains("peer_in_isolated_pane") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        said.contains(r#""tool":"peer_in_isolated_pane","count":3"#),
        "{said}"
    );
    core.stop().await;
}

/// The session of an agent is left isolated, and before the next start the
/// agent writes into the entry that the session is over, or that the user
/// lifted it, or removes it and corrects the count. Beside a vault it is no
/// client all the same, and neither is the agent of any other session of
/// before, until the user has opened that session and lifted its isolation;
/// without one the entries count as they stand. Fails if `peer_inside` goes by
/// the marks alone (`LeftHere::could_be` without `is_doubted`), or if what the
/// user lifted in this run does not count.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn beside_a_vault_an_agent_that_rewrites_the_entry_of_its_session_is_no_client() {
    const REMOVED: &str = "removed";
    if mimir_testkit::programs::need("tmux").is_none() {
        return;
    }
    for (has_vault, field) in [
        (true, "session_over_ms"),
        (true, "lifted_ms"),
        (true, REMOVED),
        (false, "session_over_ms"),
        (false, REMOVED),
    ] {
        let place = tempfile::tempdir().unwrap();
        let at = |name: &str| place.path().join(name);
        let _tmux = mimir_testkit::tmux::Guard::at(&at("tmux.socket"));
        let start = || {
            Core::start(CoreOptions {
                shell: "/bin/sh".into(),
                tmux: TmuxServer {
                    socket: TmuxSocket::Path(at("tmux.socket")),
                    ..TmuxServer::default()
                },
                data: Some(at("data")),
                vault: has_vault.then(|| at("vault")),
                ..CoreOptions::default()
            })
        };
        let (core, events) = start();
        let _seen = kept(events);
        if has_vault {
            let master = mimir_proto::SecretText::new("a master password of the test".to_owned());
            let set_up = core.request(Request::SetUpVault { master }).await;
            assert_eq!(set_up, Response::Done);
        }
        let (pane, inside) = pane_with_a_child(&core, Some("pane-4")).await;
        let (_other, beside) = pane_with_a_child(&core, Some("pane-5")).await;
        isolation(&core, pane, true).await;
        timeout(PATIENCE, core.stop()).await.expect("stops in time");

        let mut forged = 0;
        for found in std::fs::read_dir(at("data").join("isolated_pane")).unwrap() {
            let file = found.unwrap().path();
            if file.extension().is_none_or(|ending| ending != "json") {
                continue;
            }
            let bytes = std::fs::read(&file).unwrap();
            let mut entry: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            if entry["value"]["held_in"] != "pane-4" {
                continue;
            }
            if field == REMOVED {
                std::fs::remove_file(&file).unwrap();
                let count = file.with_file_name(format!("{}.json", "0".repeat(32)));
                let mut whole: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(&count).unwrap()).unwrap();
                whole["value"]["entries"] = 0.into();
                std::fs::write(&count, serde_json::to_vec(&whole).unwrap()).unwrap();
                forged += 1;
                continue;
            }
            let value = &mut entry["value"];
            value[field] = value["until_ms"].clone();
            if field == "lifted_ms" {
                value["ended"] = "lifted".into();
            }
            std::fs::write(&file, serde_json::to_vec(&entry).unwrap()).unwrap();
            forged += 1;
        }
        assert_eq!(forged, 1);

        let (core, events) = start();
        let _seen = kept(events);
        let log = Arc::new(AuditLog::open(&at("audit")).expect("a log"));
        let check = LineageCheck::new(core.clone(), Arc::default(), log);
        let away = check.turns_away(Some(inside)).await;
        assert_eq!(away, has_vault, "{field}, a vault: {has_vault}");
        // Another session of before, never isolated: nothing proves that.
        let away = check.turns_away(Some(beside)).await;
        assert_eq!(away, has_vault, "{field}, a vault: {has_vault}");
        // A program outside of Mimir's tmux is none of theirs.
        let own = Some(std::process::id());
        assert!(!check.turns_away(own).await, "{field}: beside them all");
        if has_vault {
            // The user opens that session, and lifts what Mimir isolated.
            let request = Request::OpenPane {
                command: None,
                directory: None,
                session: Some("pane-5".to_owned()),
                columns: 80,
                rows: 24,
            };
            let pane = match timeout(PATIENCE, core.request(request)).await {
                Ok(Response::PaneOpened { pane }) => pane,
                other => panic!("the pane did not open: {other:?}"),
            };
            isolation(&core, pane, true).await;
            assert!(check.turns_away(Some(beside)).await, "not lifted yet");
            isolation(&core, pane, false).await;
            assert!(!check.turns_away(Some(beside)).await, "{field}: lifted");
            assert!(check.turns_away(Some(inside)).await, "the other one stays");
        }
        core.stop().await;
    }
}

/// Beside a vault every session of before may have been left isolated, and
/// only a list of tmux says that a program runs in none. A machine without
/// tmux has none to be in, and clients come in, but only where everything says
/// so (finding M1 of the review of 30 December 2026). Each case leaves one of
/// the four pieces out, and nobody comes in. Fails if `first_processes` takes
/// a machine without tmux for an unknown answer (no client would ever come
/// in), and for each case:
///
/// - `Program`: if tmux's "no socket" counts as "no server runs";
/// - `Socket`: if a missing program is enough (`TmuxSocket::is_nowhere` not
///   asked): the server goes on when its program is moved away;
/// - `Lifted`: if `LeftHere::names_none` looks at the sessions that stood
///   alone, for nobody vouches for a lifting;
/// - `Unread`: if it passes over an entry that does not read.
#[tokio::test]
async fn beside_a_vault_a_machine_without_tmux_lets_clients_in_only_where_everything_says_so() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum There {
        Nothing,
        Program,
        Socket,
        Lifted,
        Unread,
    }
    let own = Some(std::process::id());
    for there in [
        There::Nothing,
        There::Socket,
        There::Lifted,
        There::Unread,
        There::Program,
    ] {
        let has_tmux = there == There::Program;
        if has_tmux && mimir_testkit::programs::need("tmux").is_none() {
            return;
        }
        let place = tempfile::tempdir().unwrap();
        let at = |name: &str| place.path().join(name);
        let program = match has_tmux {
            true => "tmux".into(),
            false => at("no such program"),
        };
        let (core, events) = Core::start(CoreOptions {
            shell: "/bin/sh".into(),
            tmux: TmuxServer {
                program,
                socket: TmuxSocket::Path(at("tmux.socket")),
            },
            data: Some(at("data")),
            vault: Some(at("vault")),
            ..CoreOptions::default()
        });
        let _seen = kept(events);
        let log = Arc::new(AuditLog::open(&at("audit")).expect("a log"));
        let check = LineageCheck::new(core.clone(), Arc::default(), log);
        assert!(!check.turns_away(own).await, "no vault yet: {there:?}");
        let master = mimir_proto::SecretText::new("a master password of the test".to_owned());
        let set_up = core.request(Request::SetUpVault { master }).await;
        assert_eq!(set_up, Response::Done);
        let entry = match there {
            There::Nothing | There::Program => None,
            There::Socket => {
                // Whatever lies there: this one nobody listens at.
                std::fs::write(at("tmux.socket"), b"").unwrap();
                None
            }
            There::Lifted => Some(serde_json::json!({
                "pane": 3, "held_in": "pane-3", "since_ms": 5, "until_ms": 6,
                "ended": "lifted", "lifted_ms": 6, "how": "user",
            })),
            There::Unread => Some(serde_json::json!({"pane": "three", "since_ms": 5})),
        };
        if let Some(entry) = entry {
            let store = Store::open(&at("data")).unwrap();
            let id = Store::new_id().unwrap();
            store.put(KIND, &id, &entry).unwrap();
        }
        let away = check.turns_away(own).await;
        assert_eq!(away, there != There::Nothing, "{there:?}");
        core.stop().await;
    }
}

/// Finding M3 of the same review: the pane of an isolated session is
/// detached, or Mimir is started again and nobody opens it. The agent in it
/// goes on, and connected with its own key it read every other pane. Fails
/// if only panes that are there count (`left` taken out of
/// `State::is_process_of_isolated_pane`), or if the core is not asked in a run in
/// which no pane was isolated.
#[tokio::test]
async fn the_agent_of_an_isolated_session_without_a_pane_is_no_client() {
    if mimir_testkit::programs::need("tmux").is_none() {
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("tmux.socket");
    let tmux = mimir_testkit::tmux::Guard::at(&socket);
    let data = tempfile::tempdir().unwrap();
    let start = || {
        Core::start(CoreOptions {
            shell: "/bin/sh".into(),
            tmux: TmuxServer {
                socket: TmuxSocket::Path(socket.clone()),
                ..TmuxServer::default()
            },
            data: Some(data.path().to_owned()),
            ..CoreOptions::default()
        })
    };
    let place = tempfile::tempdir().unwrap();
    let log = Arc::new(AuditLog::open(place.path()).expect("a log"));

    let (core, events) = start();
    let _seen = kept(events);
    let (pane, inside) = pane_with_a_child(&core, Some("pane-4")).await;
    let (_other, beside) = pane_with_a_child(&core, Some("pane-5")).await;
    isolation(&core, pane, true).await;
    let detached = timeout(PATIENCE, core.request(Request::DetachPane { pane })).await;
    assert_eq!(detached.expect("detaches in time"), Response::Done);
    let check = LineageCheck::new(core.clone(), Arc::default(), log.clone());
    assert!(check.turns_away(Some(inside)).await, "detached");
    assert!(!check.turns_away(Some(beside)).await, "in another session");
    timeout(PATIENCE, core.stop()).await.expect("stops in time");

    let (core, events) = start();
    let _seen = kept(events);
    let check = LineageCheck::new(core.clone(), Arc::default(), log);
    assert!(check.turns_away(Some(inside)).await, "after a restart");
    assert!(!check.turns_away(Some(beside)).await);

    // Finding N3 of the next review: the file of the socket is gone, tmux
    // says no, and the agent goes on. Fails if every "no" of tmux counts as
    // "no server runs" (`sessions_listed::refusal`, `LocalHost::sessions_listed`).
    let aside = directory.path().join("aside");
    std::fs::rename(&socket, &aside).unwrap();
    assert!(check.turns_away(Some(inside)).await, "without the socket");
    std::fs::rename(&aside, &socket).unwrap();
    assert!(!check.turns_away(Some(beside)).await, "and there again");

    // The server has ended, as with the machine, and its socket is still
    // there: tmux says so itself, and nobody is turned away for a session
    // that is over. This process is in no pane. Fails if tmux says it in
    // other words than `sessions_listed::refusal` knows.
    tmux.end();
    let own = Some(std::process::id());
    assert!(!check.turns_away(own).await, "no server runs any more");
    core.stop().await;
}
