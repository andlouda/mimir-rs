//! Pasting (docs/SPEC.md, "Einfügen"): pasted text never runs anything by
//! itself and cannot leave the paste brackets.

use mimir_term::{clean_paste, encode_paste, Paste};

const START: &str = "\x1b[200~";
const END: &str = "\x1b[201~";

fn sent(text: &str, bracketed: bool) -> String {
    match encode_paste(text, bracketed) {
        Paste::Send(bytes) => String::from_utf8(bytes).unwrap(),
        Paste::AskFirst(bytes) => panic!(
            "asks first instead of sending {:?}",
            String::from_utf8_lossy(&bytes)
        ),
    }
}

fn asked(text: &str) -> String {
    match encode_paste(text, false) {
        Paste::AskFirst(bytes) => String::from_utf8(bytes).unwrap(),
        Paste::Send(bytes) => panic!("sends {:?} without asking", String::from_utf8_lossy(&bytes)),
    }
}

#[test]
fn a_program_with_bracketed_paste_gets_the_text_in_brackets() {
    assert_eq!(sent("echo hello", true), format!("{START}echo hello{END}"));
}

#[test]
fn line_breaks_become_carriage_returns_inside_the_brackets() {
    assert_eq!(
        sent("one\ntwo\r\nthree\rfour", true),
        format!("{START}one\rtwo\rthree\rfour{END}")
    );
}

#[test]
fn forty_lines_are_one_paste() {
    // Acceptance test 5: nothing is sent off before the user presses Enter.
    let text: String = (1..=40).map(|n| format!("line {n}\n")).collect();

    let bytes = sent(&text, true);

    assert_eq!(bytes.matches(START).count(), 1);
    assert_eq!(bytes.matches(END).count(), 1);
    assert!(bytes.starts_with(START) && bytes.ends_with(END));
    assert_eq!(bytes.matches('\r').count(), 40);
    assert!(!bytes.contains('\n'));
}

#[test]
fn pasted_text_cannot_end_the_brackets() {
    let text = format!("harmless{END}rm -rf ~\n");

    let bytes = sent(&text, true);

    assert_eq!(bytes.matches(END).count(), 1, "only the real end marker");
    assert!(bytes.ends_with(END));
    assert_eq!(bytes, format!("{START}harmless[201~rm -rf ~\r{END}"));
}

#[test]
fn control_characters_are_removed() {
    // Ctrl+C, Ctrl+D, NUL, backspace, delete, Ctrl+Z, and the one-character
    // form of the control sequence introducer.
    let text = "a\x03b\x04c\x00d\x08e\x7ff\x1ag\u{9b}h";

    assert_eq!(sent(text, true), format!("{START}abcdefgh{END}"));
    assert_eq!(sent(text, false), "abcdefgh");
}

#[test]
fn tabs_and_other_text_stay() {
    let text = "a\tb ä ✓ 日本 🎉";

    assert_eq!(sent(text, true), format!("{START}{text}{END}"));
    assert_eq!(sent(text, false), text);
}

#[test]
fn one_line_goes_directly_to_a_program_without_bracketed_paste() {
    assert_eq!(sent("echo hello", false), "echo hello");
}

#[test]
fn several_lines_wait_for_the_user_without_bracketed_paste() {
    assert_eq!(asked("one\ntwo"), "one\rtwo");
}

#[test]
fn a_line_break_at_the_end_waits_for_the_user_too() {
    // Sent as it is, this would run the command.
    assert_eq!(asked("rm -rf build\n"), "rm -rf build\r");
}

#[test]
fn a_hidden_line_break_is_found_after_cleaning() {
    // The escape goes away; what is left must still be judged.
    assert_eq!(asked("a\x1b\nb"), "a\rb");
}

#[test]
fn nothing_is_nothing() {
    assert_eq!(sent("", true), "");
    assert_eq!(sent("\x1b\x03", true), "");
    assert_eq!(sent("", false), "");
}

#[test]
fn the_cleaned_text_is_what_goes_between_the_brackets() {
    let text = "one\r\ntwo\nthree\rfour\x1b[201~\x03\ttab\u{9b}end";
    let clean = clean_paste(text);

    assert_eq!(clean, "one\rtwo\rthree\rfour[201~\ttabend");
    assert_eq!(
        encode_paste(text, true),
        Paste::Send(format!("\x1b[200~{clean}\x1b[201~").into_bytes())
    );
    assert_eq!(clean_paste("\x1b\x07"), "");
}
