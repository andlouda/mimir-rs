//! Key presses as the bytes a program in a terminal expects (the encoding
//! of xterm). Key names are the ones GPUI reports.

use mimir_term::{encode_key, KeyModifiers};

const NONE: KeyModifiers = KeyModifiers {
    shift: false,
    control: false,
    alt: false,
};
const SHIFT: KeyModifiers = KeyModifiers {
    shift: true,
    ..NONE
};
const CONTROL: KeyModifiers = KeyModifiers {
    control: true,
    ..NONE
};
const ALT: KeyModifiers = KeyModifiers { alt: true, ..NONE };
const CONTROL_SHIFT: KeyModifiers = KeyModifiers {
    shift: true,
    control: true,
    alt: false,
};

/// The bytes for a key without typed text, as a string.
fn key(name: &str, modifiers: KeyModifiers) -> Option<String> {
    encode_key(name, None, modifiers, false).map(|bytes| String::from_utf8(bytes).unwrap())
}

fn typed(name: &str, text: &str, modifiers: KeyModifiers) -> Option<String> {
    encode_key(name, Some(text), modifiers, false).map(|bytes| String::from_utf8(bytes).unwrap())
}

#[test]
fn typed_text_goes_as_it_is() {
    assert_eq!(typed("a", "a", NONE).as_deref(), Some("a"));
    assert_eq!(typed("a", "A", SHIFT).as_deref(), Some("A"));
    assert_eq!(typed("ä", "ä", NONE).as_deref(), Some("ä"));
    assert_eq!(typed("space", " ", NONE).as_deref(), Some(" "));
    // A dead key followed by a letter arrives as one composed text.
    assert_eq!(typed("e", "é", NONE).as_deref(), Some("é"));
}

#[test]
fn the_editing_keys() {
    assert_eq!(key("enter", NONE).as_deref(), Some("\r"));
    assert_eq!(key("tab", NONE).as_deref(), Some("\t"));
    assert_eq!(key("tab", SHIFT).as_deref(), Some("\x1b[Z"));
    assert_eq!(key("backspace", NONE).as_deref(), Some("\x7f"));
    assert_eq!(key("backspace", CONTROL).as_deref(), Some("\x08"));
    assert_eq!(key("escape", NONE).as_deref(), Some("\x1b"));
}

#[test]
fn control_with_a_letter_is_a_control_character() {
    assert_eq!(key("a", CONTROL).as_deref(), Some("\x01"));
    assert_eq!(key("c", CONTROL).as_deref(), Some("\x03"));
    assert_eq!(key("d", CONTROL).as_deref(), Some("\x04"));
    assert_eq!(key("z", CONTROL).as_deref(), Some("\x1a"));
    // Shift makes no difference to the old encoding.
    assert_eq!(key("x", CONTROL_SHIFT).as_deref(), Some("\x18"));
}

#[test]
fn control_with_the_other_keys_that_have_a_control_character() {
    assert_eq!(key("space", CONTROL).as_deref(), Some("\x00"));
    assert_eq!(key("@", CONTROL).as_deref(), Some("\x00"));
    assert_eq!(key("[", CONTROL).as_deref(), Some("\x1b"));
    assert_eq!(key("\\", CONTROL).as_deref(), Some("\x1c"));
    assert_eq!(key("]", CONTROL).as_deref(), Some("\x1d"));
    assert_eq!(key("^", CONTROL).as_deref(), Some("\x1e"));
    assert_eq!(key("_", CONTROL).as_deref(), Some("\x1f"));
    assert_eq!(key("/", CONTROL).as_deref(), Some("\x1f"));
    assert_eq!(key("?", CONTROL).as_deref(), Some("\x7f"));
}

#[test]
fn control_with_a_key_without_control_character_sends_nothing() {
    assert_eq!(key("1", CONTROL), None);
    assert_eq!(key(",", CONTROL), None);
    assert_eq!(typed("ä", "ä", CONTROL), None);
}

#[test]
fn alt_puts_an_escape_in_front() {
    assert_eq!(typed("b", "b", ALT).as_deref(), Some("\x1bb"));
    assert_eq!(key("b", ALT).as_deref(), Some("\x1bb"));
    assert_eq!(key("enter", ALT).as_deref(), Some("\x1b\r"));
    assert_eq!(key("backspace", ALT).as_deref(), Some("\x1b\x7f"));
    let control_alt = KeyModifiers {
        control: true,
        alt: true,
        shift: false,
    };
    assert_eq!(key("c", control_alt).as_deref(), Some("\x1b\x03"));
}

#[test]
fn the_cursor_keys() {
    assert_eq!(key("up", NONE).as_deref(), Some("\x1b[A"));
    assert_eq!(key("down", NONE).as_deref(), Some("\x1b[B"));
    assert_eq!(key("right", NONE).as_deref(), Some("\x1b[C"));
    assert_eq!(key("left", NONE).as_deref(), Some("\x1b[D"));
    assert_eq!(key("home", NONE).as_deref(), Some("\x1b[H"));
    assert_eq!(key("end", NONE).as_deref(), Some("\x1b[F"));
}

#[test]
fn the_cursor_keys_in_application_mode() {
    let application =
        |name| encode_key(name, None, NONE, true).map(|bytes| String::from_utf8(bytes).unwrap());
    assert_eq!(application("up").as_deref(), Some("\x1bOA"));
    assert_eq!(application("left").as_deref(), Some("\x1bOD"));
    assert_eq!(application("home").as_deref(), Some("\x1bOH"));
    assert_eq!(application("end").as_deref(), Some("\x1bOF"));
    // With a modifier the form is the same in both modes.
    let shifted = encode_key("up", None, SHIFT, true).unwrap();
    assert_eq!(shifted, b"\x1b[1;2A");
}

#[test]
fn modifiers_on_cursor_keys_are_a_parameter() {
    assert_eq!(key("up", SHIFT).as_deref(), Some("\x1b[1;2A"));
    assert_eq!(key("up", ALT).as_deref(), Some("\x1b[1;3A"));
    assert_eq!(key("right", CONTROL).as_deref(), Some("\x1b[1;5C"));
    assert_eq!(key("left", CONTROL_SHIFT).as_deref(), Some("\x1b[1;6D"));
    assert_eq!(key("home", CONTROL).as_deref(), Some("\x1b[1;5H"));
}

#[test]
fn the_keys_above_the_cursor_keys() {
    assert_eq!(key("insert", NONE).as_deref(), Some("\x1b[2~"));
    assert_eq!(key("delete", NONE).as_deref(), Some("\x1b[3~"));
    assert_eq!(key("pageup", NONE).as_deref(), Some("\x1b[5~"));
    assert_eq!(key("pagedown", NONE).as_deref(), Some("\x1b[6~"));
    assert_eq!(key("delete", CONTROL).as_deref(), Some("\x1b[3;5~"));
    assert_eq!(key("pageup", ALT).as_deref(), Some("\x1b[5;3~"));
}

#[test]
fn the_function_keys() {
    assert_eq!(key("f1", NONE).as_deref(), Some("\x1bOP"));
    assert_eq!(key("f4", NONE).as_deref(), Some("\x1bOS"));
    assert_eq!(key("f5", NONE).as_deref(), Some("\x1b[15~"));
    assert_eq!(key("f6", NONE).as_deref(), Some("\x1b[17~"));
    assert_eq!(key("f10", NONE).as_deref(), Some("\x1b[21~"));
    assert_eq!(key("f11", NONE).as_deref(), Some("\x1b[23~"));
    assert_eq!(key("f12", NONE).as_deref(), Some("\x1b[24~"));
    assert_eq!(key("f1", SHIFT).as_deref(), Some("\x1b[1;2P"));
    assert_eq!(key("f5", CONTROL).as_deref(), Some("\x1b[15;5~"));
}

#[test]
fn keys_that_type_nothing_send_nothing() {
    assert_eq!(key("shift", SHIFT), None);
    assert_eq!(key("control", CONTROL), None);
    assert_eq!(key("f13", NONE), None);
    assert_eq!(key("capslock", NONE), None);
    assert_eq!(key("", NONE), None);
}
