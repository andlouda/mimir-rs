//! The user's one switch, "AI may work", and what it lets through
//! (`docs/SPEC.md`, "Zwei Arten von Panes: offen und geschlossen", "Text und
//! Enter an einen Agenten"): who can switch it on, which panes it opens,
//! what ends it, and what goes to an agent without a question. What the core
//! proves over real processes: `tests/core/agent_in_front.rs` and
//! `tests/core/talk_to.rs`.

use std::sync::atomic::Ordering;

use mimir_core::access::{
    is_talk, read_talk_mark, PaneSite, TalkMark, UserChange, Widening, AUTO_OFF, AUTO_ON, BY_OPEN,
    OPEN_OFF, OPEN_ON,
};
use mimir_proto::control::{NamedKey, Tool};
use mimir_proto::{InFront, MOST_TEXT_FOR_AN_AGENT};

#[path = "support/swept_gate.rs"]
mod swept_gate;
#[path = "support/talking.rs"]
mod talk;
#[path = "support/tool_sweep.rs"]
mod tool_sweep;

use swept_gate::swept;
use talk::*;

fn words(swept: &swept_gate::Swept, word: &str) -> usize {
    let log = swept.log.0.lock().unwrap();
    log.iter().filter(|entry| entry.tool == word).count()
}

/// The production change this fails for: the plain way in, or a change
/// nobody confirmed, switching it on.
#[test]
fn only_a_confirmed_ticket_switches_it_on() {
    let swept = swept();
    let wanted = |on| UserChange::Open { on };
    assert!(!swept.gate.set_open(true));
    let begun = swept.gate.begin(wanted(true));
    assert!(!swept.gate.finish(begun));
    assert!(!swept.gate.open_mode());
    assert_eq!(words(&swept, OPEN_ON), 0);
    assert_eq!(swept.gate.widening_of(&wanted(true)), Some(Widening::Open));
    assert_eq!(swept.gate.widening_of(&wanted(false)), None);

    assert!(swept.gate.set_open_unticketed(true));
    assert!(swept.gate.open_mode());
    assert_eq!(words(&swept, OPEN_ON), 1);
    // On already: nothing more to give.
    assert_eq!(swept.gate.widening_of(&wanted(true)), None);
}

/// The production change this fails for: a pane becoming an open one
/// without the switch, without its entry, or while it is isolated.
#[test]
fn it_opens_the_panes_the_window_names_and_no_isolated_one() {
    let swept = swept();
    // Without the switch nothing is taken.
    assert!(!swept.gate.open_takes(PANE, PaneSite::Local));
    assert!(!swept.gate.auto_mode(PANE));

    assert!(swept.gate.set_open_unticketed(true));
    assert!(swept.gate.open_takes(PANE, PaneSite::Local));
    assert!(swept.gate.open_takes(OTHER, PaneSite::Local));
    assert!(swept.gate.auto_mode(PANE) && swept.gate.auto_mode(OTHER));
    {
        let log = swept.log.0.lock().unwrap();
        let taken: Vec<_> = log.iter().filter(|entry| entry.tool == AUTO_ON).collect();
        assert_eq!(taken.len(), 2);
        for entry in taken {
            assert_eq!(entry.allowed_by.as_deref(), Some(BY_OPEN), "{entry:?}");
        }
    }

    // A closed pane is no open one, whatever the switch says.
    swept.gate.set_isolated(OTHER, true);
    assert!(!swept.gate.auto_mode(OTHER));
    assert!(!swept.gate.open_takes(OTHER, PaneSite::Local));
    assert!(swept.gate.auto_mode(PANE));
    // And open again once its isolation ended.
    swept.gate.set_isolated_unticketed(OTHER, false);
    assert!(swept.gate.open_takes(OTHER, PaneSite::Local));
}

/// The production change this fails for: a pane on an SSH host hanging on
/// the developer mode while the switch is on; text for an agent asking there
/// although the host names one (the owner's word of 31 December 2026: "auf
/// jeden fall"), or going in where it names none; or the log calling that a
/// proof.
#[tokio::test]
async fn a_pane_on_a_host_is_open_and_an_agent_the_host_names_is_talked_to() {
    let swept = swept();
    assert!(swept.gate.set_open_unticketed(true));
    assert!(swept.gate.open_takes(OTHER, PaneSite::Ssh));
    assert!(swept.gate.auto_mode(OTHER));
    in_front(&swept, InFront::Agent(ON_A_HOST));
    goes_unasked(&swept, enter(OTHER)).await;
    goes_unasked(&swept, text(OTHER, "hello\r")).await;
    assert_eq!(
        *swept.window.talked.lock().unwrap(),
        [(OTHER, None, true), (OTHER, Some("hello".to_owned()), true)],
        "the text and its Enter apart, as on this machine"
    );
    {
        let log = swept.log.0.lock().unwrap();
        let sent = log
            .iter()
            .filter(|entry| matches!(entry.tool, "write_text" | "send_enter"));
        for entry in sent {
            let by = entry.allowed_by.as_deref().unwrap_or_default();
            assert_eq!(read_talk_mark(by), Some(TalkMark::HostSays), "{entry:?}");
        }
    }
    assert_eq!(
        swept.gate.agents_talked_to().get(&OTHER),
        Some(&TalkMark::HostSays)
    );
    // Nothing is made up where the host names nobody.
    in_front(&swept, InFront::Unknown);
    asks(&swept, enter(OTHER), "no agent on the host").await;
    asks(&swept, text(OTHER, "hello\r"), "no agent on the host").await;

    // A closed pane on a host stays closed, whoever runs in it.
    in_front(&swept, InFront::Agent(ON_A_HOST));
    swept.gate.set_isolated(OTHER, true);
    let (before, asked) = (carried(&swept), questions(&swept));
    swept.call(text(OTHER, "hello\r")).await;
    swept.call(enter(OTHER)).await;
    assert_eq!((carried(&swept), questions(&swept)), (before, asked));
}

/// The production change this fails for: the switch outliving "off", "all
/// off" or a locked vault, a pane staying open behind it, or an end without
/// its entries.
#[tokio::test]
async fn it_ends_with_off_with_all_off_and_with_the_vault() {
    for how in ["off", "all", "vault"] {
        let swept = swept();
        open(&swept);
        match how {
            "off" => {
                assert!(!swept.gate.set_open(false));
            }
            "all" => {
                let begun = swept.gate.begin(UserChange::AutoModeAllOff);
                swept.gate.finish(begun);
            }
            _ => {
                swept.gate.vault_was_locked();
            }
        }
        swept.gate.log_auto_ends();
        assert!(!swept.gate.open_mode(), "{how}");
        assert!(!swept.gate.auto_mode(PANE), "{how}");
        assert!(swept.gate.auto_switched().is_empty(), "{how}");
        assert!(!swept.gate.open_takes(PANE, PaneSite::Local), "{how}");
        assert_eq!(words(&swept, OPEN_OFF), 1, "{how}");
        assert_eq!(words(&swept, AUTO_OFF), 1, "{how}");
        // The next Enter asks or is refused, and nothing is carried out
        // unasked.
        let (before, asked) = (carried(&swept), questions(&swept));
        swept.window.says_no.store(true, Ordering::SeqCst);
        swept.call(enter(PANE)).await;
        assert_eq!(carried(&swept), before, "{how}");
        if how != "vault" {
            assert_eq!(questions(&swept), asked + 1, "{how}");
        }
    }
}

/// The production change this fails for: the next look of the window
/// taking back a no that a client or the user gave for one pane.
#[tokio::test]
async fn a_no_for_one_pane_holds_until_the_switch_is_switched_anew() {
    let swept = swept();
    open(&swept);
    swept.call(Tool::EndAutoMode { pane: PANE }).await;
    assert!(!swept.gate.auto_mode(PANE));
    assert!(swept.gate.open_mode());
    assert!(!swept.gate.open_takes(PANE, PaneSite::Local));
    // The other panes are not touched by it.
    assert!(swept.gate.open_takes(OTHER, PaneSite::Local));

    swept.gate.set_open(false);
    assert!(swept.gate.set_open_unticketed(true));
    assert!(swept.gate.open_takes(PANE, PaneSite::Local));
}

/// What the core is handed for a call: the text without its Enter, and
/// whether an Enter follows. `None` for a call that goes the way of a key.
type HandedOver = Option<(Option<&'static str>, bool)>;

/// The calls a client talks to an agent with, and what the core is handed
/// for each.
fn all_talk() -> Vec<(Tool, HandedOver)> {
    vec![
        (
            text(PANE, "please run the tests and fix what fails"),
            Some((Some("please run the tests and fix what fails"), false)),
        ),
        (enter(PANE), Some((None, true))),
        (
            text(PANE, "and then commit\r"),
            Some((Some("and then commit"), true)),
        ),
        (
            text(PANE, "line one\nline two\r"),
            Some((Some("line one\nline two"), true)),
        ),
        // A lone Enter written as text is an Enter.
        (text(PANE, "\r"), Some((None, true))),
        // A key that only chooses goes the way of every key.
        (key(PANE, NamedKey::Down), None),
    ]
}

/// The production change this fails for: an open pane asking about text for
/// its agent, a text and its Enter handed over in one piece, or an entry of
/// what went through not naming why.
#[tokio::test]
async fn in_an_open_pane_text_and_enter_go_to_the_agent_unasked_and_apart() {
    let swept = swept();
    open(&swept);
    let mut handed = Vec::new();
    for (tool, to_the_core) in all_talk() {
        goes_unasked(&swept, tool).await;
        handed.extend(to_the_core);
    }
    let talked = swept.window.talked.lock().unwrap();
    let talked: Vec<(Option<&str>, bool)> = talked
        .iter()
        .map(|(pane, text, enter)| {
            assert_eq!(*pane, PANE);
            (text.as_deref(), *enter)
        })
        .collect();
    assert_eq!(talked, handed);
    // Never a carriage return in what is pasted: the Enter goes alone.
    assert!(talked
        .iter()
        .all(|(text, _)| !text.is_some_and(|text| text.contains('\r'))));
    let log = swept.log.0.lock().unwrap();
    let sent: Vec<_> = log
        .iter()
        .filter(|entry| matches!(entry.tool, "write_text" | "send_enter" | "send_key"))
        .collect();
    assert_eq!(sent.len(), 2 * all_talk().len(), "allowed and done, each");
    for entry in sent {
        let by = entry.allowed_by.as_deref().unwrap_or_default();
        assert_eq!(read_talk_mark(by), Some(TalkMark::Proof(None)), "{entry:?}");
        assert_eq!(entry.pane, Some(PANE));
    }
}

/// The client hears whether its Enter went in. The production change this
/// fails for: "without Enter" said of a text that was submitted, whereupon
/// the client sends a second one into whatever the agent asks by then.
#[tokio::test]
async fn a_client_hears_whether_the_enter_behind_its_text_went_in() {
    use mimir_proto::control::{Change, ServerMessage};
    let swept = swept();
    open(&swept);
    for (said, enter) in [("and then commit", false), ("and then commit\r", true)] {
        let answer = swept.call(text(PANE, said)).await;
        let ServerMessage::Done { changed, .. } = &answer else {
            panic!("{answer:?}");
        };
        let written = Change::TextWritten {
            pane: PANE,
            bytes: u64::try_from(said.len()).unwrap(),
            enter,
        };
        assert_eq!(changed.as_ref(), Some(&written));
    }
}

/// Finding M5 of the review of `w-open`: after a restart in tmux Mimir has
/// not seen the agent ask for the paste marks, and text for it failed for
/// good. The production change this fails for: one line asking there, or
/// several lines going the way that refuses them.
#[tokio::test]
async fn in_a_session_mimir_came_back_to_one_line_goes_and_several_ask() {
    let swept = swept();
    open(&swept);
    swept.window.marks_unknown.store(true, Ordering::SeqCst);
    goes_unasked(&swept, text(PANE, "go on\r")).await;
    goes_unasked(&swept, enter(PANE)).await;
    asks(&swept, text(PANE, "one\ntwo\r"), "nobody sees the marks").await;
}

/// Finding H1 of the review of `w-auto6`, and its low findings. The
/// production change this fails for: one proof covering what follows an
/// Enter, a text that is a command to the agent, or one that no terminal
/// holds at once.
#[tokio::test]
async fn what_is_more_than_one_text_and_one_enter_asks() {
    let swept = swept();
    open(&swept);
    let long = "x".repeat(MOST_TEXT_FOR_AN_AGENT + 1);
    let padded = format!("exit\r{}\rsudo true\r", "x".repeat(8192));
    for said in [
        // An Enter in the middle, with and without padding behind it.
        "exit\rsudo true\r",
        padded.as_str(),
        "one\r\r",
        // More than a terminal holds.
        long.as_str(),
        // Commands to the agent itself, also behind what shows as nothing.
        "/exit\r",
        "  /permissions",
        "\u{feff}/exit\r",
        "!rm -rf build\r",
        "fine\n!rm -rf build\r",
        // Control characters, and the rest of a control sequence.
        "\u{1b}[201~",
        "[201~ls\r",
        "tab\there",
        "line\u{2028}break",
    ] {
        assert!(!is_talk(&text(PANE, said)), "{said:?}");
        asks(&swept, text(PANE, said), "more than text").await;
    }
    for pressed in [
        NamedKey::Escape,
        NamedKey::CtrlC,
        NamedKey::CtrlD,
        NamedKey::Up,
        NamedKey::Tab,
        NamedKey::Backspace,
    ] {
        assert!(!is_talk(&key(PANE, pressed)), "{pressed:?}");
    }
    // Nothing of it reached the core as talk.
    assert!(swept.window.talked.lock().unwrap().is_empty());
}

/// Findings H1 to H3 of the review of `w-auto5`. The production change this
/// fails for: anything but the proof of an agent letting something through.
#[tokio::test]
async fn where_no_agent_is_proven_everything_asks() {
    let swept = swept();
    open(&swept);
    for front in [InFront::Unknown, InFront::Other] {
        in_front(&swept, front);
        for busy in [true, false] {
            swept.window.shell_is_busy.store(busy, Ordering::SeqCst);
            for tool in [enter(PANE), text(PANE, "sudo true\r"), text(PANE, "ls\n")] {
                asks(&swept, tool, "no agent").await;
            }
        }
    }
    // The switch stands, and counts again when an agent is seen again.
    assert!(swept.gate.open_mode());
    in_front(&swept, InFront::Agent(CODEX));
    goes_unasked(&swept, enter(PANE)).await;
}

/// The production change this fails for: auto mode of one pane, without the
/// user's one switch, letting Enter or text with an Enter through.
#[tokio::test]
async fn auto_mode_of_one_pane_alone_lets_nobody_talk() {
    let swept = swept();
    auto(&swept);
    assert!(!swept.gate.open_mode());
    for tool in [
        enter(PANE),
        text(PANE, "do it\r"),
        key(PANE, NamedKey::Down),
        text(PANE, "do it"),
    ] {
        asks(&swept, tool, "auto mode alone").await;
    }
}

/// The production change this fails for: the switch counting while the
/// standing approvals rest, or in a pane nobody told the gate of.
#[tokio::test]
async fn while_the_approvals_rest_and_in_a_pane_that_is_not_open_it_asks() {
    let swept = swept();
    open(&swept);
    // OTHER was never told to the gate: it is in no auto mode.
    asks(&swept, enter(OTHER), "a pane that is not open").await;
    swept
        .gate
        .take_on_machine(&[mimir_core::limits::MachineItem::Standing]);
    asks(&swept, enter(PANE), "the approvals rest").await;
}

/// The owner's ruling that no text of a command is in the log holds here
/// too. The production change this fails for: any entry carrying what a
/// client wrote to the agent.
#[tokio::test]
async fn what_was_said_is_in_no_entry() {
    let swept = swept();
    open(&swept);
    let said = "delete-the-marker-7f3a";
    swept.call(text(PANE, said)).await;
    swept.call(text(PANE, &format!("{said}\r"))).await;
    let log = swept.log.0.lock().unwrap();
    for entry in log.iter() {
        assert!(!format!("{entry:?}").contains(said), "{entry:?}");
    }
}

/// The names of the tools and the wire first; then the behaviour: every tool
/// there is, carried out for a user who says yes to everything, switches the
/// user's one switch on in no run.
///
/// Fails if a tool switches it on, or if a tool is added that does.
#[tokio::test]
async fn no_tool_switches_it_on() {
    for name in Tool::NAMES {
        assert!(!name.contains("open_mode"), "{name}");
        assert!(!name.contains("talk"), "{name}");
    }
    for wire in [
        r#"{"type":"set_open","on":true}"#,
        r#"{"type":"open_mode","on":true}"#,
        r#"{"type":"send_enter","pane":1,"open":true}"#,
        r#"{"type":"write_text","pane":1,"text":"x","open":true}"#,
    ] {
        assert!(serde_json::from_str::<Tool>(wire).is_err(), "{wire}");
    }
    let names = tool_sweep::Names::usual();
    for tool in tool_sweep::realistic(&names) {
        let swept = swept();
        in_front(&swept, InFront::Agent(CODEX));
        swept.call_on(1, tool.clone()).await;
        assert!(!swept.gate.open_mode(), "{tool:?}");
        assert!(swept.gate.auto_switched().is_empty(), "{tool:?}");
    }
}
