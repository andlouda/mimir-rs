//! The translation files: German and English must have the same texts.

use std::collections::BTreeMap;

/// The entries of a locale file: one `key: "text"` per line.
fn entries(locale: &str) -> BTreeMap<String, String> {
    let path = format!("{}/locales/{locale}.yml", env!("CARGO_MANIFEST_DIR"));
    let content = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
    content
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        .map(|line| {
            let (key, text) = line
                .split_once(": ")
                .unwrap_or_else(|| panic!("{path}: not `key: text`: {line}"));
            (key.to_owned(), text.trim().trim_matches('"').to_owned())
        })
        .filter(|(key, _)| key != "_version")
        .collect()
}

/// The `%{name}` placeholders of a text, sorted.
fn placeholders(text: &str) -> Vec<String> {
    let mut found: Vec<String> = text
        .split("%{")
        .skip(1)
        .filter_map(|rest| rest.split_once('}'))
        .map(|(name, _)| name.to_owned())
        .collect();
    found.sort();
    found
}

#[test]
fn german_and_english_have_the_same_keys_and_placeholders() {
    let german = entries("de");
    let english = entries("en");

    assert_eq!(
        german.keys().collect::<Vec<_>>(),
        english.keys().collect::<Vec<_>>()
    );
    for (key, text) in &german {
        assert!(!text.is_empty(), "de: {key} is empty");
        assert!(!english[key].is_empty(), "en: {key} is empty");
        assert_eq!(
            placeholders(text),
            placeholders(&english[key]),
            "placeholders of {key}"
        );
    }
}

#[test]
fn a_text_comes_in_the_chosen_language() {
    assert_eq!(mimir_ui::text("paste.confirm", "en"), "Enter: paste");
    assert_eq!(mimir_ui::text("paste.confirm", "de"), "Enter: einfügen");
    // A language without a file falls back to English.
    assert_eq!(mimir_ui::text("paste.confirm", "fr"), "Enter: paste");
}
