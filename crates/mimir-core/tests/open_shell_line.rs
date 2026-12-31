//! One line with its Enter at the prompt of a shell in an open pane
//! (`docs/SPEC.md`, "Was in einem offenen Pane ohne Frage geht"): it is the
//! `run_command` with that line, judged once and by the same judge, and
//! everything that is more than one line, or where no shell is proven to
//! wait, asks as before.

use std::sync::atomic::Ordering;
use std::time::Duration;

use mimir_core::access::{PaneSite, ANSWERED_BEFORE, PANE_AUTO, QUESTION_ALLOWED};
use mimir_core::audit::AuditOutcome;
use mimir_proto::control::{Level, RefusalCode, ServerMessage, Tool};
use mimir_proto::InFront;

#[path = "support/swept_gate.rs"]
mod swept_gate;
#[path = "support/talking.rs"]
mod talk;

use swept_gate::{swept, Swept};
use talk::*;

fn run(command: &str) -> Tool {
    Tool::RunCommand {
        pane: PANE,
        command: command.to_owned(),
    }
}

/// The pane is open and its shell waits at its prompt.
fn at_a_shell() -> Swept {
    let swept = swept();
    open(&swept);
    at_the_prompt(&swept);
    swept
}

/// What becomes of a call: whether the user was asked, what the window was
/// handed, and the code of a refusal.
async fn outcome(swept: &Swept, tool: Tool) -> (usize, Vec<Tool>, Option<RefusalCode>) {
    let asked = questions(swept);
    swept.window.carried.lock().unwrap().clear();
    let answer = swept.call(tool).await;
    let code = match answer {
        ServerMessage::Refused { code, .. } => Some(code),
        _ => None,
    };
    let carried = swept.window.carried.lock().unwrap().clone();
    (questions(swept) - asked, carried, code)
}

/// The production change this fails for: a second judgment for the line, in
/// whichever direction it differs: something of the hard list running
/// unasked because it came as text, or a harmless line asking.
#[tokio::test]
async fn a_line_with_enter_is_judged_as_the_command_it_is() {
    for line in [
        "ls -la",
        "cargo test && cargo clippy",
        "rm -rf build",
        // The hard list, its carriers and its places.
        "sudo true",
        "rm -rf /srv/elsewhere",
        "echo x >> ~/.bashrc",
        "env sudo true",
        "sh -c 'sudo true'",
        "echo \"open",
        // Refused, never asked.
        "cat ~/.ssh/id_ed25519",
    ] {
        let as_command = outcome(&at_a_shell(), run(line)).await;
        let as_text = outcome(&at_a_shell(), text(PANE, &format!("{line}\r"))).await;
        assert_eq!(as_text, as_command, "{line:?}");
    }
    // And the two ends of it, so that the comparison is not one of nothing.
    let free = outcome(&at_a_shell(), text(PANE, "ls -la\r")).await;
    assert_eq!(free, (0, vec![run("ls -la")], None));
    let (asked, ..) = outcome(&at_a_shell(), text(PANE, "sudo true\r")).await;
    assert_eq!(asked, 1);
}

/// What is refused as text does not become a command by its Enter: the rest
/// of a line that would read a key, behind the beginning that stands there.
/// The production change this fails for: the text no longer judged as text
/// before it is taken for a command.
#[tokio::test]
async fn what_is_refused_as_text_is_no_command_either() {
    let swept = at_a_shell();
    *swept.window.line.lock().unwrap() = Some("$ cat ~/.ssh/id_".to_owned());
    let (asked, carried, code) = outcome(&swept, text(PANE, "ed25519\r")).await;
    assert_eq!((asked, carried.len()), (0, 0));
    assert_eq!(code, Some(RefusalCode::Barred));
}

/// The production change this fails for: the log saying that the client ran
/// a command it never called, or not saying what let the line through.
#[tokio::test]
async fn the_log_names_the_call_the_client_made_and_not_the_line() {
    let swept = at_a_shell();
    swept.call(text(PANE, "ls marker-7f3a\r")).await;
    let log = swept.log.0.lock().unwrap();
    let sent: Vec<_> = log
        .iter()
        .filter(|entry| matches!(entry.tool, "write_text" | "run_command"))
        .collect();
    assert_eq!(sent.len(), 2, "allowed and done");
    for entry in sent {
        assert_eq!(entry.tool, "write_text");
        assert_eq!(entry.allowed_by.as_deref(), Some(PANE_AUTO));
        assert!(!format!("{entry:?}").contains("marker-7f3a"));
    }
}

/// A line of the hard list that came as text over a connection is put aside
/// like the command it is. The production change this fails for: the call
/// waiting for the user, the line going in before the yes or as keys, the yes
/// not found again because the client calls it text, a second run on the same
/// yes, or the log naming a tool the client never called.
#[tokio::test]
async fn a_line_of_the_hard_list_is_asked_aside_and_its_yes_is_for_one_run() {
    const CLIENT: u64 = 7;
    let line = || text(PANE, "sudo true\r");
    let swept = at_a_shell();
    let call = async |tool| {
        // Never a call that waits for the user.
        tokio::time::timeout(Duration::from_secs(10), swept.call_on(CLIENT, tool))
            .await
            .expect("answered at once")
    };
    let is_asked = |answer: &ServerMessage| {
        matches!(
            answer,
            ServerMessage::Refused {
                code: RefusalCode::Asked,
                ..
            }
        )
    };
    let first = call(line()).await;
    assert!(is_asked(&first), "{first:?}");
    assert_eq!(carried(&swept), 0, "nothing ran");
    // The answer of the user is heard on a task of its own.
    let heard = async |times: usize| {
        for _ in 0..400 {
            let there = {
                let log = swept.log.0.lock().unwrap();
                log.iter().filter(|e| e.tool == QUESTION_ALLOWED).count()
            };
            if there >= times {
                tokio::time::sleep(Duration::from_millis(50)).await;
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("the yes was not heard {times} times");
    };
    heard(1).await;
    assert_eq!(carried(&swept), 0, "the yes alone runs nothing");

    let second = call(line()).await;
    assert!(matches!(second, ServerMessage::Done { .. }), "{second:?}");
    let ran = swept.window.carried.lock().unwrap().clone();
    assert_eq!(ran, [run("sudo true")], "as the command that was judged");
    assert_eq!(questions(&swept), 1);
    {
        let log = swept.log.0.lock().unwrap();
        assert!(log.iter().all(|entry| entry.tool != "run_command"));
        let called: Vec<_> = log
            .iter()
            .filter(|entry| entry.tool == "write_text")
            .map(|entry| (entry.outcome, entry.allowed_by.as_deref()))
            .collect();
        let before = Some(ANSWERED_BEFORE);
        assert_eq!(
            called,
            [
                (AuditOutcome::Allowed, None),
                (AuditOutcome::Refused(RefusalCode::Asked), None),
                (AuditOutcome::Allowed, before),
                (AuditOutcome::Done, before),
            ]
        );
    }

    // Used up: the third call asks anew and runs nothing.
    let third = call(line()).await;
    assert!(is_asked(&third), "{third:?}");
    heard(2).await;
    assert_eq!((carried(&swept), questions(&swept)), (1, 2));
}

/// The production change this fails for: more than one line, or a character
/// that is a key, going to a shell unasked.
#[tokio::test]
async fn more_than_one_plain_line_asks_at_a_shell() {
    let swept = at_a_shell();
    for said in [
        "ls\rls\r",
        "ls\nls\r",
        "ls\n",
        "ls\n\r",
        "l\ts\r",
        "\u{1b}[Als\r",
        "ls\u{2028}\r",
        "\r",
        "   \r",
    ] {
        let (asked, carried, _) = outcome(&swept, text(PANE, said)).await;
        assert_eq!(asked, 1, "{said:?}");
        assert_eq!(carried, [text(PANE, said)], "as the keys it is: {said:?}");
    }
    // Enter alone runs what the shell keeps, which nobody here can read.
    let (asked, ..) = outcome(&swept, enter(PANE)).await;
    assert_eq!(asked, 1);
}

/// The production change this fails for: "nobody can tell" or "another
/// program" being read as a shell that waits.
#[tokio::test]
async fn where_no_shell_is_proven_to_wait_it_asks() {
    let swept = at_a_shell();
    for front in [InFront::Unknown, InFront::Other] {
        in_front(&swept, front);
        let (asked, ..) = outcome(&swept, text(PANE, "ls\r")).await;
        assert_eq!(asked, 1);
    }
}

/// The production change this fails for: the line running unasked in a pane
/// that is open by nothing but its own auto mode, with the approvals
/// resting, or behind the end of the switch.
#[tokio::test]
async fn only_in_an_open_pane() {
    let alone = swept();
    auto(&alone);
    at_the_prompt(&alone);
    let (asked, ..) = outcome(&alone, text(PANE, "ls\r")).await;
    assert_eq!(asked, 1, "auto mode of one pane");

    let rests = at_a_shell();
    rests
        .gate
        .take_on_machine(&[mimir_core::limits::MachineItem::Standing]);
    let (asked, ..) = outcome(&rests, text(PANE, "ls\r")).await;
    assert_eq!(asked, 1, "the approvals rest");

    let ended = at_a_shell();
    ended.gate.set_open(false);
    let (asked, ..) = outcome(&ended, text(PANE, "ls\r")).await;
    assert_eq!(asked, 1, "the switch is off");

    let closed = at_a_shell();
    closed.gate.set_isolated(PANE, true);
    let (asked, carried, code) = outcome(&closed, text(PANE, "ls\r")).await;
    assert_eq!((asked, carried.len()), (0, 0));
    assert_eq!(code, Some(RefusalCode::UnknownPane));
}

/// The production change this fails for: a shell on an SSH host treated
/// otherwise than `run_command` treats it.
#[tokio::test]
async fn at_a_shell_on_a_host_it_is_the_same() {
    let on_a_host = || {
        let swept = swept();
        *swept.window.stands.lock().unwrap() = Some(PROJECT.to_owned());
        assert!(swept.gate.set_open_unticketed(true));
        assert!(swept.gate.open_takes(PANE, PaneSite::Ssh));
        in_front(&swept, InFront::Unknown);
        swept.window.shell_is_busy.store(false, Ordering::SeqCst);
        swept
    };
    for line in ["ls", "sudo true"] {
        let as_command = outcome(&on_a_host(), run(line)).await;
        let as_text = outcome(&on_a_host(), text(PANE, &format!("{line}\r"))).await;
        assert_eq!(as_text, as_command, "{line:?}");
    }
}

/// Finding L1 of the review of `d5067bfd..52146341`: the level was checked
/// for the text (3), and the command it became (4) went on. In a pane held to
/// level 3 a line of the hard list was put to the user, whose yes led to a
/// refusal, and the log said "allowed" before it said "refused". The
/// production change this fails for: the line going on as a command without
/// the level of one being asked of the pane and of the client.
#[tokio::test]
async fn the_line_needs_the_level_of_a_command() {
    for line in ["sudo true\r", "ls -la\r"] {
        let swept = at_a_shell();
        assert!(swept.gate.set_pane_level(PANE, Level::Write));
        let (asked, carried, code) = outcome(&swept, text(PANE, line)).await;
        assert_eq!((asked, carried.len()), (0, 0), "{line:?}");
        let as_command = outcome(&swept, run(line.trim_end_matches('\r'))).await;
        assert_eq!((0, Vec::new(), code), as_command, "{line:?}");
        assert!(code.is_some(), "{line:?}");
        // And the log never said that it was let through.
        let log = swept.log.0.lock().unwrap();
        let let_through = log.iter().any(|entry| {
            entry.tool == "write_text" && matches!(entry.outcome, AuditOutcome::Allowed)
        });
        assert!(!let_through, "{line:?}");
        // The refusal names the level the line needed.
        let refused = log.iter().filter(|entry| {
            entry.tool == "write_text" && matches!(entry.outcome, AuditOutcome::Refused(_))
        });
        let levels: Vec<Option<u8>> = refused.map(|entry| entry.level).collect();
        assert_eq!(levels, vec![Some(Level::Run.number())], "{line:?}");
    }
}

/// The same finding, in the log: a line that ran was written down with the
/// level of text. The production change this fails for: the entries of a
/// line that ran as a command naming another level than `run_command` has.
#[tokio::test]
async fn the_log_names_the_level_of_what_ran() {
    let levels_of = async |sent: &str| -> Vec<Option<u8>> {
        let swept = at_a_shell();
        swept.call(text(PANE, sent)).await;
        let log = swept.log.0.lock().unwrap();
        let written = log.iter().filter(|entry| entry.tool == "write_text");
        written.map(|entry| entry.level).collect()
    };
    let command = Some(Level::Run.number());
    assert_eq!(levels_of("ls -la\r").await, vec![command, command]);
    // Words without an Enter stay what they are.
    let words = levels_of("not a command").await;
    assert!(!words.is_empty());
    assert!(words
        .iter()
        .all(|level| *level == Some(Level::Write.number())));
}
