//! A client that leaves in the middle of its call (`docs/SPEC.md`, "Der
//! Client geht mitten im Aufruf"; the rest of finding G13): the audit log
//! says what became of the call all the same, and says what happened
//! instead of guessing.
//!
//! The window here answers when the test says so. Where the client matters
//! as a client, it is a real one on a real socket; the server drops the
//! future of the call when it is gone.

use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mimir_core::access::{
    AccessSettings, Carried, ClientInfo, Confirmation, Executor, Gate, Refusal, Reply, Role,
    Service, LEFT_PATIENCE, MAX_LEFT_ALL_CLIENTS, MAX_LEFT_KEPT, MAX_LEFT_PER_CLIENT,
    MAX_PANES_PER_CLIENT,
};
use mimir_core::access_server::AccessServer;
use mimir_core::audit::{AuditEntry, AuditError, AuditOutcome, AuditSink};
use mimir_core::store::Store;
use mimir_proto::control::{
    Change, Level, Levels, PaneInfo, RefusalCode, ServerMessage, Tool, WaitUntil,
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::timeout;

const PATIENCE: Duration = Duration::from_secs(20);

#[derive(Default)]
struct Log(Mutex<Vec<AuditEntry>>);

impl Log {
    /// What the log says of the calls of this tool, oldest first.
    fn outcomes_of(&self, tool: &str) -> Vec<AuditOutcome> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter(|entry| entry.tool == tool)
            .map(|entry| entry.outcome)
            .collect()
    }

    /// The same, once there are as many as expected or the time is up.
    async fn come_to(&self, tool: &str, wanted: &[AuditOutcome]) {
        for _ in 0..400 {
            if self.outcomes_of(tool).len() >= wanted.len() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(self.outcomes_of(tool), wanted, "{tool}");
    }
}

impl AuditSink for Log {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        self.0.lock().unwrap().push(entry.clone());
        Ok(())
    }
}

/// A tool the window was told to carry out, and the place for its answer.
struct Told {
    tool: Tool,
    answer: oneshot::Sender<Result<Carried, Refusal>>,
}

/// A window with pane 1 that hands every tool to the test.
struct Window {
    told: mpsc::UnboundedSender<Told>,
}

impl Executor for Window {
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>> {
        Box::pin(async {
            Ok(vec![PaneInfo {
                pane: 1,
                title: "shell 1".to_owned(),
                host: "localhost".to_owned(),
                active: true,
                minimized: false,
                zoomed: false,
                name: None,
                agent: None,
                tmux: false,
                folder: None,
                simple_commands_unasked: false,
            }])
        })
    }

    fn carry_out(&self, tool: Tool) -> Reply<'_, Result<Carried, Refusal>> {
        let (answer, carried) = oneshot::channel();
        let _ = self.told.send(Told { tool, answer });
        Box::pin(async move {
            match carried.await {
                Ok(carried) => carried,
                // The test let go of it: a window that never answers.
                Err(_) => std::future::pending().await,
            }
        })
    }

    fn confirm(&self, _question: Confirmation) -> Reply<'_, bool> {
        Box::pin(async { false })
    }
}

struct Setup {
    gate: Arc<Gate>,
    log: Arc<Log>,
    told: mpsc::UnboundedReceiver<Told>,
}

fn setup() -> Setup {
    let (tells, told) = mpsc::unbounded_channel();
    let log = Arc::new(Log::default());
    let gate = Arc::new(Gate::new(Arc::new(Window { told: tells }), log.clone()));
    gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: Levels {
            read: true,
            navigate: true,
            write: true,
            run: true,
        },
    });
    Setup { gate, log, told }
}

impl Setup {
    async fn next(&mut self) -> Told {
        timeout(PATIENCE, self.told.recv())
            .await
            .expect("the window is told in time")
            .expect("the gate is there")
    }
}

/// A call on a connection. Aborting it is what the server does with the
/// call of a client that is gone.
fn start(gate: &Arc<Gate>, connection: u64, tool: Tool) -> JoinHandle<ServerMessage> {
    let gate = gate.clone();
    tokio::spawn(async move {
        let client = ClientInfo {
            role: Role::Mcp,
            name: "claude-code".to_owned(),
        };
        // Who is let in is not what these tests are about.
        gate.let_in_unticketed(connection);
        gate.call_from(connection, &client, 7, tool).await
    })
}

fn open_pane() -> Tool {
    Tool::OpenPane {
        beside: None,
        side: None,
        name: None,
    }
}

/// On the old code the log held "allowed" and nothing more: the server
/// dropped the future of the call, and the entry of what became of it stood
/// behind an `await` that never came back.
#[tokio::test]
async fn a_client_that_disconnects_while_its_call_is_carried_out_leaves_the_true_outcome() {
    let mut setup = setup();
    let directory = tempfile::tempdir().unwrap();
    std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let path = directory.path().join("control.sock");
    // Over the socket a client comes with the key the user made for it.
    let data = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(data.path()).unwrap());
    setup.gate.use_store(store, data.path().to_owned());
    let made = setup
        .gate
        .make_client_unticketed("claude-code", Level::Run)
        .expect("a client");
    let hello = format!(
        "{{\"type\":\"hello\",\"protocol\":1,\"role\":\"mcp\",\"name\":\"x\",\"key\":\"{}\"}}\n",
        made.key.reveal()
    );
    let server = AccessServer::bind(&path, setup.gate.clone()).expect("the server starts");

    // One call the window carries out, one it refuses, each from a client
    // that is gone before the answer.
    let refusal = Refusal {
        code: RefusalCode::Busy,
        message: "The pane could not be opened.".to_owned(),
    };
    let mut expected = Vec::new();
    for (answer, outcome) in [
        (Ok(Carried::Opened { pane: 2 }), AuditOutcome::Done),
        (Err(refusal), AuditOutcome::Refused(RefusalCode::Busy)),
    ] {
        let stream = UnixStream::connect(&path).await.unwrap();
        let (reader, mut writer) = stream.into_split();
        let mut reader = BufReader::new(reader);
        writer.write_all(hello.as_bytes()).await.unwrap();
        let mut welcome = String::new();
        timeout(PATIENCE, reader.read_line(&mut welcome))
            .await
            .expect("a welcome in time")
            .unwrap();
        assert!(welcome.contains("welcome"), "{welcome}");
        writer
            .write_all(b"{\"type\":\"call\",\"id\":1,\"tool\":{\"type\":\"open_pane\"}}\n")
            .await
            .unwrap();
        let told = setup.next().await;
        assert_eq!(told.tool, open_pane());

        // The client goes, and the server has noticed.
        drop((reader, writer));
        let mut clients = server.watch_clients();
        timeout(PATIENCE, clients.wait_for(Vec::is_empty))
            .await
            .expect("the server notices in time")
            .expect("the server runs");
        told.answer
            .send(answer)
            .expect("the answer is still waited for");
        // Before the next client comes: the entry of what became of a call
        // is written aside, and two calls have no order among each other.
        expected.extend([AuditOutcome::Allowed, outcome]);
        setup.log.come_to("open_pane", &expected).await;
    }
    server.close().await;
}

/// The window never says what came of it: the log says that it is not
/// known. It says neither "done" nor "not carried out".
#[tokio::test(start_paused = true)]
async fn where_no_answer_comes_any_more_the_log_says_that_it_is_not_known() {
    let mut setup = setup();
    let running = start(&setup.gate, 1, Tool::ShowInbox {});
    let told = setup.next().await;
    running.abort();
    let _ = running.await;
    drop(told);
    assert_eq!(
        setup.log.outcomes_of("show_inbox"),
        [AuditOutcome::Allowed],
        "nothing is known yet, and nothing is said"
    );

    tokio::time::sleep(LEFT_PATIENCE + Duration::from_secs(1)).await;
    setup
        .log
        .come_to(
            "show_inbox",
            &[AuditOutcome::Allowed, AuditOutcome::Unknown],
        )
        .await;
}

/// Mimir ends while a tool is being carried out: the entry is written as
/// the runtime lets go of the call.
#[test]
fn a_call_that_ends_with_mimir_is_not_known_either() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let log = runtime.block_on(async {
        let mut setup = setup();
        let _running = start(&setup.gate, 1, Tool::ShowInbox {});
        let _told = setup.next().await;
        setup.log.clone()
    });
    drop(runtime);
    assert_eq!(
        log.outcomes_of("show_inbox"),
        [AuditOutcome::Allowed, AuditOutcome::Unknown]
    );
}

/// Before anything was handed to the window, the log can say more: nothing
/// was carried out.
#[tokio::test]
async fn a_client_that_leaves_before_anything_is_carried_out_is_said_to_have_left() {
    let mut setup = setup();
    let running = start(
        &setup.gate,
        1,
        Tool::WaitFor {
            pane: 1,
            until: Some(WaitUntil::Done),
            timeout_ms: 60_000,
        },
    );
    for _ in 0..400 {
        if setup.gate.waits() == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(setup.gate.waits(), 1, "the call waits");
    running.abort();
    let _ = running.await;

    setup
        .log
        .come_to(
            "wait_for",
            &[AuditOutcome::Allowed, AuditOutcome::ClientLeft],
        )
        .await;
    assert!(
        setup.told.try_recv().is_err(),
        "the window was told nothing"
    );
}

/// The panes a client opened count against its limit also if it was gone
/// before they were there. On the old code a client that left each time
/// opened any number.
#[tokio::test]
async fn a_pane_opened_for_a_client_that_left_counts_against_its_limit() {
    let mut setup = setup();
    for number in 0..MAX_PANES_PER_CLIENT {
        let running = start(&setup.gate, 1, open_pane());
        let told = setup.next().await;
        running.abort();
        let _ = running.await;
        let pane = 100 + u64::try_from(number).unwrap();
        told.answer
            .send(Ok(Carried::Opened { pane }))
            .expect("the answer is still waited for");
        let wanted = [AuditOutcome::Allowed, AuditOutcome::Done].repeat(number + 1);
        setup.log.come_to("open_pane", &wanted).await;
    }

    let answer = timeout(PATIENCE, start(&setup.gate, 2, open_pane()))
        .await
        .expect("answered in time")
        .unwrap();
    assert!(
        matches!(
            answer,
            ServerMessage::Refused {
                code: RefusalCode::RateLimited,
                ..
            }
        ),
        "{answer:?}"
    );
}

/// What the window says it did for `show_inbox`.
fn shown() -> Carried {
    Carried::Changed(Change::InboxShown {})
}

/// Finding R25 of the seventh review: a client that calls, leaves and comes
/// back had any number of tools under way, each for up to a minute. Fails
/// without the place each of them takes (`LeftWork`), or if a place is not
/// given back.
#[tokio::test]
async fn a_client_that_leaves_again_and_again_has_a_bound_on_what_goes_on() {
    let mut setup = setup();
    let mut waiting = Vec::new();
    for _ in 0..MAX_LEFT_PER_CLIENT {
        let running = start(&setup.gate, 1, Tool::ShowInbox {});
        waiting.push(setup.next().await);
        running.abort();
        let _ = running.await;
    }
    // Another connection of the same client: refused before anything is
    // carried out.
    let call = || start(&setup.gate, 2, Tool::ShowInbox {});
    let refused = timeout(PATIENCE, call()).await.expect("in time").unwrap();
    assert!(
        matches!(
            refused,
            ServerMessage::Refused {
                code: RefusalCode::RateLimited,
                ..
            }
        ),
        "{refused:?}"
    );
    assert!(setup.told.try_recv().is_err());

    for told in waiting {
        let _ = told.answer.send(Ok(shown()));
    }
    let done = [AuditOutcome::Done; MAX_LEFT_PER_CLIENT];
    for _ in 0..400 {
        let outcomes = setup.log.outcomes_of("show_inbox");
        let ended = outcomes.iter().filter(|one| **one == AuditOutcome::Done);
        if ended.count() == done.len() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // The places are given back right after the entries.
    let mut again = None;
    for _ in 0..400 {
        let running = start(&setup.gate, 2, Tool::ShowInbox {});
        if let Ok(Some(told)) = timeout(Duration::from_millis(50), setup.told.recv()).await {
            let _ = told.answer.send(Ok(shown()));
            again = Some(running.await.unwrap());
            break;
        }
        let _ = running.await;
    }
    assert!(
        again.is_some_and(|answer| !matches!(answer, ServerMessage::Refused { .. })),
        "there is room again"
    );
}

/// A call on a connection of a client that calls itself `name`.
fn start_as(
    gate: &Arc<Gate>,
    connection: u64,
    name: &str,
    tool: Tool,
) -> JoinHandle<ServerMessage> {
    let (gate, name) = (gate.clone(), name.to_owned());
    tokio::spawn(async move {
        let client = ClientInfo {
            role: Role::Mcp,
            name,
        };
        // Who is let in is not what these tests are about.
        gate.let_in_unticketed(connection);
        gate.call_from(connection, &client, 7, tool).await
    })
}

/// Leaves `rounds` tools behind, each under a name of its own, as a client
/// does that names itself anew for every connection. What the window was
/// told, unanswered.
async fn leave_behind(setup: &mut Setup, rounds: usize) -> Vec<Told> {
    let mut waiting = Vec::new();
    for round in 0..rounds {
        let name = format!("another-name-{round}");
        let connection = 1_000 + round as u64;
        let running = start_as(&setup.gate, connection, &name, Tool::ShowInbox {});
        waiting.push(setup.next().await);
        running.abort();
        let _ = running.await;
    }
    waiting
}

/// Finding C13 of the review of 24 December 2026: a client is known by the
/// name it gives itself, so one with a new name for every connection filled
/// all sixteen places, and every other client was refused for up to a
/// minute. Fails if `LeftWork::has_room` holds a client that left nothing
/// behind to the bound for all.
#[tokio::test]
async fn what_others_left_behind_shuts_no_other_client_out() {
    let mut setup = setup();
    let waiting = leave_behind(&mut setup, MAX_LEFT_ALL_CLIENTS).await;

    // A client that left nothing behind is served.
    let running = start_as(&setup.gate, 2, "claude-code", Tool::ShowInbox {});
    let told = setup.next().await;
    let _ = told.answer.send(Ok(shown()));
    let answer = timeout(PATIENCE, running).await.expect("in time").unwrap();
    assert!(
        !matches!(answer, ServerMessage::Refused { .. }),
        "{answer:?}"
    );

    // One that left something behind itself is held by the bound for all,
    // as before.
    let again = start_as(&setup.gate, 3, "another-name-0", Tool::ShowInbox {});
    let refused = timeout(PATIENCE, again).await.expect("in time").unwrap();
    assert!(
        matches!(
            refused,
            ServerMessage::Refused {
                code: RefusalCode::RateLimited,
                ..
            }
        ),
        "{refused:?}"
    );
    drop(waiting);
}

/// The other side of it: with names for the asking, the bound for all no
/// longer bounds what goes on. Fails if `LeftPlace::take` gives a place
/// beyond `MAX_LEFT_KEPT`: the tool that is left then is not waited for,
/// and the log says at once that what came of it is not known.
#[tokio::test]
async fn beyond_the_most_that_is_kept_a_tool_that_is_left_is_not_waited_for() {
    let mut setup = setup();
    let waiting = leave_behind(&mut setup, MAX_LEFT_KEPT).await;
    assert!(
        !setup
            .log
            .outcomes_of("show_inbox")
            .contains(&AuditOutcome::Unknown),
        "each of those is waited for"
    );

    let running = start_as(&setup.gate, 2, "one-more", Tool::ShowInbox {});
    let unanswered = setup.next().await;
    running.abort();
    let _ = running.await;
    let mut unknown = false;
    for _ in 0..400 {
        unknown = setup
            .log
            .outcomes_of("show_inbox")
            .contains(&AuditOutcome::Unknown);
        if unknown {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(unknown, "said at once, not after a minute");
    drop((waiting, unanswered));
}

/// A log that somebody else holds for a while. It counts the entries it
/// has taken.
struct SlowLog(Mutex<()>, AtomicUsize);

impl AuditSink for SlowLog {
    fn record(&self, _entry: &AuditEntry) -> Result<(), AuditError> {
        drop(self.0.lock().unwrap());
        self.1.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

/// A window that notes, each time it is handed a tool, how many entries
/// the log had taken by then.
struct WindowBehindTheLog {
    window: Window,
    log: Arc<SlowLog>,
    written_when_told: Arc<Mutex<Vec<usize>>>,
}

impl Executor for WindowBehindTheLog {
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>> {
        self.window.panes()
    }

    fn carry_out(&self, tool: Tool) -> Reply<'_, Result<Carried, Refusal>> {
        self.written_when_told
            .lock()
            .unwrap()
            .push(self.log.1.load(Ordering::SeqCst));
        self.window.carry_out(tool)
    }

    fn confirm(&self, question: Confirmation) -> Reply<'_, bool> {
        self.window.confirm(question)
    }
}

/// Finding R25: the entries were written on a thread of the core, so a log
/// that was held stopped everything else there. Fails (the timer fires only
/// after the log is free) if an entry of a call is written where it is
/// decided.
///
/// That the call itself waits for its entry is shown by order and not by
/// a look after a pause (finding TQ-4): the window notes, at the moment it
/// is handed the tool, how many entries the log had taken. Fails with 0
/// there if the gate hands a tool to the window before the entry of the
/// call is written (`Gate::call` in `src/access.rs`: the entry of the
/// asked call written behind `carry_out`, or not waited for).
#[tokio::test]
async fn a_log_that_is_held_stops_the_call_and_nothing_else() {
    let (tells, mut told) = mpsc::unbounded_channel();
    let log = Arc::new(SlowLog(Mutex::new(()), AtomicUsize::new(0)));
    let written_when_told = Arc::new(Mutex::new(Vec::new()));
    let window = WindowBehindTheLog {
        window: Window { told: tells },
        log: log.clone(),
        written_when_told: written_when_told.clone(),
    };
    let gate = Arc::new(Gate::new(Arc::new(window), log.clone()));
    gate.set_settings_unticketed(setup().gate.settings());
    let (free, wait) = std::sync::mpsc::channel::<()>();
    let (held, holds) = std::sync::mpsc::channel::<()>();
    let holder = {
        let log = log.clone();
        std::thread::spawn(move || {
            let _turn = log.0.lock().unwrap();
            let _ = held.send(());
            // At most this long, so that a failure is one and no deadlock.
            wait.recv_timeout(Duration::from_secs(5)).is_ok()
        })
    };
    holds.recv().unwrap();

    let running = start(&gate, 1, Tool::ShowInbox {});
    // The one thread of this runtime goes on meanwhile: this timer fires
    // while the log is held, which the holder says below. It is no wait
    // for something that must not happen.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let _ = free.send(());
    assert!(
        holder.join().unwrap(),
        "the timer fired while the log was held"
    );

    let told = timeout(PATIENCE, told.recv()).await.unwrap().unwrap();
    // Not before the entry is written: the log had taken it when the
    // window was handed the tool.
    let noted = written_when_told.lock().unwrap().clone();
    assert!(
        noted.first().is_some_and(|written| *written >= 1),
        "handed over before the entry was written: {noted:?}"
    );
    let _ = told.answer.send(Ok(shown()));
    let answer = timeout(PATIENCE, running).await.unwrap().unwrap();
    assert!(
        !matches!(answer, ServerMessage::Refused { .. }),
        "{answer:?}"
    );
}

/// A log that takes one entry and no more, and counts what it was owed.
#[derive(Default)]
struct FullAfterOne {
    taken: AtomicUsize,
    owed: AtomicUsize,
}

impl AuditSink for FullAfterOne {
    fn record(&self, _entry: &AuditEntry) -> Result<(), AuditError> {
        match self.taken.fetch_add(1, Ordering::SeqCst) {
            0 => Ok(()),
            _ => Err(AuditError),
        }
    }

    fn missing(&self) {
        self.owed.fetch_add(1, Ordering::SeqCst);
    }
}

/// "Allowed" stands in the log and what became of the call does not: that is
/// counted. Fails if the second entry of a call is dropped without a word
/// (`let _ = self.audit.record(..)` in the `Drop` of `Owed`).
#[tokio::test]
async fn a_second_entry_of_a_call_that_cannot_be_written_is_counted() {
    let (tells, mut told) = mpsc::unbounded_channel();
    let log = Arc::new(FullAfterOne::default());
    let gate = Arc::new(Gate::new(Arc::new(Window { told: tells }), log.clone()));
    gate.set_settings_unticketed(setup().gate.settings());
    let running = start(&gate, 1, Tool::ShowInbox {});
    let told = timeout(PATIENCE, told.recv()).await.unwrap().unwrap();
    let _ = told.answer.send(Ok(shown()));
    let answer = timeout(PATIENCE, running).await.unwrap().unwrap();
    assert!(
        !matches!(answer, ServerMessage::Refused { .. }),
        "{answer:?}"
    );
    // The answer comes after the entry was tried.
    assert_eq!(log.owed.load(Ordering::SeqCst), 1);
}
