//! One tmux session in two windows, isolated in one of them (`docs/SPEC.md`,
//! "Isolation: was über ein Terminal hinaus gilt", "Dieselbe Sitzung in zwei
//! Fenstern"; finding M3 of the second review of auto mode): two gates over
//! one store. The other window's core writes the entry of the isolation; here
//! the test does it for it.

use std::collections::BTreeSet;
use std::sync::Arc;

use mimir_core::access::{AutoEnd, Gate, PaneSession, PaneSite, AUTO_OFF};
use mimir_core::isolated_panes::pane_records::{Ended, PaneEntry, KIND};
use mimir_core::store::Store;
use mimir_proto::control::{ReadWhat, RefusalCode, ServerMessage, Tool};
use mimir_proto::IsolatedHow;

#[path = "support/swept_gate.rs"]
mod swept_gate;

use swept_gate::{swept, Swept};

const PANE: u64 = 1;
const OTHER: u64 = 2;
const SESSION: &str = "pane-1";
const MADE: u64 = 1_700_000_000;

fn now_ms() -> u64 {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    u64::try_from(since.as_millis()).unwrap()
}

/// The entry of the other window: its pane 40 shows the session.
fn entry(ended: Option<Ended>) -> PaneEntry {
    let since_ms = now_ms();
    PaneEntry {
        pane: 40,
        held_in: Some(SESSION.to_owned()),
        profile: None,
        session_made: Some(MADE),
        session_id: Some(3),
        since_ms,
        until_ms: ended.map(|_| since_ms + 1),
        ended,
        lifted_ms: (ended == Some(Ended::Lifted)).then_some(since_ms + 1),
        how: IsolatedHow::User,
        session_over_ms: None,
    }
}

fn write(store: &Store, id: &str, ended: Option<Ended>) {
    store.put(KIND, id, &entry(ended)).unwrap();
}

const ID: &str = "0123456789abcdef0123456789abcdef";

/// This window: pane 1 shows the session, pane 2 another one.
fn window() -> Swept {
    let swept = swept();
    for (pane, session) in [(PANE, SESSION), (OTHER, "pane-2")] {
        swept.gate.set_pane_session(
            pane,
            PaneSession {
                profile: None,
                session: session.to_owned(),
                created: MADE,
            },
        );
    }
    swept
}

async fn run(swept: &Swept, pane: u64, command: &str) -> ServerMessage {
    let tool = Tool::RunCommand {
        pane,
        command: command.to_owned(),
    };
    swept.call_on(7, tool).await
}

fn questions(swept: &Swept) -> usize {
    swept.window.asked.lock().unwrap().len()
}

fn is_no_pane(answer: &ServerMessage) -> bool {
    matches!(
        answer,
        ServerMessage::Refused {
            code: RefusalCode::UnknownPane,
            ..
        }
    )
}

/// Something of the user's that lets `ls` run unasked in a pane.
fn allow(swept: &Swept, way: &str) {
    let gate = &swept.gate;
    let is_on = match way {
        "auto mode" => gate.set_auto_mode_unticketed(PANE, PaneSite::Local, true),
        _ => gate.set_simple_commands_unticketed(PANE, PaneSite::Local, true),
    };
    assert!(is_on, "{way}");
}

/// The production change this fails for: a command, unasked or asked, or a
/// read going through in a session another window has isolated.
#[tokio::test]
async fn a_session_isolated_in_another_window_is_isolated_here() {
    for way in ["auto mode", "simple commands"] {
        let swept = window();
        allow(&swept, way);
        let answer = run(&swept, PANE, "ls").await;
        assert!(matches!(answer, ServerMessage::Done { .. }), "{answer:?}");
        assert_eq!(questions(&swept), 0, "{way}");
        // The other window is a gate of its own over the same store: what its
        // user does there reaches this one by the record alone.
        let other = Gate::new(swept.window.clone(), swept.log.clone());
        other.use_seals(swept.seals.clone());
        other.use_store(swept.store.clone(), swept.directory.path().to_owned());
        other.set_isolated(40, true);
        write(&swept.store, ID, None);
        swept.window.carried.lock().unwrap().clear();

        assert!(is_no_pane(&run(&swept, PANE, "ls").await), "{way}");
        let read = Tool::ReadPane {
            pane: PANE,
            what: ReadWhat::Screen,
            lines: None,
            since: None,
        };
        assert!(is_no_pane(&swept.call_on(7, read).await), "{way}");
        assert!(swept.window.carried.lock().unwrap().is_empty(), "{way}");
        assert_eq!(questions(&swept), 0, "{way}: nobody is asked either");
        assert_eq!(swept.gate.isolated_elsewhere(), BTreeSet::from([PANE]));
        assert!(swept.gate.is_isolated(PANE));
        let listed = swept.call_on(7, Tool::ListPanes {}).await;
        let ServerMessage::Panes {
            panes, isolated, ..
        } = listed
        else {
            panic!("{listed:?}");
        };
        assert!(panes.iter().all(|info| info.pane != PANE));
        assert_eq!(isolated, 1);
        // Another session of this window is not touched.
        let answer = run(&swept, OTHER, "ls").await;
        assert!(matches!(answer, ServerMessage::Done { .. }), "{answer:?}");

        // What had been given is over, with its entry in the log.
        if way == "auto mode" {
            assert!(swept.gate.auto_switched().is_empty());
            assert_eq!(swept.gate.auto_ended()[&PANE], AutoEnd::Isolated);
            let log = swept.log.0.lock().unwrap();
            assert!(log
                .iter()
                .any(|entry| entry.tool == AUTO_OFF && entry.pane == Some(PANE)));
        }
        // Lifted there: reachable again, and asked about again.
        write(&swept.store, ID, Some(Ended::Lifted));
        let before = questions(&swept);
        run(&swept, PANE, "cargo build && ls").await;
        assert!(swept.gate.isolated_elsewhere().is_empty());
        assert_eq!(questions(&swept), before + 1, "{way}");
    }
}

/// The production change this fails for: an isolation that comes between the
/// decision and the sending not holding.
#[tokio::test]
async fn an_isolation_right_before_the_command_is_sent_holds() {
    let swept = window();
    allow(&swept, "auto mode");
    run(&swept, PANE, "ls").await;
    swept.window.carried.lock().unwrap().clear();
    let store = Arc::clone(&swept.store);
    // The gate asks for the panes at first, and once more behind the log; the
    // look at the record comes before the second time, so this is at the first.
    *swept.window.meanwhile.lock().unwrap() = Some((0, Box::new(move || write(&store, ID, None))));
    assert!(is_no_pane(&run(&swept, PANE, "ls").await));
    assert!(swept.window.carried.lock().unwrap().is_empty());
}

/// The production change this fails for: a record that cannot be read
/// letting anything run unasked, or closing every pane.
#[tokio::test]
async fn while_the_record_does_not_read_every_command_asks() {
    for way in ["auto mode", "simple commands"] {
        let swept = window();
        allow(&swept, way);
        let folder = swept.directory.path().join(KIND);
        std::fs::create_dir_all(&folder).unwrap();
        let broken = folder.join(format!("{ID}.json"));
        std::fs::write(&broken, b"{").unwrap();
        run(&swept, PANE, "ls").await;
        // In auto mode the call does not wait for its question.
        for _ in 0..400 {
            if questions(&swept) > 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert_eq!(questions(&swept), 1, "{way}");
        assert!(!swept.gate.is_isolated(PANE), "{way}");
        assert!(swept.gate.isolated_elsewhere().is_empty(), "{way}");

        std::fs::remove_file(&broken).unwrap();
        run(&swept, PANE, "ls").await;
        assert_eq!(questions(&swept), 1, "{way}: what was given still counts");
    }
}

/// The production change this fails for: the user having no way to let the
/// pane go in this window, or a pane isolated here being called one of
/// another window's.
#[tokio::test]
async fn the_users_later_word_in_this_window_counts_here() {
    let swept = window();
    write(&swept.store, ID, None);
    assert!(is_no_pane(&run(&swept, PANE, "ls").await));
    // As the pane's menu does it: isolated here, and let go.
    swept.gate.set_isolated(PANE, true);
    run(&swept, PANE, "ls").await;
    assert!(swept.gate.isolated_elsewhere().is_empty(), "said here");
    assert!(swept.gate.is_isolated(PANE));
    swept.gate.set_isolated_unticketed(PANE, false);
    let answer = run(&swept, PANE, "ls").await;
    assert!(matches!(answer, ServerMessage::Done { .. }), "{answer:?}");
}
