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

/// Decided on 25 December 2026 (finding T-9 of the audit of the terminal,
/// the owner's question, the reviewer's proposal): a write with a mark of
/// direction or a character of the block of the tags is dropped as a
/// whole. In the clipboard such a text shows a command in another order
/// than it runs, or carries letters nobody sees.
///
/// Fails if `host_may_write` asks for control characters alone.
#[test]
fn a_write_that_turns_the_direction_or_carries_tags_is_refused() {
    for hidden in [
        '\u{061c}',
        '\u{200e}',
        '\u{200f}',
        '\u{202a}',
        '\u{202b}',
        '\u{202c}',
        '\u{202d}',
        '\u{202e}',
        '\u{2066}',
        '\u{2067}',
        '\u{2068}',
        '\u{2069}',
        '\u{e0001}',
        '\u{e0041}',
        '\u{e007f}',
    ] {
        assert!(
            !host_may_write(&format!("echo safe{hidden}; rm -rf ~")),
            "{:04x}",
            u32::from(hidden)
        );
    }
}

/// What belongs to a text arrives with it: a heart with its selector, a
/// family joined of four, Persian with the joiner it is written with. The
/// whole list of what does not show would have refused each of them.
///
/// Fails if `host_may_write` refuses everything `is_hidden` names.
#[test]
fn joiners_and_selectors_are_part_of_what_a_host_may_write() {
    for text in [
        "I \u{2764}\u{fe0f} tabs",
        "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}\u{200d}\u{1f466}",
        "\u{0645}\u{06cc}\u{200c}\u{062e}\u{0648}\u{0627}\u{0647}\u{0645}",
        "a\u{00ad}b soft hyphen, a\u{200b}b zero width space",
    ] {
        assert!(host_may_write(text), "{text:?}");
    }
}
