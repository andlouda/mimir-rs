//! Talking to the agent in a pane in auto mode: the attacks of the review of
//! `w-auto5` (`docs/SPEC.md`, "Mit dem Programm im Pane sprechen"). In each
//! of them the shell of the pane "does not wait at its prompt", which is
//! also what a host says that cannot tell, and which the first fix took for
//! a proof. What the core proves over real processes:
//! `tests/core/agent_in_front.rs`.

use std::collections::BTreeSet;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use mimir_core::access::{is_talk, AccessSettings, AGENT_LEFT, TALKING_OFF};
use mimir_core::audit::{AuditLog, AuditSink};
use mimir_proto::control::{Levels, NamedKey, ServerMessage, Tool};
use mimir_proto::{AgentKind, AgentState, InFront, PaneAgent, PaneId};

#[path = "support/swept_gate.rs"]
mod swept_gate;
#[path = "support/talking.rs"]
mod talk;

use swept_gate::{swept, Swept};
use talk::*;

/// Finding H1. The production change this fails for: anything but the proof
/// letting something through. "Unknown" is every failure, timeout and host
/// that cannot say it.
#[tokio::test]
async fn where_it_cannot_be_proven_who_reads_everything_asks() {
    let swept = swept();
    talking(&swept);
    in_front(&swept, InFront::Unknown);
    for busy in [true, false] {
        swept.window.shell_is_busy.store(busy, Ordering::SeqCst);
        for tool in [
            enter(PANE),
            text(PANE, "sudo rm -rf /srv/x\r"),
            text(PANE, "ls\n"),
        ] {
            asks(&swept, tool, "unknown").await;
        }
    }
    swept.window.shell_is_busy.store(true, Ordering::SeqCst);
    asks(&swept, text(PANE, "plain words"), "unknown").await;
    // Nothing was proven either way: the switch stands, and counts again
    // when the agent is seen again.
    assert_eq!(swept.gate.talking(PANE), Some(CODEX));
    in_front(&swept, InFront::Agent(CODEX));
    goes_unasked(&swept, enter(PANE)).await;
}

/// Findings H2, H3 and M3: a program that does not read, an inner shell,
/// `sudo -i`, `ssh`, an editor, or another agent in the place of the one the
/// user said yes to. The production change this fails for: the switch
/// counting for whatever stands there, or outliving its agent.
#[tokio::test]
async fn another_program_in_front_asks_and_ends_the_switch() {
    for front in [InFront::Other, InFront::Agent(LATER)] {
        let swept = swept();
        talking(&swept);
        in_front(&swept, front);
        asks(&swept, text(PANE, "sudo rm -rf /srv/x\r"), "another program").await;
        assert_eq!(swept.gate.talking(PANE), None, "{front:?}");
        assert!(swept.gate.auto_mode(PANE), "auto mode stays: {front:?}");
        // The agent comes back: the yes was for what ended.
        in_front(&swept, InFront::Agent(CODEX));
        asks(&swept, enter(PANE), "after the end").await;
        let ends: Vec<_> = {
            let log = swept.log.0.lock().unwrap();
            log.iter()
                .filter(|entry| entry.tool == TALKING_OFF)
                .cloned()
                .collect()
        };
        assert_eq!(ends.len(), 1, "{front:?}");
        assert_eq!(ends[0].allowed_by.as_deref(), Some(AGENT_LEFT));
        // And the log on disk takes that word.
        let directory = tempfile::tempdir().unwrap();
        let on_disk = AuditLog::open(directory.path()).unwrap();
        on_disk.record(&ends[0]).unwrap();
        let read = on_disk.recent(5).unwrap();
        assert_eq!(read.damaged, 0);
        assert_eq!(read.entries[0].allowed_by.as_deref(), Some(AGENT_LEFT));
    }
}

/// The attack of finding H2 as it was described: a command that is free in
/// auto mode and does not read its terminal, then a line for the shell
/// behind it.
#[tokio::test]
async fn text_typed_ahead_of_a_command_asks() {
    let swept = swept();
    talking(&swept);
    // The agent has ended, the shell is back.
    at_the_prompt(&swept);
    let sleeps = Tool::RunCommand {
        pane: PANE,
        command: "sleep 5".to_owned(),
    };
    goes_unasked(&swept, sleeps).await;
    in_front(&swept, InFront::Other);
    for tool in [
        text(PANE, "sudo rm -rf /srv/x\r"),
        text(PANE, "sudo rm -rf /srv/x"),
        enter(PANE),
    ] {
        asks(&swept, tool, "typed ahead").await;
    }
}

/// The window looks with every round of the agents. The production change
/// this fails for: an old answer ending the yes to a new agent, or
/// "unknown" ending anything.
#[test]
fn an_answer_ends_only_the_talking_it_was_about() {
    let swept = swept();
    talking(&swept);
    swept.gate.saw_in_front(PANE, CODEX, InFront::Unknown);
    swept
        .gate
        .saw_in_front(PANE, CODEX, InFront::Agent(CODEX));
    swept.gate.saw_in_front(PANE, LATER, InFront::Other);
    assert_eq!(swept.gate.talking(PANE), Some(CODEX));
    swept.gate.saw_in_front(PANE, CODEX, InFront::Other);
    assert_eq!(swept.gate.talking(PANE), None);
}

/// Finding M1: the keys that end the agent or its dialog, change what it
/// may do, bring back an earlier input or take characters away.
#[tokio::test]
async fn keys_that_do_more_than_choose_ask() {
    let swept = swept();
    talking(&swept);
    let choose = [
        NamedKey::Down,
        NamedKey::Left,
        NamedKey::Right,
        NamedKey::Home,
        NamedKey::End,
        NamedKey::PageUp,
        NamedKey::PageDown,
    ];
    for named in NamedKey::ALL {
        if choose.contains(&named) {
            assert!(is_talk(&key(PANE, named)), "{named:?}");
        } else {
            asks(&swept, key(PANE, named), "a key that does more").await;
        }
    }
    // Ctrl+C, Ctrl+D, Ctrl+Z and Ctrl+\ as characters of a text.
    for sign in ['\u{3}', '\u{4}', '\u{1a}', '\u{1c}'] {
        asks(&swept, text(PANE, &sign.to_string()), "a sign for a key").await;
    }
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
        assert!(!is_talk(&text(PANE, smuggled)), "{smuggled:?}");
        asks(&swept, text(PANE, smuggled), "a control character").await;
    }
    for plain in ["hello", "two\nlines", "send\r", "ümläut and 日本語"] {
        assert!(is_talk(&text(PANE, plain)), "{plain:?}");
    }
}

/// Finding M5: a line that begins with `!` is a command for a shell, an
/// input that begins with `/` one to the agent itself (end, permissions,
/// hooks).
#[test]
fn commands_to_the_agent_are_no_talk() {
    for command in [
        "!rm -rf ~\r",
        "  !ls",
        "fine\r!ls\r",
        "fine\n!ls\r",
        "/exit\r",
        " /permissions",
        "fine\r/hooks\r",
    ] {
        assert!(!is_talk(&text(PANE, command)), "{command:?}");
    }
    for words in [
        "do not run it!",
        "read src/main.rs and /etc/hosts",
        "look at this:\n// a comment\n/srv/project",
    ] {
        assert!(is_talk(&text(PANE, words)), "{words:?}");
    }
}

/// Finding M2. The production change this fails for: each call being looked
/// at alone, so that the two halves of a control sequence go in one after
/// the other.
#[tokio::test]
async fn a_control_sequence_over_two_calls_asks() {
    // Behind an Escape of the user's own the gate knows nothing of.
    assert!(!is_talk(&text(PANE, "[201~rm -rf ~\r")));

    for first in [
        key(PANE, NamedKey::Escape),
        text(PANE, "\u{1b}"),
        text(PANE, "words\u{1b}[20"),
    ] {
        for second in ["1~sudo reboot\r", "b", "]52;c;AAAA", "OA"] {
            let swept = swept();
            talking(&swept);
            asks(&swept, first.clone(), "the first half").await;
            asks(&swept, text(PANE, second), "the second half").await;
            // What was asked about ended it.
            goes_unasked(&swept, text(PANE, "words")).await;
        }
    }
}

/// Finding M5: the agent is known to ask the user something. The production
/// change this fails for: a client answering it unasked where Mimir knows.
#[tokio::test]
async fn while_the_agent_is_known_to_ask_the_user_everything_asks() {
    let swept = swept();
    talking(&swept);
    let agent = |pane, state| PaneAgent {
        pane: PaneId(pane),
        kind: AgentKind::ClaudeCode,
        directory: None,
        state,
        running: None,
        from_hooks: true,
        subagents: 0,
        waits_for: None,
    };
    let now = |agents| swept.gate.set_agents(agents, BTreeSet::new());
    now(vec![agent(PANE, AgentState::Waiting)]);
    for tool in [enter(PANE), text(PANE, "1"), key(PANE, NamedKey::Down)] {
        asks(&swept, tool, "the agent asks").await;
    }
    now(vec![
        agent(PANE, AgentState::Done),
        agent(OTHER, AgentState::Waiting),
    ]);
    goes_unasked(&swept, enter(PANE)).await;
}

/// What happens between the decision and the bytes.
async fn refused_when(happens: impl FnOnce(&Swept), what: &str) {
    let swept = swept();
    talking(&swept);
    happens(&swept);
    let answer = swept.call(text(PANE, "go on\r")).await;
    assert!(
        matches!(answer, ServerMessage::Refused { .. }),
        "{what}: {answer:?}"
    );
    assert_eq!(carried(&swept), 0, "{what}");
    assert_eq!(questions(&swept), 0, "{what}");
}

/// The production change this fails for: what talking let through being
/// carried out although the user said no, or the agent left the terminal,
/// between the decision and the bytes.
#[tokio::test]
async fn a_no_between_the_decision_and_the_bytes_stops_it() {
    // The gate asks for the panes at the beginning of a call and once more
    // right before it is carried out: in between, the no.
    refused_when(
        |swept| {
            let gate = swept.gate.clone();
            let no = move || {
                gate.set_talking(PANE, None);
            };
            *swept.window.meanwhile.lock().unwrap() = Some((1, Box::new(no)));
        },
        "the switch",
    )
    .await;
    for front in [InFront::Other, InFront::Unknown, InFront::Agent(LATER)] {
        refused_when(
            |swept| {
                let window = swept.window.clone();
                let leaves = move || *window.in_front.lock().unwrap() = front;
                *swept.window.meanwhile.lock().unwrap() = Some((1, Box::new(leaves)));
            },
            "the agent",
        )
        .await;
    }
}

/// Finding M6: the last question to the host may take seconds. The
/// production change this fails for: nothing but the switch being looked at
/// behind it.
#[tokio::test]
async fn what_the_user_takes_away_during_the_last_question_to_the_host_counts() {
    type No = fn(&mimir_core::access::Gate);
    let settings = |enabled, run| AccessSettings {
        enabled,
        levels: Levels {
            read: true,
            navigate: true,
            write: true,
            run,
        },
    };
    let nos: [(&str, No); 4] = [
        ("the switch", |gate| {
            gate.set_talking(PANE, None);
        }),
        ("auto mode", |gate| {
            gate.set_auto_mode(PANE, mimir_core::access::PaneSite::Local, false);
        }),
        ("an isolation", |gate| {
            gate.set_isolated(PANE, true);
        }),
        ("the approvals", |gate| {
            gate.take_on_machine(&[mimir_core::limits::MachineItem::Standing]);
        }),
    ];
    // The second look at the terminal is the one right before the bytes.
    for (what, no) in nos {
        refused_when(
            |swept| {
                let gate = swept.gate.clone();
                *swept.window.while_asked_who.lock().unwrap() =
                    Some((1, Box::new(move || no(&gate))));
            },
            what,
        )
        .await;
    }
    for (what, less) in [
        ("level 4", settings(true, false)),
        ("access", settings(false, true)),
    ] {
        refused_when(
            |swept| {
                let gate = swept.gate.clone();
                let takes = move || {
                    gate.set_settings(less);
                };
                *swept.window.while_asked_who.lock().unwrap() = Some((1, Box::new(takes)));
            },
            what,
        )
        .await;
    }
}

/// Finding M1: `exit`, and on a second connection the line for the shell
/// behind the agent. The production change this fails for: the second one
/// being looked at while the first is on its way, or right behind it.
#[tokio::test]
async fn one_call_types_after_the_other_with_a_pause_between_them() {
    let swept = swept();
    talking(&swept);
    let pause = Duration::from_millis(300);
    swept.gate.set_talk_pause(pause);
    let began = Instant::now();
    let (first, second) = tokio::join!(
        swept.call(text(PANE, "exit\r")),
        swept.call(text(PANE, "words\r")),
    );
    for answer in [first, second] {
        assert!(matches!(answer, ServerMessage::Done { .. }), "{answer:?}");
    }
    assert!(began.elapsed() >= pause, "{:?}", began.elapsed());

    // Also behind a key the user said yes to: the agent it ended is gone by
    // the time of the look.
    asks(&swept, key(PANE, NamedKey::CtrlD), "a key that ends").await;
    let window = swept.window.clone();
    tokio::spawn(async move {
        tokio::time::sleep(pause / 3).await;
        *window.in_front.lock().unwrap() = InFront::Other;
    });
    let before = carried(&swept);
    let answer = swept.call(text(PANE, "sudo reboot\r")).await;
    assert!(
        matches!(answer, ServerMessage::Refused { .. }),
        "{answer:?}"
    );
    assert_eq!(carried(&swept), before);
}
