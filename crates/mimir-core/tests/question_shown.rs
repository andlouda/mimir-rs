//! A question to the user never runs out unseen (docs/SPEC.md,
//! "Rückbestätigung"): the user's time to answer counts from the moment the
//! window shows the question, not from the call; a question that waits
//! behind another gets its whole time once it is shown; and however the
//! window behaves, a call that asks ends in bounded time, as a no.
//!
//! The clock of these tests is tokio's, paused: time passes only where a
//! test or the gate waits for it.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use mimir_core::access::{
    AccessSettings, Carried, ClientInfo, Confirmation, Executor, Gate, Offer, Refusal, Reply, Role,
    Service, Shown, Verdict, CONFIRM_PATIENCE, QUEUE_PATIENCE,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditOutcome, AuditSink};
use mimir_proto::control::{Levels, PaneInfo, RefusalCode, ServerMessage, Tool};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::Instant;

const ALL: Levels = Levels {
    read: true,
    navigate: true,
    write: true,
    run: true,
};

/// Keeps every entry.
#[derive(Default)]
struct Log(Mutex<Vec<AuditEntry>>);

impl Log {
    fn outcomes(&self) -> Vec<AuditOutcome> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .map(|entry| entry.outcome)
            .collect()
    }
}

impl AuditSink for Log {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        self.0.lock().unwrap().push(entry.clone());
        Ok(())
    }
}

/// A question as the window got it.
struct Asked {
    question: Confirmation,
    shown: Shown,
    answer: oneshot::Sender<Verdict>,
}

/// A window with the panes 1, 2 and 3 that hands every question to the
/// test, which shows and answers it when it likes.
struct Window {
    asks: mpsc::UnboundedSender<Asked>,
}

fn pane(number: u64) -> PaneInfo {
    PaneInfo {
        pane: number,
        title: format!("shell {number}"),
        host: "localhost".to_owned(),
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

impl Executor for Window {
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>> {
        Box::pin(async { Ok(vec![pane(1), pane(2), pane(3)]) })
    }

    fn carry_out(&self, _tool: Tool) -> Reply<'_, Result<Carried, Refusal>> {
        Box::pin(async { Ok(Carried::Done) })
    }

    /// The old way of asking, without a word of when the question is
    /// shown. The gate must not take it: here it is a no.
    fn confirm(&self, _question: Confirmation) -> Reply<'_, bool> {
        Box::pin(async { false })
    }

    fn ask_user(&self, question: Confirmation, _offer: Offer, shown: Shown) -> Reply<'_, Verdict> {
        let (answer, verdict) = oneshot::channel();
        let _ = self.asks.send(Asked {
            question,
            shown,
            answer,
        });
        Box::pin(async move { verdict.await.unwrap_or(Verdict::Refuse) })
    }
}

struct Setup {
    gate: Arc<Gate>,
    log: Arc<Log>,
    asks: mpsc::UnboundedReceiver<Asked>,
}

fn setup() -> Setup {
    let (asks, asked) = mpsc::unbounded_channel();
    let log = Arc::new(Log::default());
    let gate = Arc::new(Gate::new(Arc::new(Window { asks }), log.clone()));
    gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: ALL,
    });
    Setup {
        gate,
        log,
        asks: asked,
    }
}

fn start(setup: &Setup, id: u64, tool: Tool) -> JoinHandle<ServerMessage> {
    let gate = setup.gate.clone();
    tokio::spawn(async move {
        let client = ClientInfo {
            role: Role::Mcp,
            name: "claude-code".to_owned(),
        };
        gate.call(&client, id, tool).await
    })
}

/// The next question the window gets. A gate that never asks this way
/// fails here, at once: nothing else in these tests passes the time.
async fn next(setup: &mut Setup) -> Asked {
    tokio::time::timeout(Duration::from_secs(1), setup.asks.recv())
        .await
        .expect("the gate puts the question to the window, with what tells it is shown")
        .expect("the window is still there")
}

fn not_confirmed(answer: &ServerMessage) -> bool {
    matches!(
        answer,
        ServerMessage::Refused {
            code: RefusalCode::NotConfirmed,
            ..
        }
    )
}

#[test]
fn a_question_ends_well_before_mimir_mcp_gives_up_on_its_call() {
    // A question waits at most this long to be shown and then gives the
    // user their time: a whole question in front of it fits into the wait.
    assert_eq!(CONFIRM_PATIENCE, Duration::from_secs(120));
    assert!(QUEUE_PATIENCE > CONFIRM_PATIENCE);
    // Both together, and room for the window to carry the call out, stay
    // below the time `mimir mcp` waits for an answer: a client never hears
    // "unknown" where the answer is a plain no.
    assert!(
        QUEUE_PATIENCE + CONFIRM_PATIENCE + Duration::from_secs(30)
            <= mimir_core::mcp::CALL_PATIENCE
    );
}

#[tokio::test(start_paused = true)]
async fn a_question_shown_at_once_and_not_answered_is_a_no_after_its_time() {
    let mut setup = setup();
    let begun = Instant::now();
    let running = start(&setup, 1, Tool::SendEnter { pane: 1 });
    let mut asked = next(&mut setup).await;
    assert_eq!(asked.question.tool, Tool::SendEnter { pane: 1 });
    assert_eq!(asked.shown.patience(), CONFIRM_PATIENCE);
    asked.shown.now();

    let answer = running.await.unwrap();

    assert!(not_confirmed(&answer), "{answer:?}");
    let took = begun.elapsed();
    assert!(
        took >= CONFIRM_PATIENCE && took < CONFIRM_PATIENCE + Duration::from_secs(1),
        "{took:?}"
    );
    // The gate has let go: a yes now reaches nobody.
    assert!(asked.answer.send(Verdict::Once).is_err());
}

#[tokio::test(start_paused = true)]
async fn a_question_that_is_never_shown_is_a_no_after_its_time_in_the_queue() {
    let mut setup = setup();
    let begun = Instant::now();
    let running = start(&setup, 1, Tool::SendEnter { pane: 1 });
    // The window takes the question and never shows it.
    let _asked = next(&mut setup).await;

    let answer = running.await.unwrap();

    assert!(not_confirmed(&answer), "{answer:?}");
    let took = begun.elapsed();
    assert!(
        took >= QUEUE_PATIENCE && took < QUEUE_PATIENCE + Duration::from_secs(1),
        "{took:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_question_behind_an_unanswered_one_gets_its_whole_time_once_it_is_shown() {
    let mut setup = setup();
    let begun = Instant::now();
    // Two clients ask a second apart; the window shows the first.
    let first = start(
        &setup,
        1,
        Tool::NamePane {
            pane: 1,
            name: "build".to_owned(),
        },
    );
    let mut a = next(&mut setup).await;
    a.shown.now();
    tokio::time::sleep(Duration::from_secs(1)).await;
    let second = start(&setup, 2, Tool::SendEnter { pane: 2 });
    let mut b = next(&mut setup).await;

    // Nobody answers the first: it is a no after its time, and only then
    // does the second come to the front.
    let first = first.await.unwrap();
    assert!(not_confirmed(&first), "{first:?}");
    assert!(begun.elapsed() < CONFIRM_PATIENCE + Duration::from_secs(1));
    assert!(!second.is_finished(), "the second has not been shown yet");
    b.shown.now();

    // Its whole time, from now.
    tokio::time::sleep(CONFIRM_PATIENCE - Duration::from_secs(1)).await;
    assert!(!second.is_finished(), "the second still has a second left");
    b.answer
        .send(Verdict::Once)
        .expect("the gate still waits for the answer");
    let second = second.await.unwrap();
    assert!(
        matches!(second, ServerMessage::Done { id: 2, .. }),
        "{second:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_call_that_is_dropped_while_its_question_stands_is_refused_in_the_log() {
    let mut setup = setup();
    let running = start(&setup, 1, Tool::SendEnter { pane: 1 });
    let mut asked = next(&mut setup).await;
    asked.shown.now();

    // The client goes: the server drops the future of the call.
    running.abort();
    let _ = running.await;
    tokio::task::yield_now().await;

    // The question went with it, and the log says what became of the
    // call: not confirmed, never only "allowed". The gate writes that away
    // from its own threads, and nobody is left who waits for it: so this
    // does, in real time, for the clock of the test stands still.
    assert!(asked.answer.send(Verdict::Once).is_err());
    let expected = [
        AuditOutcome::Allowed,
        AuditOutcome::Refused(RefusalCode::NotConfirmed),
    ];
    let until = std::time::Instant::now() + Duration::from_secs(10);
    while setup.log.outcomes() != expected && std::time::Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
        tokio::task::yield_now().await;
    }
    assert_eq!(setup.log.outcomes(), expected);
}

/// The limit the specification states (finding L4 of the audit of the
/// control interface, GF-M2 of the review of its fix, the main session's
/// decision of 24 December 2026): a no reaches the client at once, no
/// answer after the user's time. The code of the two is one; the time is
/// not, and no delay is put on the no. A hold of every refusal to the
/// latest moment was built and taken out again: it hid nothing from a
/// client that asks the same question over a second connection or looks
/// at the log, and cost every refusal four and a half minutes. Fails if a
/// delay is put on a refusal again without the two side channels closed.
#[tokio::test(start_paused = true)]
async fn a_no_is_told_at_once_and_differs_from_no_answer_only_in_its_time() {
    let mut setup = setup();
    let begun = Instant::now();
    let running = start(&setup, 1, Tool::SendEnter { pane: 1 });
    let mut asked = next(&mut setup).await;
    asked.shown.now();
    asked.answer.send(Verdict::Refuse).expect("the gate waits");

    let refused = running.await.unwrap();

    assert!(not_confirmed(&refused), "{refused:?}");
    assert!(
        begun.elapsed() < Duration::from_secs(1),
        "{:?}",
        begun.elapsed()
    );

    // The same answer, to the byte, as for a question nobody answered.
    let later = Instant::now();
    let running = start(&setup, 1, Tool::SendEnter { pane: 2 });
    let mut asked = next(&mut setup).await;
    asked.shown.now();
    let unanswered = running.await.unwrap();
    assert!(later.elapsed() >= CONFIRM_PATIENCE);
    assert_eq!(refused, unanswered);
}
