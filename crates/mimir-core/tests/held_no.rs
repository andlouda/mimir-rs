//! "No" and "no answer" reach a client at the same moment (`docs/SPEC.md`,
//! "Rückbestätigung"; finding L4 of the audit of the control interface, 24
//! December 2026): the code was one, the time was not.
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
use tokio::time::Instant;

/// What the user does with a question.
#[derive(Clone, Copy)]
enum User {
    /// Says this, this long after the question was shown at once.
    Says(Verdict, Duration),
    /// Sees it at once and never answers.
    Silent,
    /// Never sees it: the window is not the active one.
    Away,
}

struct Log(Mutex<Vec<AuditOutcome>>);

impl AuditSink for Log {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        self.0.lock().unwrap().push(entry.outcome);
        Ok(())
    }
}

struct Window {
    user: Mutex<User>,
    carried: Mutex<usize>,
}

impl Executor for Window {
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>> {
        Box::pin(async {
            Ok(vec![PaneInfo {
                pane: 1,
                title: String::new(),
                host: String::new(),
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

    fn carry_out(&self, _tool: Tool) -> Reply<'_, Result<Carried, Refusal>> {
        *self.carried.lock().unwrap() += 1;
        Box::pin(async { Ok(Carried::Done) })
    }

    fn confirm(&self, _question: Confirmation) -> Reply<'_, bool> {
        Box::pin(async { false })
    }

    fn ask_user(&self, _question: Confirmation, _offer: Offer, shown: Shown) -> Reply<'_, Verdict> {
        let user = *self.user.lock().unwrap();
        Box::pin(async move {
            let mut shown = shown;
            match user {
                User::Says(verdict, after) => {
                    shown.now();
                    tokio::time::sleep(after).await;
                    verdict
                }
                User::Silent => {
                    shown.now();
                    std::future::pending().await
                }
                User::Away => {
                    // Kept, so that the gate does not take it for shown.
                    let _kept = shown;
                    std::future::pending().await
                }
            }
        })
    }
}

struct Setup {
    gate: Arc<Gate>,
    window: Arc<Window>,
    log: Arc<Log>,
}

fn setup(user: User) -> Setup {
    let window = Arc::new(Window {
        user: Mutex::new(user),
        carried: Mutex::new(0),
    });
    let log = Arc::new(Log(Mutex::new(Vec::new())));
    // The gate's clock goes with the clock of the test: what it remembers
    // of a refusal ages as the test's time passes.
    let begun = Instant::now();
    let gate = Gate::with_clock(window.clone(), log.clone(), move || {
        1_000_000 + u64::try_from(begun.elapsed().as_millis()).unwrap_or(u64::MAX)
    });
    gate.set_settings(AccessSettings {
        enabled: true,
        levels: Levels {
            read: true,
            navigate: true,
            write: true,
            run: true,
        },
    });
    Setup {
        gate: Arc::new(gate),
        window,
        log,
    }
}

/// The answer to `send_enter` on pane 1 and how long it took to come.
async fn asked(setup: &Setup) -> (ServerMessage, Duration) {
    let client = ClientInfo {
        role: Role::Mcp,
        name: "claude-code".to_owned(),
    };
    let begun = Instant::now();
    let answer = setup
        .gate
        .call(&client, 1, Tool::SendEnter { pane: 1 })
        .await;
    (answer, begun.elapsed())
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

/// The moment every `not_confirmed` comes: the longest a question nobody
/// saw and nobody answered can take.
const HELD: Duration = Duration::from_secs(150 + 120);

/// The finding. Fails if `Gate::decide` no longer calls `hold_the_no`: the
/// three answers then come after 0, 3, 120 and 150 seconds.
#[tokio::test(start_paused = true)]
async fn a_no_and_no_answer_are_one_answer_at_one_moment() {
    assert_eq!(HELD, QUEUE_PATIENCE + CONFIRM_PATIENCE);
    let mut answers = Vec::new();
    for user in [
        User::Says(Verdict::Refuse, Duration::ZERO),
        User::Says(Verdict::Refuse, Duration::from_secs(3)),
        User::Silent,
        User::Away,
    ] {
        let setup = setup(user);
        setup.gate.hold_refusals();
        assert!(setup.gate.holds_refusals());

        let (answer, took) = asked(&setup).await;

        assert!(not_confirmed(&answer), "{answer:?}");
        assert!(
            took >= HELD && took < HELD + Duration::from_secs(1),
            "{took:?}"
        );
        assert_eq!(*setup.window.carried.lock().unwrap(), 0);
        answers.push(answer);
    }
    // To the byte the same answer.
    assert!(answers.iter().all(|answer| *answer == answers[0]));
}

/// Only the answer to the client waits: the log says at once what the
/// user said, and a yes is not held at all.
#[tokio::test(start_paused = true)]
async fn the_log_is_written_at_once_and_a_yes_is_not_held() {
    let refusing = setup(User::Says(Verdict::Refuse, Duration::from_secs(3)));
    refusing.gate.hold_refusals();
    let gate = refusing.gate.clone();
    let running = tokio::spawn(async move {
        let client = ClientInfo {
            role: Role::Mcp,
            name: "claude-code".to_owned(),
        };
        gate.call(&client, 1, Tool::SendEnter { pane: 1 }).await
    });
    // Ten seconds on, the user has long said no: the log says so, and the
    // client still waits.
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(
        refusing.log.0.lock().unwrap().last().copied(),
        Some(AuditOutcome::Refused(RefusalCode::NotConfirmed))
    );
    assert!(!running.is_finished());
    let answer = running.await.unwrap();
    assert!(not_confirmed(&answer));

    let allowing = setup(User::Says(Verdict::Once, Duration::from_secs(3)));
    allowing.gate.hold_refusals();
    let (answer, took) = asked(&allowing).await;
    assert!(matches!(answer, ServerMessage::Done { .. }), "{answer:?}");
    assert!(took < Duration::from_secs(5), "{took:?}");
    assert_eq!(*allowing.window.carried.lock().unwrap(), 1);
}

/// The same question is not put again for a while after a no, and that
/// while counts from the moment the client heard of it: asked again right
/// after the held answer, it is refused for its rate whether the user said
/// no at once or never answered. Fails if `hold_the_no` does not remember
/// the question once more.
#[tokio::test(start_paused = true)]
async fn asking_again_right_after_the_held_answer_tells_nothing_of_when_the_user_said_no() {
    let mut again = Vec::new();
    for user in [User::Says(Verdict::Refuse, Duration::ZERO), User::Silent] {
        let setup = setup(user);
        setup.gate.hold_refusals();
        let (first, _) = asked(&setup).await;
        assert!(not_confirmed(&first));

        let (second, took) = asked(&setup).await;

        assert!(took < Duration::from_secs(1), "{took:?}");
        again.push(second);
    }
    assert!(
        matches!(
            again[0],
            ServerMessage::Refused {
                code: RefusalCode::RateLimited,
                ..
            }
        ),
        "{:?}",
        again[0]
    );
    assert_eq!(again[0], again[1]);
}

/// A gate nobody told to hold answers at once, as the gates of the other
/// tests do; the program's gate is told (`mimir-ui`, `Access::start`).
#[tokio::test(start_paused = true)]
async fn a_gate_that_was_not_told_to_hold_answers_a_no_at_once() {
    let setup = setup(User::Says(Verdict::Refuse, Duration::ZERO));
    assert!(!setup.gate.holds_refusals());

    let (answer, took) = asked(&setup).await;

    assert!(not_confirmed(&answer));
    assert!(took < Duration::from_secs(1), "{took:?}");
}
