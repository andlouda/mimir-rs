//! The line by which the checking hook says that its last word on a call is
//! a question (`docs/SPEC.md`, "Der Agent fragt gerade selbst etwas", "Woher
//! der Kern von der Frage weiß"; finding M1 of the review of
//! `d5067bfd..52146341`): what the hook writes is what the core reads, and
//! the core reads nothing else as one.
//!
//! Pure: no socket and no program.

use mimir_core::guard::{self, CheckLine, RULES};
use serde_json::json;

const MARK: &str = "0123456789abcdef0123456789abcdef";

/// A line as it arrives: without its line break.
fn arrives(line: &[u8]) -> &[u8] {
    line.strip_suffix(b"\n").expect("a line break at the end")
}

/// The production change this fails for: the hook and the core no longer
/// agreeing on the line, for any rule a verdict can name.
#[test]
fn the_core_reads_the_line_the_hook_writes_for_every_rule() {
    for rule in RULES {
        let line = guard::asked_line(MARK, rule, None);
        let read = guard::read_asked_line(arrives(&line)).expect("the line is read");
        assert_eq!(read.rule, rule);
        assert_eq!(read.mark.expect("a mark").as_str(), MARK);
        // And it is no check: nothing is judged for it.
        assert!(matches!(
            guard::read_check_line(arrives(&line)),
            CheckLine::NotACheck
        ));
    }
    // A word that is no rule goes out as the one for "could not be read".
    let line = guard::asked_line(MARK, "rm -rf /", None);
    let read = guard::read_asked_line(arrives(&line)).expect("the line is read");
    assert_eq!(read.rule, "unreadable");
}

/// The production change this fails for: the reader taking more than the
/// fixed line: a rule that is none (it would go into the window and the
/// log), a member beside the three, a version of later, or a check that
/// names the word.
#[test]
fn nothing_but_the_fixed_line_is_read_as_one() {
    let not_one = [
        json!({"v": 1, "asked": "rm -rf /", "mark": MARK}),
        json!({"v": 1, "asked": 7, "mark": MARK}),
        json!({"v": 1, "asked": "rm", "mark": 7}),
        json!({"v": 2, "asked": "rm", "mark": MARK}),
        json!({"asked": "rm", "mark": MARK}),
        json!({"v": 1, "asked": "rm", "mark": MARK, "command": "ls"}),
        json!({"v": 1, "asked": "rm", "mark": MARK, "check": {"tool_name": "Bash", "tool_input": {"command": "ls"}}}),
        json!({"v": 1, "mark": MARK, "check": {"tool_name": "Bash", "tool_input": {"command": "ls"}}}),
        json!({"v": 1, "mark": MARK, "event": {"hook_event_name": "Stop"}}),
        json!(["asked", "rm"]),
    ];
    for line in not_one {
        let line = serde_json::to_vec(&line).unwrap();
        assert!(
            guard::read_asked_line(&line).is_none(),
            "{}",
            String::from_utf8_lossy(&line)
        );
    }
    assert!(guard::read_asked_line(b"asked rm").is_none());
    // Too long to be one, whatever it says.
    let long = json!({"v": 1, "asked": "rm", "mark": "0".repeat(400)});
    assert!(guard::read_asked_line(&serde_json::to_vec(&long).unwrap()).is_none());

    // A mark that is none makes no pane; the line is one all the same, and
    // the log says that it came for no pane.
    let unmarked = json!({"v": 1, "asked": "rm", "mark": "not a mark"});
    let read = guard::read_asked_line(&serde_json::to_vec(&unmarked).unwrap());
    assert!(read.expect("the line is read").mark.is_none());
    let unmarked = json!({"v": 1, "asked": "rm"});
    let read = guard::read_asked_line(&serde_json::to_vec(&unmarked).unwrap());
    assert!(read.expect("the line is read").mark.is_none());
}

/// Finding M1 of the review of `9d07e04f..0f95595d`: the question is one of its
/// call. The production change this fails for: the id not being in the line, not
/// being read, or read in another form than Claude Code's; or the line of a
/// hook of before, which names none, not being read any more.
#[test]
fn the_word_that_the_hook_asked_names_its_call() {
    for call in [Some("toolu_01AB-c"), None] {
        for rule in RULES {
            let line = guard::asked_line(MARK, rule, call);
            let read = guard::read_asked_line(arrives(&line)).expect("the line is read");
            assert_eq!((read.rule, read.call.as_deref()), (rule, call));
            assert!(guard::read_settled_line(arrives(&line)).is_none());
        }
    }
    let longest = "a".repeat(64);
    let line = guard::asked_line(MARK, "checker_failed", Some(&longest));
    assert!(guard::read_asked_line(arrives(&line)).is_some());
    for call in [json!(""), json!("a b"), json!("a".repeat(65)), json!(7)] {
        let line = json!({"v": 1, "asked": "rm", "mark": MARK, "call": call});
        let line = serde_json::to_vec(&line).unwrap();
        assert!(guard::read_asked_line(&line).is_none(), "{call}");
    }
}

/// The other last word: nothing is asked about this call. The production
/// change this fails for: the hook and the core no longer agreeing on the
/// line, or the reader taking another one for it (a check, a question, an
/// event, one without a mark, or an id in no form of Claude Code's).
#[test]
fn the_word_that_nothing_is_asked_is_read_in_its_one_form_alone() {
    let line = guard::settled_line(MARK, "toolu_01AB-c");
    let read = guard::read_settled_line(arrives(&line)).expect("the line is read");
    assert_eq!(read.call, "toolu_01AB-c");
    assert_eq!(read.mark.expect("a mark").as_str(), MARK);
    assert!(guard::read_asked_line(arrives(&line)).is_none());
    assert!(matches!(
        guard::read_check_line(arrives(&line)),
        CheckLine::NotACheck
    ));
    for line in [
        json!({"v": 1, "settled": "", "mark": MARK}),
        json!({"v": 1, "settled": "a b", "mark": MARK}),
        json!({"v": 1, "settled": "a".repeat(65), "mark": MARK}),
        json!({"v": 1, "settled": 7, "mark": MARK}),
        json!({"v": 2, "settled": "t1", "mark": MARK}),
        json!({"settled": "t1", "mark": MARK}),
        json!({"v": 1, "settled": "t1"}),
        json!({"v": 1, "settled": "t1", "mark": 7}),
        json!({"v": 1, "settled": "t1", "mark": MARK, "asked": "rm"}),
        json!({"v": 1, "asked": "rm", "mark": MARK}),
        json!(["settled", "t1"]),
    ] {
        let line = serde_json::to_vec(&line).unwrap();
        assert!(
            guard::read_settled_line(&line).is_none(),
            "{}",
            String::from_utf8_lossy(&line)
        );
    }
}
