//! What the panel says, and what it says it in.

use super::*;

#[test]
fn what_the_user_typed_is_cut_to_a_few_lines() {
    assert_eq!(typed("fix the parser"), ("fix the parser".to_owned(), 0));
    // Blank lines around it do not count, a tab is four blanks.
    assert_eq!(
        typed("\n\n one\n\ttwo \n\n"),
        ("one\n    two".to_owned(), 0)
    );

    let pasted: String = (0..TYPED_LINES + 30)
        .map(|line| format!("line {line}\n"))
        .collect();
    let (shown, more) = typed(&pasted);
    assert_eq!(shown.lines().count(), TYPED_LINES);
    assert_eq!(more, 30);
    assert!(shown.starts_with("line 0\nline 1\n"));

    // One endless line is cut, and says so with a sign.
    let endless = "x".repeat(TYPED_COLUMNS + 500);
    let (shown, more) = typed(&endless);
    assert_eq!(shown.chars().count(), TYPED_COLUMNS + 1);
    assert!(shown.ends_with('\u{2026}'));
    assert_eq!(more, 0);

    // What does not show is not shown here either.
    let (shown, _) = typed("rm -rf \u{1b}[2K\u{202e}");
    assert!(!shown.chars().any(char::is_control), "{shown:?}");
    assert!(!shown.contains('\u{202e}'));
}

#[test]
fn each_state_has_a_mark_of_its_own_and_words_in_both_languages() {
    let states = [
        (PanelState::Working, "agent_panel.state_working"),
        (PanelState::Waiting, "agent_panel.state_waiting"),
        (PanelState::Done, "agent_panel.state_done"),
        (PanelState::Unknown, "agent_panel.state_unknown"),
    ];
    // The marks differ, so that a state is told without its colour.
    let mut marks: Vec<&str> = states.iter().map(|(state, _)| state_mark(*state)).collect();
    marks.sort_unstable();
    marks.dedup();
    assert_eq!(marks.len(), states.len());

    for locale in ["de", "en"] {
        let mut words: Vec<String> = states
            .iter()
            .map(|(_, key)| mimir_ui::text(key, locale))
            .collect();
        words.sort();
        words.dedup();
        assert_eq!(words.len(), states.len(), "{locale}: {words:?}");
    }
    // Who is waited for is said in so many words.
    assert_eq!(state_words(PanelState::Waiting), "waits for you");
    assert_eq!(
        mimir_ui::text("agent_panel.state_waiting", "de"),
        "wartet auf dich"
    );
}

#[test]
fn entries_that_could_not_be_read_are_said_as_a_number_in_a_sentence() {
    assert_eq!(skipped_text(0), None);
    let one = skipped_text(1).expect("one entry is said");
    let many = skipped_text(17).expect("many entries are said");
    assert!(one.contains('1'), "{one}");
    assert!(many.contains("17"), "{many}");
    assert_ne!(one, many.replace("17", "1"), "one entry has its own words");
}

#[test]
fn a_turn_says_its_day_where_the_day_is_another_one() {
    // 19 December 2026, 00:00:00 UTC, in milliseconds since the Unix epoch.
    const DAY: u64 = 1_797_638_400_000;
    let at = |hours: u64, minutes: u64, seconds: u64| {
        DAY + (hours * 3600 + minutes * 60 + seconds) * 1000
    };

    // The first turn that has a time says which day and which zone.
    assert_eq!(turn_time(at(14, 3, 7), None), "2026-12-19 14:03:07 UTC");
    // On the same day the time of day is enough.
    assert_eq!(turn_time(at(14, 3, 9), Some(at(14, 3, 7))), "14:03:09");
    // Past midnight the day stands there again.
    assert_eq!(
        turn_time(DAY + 86_400_000 + 1000, Some(at(23, 59, 59))),
        "2026-12-20 00:00:01 UTC"
    );
}

#[test]
fn every_text_of_the_panel_exists_in_german_and_english() {
    for key in [
        "agent_panel.title",
        "agent_panel.close",
        "agent_panel.state_working",
        "agent_panel.state_waiting",
        "agent_panel.state_done",
        "agent_panel.state_unknown",
        "agent_panel.no_agent",
        "agent_panel.no_turns",
        "agent_panel.skipped_one",
        "agent_panel.skipped_many",
        "agent_panel.you",
        "agent_panel.time_on_day",
        "agent_panel.typed_more_one",
        "agent_panel.typed_more_many",
        "agent_panel.text_cut",
        "agent_panel.code_copy",
        "agent_panel.code_copied",
        "agent_panel.answer_copied",
        "agent_panel.to_newest",
        "agent_panel.newer_arrived",
        "agent_panel.target_hint",
        "agent_panel.target_differs",
        "settings.scope_agent_panel",
        "keys.agent_panel_next",
        "keys.agent_panel_previous",
        "keys.agent_panel_choose",
        "keys.agent_panel_newest",
        "keys.agent_panel_page_up",
        "keys.agent_panel_page_down",
        "keys.agent_panel_copy_answer",
        "keys.agent_panel_close",
    ] {
        for locale in ["de", "en"] {
            let text = mimir_ui::text(key, locale);
            // A key without a text comes back as the key itself.
            assert_ne!(text, key, "{locale}");
            assert!(!text.is_empty(), "{locale}: {key}");
        }
    }
    // The action keeps its name when it has been used.
    assert_eq!(mimir_ui::text("agent_panel.code_copy", "en"), "Copy");
    assert_eq!(mimir_ui::text("agent_panel.code_copied", "en"), "Copied");
    assert_eq!(mimir_ui::text("agent_panel.code_copy", "de"), "Kopieren");
    assert_eq!(mimir_ui::text("agent_panel.code_copied", "de"), "Kopiert");
}
