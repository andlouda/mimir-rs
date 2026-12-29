//! The translation files: German and English must have the same texts.

use std::collections::BTreeMap;

/// What stands between the quotes of a line `key: "text"`, read as strictly
/// as a YAML reader reads a double-quoted scalar on one line: the value
/// begins and ends with a quote, and a quote inside it has a backslash
/// before it. A bare quote inside ends the scalar for a YAML reader, which
/// then fails on what follows, and the whole file is lost to the program
/// (finding R5-M1 of the review of the earlier sessions: two English texts
/// had one, and this reader, which only trimmed quotes, did not see it).
fn scalar(value: &str) -> Result<String, &'static str> {
    let inside = value
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .ok_or("the text does not stand between double quotes")?;
    let mut text = String::with_capacity(inside.len());
    let mut characters = inside.chars();
    while let Some(character) = characters.next() {
        match character {
            '"' => return Err("a double quote inside the text has no backslash before it"),
            '\\' => match characters.next() {
                Some('"') => text.push('"'),
                Some('\\') => text.push('\\'),
                Some('n') => text.push('\n'),
                Some('t') => text.push('\t'),
                // Kept as written: the tests compare texts, they do not
                // show them.
                Some(other) => {
                    text.push('\\');
                    text.push(other);
                }
                None => return Err("the text ends in a lone backslash"),
            },
            other => text.push(other),
        }
    }
    Ok(text)
}

/// The entries of a locale file: one `key: "text"` per line, each key
/// once. A line that a YAML reader would not take, and a key that stands
/// twice (the reader would silently keep one of the two), fail with the
/// file and the line.
fn entries(locale: &str) -> BTreeMap<String, String> {
    let path = format!("{}/locales/{locale}.yml", env!("CARGO_MANIFEST_DIR"));
    let content = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
    let mut entries = BTreeMap::new();
    for (number, line) in content.lines().enumerate() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let at = number + 1;
        let (key, value) = line
            .split_once(": ")
            .unwrap_or_else(|| panic!("{path}:{at}: not `key: text`: {line}"));
        if key == "_version" {
            continue;
        }
        let text = scalar(value.trim()).unwrap_or_else(|why| panic!("{path}:{at}: {key}: {why}"));
        let twice = entries.insert(key.to_owned(), text).is_some();
        assert!(!twice, "{path}:{at}: the key {key} stands twice");
    }
    entries
}

// Fails if `scalar` goes back to trimming the quotes away
// (`value.trim_matches('"')`): a text with a bare quote inside would read
// as fine here and cost the program the whole file.
#[test]
fn a_text_with_a_bare_quote_inside_is_no_text_of_a_locale_file() {
    assert_eq!(scalar(r#""plain""#).as_deref(), Ok("plain"));
    assert_eq!(
        scalar(r#""the entries under \"Isolated panes\" and""#).as_deref(),
        Ok(r#"the entries under "Isolated panes" and"#)
    );
    assert_eq!(scalar(r#""a \\ b""#).as_deref(), Ok(r"a \ b"));
    // The two lines of the finding, as they stood.
    assert!(scalar(r#""the entries under "Isolated panes" and""#).is_err());
    assert!(scalar(r#""It is what "Resume, isolated" goes by.""#).is_err());
    // No quotes at all, one quote, a lone backslash at the end.
    assert!(scalar("plain").is_err());
    assert!(scalar(r#""open"#).is_err());
    assert!(scalar(r#""ends in \""#).is_err());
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

// Fails if the line of `list_agent_sessions` or of `resume_agent_session`
// on the page AI (`ai.tool_*` in `locales/{de,en}.yml`) promises again that
// the tool lists or resumes anything: both are held back, and every call is
// refused (docs/SPEC.md, "Werkzeuge für frühere Sitzungen"). Or if a line
// no longer says through which tools a client sees the agents that run
// now.
#[test]
fn the_page_ai_says_that_both_tools_for_earlier_sessions_are_held_back() {
    for (locale, held_back, refused, not_said) in [
        (
            "en",
            "held back",
            "refused",
            ["typed and sent", "asked every time", "lists the earlier"],
        ),
        (
            "de",
            "zurückgehalten",
            "abgelehnt",
            [
                "getippt und abgeschickt",
                "jedes Mal gefragt",
                "listet die früheren",
            ],
        ),
    ] {
        let texts = entries(locale);
        for key in [
            "ai.tool_list_agent_sessions",
            "ai.tool_resume_agent_session",
        ] {
            let line = &texts[key];
            for said in [
                held_back,
                refused,
                "list_panes",
                "read_agent",
                "read_inbox",
                "wait_for",
            ] {
                assert!(line.contains(said), "{locale} {key} {said}: {line}");
            }
            for gone in not_said {
                assert!(!line.contains(gone), "{locale} {key} {gone}: {line}");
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

// Fails if one of these keys comes back into a locale file: nothing in the
// window names them since the tools for earlier sessions were held back
// (finding R5-M4).
#[test]
fn the_texts_of_what_left_the_window_are_gone_from_both_files() {
    for locale in ["de", "en"] {
        let texts = entries(locale);
        for retired in [
            "notice.ai_resumed",
            "question.resume",
            "question.resume_local",
        ] {
            assert!(!texts.contains_key(retired), "{locale}: {retired}");
        }
        // And nothing of the removed marks.
        let marks = texts
            .keys()
            .filter(|key| key.contains("isolated_mark") || key.starts_with("sessions.marks_"))
            .count();
        assert_eq!(marks, 0, "{locale}");
    }
}

/// The window writes one kind of quotation marks in each language, and calls
/// the page "Protokoll" in German and "Log" in English, and what stands on it
/// by that one word. Straight quotes stand only around what stands with them
/// in a file of Claude Code. The texts of the command line go to a terminal
/// and are left as they are.
#[test]
fn each_language_has_one_kind_of_quotes_and_one_word_for_the_log() {
    const IN_A_FILE: [&str; 7] = [
        "hooks",
        "type",
        "timeout",
        "block",
        "disableAllHooks",
        "deny",
        "ask",
    ];
    let mut wrong = Vec::new();
    for (locale, opens, closes, other_names) in [
        ("de", '„', '“', ["Log", "Logs"]),
        ("en", '“', '”', ["Protokoll", "Protocol"]),
    ] {
        for (key, text) in entries(locale) {
            if key.starts_with("cli.") {
                continue;
            }
            let parts: Vec<&str> = text.split('"').collect();
            let quoted = parts.iter().skip(1).step_by(2);
            if parts.len().is_multiple_of(2)
                || quoted.into_iter().any(|word| !IN_A_FILE.contains(word))
            {
                wrong.push(format!("{locale} {key}: straight quotes"));
            }
            let mut open = false;
            for mark in text.chars().filter(|mark| "„“”»«‚‘".contains(*mark)) {
                if mark != if open { closes } else { opens } {
                    wrong.push(format!("{locale} {key}: {mark}"));
                }
                open = !open;
            }
            if open {
                wrong.push(format!("{locale} {key}: a quote that does not end"));
            }
            let mut words = text.split(|c: char| !c.is_alphanumeric());
            if words.any(|word| other_names.contains(&word)) {
                wrong.push(format!("{locale} {key}: another name of the log"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Read against the code on 29 December 2026: each of these texts said
/// something the program does not do. A preset can end the switch for simple
/// commands in panes on hosts; the key of the vault is locked in memory; the
/// time of the vault is a setting as well; the loss of the restrictions and a
/// secret given to ssh stand on the page "Log"; and the name in an entry is
/// the user's, since every client has a key of its own.
#[test]
fn texts_that_said_what_the_program_does_not_do_stay_corrected() {
    for (locale, key, gone, said) in [
        ("de", "preset.about", "kein Pane", "Panes auf Hosts"),
        ("en", "preset.about", "no pane", "panes on hosts"),
        ("de", "vault.swap_unknown", "kann seinen Speicher", "hält"),
        ("en", "vault.swap_unknown", "cannot lock", "keeps the key"),
        (
            "de",
            "settings.place_settings",
            "oder text_size",
            "vault_auto_lock",
        ),
        (
            "en",
            "settings.place_settings",
            "or text_size",
            "vault_auto_lock",
        ),
        ("de", "ai.limits_lost", "Protokoll der Hooks", "„Protokoll“"),
        ("en", "ai.limits_lost", "log of the hooks", "“Log”"),
        (
            "de",
            "settings.place_askpass",
            "der KI-Clients",
            "„Protokoll“",
        ),
        ("en", "settings.place_askpass", "audit log", "“Log”"),
        (
            "de",
            "audit.reading",
            "Rolle und Name",
            "den du ihm gegeben hast",
        ),
        (
            "en",
            "audit.reading",
            "Role and name",
            "the one you gave it",
        ),
        (
            "de",
            "ssh.purpose_help",
            "hebst du",
            "fragt dann noch einmal",
        ),
        ("en", "ssh.purpose_help", "ends the", "asks you once more"),
    ] {
        let text = mimir_ui::text(key, locale);
        assert!(!text.contains(gone), "{locale} {key}, {gone}: {text}");
        assert!(text.contains(said), "{locale} {key}, {said}: {text}");
    }
}

/// The directory of what waits for a yes also holds the lowered levels of
/// clients (`client_lowered`) and the file that tries whether it can be
/// written (finding L6 of the review of 9f0e38b7). Fails if the page names
/// only some of the files.
#[test]
fn the_place_of_what_waits_names_every_kind_of_file_in_it() {
    for (locale, words) in [
        ("de", ["Vermerk", "Marke", "neuen Stufe", "Probedatei"]),
        ("en", ["a note", "mark", "new level", "test file"]),
    ] {
        let said = mimir_ui::text("settings.place_awaits_confirmation", locale);
        for word in words {
            assert!(said.contains(word), "{locale}, {word}: {said}");
        }
    }
}

/// The page shows "Still missing, by hand only" under the same sentence: it
/// must not say that the whole preset holds.
#[test]
fn what_came_of_a_preset_claims_no_more_than_mimir_sets() {
    for key in ["preset.applied", "preset.opened"] {
        assert!(mimir_ui::text(key, "de").contains("Was Mimir einstellen kann, gilt"));
        let english = mimir_ui::text(key, "en").to_lowercase();
        assert!(english.contains("what mimir can set holds"), "{english}");
    }
}
