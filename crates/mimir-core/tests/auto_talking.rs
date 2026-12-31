//! Talking to the agent in a pane in auto mode (`docs/SPEC.md`, "Mit dem
//! Programm im Pane sprechen"): what the second switch of the user lets
//! through unasked, who can switch it on and what ends it. What it must
//! never let through, and the attacks on its proof:
//! `tests/auto_talking_proof.rs`.

use std::sync::atomic::Ordering;

use mimir_core::access::{
    is_talk, DeveloperMode, PaneSite, UserChange, Widening, AUTO_OFF, PANE_TALKING, TALKING_OFF,
    TALKING_ON,
};
use mimir_proto::control::{NamedKey, RefusalCode, ServerMessage, Tool};
use mimir_proto::InFront;

#[path = "support/swept_gate.rs"]
mod swept_gate;
#[path = "support/talking.rs"]
mod talk;
#[path = "support/tool_sweep.rs"]
mod tool_sweep;

use swept_gate::swept;
use talk::*;

/// The calls a client talks to an agent with.
fn all_talk() -> Vec<Tool> {
    vec![
        text(PANE, "please run the tests and fix what fails"),
        enter(PANE),
        text(PANE, "and then commit\r"),
        text(PANE, "line one\nline two\r"),
        key(PANE, NamedKey::Down),
        key(PANE, NamedKey::End),
    ]
}

/// The production change this fails for: talking asking about what it is
/// for, or an entry of what went through not naming it.
#[tokio::test]
async fn with_talking_text_and_enter_go_to_the_agent_unasked() {
    let swept = swept();
    talking(&swept);
    for tool in all_talk() {
        goes_unasked(&swept, tool).await;
    }
    let log = swept.log.0.lock().unwrap();
    let sent: Vec<_> = log
        .iter()
        .filter(|entry| matches!(entry.tool, "write_text" | "send_enter" | "send_key"))
        .collect();
    assert_eq!(sent.len(), 2 * all_talk().len(), "allowed and done, each");
    for entry in sent {
        assert_eq!(entry.allowed_by.as_deref(), Some(PANE_TALKING), "{entry:?}");
        assert_eq!(entry.pane, Some(PANE));
    }
}

/// The owner's ruling that no text of a command is in the log holds here
/// too. The production change this fails for: any entry carrying what a
/// client wrote to the agent.
#[tokio::test]
async fn what_was_said_is_in_no_entry() {
    let swept = swept();
    talking(&swept);
    let said = "delete-the-marker-7f3a";
    swept.call(text(PANE, said)).await;
    swept.call(text(PANE, &format!("{said}\r"))).await;
    let log = swept.log.0.lock().unwrap();
    for entry in log.iter() {
        assert!(!format!("{entry:?}").contains(said), "{entry:?}");
    }
}

/// The production change this fails for: auto mode alone letting text with
/// keys, a key of level 4 or Enter through. It must stay a second switch.
#[tokio::test]
async fn auto_mode_alone_lets_nobody_talk() {
    let swept = swept();
    auto(&swept);
    assert_eq!(swept.gate.talking(PANE), None);
    for tool in [
        enter(PANE),
        text(PANE, "do it\r"),
        key(PANE, NamedKey::Escape),
        key(PANE, NamedKey::Down),
        // Plain text for a program that is no shell at its prompt.
        text(PANE, "do it"),
    ] {
        asks(&swept, tool, "auto mode alone").await;
    }
}

/// The production change this fails for: talking in one pane letting
/// anything through in another.
#[tokio::test]
async fn talking_holds_for_its_pane_alone() {
    let swept = swept();
    talking(&swept);
    for tool in [
        enter(OTHER),
        text(OTHER, "hello\r"),
        key(OTHER, NamedKey::Down),
    ] {
        asks(&swept, tool, "another pane").await;
    }
    // Nor does it cover anything but talk in its own pane.
    assert!(!is_talk(&Tool::RunCommand {
        pane: PANE,
        command: "ls".to_owned(),
    }));
    assert!(!is_talk(&Tool::ClosePane { pane: PANE }));
}

/// The production change this fails for: SSH files named in a text going to
/// an agent unasked instead of being refused, as in every mode.
#[tokio::test]
async fn ssh_files_are_refused_with_talking_too() {
    let swept = swept();
    talking(&swept);
    let answer = swept.call(text(PANE, "cat ~/.ssh/id_ed25519\r")).await;
    assert!(
        matches!(
            answer,
            ServerMessage::Refused {
                code: RefusalCode::Barred,
                ..
            }
        ),
        "{answer:?}"
    );
    assert_eq!(questions(&swept), 0);
    assert_eq!(carried(&swept), 0);
}

/// The production change this fails for: the plain way in, or a change
/// nobody confirmed, switching talking on; talking going on in a pane that
/// is not in auto mode; or a yes to one agent counting for another.
#[test]
fn only_a_confirmed_ticket_switches_talking_on_and_only_in_auto_mode() {
    let swept = swept();
    auto(&swept);
    let wanted = |with| UserChange::Talking { pane: PANE, with };
    assert!(!swept.gate.set_talking(PANE, Some(CODEX)));
    let begun = swept.gate.begin(wanted(Some(CODEX)));
    assert!(!swept.gate.finish(begun));
    assert_eq!(swept.gate.talking(PANE), None);
    assert!(swept.gate.talking_switched().is_empty());
    let ticket = |with| Some(Widening::Talking { pane: PANE, with });
    assert_eq!(
        swept.gate.widening_of(&wanted(Some(CODEX))),
        ticket(CODEX)
    );
    assert_eq!(swept.gate.widening_of(&wanted(None)), None);
    // Not without auto mode, also for a caller with every ticket.
    assert!(!swept.gate.set_talking_unticketed(OTHER, Some(CODEX)));
    assert_eq!(swept.gate.talking(OTHER), None);
    assert!(swept
        .log
        .0
        .lock()
        .unwrap()
        .iter()
        .all(|entry| entry.tool != TALKING_ON));

    assert!(swept.gate.set_talking_unticketed(PANE, Some(CODEX)));
    assert_eq!(swept.gate.widening_of(&wanted(Some(CODEX))), None);
    assert_eq!(
        swept.gate.widening_of(&wanted(Some(LATER))),
        ticket(LATER)
    );
}

/// The production change this fails for: talking in a pane on an SSH host,
/// where nothing proves who reads.
#[test]
fn in_a_pane_on_a_host_talking_cannot_be_switched_on() {
    let swept = swept();
    assert!(swept.gate.set_developer_unticketed(DeveloperMode {
        on: true,
        ssh: true,
        off_at_start: false,
    }));
    assert!(swept
        .gate
        .set_auto_mode_unticketed(PANE, PaneSite::Ssh, true));
    in_front(&swept, InFront::Agent(CODEX));
    assert!(!swept.gate.set_talking_unticketed(PANE, Some(CODEX)));
    assert_eq!(swept.gate.talking(PANE), None);
    let log = swept.log.0.lock().unwrap();
    assert!(log.iter().all(|entry| entry.tool != TALKING_ON));
}

/// The names of the tools and the wire first; then the behaviour: every tool
/// there is, carried out for a user who says yes to everything, switches
/// talking on in no pane.
///
/// Fails if a tool switches it on, or if a tool is added that does.
#[tokio::test]
async fn no_tool_switches_talking_on() {
    for name in Tool::NAMES {
        assert!(!name.contains("talk"), "{name}");
    }
    for wire in [
        r#"{"type":"set_talking","pane":1,"on":true}"#,
        r#"{"type":"talking","pane":1}"#,
        r#"{"type":"send_enter","pane":1,"talking":true}"#,
        r#"{"type":"write_text","pane":1,"text":"x","talking":true}"#,
    ] {
        assert!(serde_json::from_str::<Tool>(wire).is_err(), "{wire}");
    }
    let names = tool_sweep::Names::usual();
    for tool in tool_sweep::realistic(&names) {
        let swept = swept();
        assert!(swept
            .gate
            .set_auto_mode_unticketed(names.pane, PaneSite::Local, true));
        in_front(&swept, InFront::Agent(CODEX));
        swept.call_on(1, tool.clone()).await;
        assert!(swept.gate.talking_switched().is_empty(), "{tool:?}");
        assert_eq!(swept.gate.talking(names.pane), None, "{tool:?}");
    }
}

/// The production change this fails for: talking outliving its switch, the
/// auto mode it rests on, an isolation, a locked vault or "all off"; or an
/// end without its entry.
#[tokio::test]
async fn talking_ends_with_its_switch_and_with_auto_mode() {
    for how in ["switch", "auto", "all", "isolated", "vault", "client"] {
        let swept = swept();
        talking(&swept);
        match how {
            "switch" => {
                assert!(!swept.gate.set_talking(PANE, None));
            }
            "auto" => {
                swept.gate.set_auto_mode(PANE, PaneSite::Local, false);
            }
            "all" => {
                let begun = swept.gate.begin(UserChange::AutoModeAllOff);
                swept.gate.finish(begun);
            }
            "isolated" => {
                swept.gate.set_isolated(PANE, true);
            }
            "vault" => {
                swept.gate.vault_was_locked();
                swept.gate.log_auto_ends();
            }
            _ => {
                swept.call(Tool::EndAutoMode { pane: PANE }).await;
            }
        }
        assert_eq!(swept.gate.talking(PANE), None, "{how}");
        assert!(swept.gate.talking_switched().is_empty(), "{how}");
        if how == "isolated" {
            swept.gate.set_isolated_unticketed(PANE, false);
        }
        // Whatever ended it, the next Enter asks or is refused, and nothing
        // is carried out unasked.
        let before = carried(&swept);
        let asked = questions(&swept);
        swept.window.says_no.store(true, Ordering::SeqCst);
        swept.call(enter(PANE)).await;
        assert_eq!(carried(&swept), before, "{how}");
        if how != "vault" {
            assert_eq!(questions(&swept), asked + 1, "{how}");
        }
        let log = swept.log.0.lock().unwrap();
        let word = if how == "switch" { TALKING_OFF } else { AUTO_OFF };
        assert!(log.iter().any(|entry| entry.tool == word), "{how}");
        // The switch alone leaves auto mode standing.
        assert_eq!(swept.gate.auto_mode(PANE), how == "switch", "{how}");
    }
}

/// The production change this fails for: auto mode switched on again after
/// it ended bringing talking back with it.
#[tokio::test]
async fn auto_mode_switched_on_again_does_not_bring_talking_back() {
    let swept = swept();
    talking(&swept);
    swept.gate.set_auto_mode(PANE, PaneSite::Local, false);
    assert!(swept
        .gate
        .set_auto_mode_unticketed(PANE, PaneSite::Local, true));
    assert!(swept.gate.auto_mode(PANE));
    assert_eq!(swept.gate.talking(PANE), None);
    asks(&swept, enter(PANE), "after auto mode began anew").await;
}

/// The production change this fails for: a pane a client opens beside this
/// one taking talking over with its auto mode.
#[tokio::test]
async fn a_pane_opened_from_here_takes_auto_mode_over_and_not_talking() {
    /// The pane the window of the tests opens.
    const OPENED: u64 = 9;
    let swept = swept();
    talking(&swept);
    let beside = Tool::OpenPane {
        beside: Some(PANE),
        side: None,
        name: None,
    };
    swept.call_on(7, beside).await;
    assert!(swept.gate.inherit_auto_mode(OPENED));
    assert!(swept.gate.auto_switched().contains(&OPENED));
    let talks: Vec<u64> = swept.gate.talking_switched().into_keys().collect();
    assert_eq!(talks, [PANE]);
}

/// The production change this fails for: talking counting while the
/// standing approvals rest.
#[tokio::test]
async fn while_the_approvals_rest_talking_asks() {
    let swept = swept();
    talking(&swept);
    swept
        .gate
        .take_on_machine(&[mimir_core::limits::MachineItem::Standing]);
    asks(&swept, enter(PANE), "the approvals rest").await;
}
