//! What output may cost (docs/SPEC.md, "Was Ausgabe kosten darf"): a host
//! and the programs on it are not trusted, and nothing they write may fill
//! the memory or stop the window. The inputs here are small on purpose (the
//! tests run under a memory limit on a small machine): a limit is shown by
//! what a few bytes leave behind, never by carrying out the attack.

use mimir_term::{Terminal, TerminalEvent, TerminalOptions};

/// Finding T-3 of the audit of the terminal (24 December 2026): the parser
/// stays behind an escape while control characters come, so `ESC NUL ]`
/// begins a control string. The state machine Mimir kept beside the parser
/// did not know that and let such a string through without any limit.
///
/// Fails if the limit is taken by anything but the parser itself: with the
/// `Scan` of before, the whole write arrives (2.25 MiB).
#[test]
fn a_control_string_begun_behind_a_control_character_is_cut_too() {
    let options = TerminalOptions {
        clipboard_write: true,
        ..TerminalOptions::default()
    };
    for start in [&b"\x1b\x00]52;c;"[..], b"\x1b\x7f\x0a]52;c;"] {
        let mut term = Terminal::with_options(80, 24, options);
        let mut events = term.feed(start);
        // "QUFB" is "AAA"; 3 MiB of it.
        let chunk = b"QUFB".repeat(16 * 1024);
        for _ in 0..48 {
            events.extend(term.feed(&chunk));
        }

        events.extend(term.feed(b"\x07after"));

        assert!(
            term.all_text().ends_with("after"),
            "the string ends where it ends"
        );
        for event in &events {
            match event {
                TerminalEvent::ClipboardWrite { text, .. } => {
                    assert!(text.len() <= 1 << 20, "{} bytes got through", text.len())
                }
                other => panic!("unexpected {other:?}"),
            }
        }
    }
}

/// The same gap hid from Mimir that a program erased the screen and the
/// scrollback: `clear; cat file` then lost the output of the command
/// (tests/command_output.rs has the case without the control character).
///
/// Fails without `Mark::ScreenErased` and `Mark::ScrollbackErased` coming
/// from what the parser reports (`Watch::csi_dispatch` in sieve.rs).
#[test]
fn erasing_behind_a_control_character_is_noticed() {
    let mut term = Terminal::new(80, 24, 1000);
    term.feed(b"before\r\nbefore\r\nbefore\r\n$ clear; cat file");
    term.mark_command_submitted();

    term.feed(b"\r\n\x1b\x00[H\x1b\x00[2J\x1b\x00[3Jone\r\ntwo\r\n$ ");

    let output = term.last_command_output().expect("the output is found");
    assert_eq!(output.text, "one\ntwo");
    assert!(output.complete);
}
