//! `remove_forward` ends unasked only a forward the same client opened
//! (`docs/SPEC.md`, "Weiterleitungen der Steuerschnittstelle"; finding L3
//! of the audit of the control interface, 24 December 2026). Until then it
//! ended any forward of a profile that is no server, also the user's own,
//! at level 2 and without a question.
//!
//! The window behind the gate is a small one that remembers what it was
//! asked and says what a test tells it about a forward.

use std::sync::{Arc, Mutex};

use mimir_core::access::{
    AccessSettings, Carried, ClientInfo, Confirmation, Executor, Gate, Offer, Refusal, Reply, Role,
    Service, Verdict,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditOutcome, AuditSink};
use mimir_proto::control::{Levels, PaneInfo, RefusalCode, ServerMessage, Tool};

const ID: u64 = 7;
const PROFILE: &str = "0123456789abcdef0123456789abcdef";

struct Log(Mutex<Vec<AuditEntry>>);

impl AuditSink for Log {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        self.0.lock().unwrap().push(entry.clone());
        Ok(())
    }
}

struct Window {
    /// Whether the forward that stands is one a client opened, as the
    /// window saw it.
    of_a_client: Mutex<bool>,
    answer: Mutex<Verdict>,
    questions: Mutex<Vec<Confirmation>>,
    offers: Mutex<Vec<Offer>>,
    carried: Mutex<Vec<Tool>>,
}

impl Executor for Window {
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn carry_out(&self, tool: Tool) -> Reply<'_, Result<Carried, Refusal>> {
        self.carried.lock().unwrap().push(tool);
        Box::pin(async { Ok(Carried::Done) })
    }

    fn confirm(&self, question: Confirmation) -> Reply<'_, bool> {
        self.questions.lock().unwrap().push(question);
        Box::pin(async { false })
    }

    fn confirm_offer(&self, question: Confirmation, offer: Offer) -> Reply<'_, Verdict> {
        self.questions.lock().unwrap().push(question);
        self.offers.lock().unwrap().push(offer);
        let answer = *self.answer.lock().unwrap();
        Box::pin(async move { answer })
    }

    fn forward_of_a_client(&self, _profile: String, _local_port: u16) -> Reply<'_, bool> {
        let said = *self.of_a_client.lock().unwrap();
        Box::pin(async move { said })
    }
}

struct Setup {
    gate: Gate,
    window: Arc<Window>,
    log: Arc<Log>,
}

fn setup() -> Setup {
    let window = Arc::new(Window {
        of_a_client: Mutex::new(true),
        answer: Mutex::new(Verdict::Once),
        questions: Mutex::new(Vec::new()),
        offers: Mutex::new(Vec::new()),
        carried: Mutex::new(Vec::new()),
    });
    let log = Arc::new(Log(Mutex::new(Vec::new())));
    let gate = Gate::with_clock(window.clone(), log.clone(), || 1_000_000);
    gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: Levels {
            read: true,
            navigate: true,
            write: true,
            run: true,
        },
    });
    Setup { gate, window, log }
}

fn client() -> ClientInfo {
    ClientInfo {
        role: Role::Mcp,
        name: "claude-code".to_owned(),
    }
}

fn add(local_port: u16) -> Tool {
    Tool::AddForward {
        profile: PROFILE.to_owned(),
        local_port,
        remote_host: None,
        remote_port: 3000,
    }
}

fn remove(local_port: u16) -> Tool {
    Tool::RemoveForward {
        profile: PROFILE.to_owned(),
        local_port,
    }
}

async fn call_over(setup: &Setup, connection: u64, tool: Tool) -> ServerMessage {
    // Who is let in is not what these tests are about.
    setup.gate.let_in_unticketed(connection);
    setup.gate.call_from(connection, &client(), ID, tool).await
}

fn is_done(answer: &ServerMessage) -> bool {
    matches!(answer, ServerMessage::Done { id: ID, .. })
}

fn code_of(answer: &ServerMessage) -> RefusalCode {
    match answer {
        ServerMessage::Refused { code, .. } => *code,
        other => panic!("not refused: {other:?}"),
    }
}

fn questions(setup: &Setup) -> Vec<Tool> {
    setup
        .window
        .questions
        .lock()
        .unwrap()
        .iter()
        .map(|question| question.tool.clone())
        .collect()
}

fn says(setup: &Setup, verdict: Verdict) {
    *setup.window.answer.lock().unwrap() = verdict;
}

/// The finding. A forward nobody opened through the gate is the user's:
/// ending it asks, with once and no, and a no ends nothing. Fails if
/// `Gate::decide` no longer asks `ends_a_forward_of_the_users`.
#[tokio::test]
async fn ending_a_forward_the_client_did_not_open_asks_the_user_and_a_no_ends_nothing() {
    let setup = setup();
    says(&setup, Verdict::Refuse);

    let answer = call_over(&setup, 1, remove(8080)).await;

    assert_eq!(code_of(&answer), RefusalCode::NotConfirmed);
    assert_eq!(questions(&setup), [remove(8080)]);
    assert_eq!(*setup.window.offers.lock().unwrap(), [Offer::Once]);
    assert!(setup.window.carried.lock().unwrap().is_empty());
    assert_eq!(
        setup.log.0.lock().unwrap().last().unwrap().outcome,
        AuditOutcome::Refused(RefusalCode::NotConfirmed)
    );

    // With the yes it is ended, and no answer makes it lasting.
    says(&setup, Verdict::Always);
    let answer = call_over(&setup, 1, remove(8081)).await;
    assert_eq!(code_of(&answer), RefusalCode::NotConfirmed);
    says(&setup, Verdict::Once);
    let answer = call_over(&setup, 1, remove(8082)).await;
    assert!(is_done(&answer), "{answer:?}");
    assert!(setup.gate.rules().is_empty());
}

/// What a client opened itself it ends without a question, once.
#[tokio::test]
async fn a_client_ends_its_own_forward_unasked_and_only_once() {
    let setup = setup();
    assert!(is_done(&call_over(&setup, 1, add(8080)).await));
    let asked_for_opening = questions(&setup).len();
    assert_eq!(asked_for_opening, 1);
    says(&setup, Verdict::Refuse);

    let ended = call_over(&setup, 1, remove(8080)).await;

    assert!(is_done(&ended), "{ended:?}");
    assert_eq!(questions(&setup).len(), asked_for_opening);
    // It is gone: whatever stands on that port next is not this client's.
    let again = call_over(&setup, 1, remove(8080)).await;
    assert_eq!(code_of(&again), RefusalCode::NotConfirmed);
    // Another port of the same profile was never its own.
    let other = call_over(&setup, 1, remove(8081)).await;
    assert_eq!(code_of(&other), RefusalCode::NotConfirmed);
}

/// "Itself" is the connection: another connection asks, also under the
/// same name, and so does a call over no connection, and the same client
/// after it has left and come back.
#[tokio::test]
async fn another_connection_does_not_end_it_unasked_whatever_it_calls_itself() {
    let setup = setup();
    assert!(is_done(&call_over(&setup, 1, add(8080)).await));
    assert!(is_done(&call_over(&setup, 1, add(8081)).await));
    says(&setup, Verdict::Refuse);

    let other = call_over(&setup, 2, remove(8080)).await;
    let nobody = call_over(&setup, 0, remove(8080)).await;
    assert_eq!(code_of(&other), RefusalCode::NotConfirmed);
    // Not asked again at once (the question was just refused), and not
    // let through either.
    assert!(
        matches!(nobody, ServerMessage::Refused { .. }),
        "{nobody:?}"
    );

    setup.gate.left(1);
    let back = call_over(&setup, 1, remove(8081)).await;
    assert_eq!(code_of(&back), RefusalCode::NotConfirmed);
    assert!(setup
        .window
        .carried
        .lock()
        .unwrap()
        .iter()
        .all(|tool| matches!(tool, Tool::AddForward { .. })));
}

/// The gate's memory is not enough: the forward may have ended with its
/// connection and the user may have opened one on the same port. The
/// window says whether what stands there is still a client's; if not, or
/// if it cannot tell, the user is asked. Fails if
/// `ends_a_forward_of_the_users` stops asking the executor.
#[tokio::test]
async fn a_forward_the_window_no_longer_knows_as_a_clients_asks() {
    let setup = setup();
    assert!(is_done(&call_over(&setup, 1, add(8080)).await));
    *setup.window.of_a_client.lock().unwrap() = false;
    says(&setup, Verdict::Refuse);

    let answer = call_over(&setup, 1, remove(8080)).await;

    assert_eq!(code_of(&answer), RefusalCode::NotConfirmed);
    assert_eq!(questions(&setup).last(), Some(&remove(8080)));
}

/// Finding GF-M3 of the review: a client that gives its place among the
/// connections to another is in the log, and the entry says whether
/// something the user had given to that connection went with it. Fails if
/// `Gate::note_gave_way` writes nothing, or the same word for both.
#[tokio::test]
async fn a_client_that_gave_way_is_logged_with_what_went_with_its_connection() {
    let setup = setup();
    assert!(is_done(&call_over(&setup, 1, add(8080)).await));

    setup.gate.gave_way(1, &client());
    setup.gate.gave_way(2, &client());

    let log = setup.log.0.lock().unwrap();
    let last: Vec<(&str, &str, &str)> = log
        .iter()
        .rev()
        .take(2)
        .rev()
        .map(|entry| (entry.role, entry.client.as_str(), entry.tool))
        .collect();
    assert_eq!(
        last,
        [
            ("mcp", "claude-code", "gave_way_losing_permissions"),
            ("mcp", "claude-code", "gave_way"),
        ]
    );
}
