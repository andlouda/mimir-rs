//! What the gate holds each client on a connection to (docs/SPEC.md,
//! "Grenzen je Client" and "Erlaubnisse, die bleiben"): how many calls it
//! makes, how many panes it opens, that a refused question rests, and to
//! whom and for what a permission for a pane is.
//!
//! The calls go through `Service::call_from`, as the server makes them. The
//! window is a small one that answers as the test says; the clock stands
//! still unless the test moves it.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mimir_core::access::{
    offer_for, AccessSettings, Allows, Carried, ClientInfo, Confirmation, Executor, Gate, Offer,
    Refusal, Reply, Role, Service, Verdict, CALLS_OF_ALL_CLIENTS, CALLS_OF_A_CLIENT, HELLOS,
    MAX_PANES_ALL_CLIENTS, MAX_PANES_PER_CLIENT, PANES_OPENED, REFUSED_REST_MS, RULE_KIND,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditOutcome, AuditSink};
use mimir_core::store::Store;
use mimir_proto::control::{
    Levels, NamedKey, PaneInfo, RefusalCode, ServerMessage, Tool, PROTOCOL,
};

const ID: u64 = 7;
const START: u64 = 1_000_000;

#[derive(Default)]
struct Log(Mutex<Vec<AuditEntry>>);

impl AuditSink for Log {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        self.0.lock().unwrap().push(entry.clone());
        Ok(())
    }
}

type Meanwhile = Arc<dyn Fn() + Send + Sync>;

/// A window with the panes 1 and 2, and every pane it opened.
struct Window {
    panes: Mutex<Vec<u64>>,
    answer: Mutex<Verdict>,
    questions: Mutex<Vec<(Confirmation, Offer)>>,
    carried: Mutex<Vec<Tool>>,
    /// The line at the cursor of every pane.
    line: Mutex<Option<String>>,
    /// What happens while a question stands.
    meanwhile: Mutex<Option<Meanwhile>>,
}

impl Executor for Window {
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>> {
        let panes: Vec<PaneInfo> = self
            .panes
            .lock()
            .unwrap()
            .iter()
            .map(|pane| PaneInfo {
                pane: *pane,
                title: String::new(),
                host: String::new(),
                active: false,
                minimized: false,
                zoomed: false,
                name: None,
                agent: None,
                tmux: false,
                folder: None,
                simple_commands_unasked: false,
            })
            .collect();
        Box::pin(async move { Ok(panes) })
    }

    fn carry_out(&self, tool: Tool) -> Reply<'_, Result<Carried, Refusal>> {
        let answer = if matches!(tool, Tool::OpenPane { .. }) {
            let mut panes = self.panes.lock().unwrap();
            let pane = panes.iter().max().copied().unwrap_or(0) + 1;
            panes.push(pane);
            Carried::Opened { pane }
        } else {
            Carried::Done
        };
        self.carried.lock().unwrap().push(tool);
        Box::pin(async move { Ok(answer) })
    }

    fn confirm(&self, _question: Confirmation) -> Reply<'_, bool> {
        Box::pin(async { false })
    }

    fn confirm_offer(&self, question: Confirmation, offer: Offer) -> Reply<'_, Verdict> {
        self.questions.lock().unwrap().push((question, offer));
        let meanwhile = self.meanwhile.lock().unwrap().clone();
        if let Some(meanwhile) = meanwhile {
            meanwhile();
        }
        let answer = *self.answer.lock().unwrap();
        Box::pin(async move { answer })
    }

    fn shell_waits(&self, _pane: u64) -> Reply<'_, Option<bool>> {
        Box::pin(async { Some(true) })
    }

    fn cursor_line(&self, _pane: u64) -> Reply<'_, Option<String>> {
        let line = self.line.lock().unwrap().clone();
        Box::pin(async move { line })
    }
}

struct Setup {
    gate: Arc<Gate>,
    window: Arc<Window>,
    log: Arc<Log>,
    now: Arc<AtomicU64>,
    /// Where the rules are kept.
    data: tempfile::TempDir,
}

fn setup() -> Setup {
    let window = Arc::new(Window {
        panes: Mutex::new(vec![1, 2]),
        answer: Mutex::new(Verdict::Once),
        questions: Mutex::new(Vec::new()),
        carried: Mutex::new(Vec::new()),
        line: Mutex::new(None),
        meanwhile: Mutex::new(None),
    });
    let log = Arc::new(Log::default());
    let now = Arc::new(AtomicU64::new(START));
    let clock = now.clone();
    let gate = Arc::new(Gate::with_clock(window.clone(), log.clone(), move || {
        clock.load(Ordering::SeqCst)
    }));
    gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: Levels {
            read: true,
            navigate: true,
            write: true,
            run: true,
        },
    });
    let data = tempfile::tempdir().unwrap();
    let store = Store::open(data.path()).unwrap();
    gate.use_store(Arc::new(store), data.path().to_owned());
    Setup {
        gate,
        window,
        log,
        now,
        data,
    }
}

impl Setup {
    fn says(&self, verdict: Verdict) {
        *self.window.answer.lock().unwrap() = verdict;
    }

    fn asked(&self) -> usize {
        self.window.questions.lock().unwrap().len()
    }

    fn carried(&self) -> usize {
        self.window.carried.lock().unwrap().len()
    }

    fn entries(&self) -> Vec<AuditEntry> {
        self.log.0.lock().unwrap().clone()
    }

    fn pass(&self, milliseconds: u64) {
        self.now.fetch_add(milliseconds, Ordering::SeqCst);
    }

    /// A call of the client "claude-code" on this connection.
    async fn call(&self, connection: u64, tool: Tool) -> ServerMessage {
        self.call_as(connection, "claude-code", tool).await
    }

    async fn call_as(&self, connection: u64, name: &str, tool: Tool) -> ServerMessage {
        let client = ClientInfo {
            role: Role::Mcp,
            name: name.to_owned(),
        };
        // Who is let in is not what these tests are about.
        self.gate.let_in_unticketed(connection);
        let call = self.gate.call_from(connection, &client, ID, tool);
        tokio::time::timeout(Duration::from_secs(20), call)
            .await
            .expect("the gate answers in time")
    }
}

fn code(answer: &ServerMessage) -> Option<RefusalCode> {
    match answer {
        ServerMessage::Refused { code, .. } => Some(*code),
        _ => None,
    }
}

fn key(pane: u64, key: NamedKey) -> Tool {
    Tool::SendKey { pane, key }
}

fn close(pane: u64) -> Tool {
    Tool::ClosePane { pane }
}

fn run(pane: u64, command: &str) -> Tool {
    Tool::RunCommand {
        pane,
        command: command.to_owned(),
    }
}

fn open() -> Tool {
    Tool::OpenPane {
        beside: None,
        side: None,
        name: None,
    }
}

// ---------------------------------------------------------------------------
// Whose permission it is, and for what.

/// Finding C6: "for this pane", given for Escape, let Ctrl+C and Ctrl+D
/// through as well.
#[tokio::test]
async fn a_permission_for_a_key_covers_that_key_and_no_other() {
    let setup = setup();
    setup.says(Verdict::ForPane);
    assert_eq!(code(&setup.call(1, key(1, NamedKey::Escape)).await), None);
    assert_eq!(setup.asked(), 1);
    assert_eq!(setup.window.questions.lock().unwrap()[0].1, Offer::Pane);

    setup.says(Verdict::Refuse);
    assert_eq!(code(&setup.call(1, key(1, NamedKey::Escape)).await), None);
    assert_eq!(setup.asked(), 1, "the key itself is not asked again");
    for (number, other) in [
        key(1, NamedKey::CtrlC),
        key(1, NamedKey::CtrlD),
        key(2, NamedKey::Escape),
        Tool::SendEnter { pane: 1 },
        close(1),
    ]
    .into_iter()
    .enumerate()
    {
        let answer = setup.call(1, other.clone()).await;
        assert_eq!(code(&answer), Some(RefusalCode::NotConfirmed), "{other:?}");
        assert_eq!(setup.asked(), 2 + number, "{other:?}");
    }
}

#[tokio::test]
async fn no_rule_covers_a_key() {
    let setup = setup();
    for named in [NamedKey::Escape, NamedKey::CtrlC, NamedKey::CtrlD] {
        assert_eq!(offer_for(&key(1, named)), Offer::Pane, "{named:?}");
    }
    assert!(!Offer::Pane.offers(Verdict::Always));
    assert!(!setup.gate.add_rule(&Allows::Tool("send_key".to_owned())));

    // A window that answers "always" all the same is not believed.
    setup.says(Verdict::Always);
    let answer = setup.call(1, key(1, NamedKey::Escape)).await;
    assert_eq!(code(&answer), Some(RefusalCode::NotConfirmed));
    assert!(setup.gate.rules().is_empty());

    // One that was kept before keys had no rules allows nothing any more.
    let store = Store::open(setup.data.path()).unwrap();
    let id = Store::new_id().unwrap();
    store
        .put(RULE_KIND, &id, &serde_json::json!({"tool": "send_key"}))
        .unwrap();
    assert!(setup.gate.rules().is_empty());
    setup.says(Verdict::Refuse);
    let answer = setup.call(1, key(1, NamedKey::CtrlC)).await;
    assert_eq!(code(&answer), Some(RefusalCode::NotConfirmed));
    assert_eq!(setup.carried(), 0);
}

/// Finding G12: every agent that starts `mimir mcp` has the same name, and
/// any process can take it. The permission is for the connection it was
/// asked on.
#[tokio::test]
async fn a_permission_is_for_the_connection_it_was_given_to_and_ends_with_it() {
    let setup = setup();
    setup.says(Verdict::ForPane);
    assert_eq!(code(&setup.call(1, close(1)).await), None);
    setup.says(Verdict::CommandForPane(2));
    assert_eq!(code(&setup.call(1, run(1, "git status")).await), None);
    assert_eq!(setup.asked(), 2);

    // The same client goes on unasked.
    setup.says(Verdict::Refuse);
    assert_eq!(code(&setup.call(1, close(1)).await), None);
    assert_eq!(code(&setup.call(1, run(1, "git status -s")).await), None);
    assert_eq!(setup.asked(), 2);

    // Another one of that name is asked.
    let answer = setup.call(2, close(1)).await;
    assert_eq!(code(&answer), Some(RefusalCode::NotConfirmed));
    let answer = setup.call(2, run(1, "git status")).await;
    assert_eq!(code(&answer), Some(RefusalCode::NotConfirmed));
    assert_eq!(setup.asked(), 4);

    // The end of another connection takes nothing away, that of its own
    // does.
    setup.gate.left(2);
    assert_eq!(code(&setup.call(1, close(1)).await), None);
    setup.gate.left(1);
    setup.pass(REFUSED_REST_MS);
    let answer = setup.call(1, close(1)).await;
    assert_eq!(code(&answer), Some(RefusalCode::NotConfirmed));
    assert_eq!(setup.asked(), 5);
}

/// Finding G12: the permission was kept before the pane was looked at once
/// more, and stayed when the isolation was lifted.
#[tokio::test]
async fn nothing_is_kept_for_a_pane_that_was_isolated_while_the_question_stood() {
    for lifted in [false, true] {
        for (tool, verdict) in [
            (close(1), Verdict::ForPane),
            (close(1), Verdict::Always),
            (run(1, "git status"), Verdict::CommandForPane(2)),
            (run(1, "git status"), Verdict::CommandAlways(2)),
        ] {
            let what = format!("{tool:?} {verdict:?} lifted: {lifted}");
            let setup = setup();
            setup.says(verdict);
            let gate = setup.gate.clone();
            *setup.window.meanwhile.lock().unwrap() = Some(Arc::new(move || {
                gate.set_isolated_unticketed(1, true);
                if lifted {
                    gate.set_isolated_unticketed(1, false);
                }
            }));
            let answer = setup.call(1, tool.clone()).await;
            // The yes to this one call holds where the pane can be reached.
            let refused = (!lifted).then_some(RefusalCode::UnknownPane);
            assert_eq!(code(&answer), refused, "{what}");

            *setup.window.meanwhile.lock().unwrap() = None;
            setup.gate.set_isolated_unticketed(1, false);
            assert!(setup.gate.rules().is_empty(), "{what}");
            setup.says(Verdict::Refuse);
            let answer = setup.call(1, tool).await;
            assert_eq!(code(&answer), Some(RefusalCode::NotConfirmed), "{what}");
            assert_eq!(setup.asked(), 2, "{what}");
        }
    }
}

// ---------------------------------------------------------------------------
// How much a client does.

/// Finding G13: a loop of `list_panes` pushed older entries out of the log.
#[tokio::test]
async fn a_client_in_a_loop_is_refused_and_does_not_fill_the_log() {
    let setup = setup();
    for number in 0..CALLS_OF_A_CLIENT.at_once {
        let answer = setup.call(1, Tool::ListPanes {}).await;
        assert_eq!(code(&answer), None, "{number}");
    }
    let before = setup.entries().len();
    for _ in 0..500 {
        // Also under the same name on a new connection.
        let answer = setup.call(2, Tool::ListPanes {}).await;
        assert_eq!(code(&answer), Some(RefusalCode::RateLimited));
    }
    let entries = setup.entries();
    assert_eq!(entries.len(), before + 1, "one entry says so");
    let last = entries.last().unwrap();
    assert_eq!(
        last.outcome,
        AuditOutcome::Refused(RefusalCode::RateLimited)
    );

    // Another client goes on, and with time so does this one.
    let answer = setup.call_as(3, "another", Tool::ListPanes {}).await;
    assert_eq!(code(&answer), None);
    setup.pass(CALLS_OF_A_CLIENT.every_ms);
    assert_eq!(code(&setup.call(1, Tool::ListPanes {}).await), None);
    let answer = setup.call(1, Tool::ListPanes {}).await;
    assert_eq!(code(&answer), Some(RefusalCode::RateLimited));
}

#[tokio::test]
async fn a_client_with_a_new_name_every_time_is_held_by_the_limit_for_all() {
    let setup = setup();
    let mut admitted = 0;
    for number in 0..2 * CALLS_OF_ALL_CLIENTS.at_once {
        let name = format!("client-{number}");
        let answer = setup.call_as(number + 1, &name, Tool::ListPanes {}).await;
        admitted += u64::from(code(&answer).is_none());
    }
    assert_eq!(admitted, CALLS_OF_ALL_CLIENTS.at_once);
}

#[test]
fn hellos_have_a_limit_and_do_not_fill_the_log() {
    let setup = setup();
    for number in 0..HELLOS.at_once {
        let hello = setup.gate.hello(PROTOCOL, "mcp", "an agent");
        assert!(hello.is_ok(), "{number}");
    }
    let before = setup.entries().len();
    for _ in 0..100 {
        let answer = setup.gate.hello(PROTOCOL, "mcp", "an agent").unwrap_err();
        assert_eq!(code(&answer), Some(RefusalCode::RateLimited));
    }
    assert_eq!(setup.entries().len(), before + 1);
    setup.pass(HELLOS.every_ms);
    assert!(setup.gate.hello(PROTOCOL, "mcp", "an agent").is_ok());
}

#[tokio::test]
async fn a_client_has_only_so_many_panes_open() {
    let setup = setup();
    let mut opened = Vec::new();
    for _ in 0..MAX_PANES_PER_CLIENT {
        match setup.call(1, open()).await {
            ServerMessage::Opened { pane, .. } => opened.push(pane),
            other => panic!("not opened: {other:?}"),
        }
    }
    // Neither here nor on a new connection of the same name.
    for connection in [1, 2] {
        let answer = setup.call(connection, open()).await;
        assert_eq!(code(&answer), Some(RefusalCode::RateLimited));
    }
    assert_eq!(setup.carried(), MAX_PANES_PER_CLIENT);

    // Closing one makes room for one.
    setup.gate.forget_pane(opened[0]);
    assert_eq!(code(&setup.call(1, open()).await), None);
    let answer = setup.call(1, open()).await;
    assert_eq!(code(&answer), Some(RefusalCode::RateLimited));
}

#[tokio::test]
async fn all_clients_together_have_only_so_many_panes_open() {
    let setup = setup();
    // Slowly, so that it is the number of panes that ends it.
    for number in 0..MAX_PANES_ALL_CLIENTS as u64 {
        let name = format!("client-{number}");
        let answer = setup.call_as(number + 1, &name, open()).await;
        assert_eq!(code(&answer), None, "{number}");
        setup.pass(PANES_OPENED.every_ms);
    }
    let answer = setup.call_as(99, "one-more", open()).await;
    assert_eq!(code(&answer), Some(RefusalCode::RateLimited));
}

/// A pane that is detached is gone from the window, and its program runs
/// on: without a pace a client could open one after another.
#[tokio::test]
async fn panes_that_are_let_go_at_once_are_opened_only_so_fast() {
    let setup = setup();
    let mut opened = 0;
    for _ in 0..2 * PANES_OPENED.at_once {
        if let ServerMessage::Opened { pane, .. } = setup.call(1, open()).await {
            opened += 1;
            setup.gate.forget_pane(pane);
        }
    }
    assert_eq!(opened, PANES_OPENED.at_once);
}

/// Finding G13: a client that asks again and again wears the user down, or
/// catches a click meant for something else.
#[tokio::test]
async fn a_refused_question_is_not_put_again_at_once() {
    let setup = setup();
    setup.says(Verdict::Refuse);
    let answer = setup.call(1, close(1)).await;
    assert_eq!(code(&answer), Some(RefusalCode::NotConfirmed));
    assert_eq!(setup.asked(), 1);

    setup.says(Verdict::Once);
    // Not by this client, and not by one that calls itself otherwise.
    for (connection, name) in [(1, "claude-code"), (2, "another")] {
        let answer = setup.call_as(connection, name, close(1)).await;
        assert_eq!(code(&answer), Some(RefusalCode::RateLimited), "{name}");
    }
    assert_eq!(setup.asked(), 1);
    assert_eq!(setup.carried(), 0);
    // Something else is asked.
    assert_eq!(code(&setup.call(1, close(2)).await), None);
    assert_eq!(setup.asked(), 2);

    // After a while it may be asked once more.
    setup.pass(REFUSED_REST_MS - 1);
    let answer = setup.call(1, close(1)).await;
    assert_eq!(code(&answer), Some(RefusalCode::RateLimited));
    setup.pass(1);
    assert_eq!(code(&setup.call(1, close(1)).await), None);
    assert_eq!(setup.asked(), 3);
    // What was allowed once is asked again as before.
    assert_eq!(code(&setup.call(1, close(1)).await), None);
    assert_eq!(setup.asked(), 4);
}

/// Enter is about the line it would run: another line is another question.
#[tokio::test]
async fn enter_on_another_line_is_another_question() {
    let setup = setup();
    let enter = Tool::SendEnter { pane: 1 };
    *setup.window.line.lock().unwrap() = Some("$ make".to_owned());
    setup.says(Verdict::Refuse);
    let answer = setup.call(1, enter.clone()).await;
    assert_eq!(code(&answer), Some(RefusalCode::NotConfirmed));
    let answer = setup.call(1, enter.clone()).await;
    assert_eq!(code(&answer), Some(RefusalCode::RateLimited));

    *setup.window.line.lock().unwrap() = Some("$ make test".to_owned());
    let answer = setup.call(1, enter).await;
    assert_eq!(code(&answer), Some(RefusalCode::NotConfirmed));
    assert_eq!(setup.asked(), 2);
}

/// While a question rests, a pane that was isolated answers as one that is
/// not there.
#[tokio::test]
async fn a_resting_question_tells_nothing_of_an_isolated_pane() {
    let setup = setup();
    setup.says(Verdict::Refuse);
    setup.call(1, close(1)).await;
    setup.gate.set_isolated_unticketed(1, true);
    let isolated = setup.call(1, close(1)).await;
    let missing = setup.call(1, close(77)).await;
    assert_eq!(isolated, missing);
    assert_eq!(code(&isolated), Some(RefusalCode::UnknownPane));
}
