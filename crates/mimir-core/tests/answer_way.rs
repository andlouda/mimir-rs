//! The audit log says how the user's yes to a question came (`docs/SPEC.md`,
//! "Wie ein Ja kam"; finding H2 of the audit of the control interface, 24
//! December 2026). Mimir cannot tell a key a program made from one the
//! user pressed; the entry at least says by which way the yes arrived.

use std::sync::{Arc, Mutex};

use mimir_core::access::{
    AccessSettings, AnswerWay, Carried, ClientInfo, Confirmation, Confirmed, Executor, Gate, Offer,
    Refusal, Reply, Role, Service, Shown, Verdict,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditLog, AuditOutcome, AuditSink, YES_WAYS};
use mimir_proto::control::{Levels, PaneInfo, RefusalCode, ServerMessage, Tool};

struct Log(Mutex<Vec<AuditEntry>>);

impl AuditSink for Log {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        self.0.lock().unwrap().push(entry.clone());
        Ok(())
    }
}

/// A window whose user answers at once, by the way a test says, or by a
/// way the window does not tell.
struct Window {
    answer: Mutex<(Verdict, Option<AnswerWay>)>,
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
        Box::pin(async { Ok(Carried::Done) })
    }

    fn confirm(&self, _question: Confirmation) -> Reply<'_, bool> {
        Box::pin(async { false })
    }

    fn ask_user(&self, _question: Confirmation, _offer: Offer, shown: Shown) -> Reply<'_, Verdict> {
        let (verdict, way) = *self.answer.lock().unwrap();
        Box::pin(async move {
            let mut shown = shown;
            shown.now();
            if let Some(way) = way {
                shown.answered_by(way);
            }
            verdict
        })
    }
}

/// The entries of a `send_enter` on pane 1 that the user answers so.
async fn entries_of(verdict: Verdict, way: Option<AnswerWay>) -> (ServerMessage, Vec<AuditEntry>) {
    let window = Arc::new(Window {
        answer: Mutex::new((verdict, way)),
    });
    let log = Arc::new(Log(Mutex::new(Vec::new())));
    let gate = Gate::with_clock(window, log.clone(), || 1_000_000);
    gate.set_settings(AccessSettings {
        enabled: true,
        levels: Levels {
            read: true,
            navigate: true,
            write: true,
            run: true,
        },
    });
    let client = ClientInfo {
        role: Role::Mcp,
        name: "claude-code".to_owned(),
    };
    let answer = gate.call(&client, 1, Tool::SendEnter { pane: 1 }).await;
    let entries = log.0.lock().unwrap().clone();
    (answer, entries)
}

/// Fails if `Gate::perform` no longer hands the way to
/// `OpenCall::allowed_by_the_user`.
#[tokio::test]
async fn the_entry_of_a_call_the_user_allowed_says_how_the_yes_came() {
    for way in AnswerWay::ALL {
        let (answer, entries) = entries_of(Verdict::Once, Some(way)).await;

        assert!(matches!(answer, ServerMessage::Done { .. }), "{answer:?}");
        assert_eq!(entries.len(), 2, "{entries:?}");
        // The first entry is written before anybody is asked.
        assert_eq!(entries[0].outcome, AuditOutcome::Allowed);
        assert_eq!(entries[0].allowed_by, None);
        assert_eq!(entries[1].outcome, AuditOutcome::Done);
        assert_eq!(entries[1].allowed_by.as_deref(), Some(way.word()));
        assert!(YES_WAYS.contains(&way.word()));
    }
}

/// A no has no way worth a word, and a window that tells none leaves the
/// entry as it always was.
#[tokio::test]
async fn a_no_and_an_answer_without_a_way_leave_the_entry_as_it_was() {
    let (answer, entries) = entries_of(Verdict::Refuse, Some(AnswerWay::Key)).await;
    assert!(
        matches!(
            answer,
            ServerMessage::Refused {
                code: RefusalCode::NotConfirmed,
                ..
            }
        ),
        "{answer:?}"
    );
    assert!(entries.iter().all(|entry| entry.allowed_by.is_none()));

    let (answer, entries) = entries_of(Verdict::Once, None).await;
    assert!(matches!(answer, ServerMessage::Done { .. }), "{answer:?}");
    assert!(entries.iter().all(|entry| entry.allowed_by.is_none()));
}

/// The log on disk takes the three words and gives them back. Fails if
/// `is_allowed_by` in `audit.rs` does not know them: the entry would not be
/// written at all.
#[test]
fn the_log_keeps_the_way_of_a_yes_and_reads_it_back() {
    let directory = tempfile::tempdir().unwrap();
    let log = AuditLog::open(directory.path()).unwrap();
    for (time, way) in (1_766_160_000_000u64..).zip(YES_WAYS) {
        let entry = AuditEntry {
            time,
            role: "mcp",
            client: "claude-code".to_owned(),
            tool: "send_enter",
            level: Some(4),
            pane: Some(1),
            profile: None,
            key: None,
            size: None,
            outcome: AuditOutcome::Done,
            address: None,
            allowed_by: Some(way.to_owned()),
            named: false,
            local_port: None,
            remote_port: None,
            ssh_key: None,
        };
        log.record(&entry).expect("the entry is written");
    }

    let read = log.recent(10).unwrap();

    assert_eq!(read.damaged, 0);
    let ways: Vec<Option<&str>> = read
        .entries
        .iter()
        .map(|entry| entry.allowed_by.as_deref())
        .collect();
    assert_eq!(ways, YES_WAYS.map(Some));
}

/// What the user confirmed in the window before it widened what AI clients
/// reach (lifting an isolation, simple commands unasked; finding T2 of the
/// threat model) is an entry of the user's with the pane and the way the
/// yes came, and the log on disk takes it. Fails if `Gate::note_confirmed`
/// drops the way, or `PANE_ACTIONS` in `audit.rs` loses the two words.
#[test]
fn what_the_user_confirmed_in_the_window_is_logged_with_the_way_of_the_yes() {
    let directory = tempfile::tempdir().unwrap();
    let on_disk = Arc::new(AuditLog::open(directory.path()).unwrap());
    let window = Arc::new(Window {
        answer: Mutex::new((Verdict::Refuse, None)),
    });
    let gate = Gate::with_clock(window, on_disk.clone(), || 1_766_160_000_000);

    for (what, way) in [
        (Confirmed::IsolationLifted, AnswerWay::Key),
        (Confirmed::SimpleCommandsUnasked, AnswerWay::Click),
    ] {
        assert!(gate.note_confirmed(3, what, way), "{what:?}");
    }

    let read = on_disk.recent(10).unwrap();
    assert_eq!(read.damaged, 0);
    let told: Vec<(&str, &str, &str, Option<u64>, Option<&str>)> = read
        .entries
        .iter()
        .map(|entry| {
            (
                entry.role.as_str(),
                entry.client.as_str(),
                entry.tool.as_str(),
                entry.pane,
                entry.allowed_by.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        told,
        [
            ("user", "window", "isolation_lifted", Some(3), Some("yes_key")),
            (
                "user",
                "window",
                "simple_commands_confirmed",
                Some(3),
                Some("yes_click")
            ),
        ]
    );
}
