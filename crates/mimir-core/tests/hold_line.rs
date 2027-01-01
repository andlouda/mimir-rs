//! The line by which a checking hook has a call held, as the core reads it,
//! and the entry of a hook that holds on this machine (`docs/SPEC.md`,
//! "Mimir fragt im eigenen Fenster: halten statt fragen").

use std::path::Path;

use mimir_core::claude_hooks;
use mimir_core::guard::{
    check_prefix, hold_check_prefix, read_check_line, read_hold_line, Call, CheckLine, HoldRead,
    HOLD_HOOK_TIMEOUT, HOOK_TIMEOUT, MAX_CHECK_LINE,
};
use serde_json::{json, Value};

const MARK: &str = "0123456789abcdef0123456789abcdef";

fn bash(command: &str) -> Call {
    Call {
        tool: "Bash",
        fields: vec![("command", command.to_owned())],
    }
    .in_directory(Some("/home/dev/project"))
    .at_homes(["/home/dev"])
}

/// The line of the hook without its line break, as the socket reads it.
fn line_of(call: &Call, mode: Option<&'static str>, rule: &str, id: Option<&str>) -> Vec<u8> {
    let mut line = call.hold_line(MARK, mode, rule, id, &[]).expect("a line");
    assert_eq!(line.pop(), Some(b'\n'));
    line
}

/// The production change this fails for: the core reading anything else
/// out of the line than the hook put into it.
#[test]
fn the_core_reads_what_the_hook_writes() {
    let call = bash("rm -rf build");
    for (mode, id) in [
        (Some("default"), Some("toolu_01ABC")),
        (None, Some("toolu_01ABC")),
        (Some("bypassPermissions"), None),
        (None, None),
    ] {
        let line = line_of(&call, mode, "rm", id);
        let HoldRead::Hold(hold) = read_hold_line(&line) else {
            panic!("no hold: {mode:?} {id:?}");
        };
        assert_eq!(hold.call, call);
        assert_eq!(hold.rule, "rm");
        assert_eq!(hold.id.as_deref(), id);
        assert_eq!(hold.mode.is_some(), mode.is_some());
        assert!(hold.mark.is_some());
    }
}

/// The production change this fails for: a line that says `hold` and is
/// not exactly such a line being taken for one, or for a check.
#[test]
fn a_line_that_says_hold_is_read_as_strictly_as_a_check() {
    let check = json!({"tool_name": "Bash", "tool_input": {"command": "ls"}});
    for hold in [
        json!("rm"),
        json!({}),
        json!({"rule": "bogus"}),
        json!({"rule": 7}),
        json!({"rule": "rm", "id": "not an id"}),
        json!({"rule": "rm", "id": 7}),
        json!({"rule": "rm", "more": true}),
        Value::Null,
    ] {
        let line = json!({"v": 1, "mark": MARK, "check": check, "hold": hold});
        let line = serde_json::to_vec(&line).unwrap();
        assert!(
            matches!(read_hold_line(&line), HoldRead::Unreadable),
            "{hold}"
        );
    }
    // What is beside it has to be a check that reads.
    for line in [
        json!({"v": 1, "mark": MARK, "hold": {"rule": "rm"}}),
        json!({"v": 9, "mark": MARK, "check": check, "hold": {"rule": "rm"}}),
        json!({"v": 1, "check": {"tool_name": "Shell", "tool_input": {}}, "hold": {"rule": "rm"}}),
        json!({"v": 1, "check": check, "hold": {"rule": "rm"}, "other": 1}),
    ] {
        let line = serde_json::to_vec(&line).unwrap();
        assert!(
            matches!(read_hold_line(&line), HoldRead::Unreadable),
            "{}",
            String::from_utf8_lossy(&line)
        );
    }
    // Too long for a line.
    let long = json!({"v": 1, "check": {"tool_name": "Bash", "tool_input": {"command": "x".repeat(MAX_CHECK_LINE)}}, "hold": {"rule": "rm"}});
    let long = serde_json::to_vec(&long).unwrap();
    assert!(matches!(read_hold_line(&long), HoldRead::Unreadable));
}

/// The production change this fails for: a check, an event or anything
/// that is no JSON being taken for a held call; or a line that holds a call
/// being read as a check that can be answered with a verdict.
#[test]
fn what_does_not_say_hold_is_no_held_call_and_a_held_call_is_no_check() {
    let call = bash("rm -rf build");
    let check = call.check_line(Some(MARK));
    for line in [
        &check[..check.len() - 1],
        br#"{"v":1,"mark":"0123456789abcdef0123456789abcdef","event":{"hook_event_name":"Stop"}}"#,
        br#"{"v":1,"asked":"rm","mark":"0123456789abcdef0123456789abcdef"}"#,
        b"no json",
        b"",
    ] {
        assert!(matches!(read_hold_line(line), HoldRead::NotAHold));
    }
    // A core of before reads the line as a check it cannot read, which
    // the hook takes for no yes.
    let held = line_of(&call, Some("default"), "rm", None);
    assert!(matches!(
        read_check_line(&held),
        CheckLine::Unreadable(_)
    ));
}

/// Every handler of `PreToolUse` in these hooks.
fn handlers_of(hooks: &Value) -> Vec<&Value> {
    hooks
        .get("PreToolUse")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|group| group.get("hooks").and_then(Value::as_array))
        .flatten()
        .collect()
}

fn hooks_with(handler: Value) -> Value {
    json!({"PreToolUse": [{
        "matcher": mimir_core::guard::MATCHER,
        "hooks": [handler],
    }]})
}

/// The production change this fails for: a setup on this machine writing
/// an entry that asks in the terminal, or with the timeout of one; an entry
/// of before counting as the checking hook of today, or staying beside it.
#[test]
fn the_entry_of_this_machine_holds_and_the_one_that_asks_is_of_before() {
    let program = Path::new("/home/dev/.local/bin/mimir-hook");
    let today = claude_hooks::check_command(program);
    let holding = hold_check_prefix("mimir-hook-check").expect("a shell that holds");
    assert!(today.starts_with(&holding), "{today}");
    assert!(claude_hooks::holds(&today));
    assert_eq!(claude_hooks::checker_timeout(&today), HOLD_HOOK_TIMEOUT);
    let handler = claude_hooks::checking_handler(&today);
    assert_eq!(handler["timeout"], HOLD_HOOK_TIMEOUT);
    assert!(claude_hooks::is_checking_on(&hooks_with(handler), &today));
    // With the timeout of an entry that asks, the shell would be killed
    // while the user still reads the question: not the checking hook.
    let short = json!({"type": "command", "command": today, "timeout": HOOK_TIMEOUT});
    assert!(!claude_hooks::is_checking_on(&hooks_with(short), &today));

    // The entry of before: behind the shell that asks.
    let before = claude_hooks::asking_check_command(program);
    assert!(before.starts_with(&check_prefix("mimir-hook-check")));
    assert_ne!(before, today);
    assert!(!claude_hooks::holds(&before));
    assert_eq!(claude_hooks::checker_timeout(&before), HOOK_TIMEOUT);
    let old = hooks_with(claude_hooks::checking_handler(&before));
    assert!(!claude_hooks::is_checking_on(&old, &today));
    // A removal takes it, and a setup leaves exactly today's.
    let removed = claude_hooks::remove_checking(&old, &today);
    assert!(handlers_of(&removed).is_empty(), "{removed}");
    let set_up = claude_hooks::add_checking(&old, &today).unwrap();
    let handlers = handlers_of(&set_up);
    assert_eq!(handlers.len(), 1, "{set_up}");
    assert_eq!(handlers[0]["command"], today.as_str());
    assert_eq!(handlers[0]["timeout"], HOLD_HOOK_TIMEOUT);
}
