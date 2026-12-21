//! Merge requests and issues named by their number (docs/SPEC.md, section
//! "Terminal und Copy/Paste", "MR- und Issue-Verweise"): which text is one,
//! and where one is in the grid, also where the terminal broke it over rows.

use mimir_term::{
    reference_at, references, GridPoint, GridReference, Reference, ReferenceSign, Terminal,
};

fn terminal(columns: usize, screen_lines: usize, output: &str) -> Terminal {
    let mut term = Terminal::new(columns, screen_lines, 1000);
    term.feed(output.as_bytes());
    term
}

fn merge_request(number: u64) -> Reference {
    Reference {
        sign: ReferenceSign::Bang,
        number,
    }
}

fn issue(number: u64) -> Reference {
    Reference {
        sign: ReferenceSign::Hash,
        number,
    }
}

/// The references of a text, each as the words it takes and what it is.
fn found(text: &str) -> Vec<(&str, Reference)> {
    references(text)
        .into_iter()
        .map(|(range, reference)| (&text[range], reference))
        .collect()
}

#[test]
fn a_merge_request_and_an_issue_are_found_by_their_sign_and_number() {
    assert_eq!(found("!243"), [("!243", merge_request(243))]);
    assert_eq!(found("#17"), [("#17", issue(17))]);
    assert_eq!(
        found("MR !243 fixes #17 and #9."),
        [
            ("!243", merge_request(243)),
            ("#17", issue(17)),
            ("#9", issue(9)),
        ]
    );
    assert_eq!(
        found("see !999999999"),
        [("!999999999", merge_request(999_999_999))]
    );
}

#[test]
fn a_reference_may_stand_in_brackets_quotes_and_before_the_punctuation_of_a_sentence() {
    for text in [
        "(!243)",
        "[!243]",
        "{!243}",
        "\"!243\"",
        "'!243'",
        "`!243`",
        "!243,",
        "!243;",
        "!243:",
        "!243!",
        "!243?",
        "!243).",
        "\t!243\n",
        "(see !243).",
    ] {
        assert_eq!(found(text), [("!243", merge_request(243))], "{text:?}");
    }
}

#[test]
fn what_is_no_whole_word_is_no_reference() {
    for text in [
        // Inside a word.
        "a#1",
        "MR!243",
        "issue#17",
        "&#123;",
        "x!1",
        // A colour or a hash written in hexadecimal.
        "#fff",
        "#12ab",
        "#1f1f1f",
        "!12ab",
        // A comment of the shell, and the line that names an interpreter.
        "# 17",
        "#!/bin/sh",
        "! 3",
        // A number that goes on.
        "#1.5",
        "!2,000",
        "#17abc",
        "#17/x",
        "#17-1",
        // Behind another sign, or a sign alone.
        "##17",
        "!!17",
        "#!17",
        "#",
        "!",
        "#)",
    ] {
        assert!(found(text).is_empty(), "{text:?}");
    }
}

#[test]
fn the_number_has_no_leading_zero_and_at_most_nine_digits() {
    assert!(found("!0").is_empty());
    assert!(found("#017").is_empty());
    assert!(found("#00").is_empty());
    assert!(found("#1234567890").is_empty());
    assert!(found("#99999999999999999999999").is_empty());
    // Digits of other scripts are not digits here.
    assert!(found("#\u{661}\u{662}").is_empty());
    // A mark that does not show behind the number ends nothing well.
    assert!(found("#17\u{301}").is_empty());
}

/// The reference that covers the cell in this line and column.
fn at(term: &Terminal, line: i32, column: usize) -> Option<GridReference> {
    reference_at(term, GridPoint::new(line, column))
}

#[test]
fn a_reference_in_the_grid_is_found_on_each_of_its_cells_and_only_there() {
    let term = terminal(40, 4, "see !243 now");
    let expected = GridReference {
        start: GridPoint::new(0, 4),
        end: GridPoint::new(0, 7),
        reference: merge_request(243),
        shown: "!243".to_owned(),
    };
    for column in 4..=7 {
        assert_eq!(
            at(&term, 0, column),
            Some(expected.clone()),
            "column {column}"
        );
    }
    for column in [0, 3, 8, 9, 39] {
        assert_eq!(at(&term, 0, column), None, "column {column}");
    }
    // Rows that are not there hold none.
    assert_eq!(at(&term, 7, 4), None);
    assert_eq!(at(&term, -1, 4), None);
}

#[test]
fn a_reference_the_terminal_broke_over_two_rows_is_one_reference() {
    // "abcdefg " takes eight columns of ten; "#12345" goes on in the
    // second row.
    let term = terminal(10, 4, "abcdefg #12345 x");
    assert!(term.row_wraps(0));
    let expected = GridReference {
        start: GridPoint::new(0, 8),
        end: GridPoint::new(1, 3),
        reference: issue(12345),
        shown: "#12345".to_owned(),
    };
    assert_eq!(at(&term, 0, 9), Some(expected.clone()));
    assert_eq!(at(&term, 1, 2), Some(expected));
}

#[test]
fn a_row_the_program_ended_ends_a_reference() {
    // The number goes on in the next row, but the program ended the row:
    // `#12` is one, and `345` is no part of it.
    let term = terminal(40, 4, "see #12\r\n345");
    assert_eq!(
        at(&term, 0, 5).map(|found| found.reference),
        Some(issue(12))
    );
    assert_eq!(at(&term, 1, 0), None);
}

#[test]
fn a_reference_in_an_address_or_in_linked_text_is_none() {
    let term = terminal(
        60,
        4,
        "https://example.org/(#17) and https://x.example/a?b=!2",
    );
    for column in [21, 22, 23, 52, 53] {
        assert_eq!(at(&term, 0, column), None, "column {column}");
    }

    // Text linked to a target of its own is judged by its target alone,
    // also where the target is no address that may be opened.
    let output =
        "\x1b]8;;https://gitlab.example/g/p/-/merge_requests/9\x1b\\MR !222\x1b]8;;\x1b\\ \
                  \x1b]8;;javascript:alert(1)\x1b\\#17\x1b]8;;\x1b\\";
    let term = terminal(60, 4, output);
    assert_eq!(at(&term, 0, 4), None);
    assert_eq!(at(&term, 0, 9), None);
}

#[test]
fn a_reference_the_program_concealed_is_none() {
    let term = terminal(40, 4, "see \x1b[8m!243\x1b[0m now");
    assert_eq!(at(&term, 0, 5), None);
    // Nor one whose sign alone is concealed: what is left is a number.
    let term = terminal(40, 4, "see \x1b[8m!\x1b[0m243 now");
    assert_eq!(at(&term, 0, 5), None);
}

#[test]
fn a_reference_in_the_scrollback_is_found_where_it_is() {
    let term = terminal(20, 2, "fixes #17\r\na\r\nb\r\nc");
    assert_eq!(term.history_size(), 2);
    let line = -2;
    assert_eq!(
        at(&term, line, 7).map(|found| found.reference),
        Some(issue(17))
    );
}

#[test]
fn the_narrowest_grid_reads_only_the_rows_a_reference_can_take() {
    // Two characters in each row (no grid is narrower): the reference is
    // found across its rows, and the long line around it is read no
    // further than a reference can reach. No wide characters here (see
    // `tiny_grid.rs`).
    let mut output = "x".repeat(200);
    output.push_str(" #42 ");
    output.push_str(&"y".repeat(200));
    let term = terminal(2, 400, &output);
    assert_eq!(term.columns(), 2);
    let expected = GridReference {
        start: GridPoint::new(100, 1),
        end: GridPoint::new(101, 1),
        reference: issue(42),
        shown: "#42".to_owned(),
    };
    assert_eq!(at(&term, 100, 1), Some(expected.clone()));
    assert_eq!(at(&term, 101, 0), Some(expected));
    assert_eq!(at(&term, 100, 0), None);
    assert_eq!(at(&term, 102, 0), None);
}
