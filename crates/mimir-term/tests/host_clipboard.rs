//! What a host may put into the clipboard with OSC 52 (docs/SPEC.md,
//! "Kopieren"): plain text of a bounded size, nothing that could press
//! keys where it is pasted.

use mimir_term::{
    host_may_write, Terminal, TerminalEvent, TerminalOptions, MAX_HOST_CLIPBOARD_BYTES,
};

/// OSC 52 for the clipboard with "hello" in base64.
const WRITE_HELLO: &[u8] = b"\x1b]52;c;aGVsbG8=\x07";
/// OSC 52 for the clipboard with "\x1b[31m" (ESC [ 3 1 m) in base64.
const WRITE_ESCAPE: &[u8] = b"\x1b]52;c;G1szMW0=\x07";

fn allowing(allowed: bool) -> Terminal {
    let options = TerminalOptions {
        clipboard_write: allowed,
        ..TerminalOptions::default()
    };
    Terminal::with_options(80, 24, options)
}

#[test]
fn a_grid_with_the_switch_on_passes_a_write_and_one_with_it_off_does_not() {
    assert_eq!(
        allowing(true).feed(WRITE_HELLO),
        [TerminalEvent::ClipboardWrite {
            primary: false,
            text: "hello".to_owned()
        }]
    );
    assert_eq!(allowing(false).feed(WRITE_HELLO), []);
}

#[test]
fn plain_text_with_tabs_and_line_breaks_may_be_written() {
    assert!(host_may_write("hello"));
    assert!(host_may_write("one\ttwo\r\nthree\n"));
    assert!(host_may_write("Grüße, 日本語, 🦀"));
}

#[test]
fn an_empty_text_is_not_written() {
    assert!(!host_may_write(""));
}

#[test]
fn a_text_of_the_greatest_size_is_written_and_one_byte_more_is_not() {
    let largest = "a".repeat(MAX_HOST_CLIPBOARD_BYTES);
    assert!(host_may_write(&largest));

    let larger = "a".repeat(MAX_HOST_CLIPBOARD_BYTES + 1);
    assert!(!host_may_write(&larger));
}

#[test]
fn the_size_counts_bytes_and_not_characters() {
    // Two bytes each: half as many characters fill the limit.
    let umlauts = "ü".repeat(MAX_HOST_CLIPBOARD_BYTES / 2 + 1);
    assert!(!host_may_write(&umlauts));
}

#[test]
fn a_text_with_a_control_character_is_dropped_as_a_whole() {
    for control in ['\x1b', '\x00', '\x03', '\x7f', '\u{9b}', '\u{85}', '\x08'] {
        let text = format!("echo safe{control}[31m");
        assert!(!host_may_write(&text), "{control:?} let through");
    }
}

#[test]
fn an_escape_sequence_from_the_host_reaches_the_owner_who_then_drops_it() {
    // The grid hands on what the host wrote; the rule is the owner's.
    let events = allowing(true).feed(WRITE_ESCAPE);
    let [TerminalEvent::ClipboardWrite { text, .. }] = events.as_slice() else {
        panic!("one write expected: {events:?}");
    };
    assert_eq!(text, "\x1b[31m");
    assert!(!host_may_write(text));
}
