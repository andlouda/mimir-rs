//! Search in the scrollback and on the screen: the places where a text
//! occurs, as cells of the grid.

use mimir_term::{
    search, search_rows, GridPoint, RowChar, SearchMatch, Terminal, MAX_SEARCH_MATCHES,
};

fn terminal(columns: usize, screen_lines: usize, output: &str) -> Terminal {
    let mut term = Terminal::new(columns, screen_lines, 1000);
    term.feed(output.as_bytes());
    term
}

/// The places where `query` occurs, upper and lower case told apart.
fn find(term: &Terminal, query: &str) -> Vec<SearchMatch> {
    search(term, query, true)
}

/// A match from its first to its last cell, each as line and column.
fn found(start: (i32, usize), end: (i32, usize)) -> SearchMatch {
    SearchMatch {
        start: GridPoint::new(start.0, start.1),
        end: GridPoint::new(end.0, end.1),
    }
}

fn cell(column: usize, width: usize, character: char) -> RowChar {
    RowChar {
        column,
        width,
        character,
    }
}

/// Ten lines on a screen of three rows: "line 9" is in the last row, "line
/// 7" in the first, and "line 0" seven rows up in the scrollback.
fn ten_lines() -> Terminal {
    let lines: Vec<String> = (0..10).map(|i| format!("line {i}")).collect();
    terminal(20, 3, &lines.join("\r\n"))
}

#[test]
fn an_empty_query_finds_nothing() {
    let term = terminal(20, 4, "hello world");
    assert_eq!(search(&term, "", true), []);
    assert_eq!(search(&term, "", false), []);
}

#[test]
fn a_word_is_found_from_its_first_to_its_last_cell() {
    let term = terminal(20, 4, "hello world");
    assert_eq!(find(&term, "world"), [found((0, 6), (0, 10))]);
}

#[test]
fn every_place_is_found_in_reading_order() {
    let term = terminal(20, 4, "ab ab\r\nxx\r\n  ab");
    assert_eq!(
        find(&term, "ab"),
        [
            found((0, 0), (0, 1)),
            found((0, 3), (0, 4)),
            found((2, 2), (2, 3)),
        ]
    );
}

#[test]
fn a_text_that_is_not_there_is_not_found() {
    let term = terminal(20, 4, "hello world");
    assert_eq!(find(&term, "word"), []);
    assert_eq!(find(&term, "hello world and more"), []);
}

#[test]
fn upper_and_lower_case_differ_only_when_asked_for() {
    let term = terminal(30, 4, "Hello HELLO hello");
    let all = [
        found((0, 0), (0, 4)),
        found((0, 6), (0, 10)),
        found((0, 12), (0, 16)),
    ];
    assert_eq!(search(&term, "hello", false), all);
    assert_eq!(search(&term, "HeLLo", false), all);
    assert_eq!(search(&term, "hello", true), [found((0, 12), (0, 16))]);
}

#[test]
fn letters_outside_ascii_are_found_in_either_case() {
    let term = terminal(30, 4, "Ärger ÄRGER ärger");
    let all = [
        found((0, 0), (0, 4)),
        found((0, 6), (0, 10)),
        found((0, 12), (0, 16)),
    ];
    assert_eq!(search(&term, "ärger", false), all);
    assert_eq!(search(&term, "ÄRGER", false), all);
    assert_eq!(search(&term, "Ärger", true), [found((0, 0), (0, 4))]);
}

#[test]
fn a_match_runs_across_a_soft_wrap() {
    let term = terminal(10, 4, "0123456789abcdef");
    assert!(term.row_wraps(0));
    assert_eq!(find(&term, "89ab"), [found((0, 8), (1, 1))]);
}

#[test]
fn a_match_can_span_several_rows_of_one_line() {
    let term = terminal(4, 4, "abcdefghijkl");
    assert_eq!(find(&term, "defghi"), [found((0, 3), (2, 0))]);
    assert_eq!(find(&term, "abcdefghijkl"), [found((0, 0), (2, 3))]);
}

#[test]
fn a_match_never_crosses_a_line_break_of_the_program() {
    let term = terminal(10, 4, "foo\r\nbar");
    assert_eq!(find(&term, "foobar"), []);
    assert_eq!(find(&term, "ob"), []);

    // Not even when the first line fills its row to the last column.
    let term = terminal(10, 4, "0123456789\r\nabc");
    assert!(!term.row_wraps(0));
    assert_eq!(find(&term, "9a"), []);
    assert_eq!(find(&term, "89"), [found((0, 8), (0, 9))]);
}

#[test]
fn places_that_overlap_are_found_once_from_the_left() {
    let term = terminal(20, 4, "aaaaa ababa");
    assert_eq!(
        find(&term, "aa"),
        [found((0, 0), (0, 1)), found((0, 2), (0, 3))]
    );
    assert_eq!(find(&term, "aba"), [found((0, 6), (0, 8))]);
}

#[test]
fn a_wide_character_counts_with_both_of_its_cells() {
    // a in column 0, 日 in 1 and 2, 本 in 3 and 4, b in 5.
    let term = terminal(20, 4, "a日本b");
    assert_eq!(find(&term, "本"), [found((0, 3), (0, 4))]);
    assert_eq!(find(&term, "日本"), [found((0, 1), (0, 4))]);
    assert_eq!(find(&term, "a日"), [found((0, 0), (0, 2))]);
    assert_eq!(find(&term, "本b"), [found((0, 3), (0, 5))]);
}

#[test]
fn the_text_between_the_ends_of_a_match_is_what_was_searched_for() {
    let term = terminal(20, 4, "a日本b and more");
    for query in ["日本", "a日", "本b and", "more"] {
        let places = find(&term, query);
        assert_eq!(places.len(), 1, "{query}");
        let copied = term.text_between(places[0].start, places[0].end);
        assert_eq!(copied, query);
    }
}

#[test]
fn a_wide_character_that_moved_to_the_next_row_still_joins_its_line() {
    // Five columns: 日 does not fit behind "abcd" and starts the next row.
    // The last cell of the first row stays empty and is no part of a match.
    let term = terminal(5, 4, "abcd日本");
    assert!(term.row_wraps(0));
    assert_eq!(term.row_text(1), "日本");
    assert_eq!(find(&term, "d日"), [found((0, 3), (1, 1))]);
    assert_eq!(find(&term, "d"), [found((0, 3), (0, 3))]);
    assert_eq!(find(&term, "abcd日本"), [found((0, 0), (1, 3))]);
}

#[test]
fn wide_characters_are_found_across_a_soft_wrap() {
    // Four columns hold 日本; 語 is on the next row.
    let term = terminal(4, 4, "日本語");
    assert_eq!(find(&term, "本語"), [found((0, 2), (1, 1))]);
}

#[test]
fn a_tab_is_the_blanks_it_shows_as() {
    // The tab moves from column 1 to the stop at column 8.
    let term = terminal(20, 4, "a\tb");
    assert_eq!(find(&term, "b"), [found((0, 8), (0, 8))]);
    assert_eq!(find(&term, "a       b"), [found((0, 0), (0, 8))]);
    assert_eq!(find(&term, "a b"), []);
    assert_eq!(find(&term, "\t"), []);
}

#[test]
fn rows_in_the_scrollback_have_negative_lines() {
    let term = ten_lines();
    assert_eq!(term.history_size(), 7);
    assert_eq!(term.row_text(-5), "line 2");
    assert_eq!(find(&term, "line 2"), [found((-5, 0), (-5, 5))]);
    assert_eq!(find(&term, "line 9"), [found((2, 0), (2, 5))]);
}

#[test]
fn matches_come_from_the_oldest_row_to_the_newest() {
    let term = ten_lines();
    let lines: Vec<i32> = find(&term, "line")
        .iter()
        .map(|place| place.start.line)
        .collect();
    assert_eq!(lines, [-7, -6, -5, -4, -3, -2, -1, 0, 1, 2]);
}

#[test]
fn the_position_of_the_view_changes_nothing() {
    let mut term = ten_lines();
    let before = find(&term, "line");
    term.scroll_display(4);
    assert_eq!(term.display_offset(), 4);
    assert_eq!(find(&term, "line"), before);
}

#[test]
fn blanks_after_the_end_of_a_line_are_no_text() {
    // As in copying. The third line ends in blanks that the program wrote.
    let term = terminal(20, 4, "foo\r\nfoo bar\r\nfoo   ");
    assert_eq!(find(&term, "foo "), [found((1, 0), (1, 3))]);
    assert_eq!(find(&term, " "), [found((1, 3), (1, 3))]);
    assert_eq!(find(&terminal(20, 4, ""), " "), []);
}

#[test]
fn blanks_at_a_soft_wrap_are_text() {
    // The first row is "echo 1234 " and the line goes on in the second.
    let term = terminal(10, 4, "echo 1234 abc");
    assert_eq!(find(&term, "1234 abc"), [found((0, 5), (1, 2))]);
    assert_eq!(find(&term, "1234 "), [found((0, 5), (0, 9))]);
}

#[test]
fn a_combining_mark_shares_the_cell_of_its_letter() {
    // The é is an e and a combining acute accent: two characters, one cell.
    let term = terminal(20, 4, "cafe\u{301} au lait");
    assert_eq!(find(&term, "cafe\u{301}"), [found((0, 0), (0, 3))]);
    assert_eq!(find(&term, "e\u{301} au"), [found((0, 3), (0, 6))]);
    assert_eq!(find(&term, "cafe"), [found((0, 0), (0, 3))]);
    // Nothing is normalised: the é in one piece is another character.
    assert_eq!(find(&term, "caf\u{e9}"), []);
}

#[test]
fn the_search_covers_the_screen_that_is_shown() {
    let mut term = terminal(20, 4, "needle in the shell");
    // A full-screen program has a screen of its own.
    term.feed(b"\x1b[?1049h\x1b[Heditor needle");
    assert_eq!(find(&term, "needle"), [found((0, 7), (0, 12))]);
    term.feed(b"\x1b[?1049l");
    assert_eq!(find(&term, "needle"), [found((0, 0), (0, 5))]);
}

#[test]
fn more_matches_than_the_limit_leave_the_newest() {
    // 150 rows of 100 matches each, in the lines -140 to 9.
    let mut term = Terminal::new(100, 10, 200);
    let rows = vec!["a".repeat(100); 150];
    term.feed(rows.join("\r\n").as_bytes());
    assert_eq!(term.history_size(), 140);

    let places = find(&term, "a");

    // The last 100 rows hold the 10,000 matches nearest to the live screen.
    assert_eq!(MAX_SEARCH_MATCHES, 10_000);
    assert_eq!(places.len(), MAX_SEARCH_MATCHES);
    assert_eq!(places.first(), Some(&found((-90, 0), (-90, 0))));
    assert_eq!(places.last(), Some(&found((9, 99), (9, 99))));
}

#[test]
fn a_long_scrollback_is_searched_in_every_row() {
    let mut term = Terminal::new(80, 24, 5000);
    let lines: Vec<String> = (0..2000).map(|i| format!("row {i:04} needle")).collect();
    term.feed(lines.join("\r\n").as_bytes());

    let places = find(&term, "needle");

    assert_eq!(places.len(), 2000);
    assert_eq!(places.first(), Some(&found((-1976, 9), (-1976, 14))));
    assert_eq!(places.last(), Some(&found((23, 9), (23, 14))));
}

#[test]
fn the_characters_of_a_row_come_with_their_cells() {
    let term = terminal(6, 2, "a日b");
    assert_eq!(
        term.row_chars(0),
        [
            cell(0, 1, 'a'),
            cell(1, 2, '日'),
            cell(3, 1, 'b'),
            cell(4, 1, ' '),
            cell(5, 1, ' '),
        ]
    );
}

#[test]
fn the_cell_that_fills_a_row_before_a_wide_character_holds_no_character() {
    let term = terminal(5, 2, "abcd日");
    assert_eq!(
        term.row_chars(0),
        [
            cell(0, 1, 'a'),
            cell(1, 1, 'b'),
            cell(2, 1, 'c'),
            cell(3, 1, 'd'),
        ]
    );
    assert_eq!(term.row_chars(1).first(), Some(&cell(0, 2, '日')));
}

#[test]
fn a_tab_is_a_blank_and_a_combining_mark_has_the_cell_of_its_letter() {
    // Four columns have no tab stop but the first: the tab moves to the
    // last column.
    let term = terminal(4, 2, "e\u{301}\tx");
    assert_eq!(
        term.row_chars(0),
        [
            cell(0, 1, 'e'),
            cell(0, 1, '\u{301}'),
            cell(1, 1, ' '),
            cell(2, 1, ' '),
            cell(3, 1, 'x'),
        ]
    );
}

#[test]
fn a_line_outside_the_grid_has_no_characters() {
    let term = terminal(6, 2, "ab");
    assert_eq!(term.row_chars(2), []);
    assert_eq!(term.row_chars(-1), []);
}

#[test]
fn a_search_over_some_rows_finds_what_is_in_them() {
    // "line 0" to "line 9" on a screen of three rows: rows -7 to 2.
    let term = ten_lines();
    let all = find(&term, "line");
    assert_eq!(all.len(), 10);

    let shown = search_rows(&term, "line", true, 0, 2);

    assert_eq!(shown, all[7..]);
    assert_eq!(search_rows(&term, "line", true, -7, -6), all[..2]);
    // Rows that are not there are no rows to search.
    assert_eq!(search_rows(&term, "line", true, -100, -7), all[..1]);
    assert_eq!(search_rows(&term, "line", true, 3, 100), []);
    assert_eq!(search_rows(&term, "line", true, 2, 1), []);
    assert_eq!(search_rows(&term, "", true, 0, 2), []);
}

#[test]
fn a_search_over_some_rows_takes_whole_lines_of_text() {
    // One line of text over three rows of ten columns; the word begins in
    // the first row and ends in the second.
    let term = terminal(10, 4, "abcdefgWORDxyz 0123456789\r\nnext");
    let whole = search(&term, "word", false);
    assert_eq!(whole, [found((0, 7), (1, 0))]);

    // Asked for the second row only, the search still sees the word, which
    // reaches into it.
    assert_eq!(search_rows(&term, "word", false, 1, 1), whole);
    assert_eq!(search_rows(&term, "word", false, 0, 0), whole);
    assert_eq!(search_rows(&term, "word", false, 3, 3), []);
}
