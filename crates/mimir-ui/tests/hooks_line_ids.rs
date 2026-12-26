//! What the page "Hooks" says of a host that reports without ids (finding
//! AI-1 of the re-review of 25 December 2026; docs/SPEC.md, "Was den Host
//! verlässt"). Words only: no window.

use mimir_proto::{HostHooks, HostHooksForward, HostLines};
use mimir_ui::hooks_page::line_ids::{ids_title, without_ids_text};
use mimir_ui::hooks_page::{MISSING_MARK, ON_MARK};

/// A host whose hooks are forwarded, with this many lines of events with
/// a session and without one.
fn host(with_session: u64, without_session: u64) -> HostHooks {
    HostHooks {
        profile: "p".into(),
        switched_on: true,
        declined: false,
        connected: true,
        active: true,
        forward: HostHooksForward::Up,
        sender: None,
        dropped: 0,
        lines: HostLines {
            with_session,
            without_session,
        },
        forwards_agent: false,
    }
}

/// Guards `without_ids_text` and the rule it asks
/// (`HostLines::without_ids`): with the row shown whenever a line without
/// a session came (`without_session > 0` alone), a host that has the new
/// entries is told to be set up again after one large input; with the row
/// shown for a host that sent nothing, every host is.
#[test]
fn the_row_stands_only_for_a_host_whose_lines_name_no_session() {
    // Nothing arrived, or ids arrive: no row.
    for (with_session, without_session) in [(0, 0), (1, 0), (7, 0), (1, 1), (1, 900)] {
        assert_eq!(
            without_ids_text(&host(with_session, without_session)),
            None,
            "{with_session} with, {without_session} without"
        );
    }
    // Only lines without a session: the row, never with the mark of "on".
    for without_session in [1, 2, 900] {
        let (mark, text) = without_ids_text(&host(0, without_session)).expect("a row");
        assert_eq!(mark, MISSING_MARK);
        assert_ne!(mark, ON_MARK);
        // Words of the locale, not the name of a key.
        assert!(!text.is_empty());
        assert!(!text.contains("hooks.host_ids"), "{text}");
    }
    assert!(!ids_title().is_empty());
    assert!(!ids_title().contains("hooks.host_ids"), "{}", ids_title());
}

/// Guards the two keys in `locales/de.yml` and `locales/en.yml`: the row
/// says in both languages what is missing, what to do, and what does not
/// help. With a key taken out of one file, or the hint to set the host up
/// again dropped from its text, this fails.
#[test]
fn both_languages_say_what_is_missing_and_what_to_do() {
    for (locale, counted, again, parser) in [
        ("en", "counted", "Set the host up again", "JSON parser"),
        ("de", "gezählt", "Richte den Host neu ein", "JSON-Leser"),
    ] {
        let path = format!("{}/locales/{locale}.yml", env!("CARGO_MANIFEST_DIR"));
        let texts = std::fs::read_to_string(path).expect("a file of texts");
        let of = |key: &str| {
            let start = format!("{key}: \"");
            let mut found = texts.lines().filter_map(|line| line.strip_prefix(&start));
            let text = found.next().unwrap_or_else(|| panic!("{locale}: no {key}"));
            assert!(found.next().is_none(), "{locale}: {key} twice");
            text.to_owned()
        };
        assert!(!of("hooks.host_ids").is_empty());
        let row = of("hooks.host_ids_without");
        for said in [counted, again, parser] {
            assert!(row.contains(said), "{locale}: {said} is not in {row}");
        }
        // Nothing to fill in: the row names no host and no number.
        assert!(!row.contains("%{"), "{locale}: {row}");
    }
}
