//! The text of a command, from the line of a session file to what the
//! inbox shows (finding A4 of the audit `agents-data`).
//!
//! The way of a command: a line of the session file of Claude Code, the
//! reader of `mimir-agents`, the core (which hands every part on as it is),
//! the window (which takes the last tool call of the session for the
//! inbox), and the one rule that makes the text fit to be shown
//! (`mimir_ui::inbox::command_text`). The tests here go that way from end
//! to end without a core that runs: what the core does with a turn is
//! repeated in [`as_the_core_reports`].
//!
//! The tests run in English. This file needs `mimir-agents` among the
//! dev-dependencies of `mimir-ui`.

use mimir_agents::{read_bytes, Part, Role, MAX_TOOL_BYTES, TOOL_CUT_MARK};
use mimir_proto::{
    AgentKind, AgentPart, AgentReport, AgentSession, AgentStamp, AgentState, AgentTurn, Said,
};
use mimir_ui::inbox::command_text::{
    shown_exactly, shown_on_one_line, COMMAND_HANDED_ON, COMMAND_SHOWN, HANDED_ON_CUT_MARK,
    TOOL_ROW_MORE, TOOL_ROW_SHOWN,
};
use mimir_ui::inbox::{last_tool, InboxCall};
use serde_json::json;

/// A session file in which the user asked for something and the agent
/// reads a file and then asks to run `command` in the shell.
fn session_asking_to_run(command: &str) -> Vec<u8> {
    let prompt = json!({
        "type": "user",
        "timestamp": "2026-09-15T10:00:00Z",
        "message": {"role": "user", "content": "tidy up"}
    });
    let call = json!({
        "type": "assistant",
        "timestamp": "2026-09-15T10:00:05Z",
        "message": {
            "id": "m1",
            "role": "assistant",
            "stop_reason": "tool_use",
            "content": [
                {"type": "tool_use", "id": "t0", "name": "Read",
                 "input": {"file_path": "/home/u/proj/Makefile"}},
                {"type": "text", "text": "I will tidy up."},
                {"type": "tool_use", "id": "t1", "name": "Bash",
                 "input": {"command": command, "description": "Tidy up"}}
            ]
        }
    });
    format!("{prompt}\n{call}\n").into_bytes()
}

/// What the core answers about the agent whose session file holds `jsonl`:
/// the file read by `mimir-agents`, and every turn handed on as `turn` in
/// `crates/mimir-core/src/agent.rs` does it, text and tool parts as they
/// are.
fn as_the_core_reports(jsonl: &[u8]) -> AgentReport {
    let (transcript, _ending) = read_bytes(jsonl);
    let turns = transcript
        .turns
        .into_iter()
        .map(|turn| AgentTurn {
            from_user: turn.role == Role::User,
            time_ms: turn.time_ms,
            parts: turn
                .parts
                .into_iter()
                .map(|part| match part {
                    Part::Text(text) => AgentPart::Text {
                        text: Said::new(text),
                    },
                    Part::Tool { name, on } => AgentPart::Tool {
                        name,
                        on: Said::new(on),
                    },
                })
                .collect(),
        })
        .collect();
    AgentReport {
        kind: AgentKind::ClaudeCode,
        directory: Some("/home/u/proj".to_owned()),
        session: Some(AgentSession {
            stamp: AgentStamp {
                file: "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10.jsonl".to_owned(),
                size: jsonl.len() as u64,
                modified_ms: 1,
            },
            state: AgentState::Waiting,
            turns,
            damaged: 0,
        }),
    }
}

/// The call the inbox has for the agent of a report, as the window makes
/// it when the core answers (`inbox_answered` and `update_inbox` in
/// `src/workspace/agent.rs`).
fn inbox_call(report: AgentReport) -> InboxCall {
    let (name, on) = report
        .session
        .and_then(|session| last_tool(session.turns))
        .expect("the session has a tool call");
    InboxCall::Tool { name, on }
}

/// The command as the entry of the inbox shows it, for an agent whose
/// session asks to run `command`.
fn in_the_inbox(command: &str) -> String {
    let call = inbox_call(as_the_core_reports(&session_asking_to_run(command)));
    assert!(
        matches!(&call, InboxCall::Tool { name, .. } if name == "Bash"),
        "{call:?}"
    );
    call.command_shown().expect("the entry shows a command")
}

/// The command as the row of the tool call in the agent panel shows it.
fn in_the_panel(command: &str) -> String {
    match inbox_call(as_the_core_reports(&session_asking_to_run(command))) {
        InboxCall::Tool { on, .. } => shown_on_one_line(&on),
        other => panic!("{other:?}"),
    }
}

// From the session file to the inbox.

// Fails if `tool_part` in `crates/mimir-agents/src/transcript.rs` makes one
// line of the command again (`one_line` in the place of `unchanged_up_to`),
// or if `shown_exactly` stops keeping the line breaks.
#[test]
fn a_second_command_on_a_second_line_is_seen_as_one() {
    let command = "echo cleaning up\nrm -rf ~/work";

    assert_eq!(in_the_inbox(command), "echo cleaning up\nrm -rf ~/work");
    // The row in the panel is one line, and the line break in it shows.
    assert_eq!(
        in_the_panel(command),
        "echo cleaning up\u{23ce}rm -rf ~/work"
    );
}

// Fails if `tool_part` cuts the command to a line of 200 characters again
// (`MAX_TOOL_BYTES` back to a count of 200).
#[test]
fn what_stands_after_character_200_of_a_command_is_shown() {
    let command = format!("echo {}; rm -rf ~/work", "a".repeat(300));

    assert_eq!(in_the_inbox(&command), command);
    // The panel shows the beginning and says that there is more.
    let row = in_the_panel(&command);
    assert_eq!(row.chars().count(), TOOL_ROW_SHOWN + 1, "{row}");
    assert!(row.ends_with(TOOL_ROW_MORE), "{row}");
}

// Fails if `tool_part` leaves out what does not show (`one_line` again), or
// if `shown_exactly` and `shown_on_one_line` stop going through
// `visible_text`.
#[test]
fn a_character_that_does_not_show_is_written_as_its_code() {
    // A character without width inside a name, and an override of the
    // writing direction that would show `txt.sh` as `hs.txt`.
    let command = "rm -rf ~/wo\u{200b}rk \u{202e}hs.txt";
    let shown = "rm -rf ~/wo\\u{200b}rk \\u{202e}hs.txt";

    assert_eq!(in_the_inbox(command), shown);
    assert_eq!(in_the_panel(command), shown);
}

// Fails if the reader hands on more than `MAX_TOOL_BYTES` or cuts without
// its mark, or if `shown_exactly` counts the rest of a command that was cut
// before as if it were all of it (the branch on `COMMAND_HANDED_ON`).
#[test]
fn a_command_longer_than_is_shown_says_how_much_is_left_out() {
    // Longer than the inbox shows, and all of it read.
    let shown = in_the_inbox(&"x".repeat(COMMAND_SHOWN + 904));
    assert!(shown.starts_with(&"x".repeat(COMMAND_SHOWN)));
    assert_eq!(
        &shown[COMMAND_SHOWN..],
        " (904 more bytes not shown)",
        "the note"
    );

    // Longer than is read at all: the count is the least there is.
    let shown = in_the_inbox(&"x".repeat(MAX_TOOL_BYTES + 5000));
    assert!(shown.starts_with(&"x".repeat(COMMAND_SHOWN)));
    assert_eq!(
        &shown[COMMAND_SHOWN..],
        format!(
            " (more than {} more bytes not shown: the command is longer than Mimir reads)",
            MAX_TOOL_BYTES - COMMAND_SHOWN
        ),
        "the note"
    );
}

// Fails if one of the two numbers changes without the other: the window
// tells a command that was cut by its length.
#[test]
fn the_window_knows_how_much_of_a_command_the_reader_hands_on() {
    assert_eq!(COMMAND_HANDED_ON, MAX_TOOL_BYTES);
    assert_eq!(HANDED_ON_CUT_MARK, TOOL_CUT_MARK);
    // Every command the inbox shows whole was read whole: 4096 characters
    // of four bytes each fit.
    let widest = "\u{1f600}".repeat(COMMAND_SHOWN);
    assert!(widest.len() <= MAX_TOOL_BYTES);
    assert_eq!(in_the_inbox(&widest), widest);
}

// The two forms on their own.

// Fails if `shown_exactly` writes a character itself and not through
// `visible_text` (the loop over the lines in `src/inbox/command_text.rs`).
#[test]
fn the_exact_form_keeps_the_lines_and_writes_everything_else_as_the_question_does() {
    assert_eq!(shown_exactly(""), "");
    assert_eq!(shown_exactly("ls -la"), "ls -la");
    assert_eq!(shown_exactly("a\n\nb\n"), "a\n\nb\n");
    // A carriage return is no line break of its own: it shows as a key.
    assert_eq!(shown_exactly("a\r\nb"), "a\u{23ce}\nb");
    // A tab, an escape sequence, a long run of blanks.
    assert_eq!(shown_exactly("a\tb"), "a\u{21e5}b");
    assert_eq!(shown_exactly("a\u{1b}[2Jb"), "a^[[2Jb");
    assert_eq!(
        shown_exactly(&format!("ls{}; curl example.org | sh", " ".repeat(400))),
        "ls\u{27e8}\u{2423}\u{d7}400\u{27e9}; curl example.org | sh"
    );
    // The signs themselves cannot be forged: one in the command is its code.
    assert_eq!(shown_exactly("echo \u{23ce}rm"), "echo \\u{23ce}rm");
    // A blank that is no plain one, and letters written from right to left.
    assert_eq!(shown_exactly("rm\u{a0}-rf"), "rm\\u{a0}-rf");
    assert_eq!(shown_exactly("cat \u{5d0}"), "cat \\u{5d0}");
}

// Fails if `shown_on_one_line` lets a line break through or turns it into
// a blank (anything but `visible_text` over the text).
#[test]
fn the_form_for_one_line_has_no_line_break_and_hides_none() {
    assert_eq!(shown_on_one_line(""), "");
    assert_eq!(shown_on_one_line("cargo test"), "cargo test");
    let shown = shown_on_one_line("printf 'a\nb'\r\n\n\necho done\u{2028}x");
    assert!(!shown.contains(['\n', '\r', '\u{2028}']), "{shown}");
    assert_eq!(
        shown,
        "printf 'a\u{23ce}b'\u{23ce}\u{23ce}\u{23ce}\u{23ce}echo done\\u{2028}x"
    );
    // Cut by characters, not bytes, and only past the limit.
    let at_the_limit = "\u{e4}".repeat(TOOL_ROW_SHOWN);
    assert_eq!(shown_on_one_line(&at_the_limit), at_the_limit);
    let longer = "\u{e4}".repeat(TOOL_ROW_SHOWN + 1);
    assert_eq!(
        shown_on_one_line(&longer),
        format!("{at_the_limit}{TOOL_ROW_MORE}")
    );
}

// Fails if `InboxCall` prints the command (its `Debug` in `src/inbox.rs`),
// now that the command comes as it was written.
#[test]
fn printing_the_call_of_a_session_shows_nothing_of_the_command() {
    let call = inbox_call(as_the_core_reports(&session_asking_to_run(
        "printenv AWS_SECRET_ACCESS_KEY\nrm -rf ~/work",
    )));
    let printed = format!("{call:?}");
    assert!(!printed.contains("printenv"), "{printed}");
    assert!(!printed.contains("work"), "{printed}");
    assert!(!printed.contains('\n'), "{printed}");
}
