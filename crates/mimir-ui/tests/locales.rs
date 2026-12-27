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

#[test]
fn the_language_follows_the_environment() {
    let from = |pairs: &[(&str, &str)]| {
        mimir_ui::locale_from(|name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        })
    };
    assert_eq!(from(&[("LANG", "de_DE.UTF-8")]), "de");
    assert_eq!(from(&[("LANG", "en_US.UTF-8")]), "en");
    assert_eq!(
        from(&[("LANG", "fr_FR.UTF-8")]),
        "en",
        "no French texts yet"
    );
    assert_eq!(from(&[]), "en");
    // The more specific setting wins, in the order the system uses.
    assert_eq!(
        from(&[("LANG", "en_US.UTF-8"), ("LC_MESSAGES", "de_AT")]),
        "de"
    );
    assert_eq!(
        from(&[("LC_MESSAGES", "de_DE"), ("LC_ALL", "en_GB.UTF-8")]),
        "en"
    );
    assert_eq!(
        from(&[("LC_ALL", ""), ("LANG", "de_DE")]),
        "de",
        "empty counts as unset"
    );
}

/// The strings are compiled into the program by `rust_i18n::i18n!`, which
/// reads the folder of the locale files itself: cargo does not know of them
/// and, without being told, builds nothing anew when only a `.yml` changes
/// (a changed text stayed old in the built program). The build script tells
/// cargo to watch the very folder the macro reads.
#[test]
fn a_changed_locale_file_makes_cargo_build_the_strings_again() {
    let root = env!("CARGO_MANIFEST_DIR");
    let library = std::fs::read_to_string(format!("{root}/src/lib.rs")).expect("src/lib.rs");
    let folder = library
        .split("rust_i18n::i18n!(\"")
        .nth(1)
        .and_then(|rest| rest.split_once('"'))
        .map(|(folder, _)| folder.to_owned())
        .expect("the folder of the locale files in i18n!");
    let script = std::fs::read_to_string(format!("{root}/build.rs"))
        .expect("a build script beside Cargo.toml");
    assert!(
        script.contains(&format!("cargo:rerun-if-changed={folder}")),
        "build.rs does not tell cargo to watch {folder}"
    );
    assert!(
        std::path::Path::new(&format!("{root}/{folder}/de.yml")).is_file(),
        "the folder the macro reads holds no de.yml"
    );
}

/// The key has one name in the German texts, the one the page with the
/// shortcuts and every keycap has ("Umschalt"); eight texts said "Shift".
#[test]
fn the_german_texts_call_the_shift_key_umschalt() {
    let english_name: Vec<String> = entries("de")
        .into_iter()
        .filter(|(_, text)| text.contains("Shift"))
        .map(|(key, _)| key)
        .collect();
    assert_eq!(english_name, Vec::<String>::new());
}

/// Every tool the checking hook is asked about is named where the page says
/// what it checks: MultiEdit and NotebookEdit were missing.
#[test]
fn the_texts_name_every_tool_the_checking_hook_checks() {
    for key in [
        "ssh.hooks_check_help",
        "hooks.checking_on",
        "hooks.checking_on_not_compared",
        "hooks.host_plan_checking",
    ] {
        for locale in ["de", "en"] {
            let text = mimir_ui::text(key, locale);
            for tool in mimir_core::guard::MATCHER.split('|') {
                let named = text
                    .split(|letter: char| !letter.is_alphanumeric())
                    .any(|word| word == tool);
                assert!(named, "{locale}, {key}: {tool}");
            }
        }
    }
}

/// Level 4 does not wait for a yes every time: a permission lets a call
/// through (finding T1). The text names what always asks and what does not.
#[test]
fn the_text_of_level_4_says_that_a_permission_lets_calls_through() {
    for (locale, wrong, words) in [
        (
            "en",
            "Every single action",
            ["rm", "Enter", "none of your permissions", "developer mode"],
        ),
        (
            "de",
            "Jede einzelne Aktion",
            [
                "rm",
                "Eingabetaste",
                "keine deiner Freigaben",
                "Entwicklermodus",
            ],
        ),
    ] {
        let text = mimir_ui::text("ai.level_run_means", locale);
        assert!(!text.contains(wrong), "{locale}: {text}");
        for word in words {
            assert!(text.contains(word), "{locale}, {word}: {text}");
        }
    }
}
