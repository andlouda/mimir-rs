//! The entry a setup writes today: in a pane of Mimir the scripts of a host
//! hold a question and never hand it to Claude Code (`docs/SPEC.md`, "Mimir
//! fragt im eigenen Fenster: halten statt fragen").

use super::*;

/// Answers a check with a question about `rm`, every other line with the
/// one byte of an event, and a line that holds a call with `held`.
fn serve(stream: UnixStream, held: &[u8]) {
    let line = read_line(&stream);
    let mut stream = stream;
    let read: Value = serde_json::from_slice(&line).unwrap_or(Value::Null);
    let answer: &[u8] = if read.get("hold").is_some() {
        // What is asked stands in the line, with the mark and the rule.
        assert_eq!(read["hold"]["rule"], "rm");
        assert_eq!(read["hold"]["id"], "toolu_01ABC");
        assert_eq!(read["mark"], MARK);
        assert_eq!(read["check"]["tool_input"]["command"], "rm -rf build");
        held
    } else if read.get("check").is_some() {
        b"ask rm\n"
    } else {
        b"\n"
    };
    let _ = stream.write_all(answer);
}

fn says_yes(stream: UnixStream) {
    serve(stream, b"yes\n");
}

fn says_no(stream: UnixStream) {
    serve(stream, b"no refused\n");
}

/// A core of before: it reads the line as a check it cannot read.
fn does_not_hold(stream: UnixStream) {
    serve(stream, b"ask unreadable\n");
}

/// Runs the entry of today for `rm -rf build`.
fn held(checker: &HookSender, socket: Option<&Path>) -> Output {
    let command = remote_hooks::check_command(checker, HostAgents::Personal, NO_DIRECTORY)
        .expect("a command for the checker");
    let input = event("Bash", &json!({"command": "rm -rf build"}));
    run_command("/bin/sh", &command, &[], socket, &input).0
}

/// The production change this fails for: a script handing Claude Code a
/// question in a pane, taking anything but the one word for a yes, or
/// saying "allow" after a yes.
#[test]
fn in_a_pane_the_scripts_hold_and_never_ask() {
    for checker in checkers() {
        let (_place, socket) = fake_mimir(says_yes);
        let (decision, reason) = told(&held(&checker, Some(&socket))).expect("a decision");
        assert_eq!(decision, "allow", "{checker:?}");
        assert!(reason.contains("yes in Mimir"), "{reason}");
        for (serve, why) in [
            (says_no as fn(UnixStream), "refused"),
            (does_not_hold, "mimir_unreadable"),
        ] {
            let (_place, socket) = fake_mimir(serve);
            let (decision, reason) = told(&held(&checker, Some(&socket))).expect("a decision");
            assert_eq!(decision, "deny", "{checker:?} {why}");
            assert!(reason.contains(why), "{checker:?}: {reason}");
            assert!(reason.contains("window of Mimir"), "{reason}");
        }
    }
}

/// The production change this fails for: the entry of today denying outside
/// of a pane of Mimir, where nobody could be asked in a window.
#[test]
fn outside_of_a_pane_the_scripts_ask_as_before() {
    for checker in checkers() {
        asks(&held(&checker, None), "mimir_unreachable");
    }
}
