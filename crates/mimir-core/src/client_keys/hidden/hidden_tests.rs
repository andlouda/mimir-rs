//! Keys in a text, whole, cut and wrapped.

use super::*;
use crate::client_keys::ClientKey;

/// Whether eight digits of the key in a row are still in the text.
fn shows(text: &str, key: &str) -> bool {
    let digits = &key[KEY_START.len()..];
    (0..=digits.len() - 8).any(|at| text.contains(&digits[at..at + 8]))
}

/// Finding L5: a program wraps its text itself, and the break falls early in
/// the key. Fails if either part stays, wherever the break is.
#[test]
fn a_key_is_hidden_wherever_a_line_break_cuts_it() {
    let key = ClientKey::make().unwrap();
    let key = key.reveal();
    for at in 1..key.len() {
        let (one, two) = key.split_at(at);
        for gap in ["\n", "\r\n", "  \n    ", " │\n│ ", " |\n| ", "\\\n"] {
            let text = format!("key: {one}{gap}{two} end");
            let hidden = hide_keys(&text);
            assert!(!shows(&hidden, key), "{at} {gap:?}");
            assert!(hidden.starts_with("key: [key hidden"), "{at} {gap:?}");
            assert!(hidden.ends_with(" end"), "{at} {gap:?}");
            assert!(hidden.contains(gap), "{at} {gap:?}: the lines stay");
            assert!(hidden.len() < text.len(), "{at} {gap:?}");
        }
    }
}

/// The control interface looks at a line of JSON, where a line break is
/// written as `\n`. Fails if the key stays, or if the line is no JSON after it.
#[test]
fn a_wrapped_key_in_a_line_of_json_is_hidden_and_the_line_reads() {
    let key = ClientKey::make().unwrap();
    let key = key.reveal();
    for at in [3, 6, 7, 15, 40, 69] {
        let text = format!("│ {} │\n│ {} │\t\"\\", &key[..at], &key[at..]);
        let line = serde_json::to_string(&text).unwrap();
        let hidden = hide_keys(&line);
        assert!(!shows(&hidden, key), "{at}");
        let read: String = serde_json::from_str(&hidden).expect("still JSON");
        assert_eq!(read, "│ [key hidden by Mimir] │\n│  │\t\"\\", "{at}");
    }
}

/// A column of eight characters breaks it into many parts.
#[test]
fn a_key_in_many_parts_is_hidden_in_all_of_them() {
    let key = ClientKey::make().unwrap();
    let key = key.reveal();
    let parts: Vec<&str> = (0..key.len())
        .step_by(8)
        .map(|at| &key[at..key.len().min(at + 8)])
        .collect();
    let hidden = hide_keys(&parts.join("\n")).into_owned();
    assert_eq!(hidden.trim_end(), "[key hidden by Mimir]");
}

/// Fails if a text without a key is changed, or if more than the key is taken.
#[test]
fn what_is_no_key_stays() {
    for text in [
        "",
        "mimir_",
        "mimir_core\n0123456789abcdef0123",
        "mimir_ab\nis short",
        "mimir_ab 0123456789abcdef0123",
        "mimir_ab\\0123456789abcdef0123",
        "m\n\n  │ \n",
    ] {
        assert!(matches!(hide_keys(text), Cow::Borrowed(_)), "{text:?}");
    }
    // A key that was cut short, and a line that has nothing to do with it.
    let cut = format!("mimir_{}\nfile added", "0".repeat(20));
    assert_eq!(hide_keys(&cut), "[key hidden by Mimir]\nfile added");
    // Nothing is missing any more behind a whole one.
    let whole = format!("mimir_{}\ncafe", "0".repeat(64));
    assert_eq!(hide_keys(&whole), "[key hidden by Mimir]\ncafe");
}
