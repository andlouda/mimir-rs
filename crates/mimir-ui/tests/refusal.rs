//! Finding R17 of the seventh review: sentences of the core in English
//! reached a user who reads German. Every code of the core is decided on in
//! `mimir_ui::refusal`, and those with words have them in both languages.

use mimir_proto::ErrorCode;
use mimir_ui::refusal::key;

/// Every code there is, read from the source of the protocol: a list kept
/// here by hand would miss the next one.
fn every_code() -> Vec<ErrorCode> {
    // In whatever file of the protocol the codes stand (finding TQ-5: they
    // were looked for in `lib.rs` by name).
    let sources = mimir_testkit::sources::production_sources(
        &["mimir-proto"],
        mimir_testkit::sources::AtLeast {
            files: 6,
            bytes: 70_000,
        },
    );
    let mut with = sources
        .iter()
        .filter(|source| source.code.contains("pub enum ErrorCode {"));
    let source = with.next().expect("the codes").code.as_str();
    assert!(with.next().is_none(), "the codes stand in two files");
    let from = source.find("pub enum ErrorCode {").expect("the codes");
    let body = &source[from..];
    let body = &body[..body.find("\n}").expect("their end")];
    body.lines()
        .skip(1)
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("//"))
        .map(|line| {
            let mut wire = String::new();
            for character in line.trim_end_matches(',').chars() {
                if character.is_ascii_uppercase() && !wire.is_empty() {
                    wire.push('_');
                }
                wire.push(character.to_ascii_lowercase());
            }
            serde_json::from_value(serde_json::Value::String(wire.clone()))
                .unwrap_or_else(|failure| panic!("{wire}: {failure}"))
        })
        .collect()
}

/// Whether a locale file has this key itself: the fallback to English would
/// hide that the German words are missing.
fn has(locale: &str, key: &str) -> bool {
    let path = format!("{}/locales/{locale}.yml", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .any(|line| line.starts_with(&format!("{key}: ")))
}

/// Fails where a code is given a key that a locale file does not have.
#[test]
fn every_code_with_words_has_them_in_both_languages() {
    let codes = every_code();
    assert!(codes.len() > 25, "{}", codes.len());
    let mut worded = 0;
    for code in codes {
        let Some(key) = key(code) else {
            continue;
        };
        worded += 1;
        for locale in ["de", "en"] {
            assert!(has(locale, key), "{locale}: {key} for {code:?}");
        }
        let (german, english) = (mimir_ui::text(key, "de"), mimir_ui::text(key, "en"));
        assert_ne!(german, english, "{key}: German is German");
    }
    assert!(worded >= 16, "{worded}");
}

/// Fails where a profile that was not saved shows the sentence of the core
/// although the code has words, or says twice that it was not saved: the
/// reason stands behind "The profile was not saved:".
#[test]
fn a_profile_that_was_not_saved_says_why_in_the_words_of_the_window() {
    let sentence = "a sentence of the core";
    for code in [
        ErrorCode::Locked,
        ErrorCode::StoredSecretLeft,
        ErrorCode::LogNotWritten,
    ] {
        let shown = mimir_ui::refusal::profile_not_saved(code, sentence);
        assert!(!shown.contains(sentence), "{code:?}: {shown}");
    }
    for (locale, twice) in [("de", "Nicht gespeichert"), ("en", "Not saved")] {
        for key in ["refusal.stored_secret_left", "seal.profile_needs_vault"] {
            let said = mimir_ui::text(key, locale);
            assert!(!said.starts_with(twice), "{locale}: {said}");
        }
    }
}

/// The codes named in the finding never show the sentence of the core.
#[test]
fn a_code_with_words_does_not_show_the_sentence_of_the_core() {
    let sentence = "a sentence of the core";
    for code in [
        ErrorCode::HostSettingsOpen,
        ErrorCode::LogNotWritten,
        ErrorCode::UploadPathRefused,
        ErrorCode::Busy,
    ] {
        let shown = mimir_ui::refusal::reason(code, sentence);
        assert!(!shown.contains(sentence), "{code:?}: {shown}");
    }
    assert_eq!(
        mimir_ui::refusal::reason(ErrorCode::Unavailable, sentence),
        sentence
    );
}
