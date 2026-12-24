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

// Fails if the line of `resume_agent_session` on the page AI
// (`ai.tool_resume_agent_session` in `locales/{de,en}.yml`) no longer says
// that the command is sent, that the user is asked every time and shown
// the line, or still says that the tool is held back or that nothing is
// sent (docs/SPEC.md, "`resume_agent_session` für Clients"). Or if the line
// of `list_agent_sessions` no longer says that the name of a project
// directory is its path, or what is left out.
#[test]
fn the_page_ai_says_what_resuming_runs_and_what_the_list_tells() {
    for (locale, sent, asked, line, not_said, path, left_out, locked) in [
        (
            "en",
            "typed and sent",
            "asked every time",
            "the exact line",
            ["held back", "without sending"],
            "its path with dashes",
            "ran in isolated panes are left out",
            "while the vault is locked",
        ),
        (
            "de",
            "getippt und abgeschickt",
            "jedes Mal gefragt",
            "genau die Zeile",
            ["zurückgehalten", "ohne ihn abzuschicken"],
            "sein Pfad mit Strichen",
            "in isolierten Panes liefen, fehlen",
            "solange der Tresor gesperrt ist",
        ),
    ] {
        let texts = entries(locale);
        let resume = &texts["ai.tool_resume_agent_session"];
        for said in [sent, asked, line] {
            assert!(resume.contains(said), "{locale} {said}: {resume}");
        }
        for gone in not_said {
            assert!(!resume.contains(gone), "{locale} {gone}: {resume}");
        }
        let list = &texts["ai.tool_list_agent_sessions"];
        for said in [path, left_out, locked] {
            assert!(list.contains(said), "{locale} {said}: {list}");
        }
    }
}
