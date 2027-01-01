//! The line and the answer of a held call (`docs/SPEC.md`, "Mimir fragt im
//! eigenen Fenster: halten statt fragen").

use mimir_judge::call::{held_denial, Call, Held, Verdict, HELD_WHYS, HOLD, MAX_CHECK_LINE};
use serde_json::{json, Value};

const MARK: &str = "0123456789abcdef0123456789abcdef";

fn bash(command: &str) -> Call {
    Call {
        tool: "Bash",
        fields: vec![("command", command.to_owned())],
    }
}

/// The production change this fails for: the hold line being anything but
/// the line of the check with one member more, or carrying an id that is
/// none.
#[test]
fn the_hold_line_is_the_check_line_with_the_question_beside_it() {
    let call = bash("rm -rf build").in_directory(Some("/home/dev/project"));
    let line = call
        .hold_line(MARK, Some("default"), "rm", Some("toolu_01ABC"))
        .expect("a line");
    assert_eq!(line.last(), Some(&b'\n'));
    let mut read: Value = serde_json::from_slice(&line).unwrap();
    let hold = read.as_object_mut().unwrap().remove(HOLD).unwrap();
    assert_eq!(hold, json!({"rule": "rm", "id": "toolu_01ABC"}));
    let check: Value = serde_json::from_slice(&call.moded_check_line(Some(MARK), "default")).unwrap();
    assert_eq!(read, check);

    // Without a mode it is the placed line; an id that is none is left out,
    // and a word that is no rule is `unreadable`.
    let line = call
        .hold_line(MARK, None, "bogus", Some("not an id"))
        .expect("a line");
    let mut read: Value = serde_json::from_slice(&line).unwrap();
    let hold = read.as_object_mut().unwrap().remove(HOLD).unwrap();
    assert_eq!(hold, json!({"rule": "unreadable"}));
    let check: Value = serde_json::from_slice(&call.check_line(Some(MARK))).unwrap();
    assert_eq!(read, check);
}

/// The production change this fails for: a call too large for a line being
/// sent cut, or not at all being "a line".
#[test]
fn a_call_too_large_for_a_line_has_no_hold_line() {
    let call = bash(&"x".repeat(MAX_CHECK_LINE));
    assert_eq!(call.hold_line(MARK, None, "rm", None), None);
}

/// The production change this fails for: anything but the one word `yes`
/// being read as a yes, the answer to a check among them.
#[test]
fn only_the_one_line_is_a_yes() {
    assert_eq!(Held::parse_answer(b"yes\n"), Some(Held::Yes));
    assert_eq!(Held::Yes.answer_line(), "yes\n");
    for why in HELD_WHYS {
        let no = Held::no(why);
        assert_eq!(no, Held::No(why));
        assert_eq!(Held::parse_answer(no.answer_line().as_bytes()), Some(no));
    }
    assert_eq!(Held::no("bogus"), Held::No("check_failed"));
    for other in [
        &b"yes"[..],
        b"yes \n",
        b"Yes\n",
        b"yes\nyes\n",
        b"no\n",
        b"no bogus\n",
        b"none\n",
        b"auto\n",
        b"allow\n",
        b"ask unreadable\n",
        b"deny ssh_files\n",
        b"\n",
        b"",
    ] {
        assert_eq!(Held::parse_answer(other), None, "{other:?}");
    }
    // The answers of a check read no held answer either way round.
    assert_eq!(Verdict::parse_answer(b"yes\n"), None);
    assert_eq!(Verdict::parse_answer(b"no refused\n"), None);
}

/// The production change this fails for: a held call that does not run
/// being told to Claude Code as anything but a denial, or with a reason
/// that does not say why.
#[test]
fn what_is_not_a_yes_is_a_denial_with_its_reason() {
    for why in HELD_WHYS {
        let said: Value = serde_json::from_str(&held_denial(why)).unwrap();
        let specific = &said["hookSpecificOutput"];
        assert_eq!(specific["hookEventName"], "PreToolUse");
        assert_eq!(specific["permissionDecision"], "deny");
        let reason = specific["permissionDecisionReason"].as_str().unwrap();
        assert!(reason.contains(why), "{reason}");
        assert!(reason.contains("tell the user"), "{reason}");
    }
    // One line: two would be no JSON text for Claude Code.
    assert!(!held_denial("time").contains('\n'));
}
