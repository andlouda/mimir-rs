//! The looks the pages share: what can be said about them without a window.

use mimir_ui::page::key_pieces;

fn pieces(shortcut: &str) -> Vec<String> {
    key_pieces(shortcut)
}

#[test]
fn a_shortcut_is_shown_as_the_keys_to_press() {
    assert_eq!(pieces("Ctrl+Shift+D"), ["Ctrl", "Shift", "D"]);
    assert_eq!(pieces("Esc"), ["Esc"]);
    assert_eq!(pieces("Alt+1"), ["Alt", "1"]);
    // The names of the keys are those of the language.
    assert_eq!(pieces("Strg+Umschalt+D"), ["Strg", "Umschalt", "D"]);
    assert_eq!(pieces("Ctrl+Shift+\u{2190}"), ["Ctrl", "Shift", "\u{2190}"]);
}

#[test]
fn a_plus_where_a_key_is_expected_is_the_plus_key() {
    assert_eq!(pieces("Ctrl++"), ["Ctrl", "+"]);
    assert_eq!(pieces("+"), ["+"]);
    assert_eq!(pieces("Ctrl+,"), ["Ctrl", ","]);
    assert_eq!(pieces("Ctrl+++"), ["Ctrl", "+"]);
}

#[test]
fn nothing_makes_no_key() {
    assert_eq!(pieces(""), Vec::<String>::new());
    // A plus at the end joins nothing: the keys before it stand.
    assert_eq!(pieces("Ctrl+"), ["Ctrl"]);
}
