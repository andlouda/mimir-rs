//! One line with its Enter at the prompt of a shell in an open pane
//! (`docs/SPEC.md`, "Was in einem offenen Pane ohne Frage geht"): it is the
//! `run_command` with that line, judged once and by the same judge, and
//! everything that is more than one line, or where no shell is proven to
//! wait, asks as before.

use std::sync::atomic::Ordering;

use mimir_core::access::{PaneSite, PANE_AUTO};
use mimir_proto::control::{RefusalCode, ServerMessage, Tool};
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
