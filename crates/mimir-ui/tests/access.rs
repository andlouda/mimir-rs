//! The program's side of AI access: what the gate asks is handed to the
//! window, and a window that does not answer never turns into a yes.

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::Duration;

use mimir_core::access::AccessSettings;
use mimir_core::access::{
    Carried, ClientInfo, Confirmation, Executor, Offer, Refusal, Role, Shown, Verdict,
};
use mimir_core::mcp::{Connection, SocketConnection};
use mimir_core::security_log::SecurityLogState;
use mimir_proto::control::Level;
use mimir_proto::control::{ClientMessage, HelloKey, Levels, ServerMessage, PROTOCOL};
use mimir_proto::control::{PaneInfo, RefusalCode, Tool, WaitingInfo};
use mimir_proto::AgentKind;
use mimir_ui::access::{
    ai_state, audit_state, claim_socket, mcp_command, with_commands, with_level, Access, GateWork,
    WindowExecutor,
};
use mimir_ui::ai_page::LogOutcome;
use mimir_ui::workspace::Ask;
use tokio::sync::mpsc;

const SHORT: Duration = Duration::from_millis(200);

fn executor() -> (Arc<WindowExecutor>, mpsc::Receiver<Ask>) {
    let (asks, window) = mpsc::channel(8);
    (Arc::new(WindowExecutor::new(asks, SHORT)), window)
}

fn pane(number: u64) -> PaneInfo {
    PaneInfo {
        pane: number,
        title: "Shell".into(),
        host: "pi5".into(),
        active: number == 1,
        minimized: false,
        zoomed: false,
        name: None,
        agent: None,
        tmux: false,
        folder: None,
        simple_commands_unasked: false,
    }
}

fn question() -> Confirmation {
    Confirmation {
        client: ClientInfo {
            role: Role::Mcp,
            name: "claude-code".into(),
        },
        tool: Tool::SendEnter { pane: 1 },
        check: None,
        once: None,
    }
}

fn busy(refusal: &Refusal) -> bool {
    refusal.code == RefusalCode::Busy
}

#[tokio::test]
async fn the_panes_are_the_ones_the_window_names() {
    let (executor, mut window) = executor();
    tokio::spawn(async move {
        while let Some(ask) = window.recv().await {
            if let Ask::Panes(reply) = ask {
                let _ = reply.send(vec![pane(1), pane(2)]);
            }
        }
    });

    assert_eq!(executor.panes().await, Ok(vec![pane(1), pane(2)]));
}

#[tokio::test]
async fn a_tool_is_carried_out_by_the_window_and_its_answer_passed_on() {
    let (executor, mut window) = executor();
    tokio::spawn(async move {
        while let Some(ask) = window.recv().await {
            if let Ask::CarryOut(tool, reply) = ask {
                let answer = match tool {
                    Tool::FocusPane { pane: 1 } => Ok(Carried::Done),
                    _ => Err(Refusal {
                        code: RefusalCode::UnknownPane,
                        message: "There is no such pane.".into(),
                    }),
                };
                let _ = reply.send(answer);
            }
        }
    });

    assert_eq!(
        executor.carry_out(Tool::FocusPane { pane: 1 }).await,
        Ok(Carried::Done)
    );
    let refused = executor.carry_out(Tool::FocusPane { pane: 9 }).await;
    assert!(matches!(&refused, Err(refusal) if refusal.code == RefusalCode::UnknownPane));
}

#[tokio::test]
async fn who_waits_is_told_by_the_window_and_passed_on_as_it_is() {
    let waiting = vec![
        WaitingInfo {
            pane: 2,
            agent: AgentKind::OpenCode,
            host: "pi5".into(),
        },
        WaitingInfo {
            pane: 1,
            agent: AgentKind::ClaudeCode,
            host: "pi5".into(),
        },
    ];
    let told = waiting.clone();
    let (executor, mut window) = executor();
    tokio::spawn(async move {
        while let Some(ask) = window.recv().await {
            if let Ask::CarryOut(Tool::ReadInbox {}, reply) = ask {
                let _ = reply.send(Ok(Carried::Inbox(told.clone())));
            }
        }
    });

    assert_eq!(
        executor.carry_out(Tool::ReadInbox {}).await,
        Ok(Carried::Inbox(waiting))
    );
}

#[tokio::test]
async fn a_window_that_is_gone_or_does_not_answer_is_a_refusal_and_no_hang() {
    // Gone: nobody holds the other end.
    let (executor, window) = executor();
    drop(window);
    assert!(matches!(&executor.panes().await, Err(refusal) if busy(refusal)));
    let carried = executor.carry_out(Tool::SendEnter { pane: 1 }).await;
    assert!(matches!(&carried, Err(refusal) if busy(refusal)));
    assert!(!executor.confirm(question()).await);

    // There, but silent: it takes what is asked and never answers.
    let (executor, mut window) = executor_that_waits();
    let kept = tokio::spawn(async move {
        let mut kept = Vec::new();
        while let Some(ask) = window.recv().await {
            kept.push(ask);
        }
        kept
    });
    let carried = executor.carry_out(Tool::FocusPane { pane: 1 }).await;
    assert!(matches!(&carried, Err(refusal) if busy(refusal)));
    assert!(matches!(&executor.panes().await, Err(refusal) if busy(refusal)));
    drop(executor);
    kept.await.unwrap();
}

fn executor_that_waits() -> (Arc<WindowExecutor>, mpsc::Receiver<Ask>) {
    executor()
}

#[tokio::test]
async fn the_answer_to_a_question_is_the_users_and_nothing_else_counts_as_yes() {
    let (executor, mut window) = executor();
    let user = tokio::spawn(async move {
        let mut says = [true, false].into_iter();
        let mut ids = Vec::new();
        while let Some(ask) = window.recv().await {
            if let Ask::Confirm { id, answer, .. } = ask {
                ids.push(id);
                match says.next() {
                    Some(verdict) => {
                        let _ = answer.send(verdict);
                    }
                    // The third question is dropped without an answer.
                    None => drop(answer),
                }
            }
        }
        ids
    });

    assert!(executor.confirm(question()).await);
    assert!(!executor.confirm(question()).await);
    assert!(!executor.confirm(question()).await, "no answer is no");
    drop(executor);
    let ids = user.await.unwrap();
    assert_eq!(ids.len(), 3);
    assert!(
        ids[0] != ids[1] && ids[1] != ids[2],
        "each question has its own name"
    );
}

#[tokio::test]
async fn a_question_the_gate_stops_waiting_for_is_taken_out_of_the_window() {
    let (executor, mut window) = executor();

    // The gate asks and then gives up: its future is dropped.
    let asking = tokio::spawn({
        let executor = executor.clone();
        async move { executor.confirm(question()).await }
    });
    let Some(Ask::Confirm { id, answer, .. }) = window.recv().await else {
        panic!("no question");
    };
    asking.abort();
    let _ = asking.await;

    match tokio::time::timeout(Duration::from_secs(5), window.recv()).await {
        Ok(Some(Ask::Withdraw { id: withdrawn })) => assert_eq!(withdrawn, id),
        _ => panic!("the question was not taken back"),
    }
    // A yes that comes now reaches nobody.
    assert!(answer.send(true).is_err());
}

#[tokio::test]
async fn the_window_tells_the_gate_when_a_question_is_shown_and_not_before() {
    let (executor, mut window) = executor();
    let (shown, mut seen) = Shown::new(Duration::from_secs(120));
    let asking = tokio::spawn({
        let executor = executor.clone();
        async move { executor.ask_user(question(), Offer::Once, shown).await }
    });
    let Some(Ask::ConfirmOffer {
        answer, mut shown, ..
    }) = window.recv().await
    else {
        panic!("no question");
    };
    // The question is in the window, behind another or in a window the
    // user does not look at: the user's time has not begun.
    assert!(seen.try_recv().is_err(), "shown before the window said so");
    assert_eq!(shown.patience(), Duration::from_secs(120));

    shown.now();
    assert!(seen.try_recv().is_ok(), "the gate learns it is shown");
    answer.send(Verdict::Once).unwrap();
    assert_eq!(asking.await.unwrap(), Verdict::Once);
}

#[tokio::test]
async fn an_answered_question_is_not_taken_back() {
    let (executor, mut window) = executor();
    let asking = tokio::spawn({
        let executor = executor.clone();
        async move { executor.confirm(question()).await }
    });
    let Some(Ask::Confirm { answer, .. }) = window.recv().await else {
        panic!("no question");
    };
    answer.send(true).unwrap();

    assert!(asking.await.unwrap());
    let more = tokio::time::timeout(SHORT, window.recv()).await;
    assert!(more.is_err(), "nothing else was said to the window");
}

#[test]
fn a_socket_nobody_listens_on_is_cleared_and_one_in_use_is_left_alone() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let path = directory.path().join("control.sock");

    // Nothing there: nothing to do.
    assert_eq!(claim_socket(&path), Ok(()));

    // Left behind by a run that ended badly: nobody answers.
    drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
    assert!(path.exists());
    assert_eq!(claim_socket(&path), Ok(()));
    assert!(!path.exists());

    // Another Mimir listens there: it keeps its socket.
    let other = std::os::unix::net::UnixListener::bind(&path).unwrap();
    let refused = claim_socket(&path);
    assert!(refused.is_err());
    assert!(path.exists());
    drop(other);

    // What is no socket is never removed.
    std::fs::remove_file(&path).unwrap();
    std::fs::write(&path, "a file of the user's").unwrap();
    assert!(claim_socket(&path).is_err());
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "a file of the user's"
    );
}

/// The places of one test: a runtime directory for the socket and a state
/// directory for the log, both the user's alone.
struct Places {
    directory: tempfile::TempDir,
}

impl Places {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        Self { directory }
    }

    fn socket(&self) -> std::path::PathBuf {
        self.directory.path().join("run").join("control.sock")
    }

    fn log(&self) -> std::path::PathBuf {
        self.directory.path().join("state").join("audit")
    }
}

/// Says hello as the adapter behind `mimir mcp` does, on a thread of its
/// own because that client blocks.
async fn hello(
    socket: std::path::PathBuf,
    key: Option<HelloKey>,
) -> (SocketConnection, ServerMessage) {
    tokio::task::spawn_blocking(move || {
        let mut connection = SocketConnection::connect(&socket).expect("the socket is there");
        let answer = connection
            .send(&ClientMessage::Hello {
                protocol: PROTOCOL,
                role: "mcp".into(),
                name: "claude-code".into(),
                key,
            })
            .expect("an answer");
        (connection, answer)
    })
    .await
    .unwrap()
}

/// The key of a client the user made, with a store to keep it in.
fn key_of_a_client(access: &Access, places: &Places) -> Option<HelloKey> {
    let data = places.directory.path().join("data");
    let store = mimir_core::store::Store::open(&data).expect("a store");
    access.gate.use_store(Arc::new(store), data);
    let made = access
        .gate
        .make_client_unticketed("claude-code", Level::Run)
        .expect("a client");
    Some(made.key.for_hello())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_client_reaches_the_window_through_socket_gate_and_log() {
    let places = Places::new();
    let (asks, mut window) = mpsc::channel(8);
    let access = Access::start(asks, &places.log(), &places.socket()).expect("it starts");
    tokio::spawn(async move {
        while let Some(ask) = window.recv().await {
            if let Ask::Panes(reply) = ask {
                let _ = reply.send(vec![pane(1), pane(2)]);
            }
        }
    });

    // Off until the user switches it on: a client is turned away.
    let (_, refused) = hello(places.socket(), None).await;
    assert!(
        matches!(
            &refused,
            ServerMessage::Refused {
                code: RefusalCode::Disabled,
                ..
            }
        ),
        "{refused:?}"
    );

    access.gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: Levels::default(),
    });
    access.gate.set_isolated_unticketed(2, true);
    let key = key_of_a_client(&access, &places);
    let (mut connection, welcome) = hello(places.socket(), key).await;
    assert!(
        matches!(welcome, ServerMessage::Welcome { .. }),
        "{welcome:?}"
    );
    assert_eq!(access.clients().len(), 1);

    let listed = tokio::task::spawn_blocking(move || {
        connection.send(&ClientMessage::Call {
            id: 1,
            tool: Tool::ListPanes {},
        })
    })
    .await
    .unwrap()
    .expect("an answer");

    // The isolated pane is counted and not named.
    assert_eq!(
        listed,
        ServerMessage::Panes {
            id: 1,
            panes: vec![pane(1)],
            isolated: 1,
            auto_mode: Vec::new(),
            boxed: Vec::new(),
        }
    );
    // And the log says who did what: the refused hello, the client the user
    // made, its hello, and the call, allowed and done.
    let log = access.log.recent(10).expect("the log can be read");
    let mut seen: Vec<(String, String)> = log
        .entries
        .iter()
        .map(|entry| (entry.client.clone(), entry.tool.clone()))
        .collect();
    assert_eq!(seen.len(), 5, "{seen:?}");
    let by_the_user = seen.remove(1);
    assert_eq!(by_the_user, ("window".into(), "ai_client_made".into()));
    assert!(seen.iter().all(|(client, _)| client == "claude-code"));
    assert_eq!(seen[3].1, "list_panes");
    assert_eq!(log.damaged, 0);
}

#[tokio::test]
async fn a_second_mimir_does_not_take_the_socket_of_the_first() {
    let places = Places::new();
    let (asks, _window) = mpsc::channel(8);
    let first = Access::start(asks.clone(), &places.log(), &places.socket()).expect("it starts");

    let second = Access::start(asks, &places.log(), &places.socket());

    let why = second.err().expect("the second one does not start");
    // In Mimir's words since 22.12.2026 ("Another Mimir on this machine
    // already serves the socket …").
    assert!(why.to_lowercase().contains("another mimir"), "{why}");
    assert!(places.socket().exists(), "the first keeps its socket");
    drop(first);
}

#[tokio::test]
async fn the_socket_of_a_run_that_ended_badly_is_no_obstacle() {
    let places = Places::new();
    std::fs::create_dir(places.socket().parent().unwrap()).unwrap();
    std::fs::set_permissions(
        places.socket().parent().unwrap(),
        std::fs::Permissions::from_mode(0o700),
    )
    .unwrap();
    drop(std::os::unix::net::UnixListener::bind(places.socket()).unwrap());
    let (asks, _window) = mpsc::channel(8);

    let access = Access::start(asks, &places.log(), &places.socket());

    assert!(access.is_ok(), "{:?}", access.err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn at_the_end_the_socket_is_gone_and_clients_with_it() {
    let places = Places::new();
    let (asks, _window) = mpsc::channel(8);
    let access = Access::start(asks, &places.log(), &places.socket()).expect("it starts");
    access.gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: Levels::default(),
    });
    let key = key_of_a_client(&access, &places);
    let (_connection, welcome) = hello(places.socket(), key).await;
    assert!(matches!(welcome, ServerMessage::Welcome { .. }));
    assert!(places.socket().exists());

    access.close().await;

    assert!(
        !places.socket().exists(),
        "nothing is left where clients knock"
    );
    assert_eq!(access.clients(), []);
    // Asking twice is harmless.
    access.close().await;
    access.disconnect_all();
}

/// Disconnecting the clients is a no like every other: a yes from before it
/// that still waits is void (finding M2 of the review of 26 December 2026).
/// Fails if `Access::disconnect_all` does not tell the gate.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn disconnecting_the_clients_voids_a_yes_that_waits() {
    use mimir_core::access::{AnswerWay, Ticket, Widening, WIDENING_REST_MS};
    use mimir_proto::control::Level;
    let places = Places::new();
    let (asks, _window) = mpsc::channel(8);
    let access = Access::start(asks, &places.log(), &places.socket()).expect("it starts");
    let gate = &access.gate;
    let mut wanted = AccessSettings {
        enabled: true,
        levels: Levels {
            run: false,
            ..Levels::default()
        },
    };
    gate.set_settings_unticketed(wanted);
    wanted.levels.run = true;
    for (ticket, disconnected) in [(1, true), (2, false)] {
        assert!(gate.ask_to_widen(Ticket(ticket), Widening::LevelOn(Level::Run)));
        tokio::time::sleep(Duration::from_millis(WIDENING_REST_MS + 50)).await;
        gate.confirm_widening(Ticket(ticket), AnswerWay::Click)
            .expect("confirmed");
        let yes = gate.clicked();
        if disconnected {
            access.disconnect_all();
        }
        assert_eq!(gate.set_settings_ticketed(wanted, yes), !disconnected);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_page_about_ai_is_told_what_is_true_of_gate_and_server_and_nothing_of_the_log() {
    let places = Places::new();
    let (asks, _window) = mpsc::channel(8);
    let access = Access::start(asks, &places.log(), &places.socket()).expect("it starts");

    // At the start: off, nobody connected.
    let command = Some("claude mcp add mimir -- /opt/mimir mcp".to_owned());
    let state = ai_state(Ok(&access), 0, false, command.clone());
    assert!(!state.enabled && state.unavailable.is_none());
    assert_eq!(state.levels, Levels::default());
    assert_eq!(state.socket, Some(places.socket()));
    assert_eq!(state.command, command);
    assert!(state.clients.is_empty());

    access.gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: with_level(Levels::default(), Level::Write, true),
    });
    let key = key_of_a_client(&access, &places);
    let (_connection, welcome) = hello(places.socket(), key).await;
    assert!(matches!(welcome, ServerMessage::Welcome { .. }));

    let state = ai_state(Ok(&access), 2, true, None);
    assert!(state.enabled && state.levels.write && !state.levels.run);
    assert_eq!(state.isolated, 2);
    assert!(state.test_interface);
    assert_eq!(state.clients.len(), 1);
    assert_eq!(state.clients[0].role, "mcp");
    assert_eq!(state.clients[0].name, "claude-code");

    // The hello that was admitted is in the log, after the client the user
    // made for it, and there is nothing else. The page about AI is told
    // nothing of it: its state has no place for an entry, and the page "Log"
    // is given the log and where it is.
    let log = audit_state(Ok(&access), SecurityLogState::default());
    assert_eq!(log.directory.as_deref(), Some(places.log().as_path()));
    assert_eq!(log.entries.len(), 2);
    assert_eq!(log.entries[0].tool, "ai_client_made");
    assert_eq!(log.entries[1].tool, "hello");
    assert_eq!(log.entries[1].client, "claude-code");
    assert_eq!(log.entries[1].outcome, LogOutcome::Allowed);
    assert_eq!(log.damaged, 0);
    // Every field of the state by name and without `..`: a field for
    // entries of the log would have to be added here, and whoever adds one
    // reads this first.
    let mimir_ui::ai_page::AiState {
        unavailable: _,
        enabled: _,
        levels: _,
        socket: _,
        command: _,
        // The clients the user made, with the file of each key and the
        // command that names it, and whether their list is in doubt: never a
        // key, and no entry of the log.
        client_commands: _,
        clients_in_doubt: _,
        ai_clients: _,
        clients: _,
        isolated: _,
        // Two words of the kernel, no entry of the log.
        between_programs: _,
        test_interface: _,
        rules: _,
        rules_place: _,
        developer: _,
        own_patterns: _,
        patterns_place: _,
        // Pane numbers only, no entry of the log.
        simple_commands_unasked: _,
        // The panes in auto mode, why it ended last in each, and those a
        // client opened: pane numbers and fixed words, no entry of the log.
        auto_mode: _,
        // The user's one switch: on or off, nothing of a log.
        open: _,
        // Since when a level is on, and by pane what named the agent that
        // text went to, with the path the system says: no entry of the log
        // and nothing of the text.
        levels_since: _,
        agents_talked_to: _,
        auto_rests: _,
        auto_ended: _,
        auto_inherit: _,
        auto_offer: _,
        auto_barred: _,
        // What holds, and the settings presets by id and name: no entry of
        // the log.
        presets: _,
        // How the seals stand and which entries wait to be confirmed:
        // kinds, ids and pane numbers, no entry of the log.
        developer_withheld: _,
        seals: _,
        // Levels that wait, and the one word why: no entry of the log.
        levels_wait: _,
        unconfirmed: _,
        // Sessions without a pane, with their host, level and sets: no entry
        // of the log.
        kept_limits: _,
        // Yes or no, no entry of the log.
        limits_lost: _,
        limits_not_kept: _,
        withheld_panes: _,
        // Panes by their numbers, no entry of the log.
        isolated_elsewhere: _,
        // What the user allowed for a pane alone: tools, keys and words the
        // user chose, no entry of the log.
        pane_permissions: _,
        // The highest levels of panes by their numbers, no entry of the log.
        pane_levels: _,
        // The sets of approvals with their rules, and where they are on: the
        // user's own words, no entry of the log.
        sets: _,
        pane_sets: _,
        // The user's bar lists with their rules, no entry of the log.
        bars: _,
        local_hook: _,
        // Session names and ids of entries, no entry of the log.
        isolated_by_seal: _,
        released_sessions: _,
        // Entries that give a right, by kind and id, the day they were taken
        // over, and a number of seals: no entry of the log.
        taken_over: _,
        taken_over_at: _,
        noted: _,
        seals_left: _,
        seals_full: _,
    } = state;
}

/// The directory with the marks takes no file, and the user takes something
/// away. Fails if the page "AI" is not told that no other window heard of it
/// (`limits_not_kept` in `ai_state`), or goes on being told once it is written.
/// Not as root.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_page_about_ai_is_told_of_a_no_that_is_not_kept_yet() {
    use mimir_core::seal::HELD_KIND;
    use mimir_core::store::Store;

    let places = Places::new();
    let (asks, _window) = mpsc::channel(8);
    let access = Access::start(asks, &places.log(), &places.socket()).expect("it starts");
    let data = places.directory.path().join("data");
    let store = Arc::new(Store::open(&data).unwrap());
    access.gate.use_store(store, data.clone());
    let marks = data.join(HELD_KIND);
    std::fs::create_dir_all(&marks).unwrap();
    let mode = |mode| {
        std::fs::set_permissions(&marks, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    assert!(!ai_state(Ok(&access), 0, false, None).limits_not_kept);
    mode(0o500);
    access.gate.set_isolated(1, true);
    assert!(ai_state(Ok(&access), 0, false, None).limits_not_kept);
    mode(0o700);
    assert!(!ai_state(Ok(&access), 0, false, None).limits_not_kept);
}

#[test]
fn a_run_without_access_says_why_and_shows_everything_off() {
    let state = ai_state(Err("another Mimir is listening"), 1, false, None);

    assert_eq!(
        state.unavailable.as_deref(),
        Some("another Mimir is listening")
    );
    assert!(!state.enabled);
    assert!(state.socket.is_none());
    assert!(state.clients.is_empty());
    assert_eq!(state.isolated, 1);
}

#[test]
fn each_level_is_switched_by_itself() {
    let levels = Levels::default();
    assert_eq!(
        with_level(levels, Level::Run, true),
        Levels {
            run: true,
            ..levels
        }
    );
    assert_eq!(
        with_level(levels, Level::Read, false),
        Levels {
            read: false,
            ..levels
        }
    );
    assert_eq!(with_level(levels, Level::Navigate, true), levels);
    assert_eq!(
        with_level(levels, Level::Write, true),
        Levels {
            write: true,
            ..levels
        }
    );
}

/// Finding M1: every client had the same file, so the commands of a second
/// one changed the first. And the command of the page is one that works: that
/// of the client made last, or none.
#[test]
fn every_client_has_the_command_with_its_own_key_file() {
    use mimir_core::access::ListedClient;
    let client = |id: &str, made, file: Option<&str>| ListedClient {
        id: id.to_owned(),
        name: id.to_owned(),
        highest: Level::Read,
        program: None,
        made,
        counts: true,
        spoke: None,
        key_file: file.map(Into::into),
    };
    let state = mimir_ui::ai_page::AiState {
        ai_clients: vec![
            client("a", 2, Some("/k/a.key")),
            client("b", 1, Some("/k/b.key")),
            client("c", 3, None),
        ],
        ..Default::default()
    };
    let program = std::path::Path::new("/opt/mimir");
    let state = with_commands(state, Some(program));
    let command = |file: &str| format!("claude mcp add mimir -- /opt/mimir mcp --key-file {file}");
    assert_eq!(state.command, Some(command("/k/a.key")));
    assert_eq!(state.client_commands.len(), 2);
    assert_eq!(state.client_commands["b"], command("/k/b.key"));
    let none = with_commands(Default::default(), Some(program));
    assert_eq!(none.command, None);
}

#[test]
fn the_command_for_claude_code_names_this_program_as_one_word() {
    assert_eq!(
        mcp_command(std::path::Path::new("/opt/mimir/mimir"), None),
        "claude mcp add mimir -- /opt/mimir/mimir mcp"
    );
    // The file with the key, never the key.
    let key_file = std::path::Path::new("/home/dev/my keys/k");
    assert_eq!(
        mcp_command(std::path::Path::new("/opt/mimir/mimir"), Some(key_file)),
        "claude mcp add mimir -- /opt/mimir/mimir mcp --key-file '/home/dev/my keys/k'"
    );
    // A path a shell would take apart is quoted.
    assert_eq!(
        mcp_command(std::path::Path::new("/home/dev/my tools/it's/mimir"), None),
        r"claude mcp add mimir -- '/home/dev/my tools/it'\''s/mimir' mcp"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_log_page_is_given_the_whole_log_and_where_it_is() {
    let places = Places::new();
    let (asks, _window) = mpsc::channel(8);
    let access = Access::start(asks, &places.log(), &places.socket()).expect("it starts");
    // Two attempts to connect while access is off: two refused entries.
    for _ in 0..2 {
        let (_, refused) = hello(places.socket(), None).await;
        assert!(matches!(refused, ServerMessage::Refused { .. }));
    }

    let state = audit_state(Ok(&access), SecurityLogState::default());

    assert_eq!(state.unavailable, None);
    assert_eq!(state.directory.as_deref(), Some(places.log().as_path()));
    assert_eq!(state.entries.len(), 2);
    assert!(state
        .entries
        .iter()
        .all(|entry| entry.tool == "hello"
            && entry.outcome == LogOutcome::Refused("disabled".into())));
    assert_eq!(state.damaged, 0);

    // A run without the log says why and shows no entries.
    let none = audit_state(Err("no place for it"), SecurityLogState::default());
    assert_eq!(none.unavailable.as_deref(), Some("no place for it"));
    assert!(none.entries.is_empty() && none.directory.is_none());
}

/// Finding S6: the window's thread waited for the lock of the log.
#[test]
fn what_the_user_changes_is_finished_in_order_on_a_thread_of_its_own() {
    let work = GateWork::start().expect("a thread");
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let done = Arc::new(std::sync::Mutex::new(Vec::new()));
    // The first one waits, as for a lock another Mimir holds; handing over
    // the others does not.
    let list = done.clone();
    work.push(move || {
        let _ = wait.recv();
        list.lock().unwrap().push(1);
    });
    work.push(|| panic!("one that fails takes only itself along"));
    let list = done.clone();
    work.push(move || list.lock().unwrap().push(2));
    assert!(done.lock().unwrap().is_empty());

    go.send(()).unwrap();
    assert!(
        work.done_within(Duration::from_secs(20)),
        "all of it is finished"
    );
    assert_eq!(*done.lock().unwrap(), [1, 2]);

    // What does not come to an end does not keep the program from ending.
    let stuck = GateWork::start().expect("a thread");
    let (_never, wait) = std::sync::mpsc::channel::<()>();
    stuck.push(move || {
        let _ = wait.recv();
    });
    assert!(!stuck.done_within(Duration::from_millis(50)));
}

/// What the user takes away while the vault is locked is gone at the click,
/// through the window's own way (`GateWork::change`), and when the window
/// says that the vault opened (`GateWork::settle`, what `main` calls at the
/// start and on `WorkspaceEvent::VaultChanged`) the seal left behind goes
/// too (`docs/SPEC.md`, "Was der Nutzer am Zugang der KI ändert").
///
/// Fails if `GateWork::change` does not go through `Gate::begin` (then
/// nothing is taken while the vault is locked), or if `GateWork::settle`
/// does not reach `Gate::settle_seals`. No right hangs on the second: the
/// rule allows nothing before it as well, which the test asks first.
#[test]
fn what_is_taken_away_while_locked_is_gone_at_once_and_its_seal_when_the_vault_opens() {
    use mimir_core::access::{Allows, Gate, UserChange};
    use mimir_core::seal::{MemorySeals, Seals};

    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(mimir_core::store::Store::open(&directory.path().join("data")).unwrap());
    let log = Arc::new(mimir_core::audit::AuditLog::open(&directory.path().join("log")).unwrap());
    let place = MemorySeals::open();
    let start = || {
        let (executor, _asks) = executor();
        let gate = Arc::new(Gate::new(executor, log.clone()));
        gate.use_seals(Seals::new(place.clone()));
        gate.use_store(store.clone(), directory.path().join("data"));
        gate
    };
    let gate = start();
    assert!(gate.add_rule(&Allows::Tool("focus_pane".to_owned())));
    let rule = gate.rules()[0].id.clone();
    place.lock();

    let work = GateWork::start().expect("a thread");
    work.change(&gate, UserChange::RuleRemoved(rule), || {});
    assert!(work.done_within(Duration::from_secs(20)));
    drop(gate);

    // Mimir starts again, the user opens the vault, and the window says so.
    let gate = start();
    place.unlock();
    assert!(gate.rules().is_empty(), "before anything is settled");
    assert_eq!(gate.seals_left(), 1);
    work.settle(&gate, || {});
    assert!(work.done_within(Duration::from_secs(20)));
    assert_eq!(gate.seals_left(), 0);
    assert!(gate.rules().is_empty());
}
