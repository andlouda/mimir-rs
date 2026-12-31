//! Talking to the program of a pane in auto mode (`docs/SPEC.md`, "Mit dem
//! Programm im Pane sprechen"): what the second switch of the user lets
//! through unasked, what it never does, who can switch it on and what ends
//! it.

use std::sync::atomic::Ordering;

use mimir_core::access::{
    is_talk, PaneSite, UserChange, Widening, AUTO_OFF, PANE_TALKING, TALKING_OFF, TALKING_ON,
};
use mimir_proto::control::{NamedKey, RefusalCode, ServerMessage, Tool};

#[path = "support/swept_gate.rs"]
mod swept_gate;
#[path = "support/tool_sweep.rs"]
mod tool_sweep;

use swept_gate::{swept, Swept};

const PANE: u64 = 1;
const OTHER: u64 = 2;
const PROJECT: &str = "/home/dev/project";

fn questions(swept: &Swept) -> usize {
    swept.window.asked.lock().unwrap().len()
}

fn carried(swept: &Swept) -> usize {
    swept.window.carried.lock().unwrap().len()
}

fn text(pane: u64, text: &str) -> Tool {
    Tool::WriteText {
        pane,
        text: text.to_owned(),
    }
}

fn enter(pane: u64) -> Tool {
    Tool::SendEnter { pane }
}

fn key(pane: u64, key: NamedKey) -> Tool {
    Tool::SendKey { pane, key }
}

/// A program stands in the foreground of every pane, or the shell waits.
fn program(swept: &Swept, in_front: bool) {
    swept
        .window
        .program_in_front
        .store(in_front, Ordering::SeqCst);
}

/// The pane of the tests in auto mode, a program in its foreground.
fn auto(swept: &Swept) {
    *swept.window.stands.lock().unwrap() = Some(PROJECT.to_owned());
    assert!(swept
        .gate
        .set_auto_mode_unticketed(PANE, PaneSite::Local, true));
    program(swept, true);
}

/// The same, and the user lets clients talk to the program there.
fn talking(swept: &Swept) {
    auto(swept);
    assert!(swept.gate.set_talking_unticketed(PANE, true));
    assert!(swept.gate.talking(PANE));
}

/// The calls a client talks to a program with.
fn talk() -> Vec<Tool> {
    vec![
        text(PANE, "please run the tests and fix what fails"),
        enter(PANE),
        text(PANE, "and then commit\r"),
        text(PANE, "line one\nline two\r"),
        key(PANE, NamedKey::Escape),
        key(PANE, NamedKey::Down),
        key(PANE, NamedKey::CtrlC),
    ]
}

/// The production change this fails for: talking asking about what it is
/// for, or an entry of what went through not naming it.
#[tokio::test]
async fn with_talking_text_keys_and_enter_go_to_a_program_unasked() {
    let swept = swept();
    talking(&swept);
    for tool in talk() {
        let answer = swept.call(tool.clone()).await;
        assert!(
            matches!(answer, ServerMessage::Done { .. }),
            "{tool:?}: {answer:?}"
        );
        assert_eq!(questions(&swept), 0, "{tool:?}");
    }
    assert_eq!(carried(&swept), talk().len());
    let log = swept.log.0.lock().unwrap();
    let sent: Vec<_> = log
        .iter()
        .filter(|entry| matches!(entry.tool, "write_text" | "send_enter" | "send_key"))
        .collect();
    assert_eq!(sent.len(), 2 * talk().len(), "allowed and done, each");
    for entry in sent {
        assert_eq!(entry.allowed_by.as_deref(), Some(PANE_TALKING), "{entry:?}");
        assert_eq!(entry.pane, Some(PANE));
    }
}

/// The owner's ruling that no text of a command is in the log holds here
/// too. The production change this fails for: any entry carrying what a
/// client wrote to the program.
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
    assert!(!swept.gate.talking(PANE));
    for tool in [
        enter(PANE),
        text(PANE, "do it\r"),
        key(PANE, NamedKey::Escape),
        // Plain text for a program that is no shell at its prompt.
        text(PANE, "do it"),
    ] {
        let before = questions(&swept);
        swept.call(tool.clone()).await;
        assert_eq!(questions(&swept), before + 1, "{tool:?}");
    }
}

/// Finding H2 of the second review of auto mode stays closed. The
/// production change this fails for: Enter, a text with keys or a key of
/// level 4 reaching a shell at its prompt unasked because of talking, or
/// reaching a pane of which nobody can say whether its shell waits.
#[tokio::test]
async fn at_a_prompt_and_where_nobody_can_tell_talking_lets_nothing_through() {
    let swept = swept();
    talking(&swept);
    for unknown in [false, true] {
        program(&swept, false);
        swept.window.shell_unknown.store(unknown, Ordering::SeqCst);
        for line in ["$ rm -rf ~", "$ ls", ""] {
            *swept.window.line.lock().unwrap() = Some(line.to_owned());
            for tool in [
                enter(PANE),
                text(PANE, "ls\r"),
                text(PANE, "ls\n"),
                key(PANE, NamedKey::Escape),
                key(PANE, NamedKey::CtrlC),
            ] {
                let before = questions(&swept);
                swept.call(tool.clone()).await;
                assert_eq!(
                    questions(&swept),
                    before + 1,
                    "{tool:?} at {line:?}, unknown: {unknown}"
                );
            }
        }
    }
    // The switch is still on: it only did not count there.
    assert!(swept.gate.talking(PANE));
}

/// The production change this fails for: a control sequence, the marks of
/// a paste or a tab going in unasked as "text".
#[tokio::test]
async fn text_that_steers_asks_with_talking_too() {
    let swept = swept();
    talking(&swept);
    for smuggled in [
        "\u{1b}[201~rm -rf ~\r",
        "\u{1b}]52;c;AAAA\u{7}",
        "a\tb",
        "a\u{8}b",
        "a\u{7f}b",
        "a\u{9b}31mb",
        "a\u{2028}b",
        "a\u{2029}b",
        "a\u{0}b",
    ] {
        let tool = text(PANE, smuggled);
        assert!(!is_talk(&tool), "{smuggled:?}");
        let before = questions(&swept);
        swept.call(tool).await;
        assert_eq!(questions(&swept), before + 1, "{smuggled:?}");
    }
    for plain in ["hello", "two\nlines", "send\r", "ümläut and 日本語"] {
        assert!(is_talk(&text(PANE, plain)), "{plain:?}");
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
        key(OTHER, NamedKey::Escape),
    ] {
        let before = questions(&swept);
        swept.call(tool.clone()).await;
        assert_eq!(questions(&swept), before + 1, "{tool:?}");
    }
    // Nor does it cover anything but talk in its own pane.
    assert!(!is_talk(&Tool::RunCommand {
        pane: PANE,
        command: "ls".to_owned(),
    }));
    assert!(!is_talk(&Tool::ClosePane { pane: PANE }));
}

/// The production change this fails for: SSH files named in a text going to
/// a program unasked instead of being refused, as in every mode.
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
/// nobody confirmed, switching talking on; or talking going on in a pane
/// that is not in auto mode.
#[test]
fn only_a_confirmed_ticket_switches_talking_on_and_only_in_auto_mode() {
    let swept = swept();
    auto(&swept);
    assert!(!swept.gate.set_talking(PANE, true));
    let begun = swept.gate.begin(UserChange::Talking {
        pane: PANE,
        on: true,
    });
    assert!(!swept.gate.finish(begun));
    assert!(!swept.gate.talking(PANE));
    assert!(swept.gate.talking_switched().is_empty());
    assert_eq!(
        swept.gate.widening_of(&UserChange::Talking {
            pane: PANE,
            on: true
        }),
        Some(Widening::Talking { pane: PANE })
    );
    assert_eq!(
        swept.gate.widening_of(&UserChange::Talking {
            pane: PANE,
            on: false
        }),
        None
    );
    // Not without auto mode, also for a caller with every ticket.
    assert!(!swept.gate.set_talking_unticketed(OTHER, true));
    assert!(!swept.gate.talking(OTHER));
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
        program(&swept, true);
        swept.call_on(1, tool.clone()).await;
        assert!(swept.gate.talking_switched().is_empty(), "{tool:?}");
        assert!(!swept.gate.talking(names.pane), "{tool:?}");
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
                assert!(!swept.gate.set_talking(PANE, false));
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
        assert!(!swept.gate.talking(PANE), "{how}");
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
    assert!(!swept.gate.talking(PANE));
    let before = questions(&swept);
    swept.call(enter(PANE)).await;
    assert_eq!(questions(&swept), before + 1);
}

/// The production change this fails for: what talking let through being
/// carried out although the user said no, or the program left the
/// foreground, between the decision and the bytes.
#[tokio::test]
async fn a_no_between_the_decision_and_the_bytes_stops_it() {
    for how in ["switch", "prompt"] {
        let swept = swept();
        talking(&swept);
        let gate = swept.gate.clone();
        let window = swept.window.clone();
        // The gate asks for the panes at the beginning of a call and once
        // more right before it is carried out: in between, the no.
        *swept.window.meanwhile.lock().unwrap() = Some((
            1,
            Box::new(move || {
                if how == "switch" {
                    gate.set_talking(PANE, false);
                } else {
                    window.program_in_front.store(false, Ordering::SeqCst);
                }
            }),
        ));
        let answer = swept.call(enter(PANE)).await;
        assert!(
            matches!(answer, ServerMessage::Refused { .. }),
            "{how}: {answer:?}"
        );
        assert_eq!(carried(&swept), 0, "{how}");
        assert_eq!(questions(&swept), 0, "{how}");
    }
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
    let before = questions(&swept);
    swept.call(enter(PANE)).await;
    assert_eq!(questions(&swept), before + 1);
}
