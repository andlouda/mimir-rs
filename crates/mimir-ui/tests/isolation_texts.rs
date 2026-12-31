//! What Mimir says of isolation (`docs/SPEC.md`, "Was Mimir darüber sagt"):
//! Mimir gives an isolated pane to no AI client, and it is no wall against a
//! program of the user. The other corrected texts are held in
//! `tests/locales.rs`.

use std::path::Path;

/// What no sentence about an isolated pane may say, in small letters.
const ABSOLUTES: [&str; 14] = [
    "nie erreich",
    "niemals",
    "unerreichbar",
    "außer reichweite",
    "kein programm erreicht",
    "kein programm kann",
    "keine ki erreicht",
    "never reach",
    "unreachable",
    "out of reach",
    "no program reaches",
    "no program can",
    "no ai reaches",
    "nothing reaches",
];

/// Fails if a text of either language, or a line of one of the documents for
/// users, speaks of isolation and says that nothing reaches such a pane.
#[test]
fn no_text_calls_an_isolated_pane_out_of_reach() {
    let crate_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut seen = 0;
    for file in [
        "locales/de.yml",
        "locales/en.yml",
        "../../README.md",
        "../../docs/HANDBUCH.md",
        "../../docs/SICHERHEIT.md",
    ] {
        let content = std::fs::read_to_string(crate_root.join(file)).expect(file);
        for (number, line) in content.lines().enumerate() {
            // The text of a key, and not its name.
            let text = match line.split_once(": \"") {
                Some((_, text)) if file.ends_with(".yml") => text,
                _ => line,
            };
            let low = text.to_lowercase();
            if !low.contains("isolat") && !low.contains("isolier") {
                continue;
            }
            seen += 1;
            for absolute in ABSOLUTES {
                let at = number + 1;
                assert!(!low.contains(absolute), "{file}:{at}, {absolute}: {text}");
            }
        }
    }
    assert!(seen > 100, "only {seen} texts about isolation were found");
}

/// Fails if one of the places that explain isolation leaves out what does
/// reach such a pane, where nobody asks, or what does make a wall.
#[test]
fn the_places_that_explain_isolation_say_what_it_does_not_hold() {
    for (locale, words) in [
        (
            "de",
            [
                "über tmux",
                "Terminal",
                "Prozesse",
                "fragt niemand",
                "Container",
            ],
        ),
        (
            "en",
            [
                "through tmux",
                "terminal",
                "processes",
                "nobody asks",
                "container",
            ],
        ),
    ] {
        let beside = mimir_ui::text("ai.rule_isolation_beside", locale);
        for word in words {
            assert!(beside.contains(word), "{locale}, {word}: {beside}");
        }
        for key in ["ai.pane_isolated", "tag.isolated_about"] {
            let said = mimir_ui::text(key, locale);
            assert!(said.contains(words[0]), "{locale} {key}: {said}");
        }
        // The tooltip begins with the word of the tag it explains.
        let tag = mimir_ui::text("tag.isolated", locale);
        let about = mimir_ui::text("tag.isolated_about", locale);
        assert!(about.starts_with(&tag), "{locale}: {about}");
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (file, words) in [
        ("README.md", ["through tmux", "nobody asks", "container"]),
        (
            "docs/HANDBUCH.md",
            ["über tmux", "fragt niemand", "Container"],
        ),
        (
            "docs/SICHERHEIT.md",
            ["über tmux", "fragt niemand", "Container"],
        ),
    ] {
        let document = std::fs::read_to_string(root.join(file)).expect(file);
        for word in words {
            assert!(document.contains(word), "{file}: {word}");
        }
    }
}

/// This mark never gives way in the sidebar, whose least width follows the
/// longest such mark: "locked until vault" once made it 417 of 640 pixels at
/// text size 20. Fails if the mark grows again, or if it no longer says on
/// hover what it means.
#[test]
fn the_mark_of_a_withheld_pane_is_short_and_explained_on_hover() {
    use mimir_ui::tags;
    for (key, tag) in [
        ("tag.withheld", tags::withheld_tag()),
        ("tag.unchecked", tags::unchecked_tag()),
    ] {
        let about = tags::hover_words(&tag).expect("said on hover");
        assert!(about.to_lowercase().starts_with(&tag.text.to_lowercase()));
        for locale in ["de", "en"] {
            let words = mimir_ui::text(key, locale);
            assert!(words.chars().count() <= 11, "{locale}: {words}");
        }
    }
}
