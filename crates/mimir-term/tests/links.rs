//! Addresses on the web in the grid: where they are, cell by cell, also
//! where the terminal broke them over rows (docs/SPEC.md, section "Terminal
//! und Copy/Paste": "URLs werden auch über Zeilenumbrüche hinweg erkannt").
//!
//! What counts as an address is the rule of the agent panel, which lives in
//! `mimir_term::links` and is tested where the panel is tested
//! (`crates/mimir-ui/tests/agent_panel.rs`). Here it is tested as far as the
//! grid adds to it.

use mimir_term::links::{is_web_link, web_addresses, MAX_ADDRESS_BYTES};
use mimir_term::{link_at, links_in_rows, GridPoint, HyperlinkSpan, Link, Terminal};

/// 44 characters: at 20 columns, behind "see ", it takes the rest of the
/// first row, all of the second and eight cells of the third.
const LONG: &str = "https://example.org/a/long/path/that/goes/on";

fn terminal(columns: usize, screen_lines: usize, output: &str) -> Terminal {
    let mut term = Terminal::new(columns, screen_lines, 1000);
    term.feed(output.as_bytes());
    term
}

/// Every address in the scrollback and on the screen.
fn all(term: &Terminal) -> Vec<Link> {
    let top = -(term.history_size() as i32);
    let bottom = term.screen_lines() as i32 - 1;
    links_in_rows(term, top, bottom)
}

/// The addresses alone, in reading order.
fn addresses(term: &Terminal) -> Vec<String> {
    all(term).into_iter().map(|link| link.address).collect()
}

/// An address from its first to its last cell, each as line and column.
fn link(start: (i32, usize), end: (i32, usize), address: &str) -> Link {
    Link {
        start: GridPoint::new(start.0, start.1),
        end: GridPoint::new(end.0, end.1),
        address: address.to_owned(),
        shown: None,
    }
}

#[test]
fn an_address_on_one_row_is_found_from_its_first_to_its_last_cell() {
    let term = terminal(40, 4, "see https://example.org/a for more");
    assert_eq!(all(&term), [link((0, 4), (0, 24), "https://example.org/a")]);
}

#[test]
fn a_grid_without_an_address_has_none() {
    assert_eq!(all(&terminal(40, 4, "")), []);
    assert_eq!(all(&terminal(40, 4, "cargo test --workspace\r\nok")), []);
}

#[test]
fn an_address_the_terminal_broke_over_two_rows_is_one_address() {
    // "see " and 31 characters of address in 20 columns: the address goes
    // on in the second row and ends in its column 14.
    let term = terminal(20, 4, "see https://example.org/a/long/path end");
    assert!(term.row_wraps(0));
    assert_eq!(
        all(&term),
        [link((0, 4), (1, 14), "https://example.org/a/long/path")]
    );
}

#[test]
fn an_address_the_terminal_broke_over_three_rows_is_one_address() {
    let term = terminal(20, 5, &format!("see {LONG} done"));
    assert!(term.row_wraps(0) && term.row_wraps(1));
    assert_eq!(all(&term), [link((0, 4), (2, 7), LONG)]);

    // Also when it begins in the first cell of a row and fills rows whole.
    let term = terminal(12, 5, "https://example.org/a/long/path");
    assert_eq!(
        all(&term),
        [link((0, 0), (2, 6), "https://example.org/a/long/path")]
    );
}

#[test]
fn an_address_is_not_joined_across_a_row_the_program_ended() {
    // The program broke the address itself and indented the rest: what
    // follows the line break is not part of it. ("Copy as one line" is for
    // that.)
    let term = terminal(40, 4, "https://example.org/a/very/\r\n    long/path");
    assert_eq!(
        all(&term),
        [link((0, 0), (0, 26), "https://example.org/a/very/")]
    );

    // Not even when the first line fills its row to the last column.
    let term = terminal(20, 4, "https://example.org/\r\npath/that/goes/on");
    assert!(!term.row_wraps(0));
    assert_eq!(all(&term), [link((0, 0), (0, 19), "https://example.org/")]);
}

#[test]
fn two_addresses_on_a_line_are_two_addresses() {
    let term = terminal(60, 4, "https://a.example, http://b.example; done");
    assert_eq!(
        all(&term),
        [
            link((0, 0), (0, 16), "https://a.example"),
            link((0, 19), (0, 34), "http://b.example"),
        ]
    );
}

#[test]
fn addresses_come_in_reading_order_over_several_lines() {
    // The third line is longer than the 40 columns: its second address is
    // broken over two rows.
    let lines = [
        "one https://a.example/1",
        "nothing here",
        "two https://b.example/2 and https://c.example/3",
    ];
    let term = terminal(40, 6, &lines.join("\r\n"));
    assert_eq!(
        addresses(&term),
        [
            "https://a.example/1",
            "https://b.example/2",
            "https://c.example/3"
        ]
    );
}

#[test]
fn the_punctuation_of_the_sentence_is_not_part_of_an_address() {
    // The full stop, the comma and the bracket that was opened before the
    // address began belong to the sentence.
    let term = terminal(80, 4, "See https://example.org/a.");
    assert_eq!(all(&term), [link((0, 4), (0, 24), "https://example.org/a")]);

    let term = terminal(80, 4, "Read https://example.org/a, then go on");
    assert_eq!(addresses(&term), ["https://example.org/a"]);

    let term = terminal(80, 4, "(https://example.org/a)");
    assert_eq!(all(&term), [link((0, 1), (0, 21), "https://example.org/a")]);

    let term = terminal(80, 4, "<https://example.org/a> \"https://example.org/b\"!");
    assert_eq!(
        addresses(&term),
        ["https://example.org/a", "https://example.org/b"]
    );
}

#[test]
fn a_bracket_that_was_opened_inside_an_address_belongs_to_it() {
    let wiki = "https://en.wikipedia.org/wiki/Rust_(programming_language)";
    let term = terminal(80, 4, wiki);
    assert_eq!(all(&term), [link((0, 0), (0, 56), wiki)]);

    // And the one around it still does not.
    let term = terminal(80, 4, &format!("({wiki})."));
    assert_eq!(all(&term), [link((0, 1), (0, 57), wiki)]);
}

#[test]
fn the_punctuation_is_told_from_the_address_across_a_wrap_too() {
    // The full stop of the sentence is the first cell of the second row.
    let term = terminal(20, 4, "https://example.org/. And on");
    assert!(term.row_wraps(0));
    assert_eq!(all(&term), [link((0, 0), (0, 19), "https://example.org/")]);
}

#[test]
fn what_leads_somewhere_else_than_to_the_web_is_no_address() {
    for text in [
        "javascript:alert(1)",
        "file:///etc/passwd",
        "ssh://host.example/",
        "ftp://host.example/file",
        "mailto:someone@host.example",
        "data:text/html,hello",
        "host.example/path",
        // The scheme in capitals, a scheme with a word before it.
        "HTTPS://host.example/",
        "xhttps://host.example/",
        // No host.
        "https://",
        "https:///etc/passwd",
    ] {
        let term = terminal(100, 4, &format!("open {text} now"));
        assert_eq!(all(&term), [], "{text}");
    }
}

#[test]
fn an_address_that_could_mislead_is_no_address() {
    for text in [
        // The host would be what stands behind the user name.
        "https://host.example@other.example/",
        "https://user:word@host.example/",
        "https://host.example\\@other.example/",
        // A host that is not in ASCII: letters of another script that
        // look like these ones.
        "https://ex\u{430}mple.org/",
        "https://m\u{fc}nchen.example/",
    ] {
        let term = terminal(100, 4, &format!("open {text} now"));
        assert_eq!(all(&term), [], "{text}");
    }
}

#[test]
fn an_address_with_a_character_that_does_not_show_is_no_address() {
    for hidden in [
        // Without width.
        '\u{200b}', '\u{2060}', '\u{feff}', // Turns the writing around.
        '\u{202e}', '\u{200f}',
    ] {
        // The terminal keeps such a character in the cell of the one
        // before it: the row looks like a plain address.
        let term = terminal(100, 4, &format!("https://example.org/a{hidden}b/c"));
        assert_eq!(all(&term), [], "{hidden:?}");
    }
}

#[test]
fn an_address_longer_than_the_limit_is_no_address() {
    assert_eq!(MAX_ADDRESS_BYTES, 2048);
    let start = "https://example.org/";

    // 2048 bytes in 100 columns: 20 whole rows and 48 cells of the next.
    let fits = format!("{start}{}", "a".repeat(MAX_ADDRESS_BYTES - start.len()));
    let term = terminal(100, 30, &fits);
    assert_eq!(all(&term), [link((0, 0), (20, 47), &fits)]);

    let term = terminal(100, 30, &format!("{fits}a"));
    assert_eq!(all(&term), []);
}

#[test]
fn a_run_of_characters_longer_than_the_limit_holds_no_address() {
    // Nothing breaks these 3000 characters: finding out where such a run
    // begins has no end, so it is not searched at all, whatever its end
    // looks like.
    let run = format!("{}=https://example.org/a", "x".repeat(3000));
    let term = terminal(100, 40, &run);
    assert_eq!(all(&term), []);
    // Asked for the rows of the end alone, the answer is the same.
    assert_eq!(links_in_rows(&term, 30, 30), []);
    assert_eq!(link_at(&term, GridPoint::new(30, 10)), None);

    // A blank before the address is the end of that run.
    let term = terminal(
        100,
        40,
        &format!("{} https://example.org/a", "x".repeat(3000)),
    );
    assert_eq!(addresses(&term), ["https://example.org/a"]);
}

#[test]
fn text_the_program_concealed_is_not_part_of_an_address() {
    // What is shown is what is found. The program hides ".other.example"
    // (SGR 8): the user sees an address that ends after "example.org",
    // blanks, and "/login".
    let term = terminal(
        80,
        4,
        "https://example.org\x1b[8m.other.example\x1b[0m/login",
    );
    assert_eq!(all(&term), [link((0, 0), (0, 18), "https://example.org")]);

    // An address that is concealed as a whole is not there at all.
    let term = terminal(80, 4, "\x1b[8mhttps://example.org/a\x1b[0m");
    assert_eq!(all(&term), []);
}

#[test]
fn text_in_the_colour_of_its_background_is_not_part_of_an_address() {
    // Black on the black of the pane, and red on red.
    for unseen in ["\x1b[38;2;0;0;0m", "\x1b[31;41m"] {
        let term = terminal(
            80,
            4,
            &format!("https://example.org{unseen}.other.example\x1b[0m/login"),
        );
        assert_eq!(
            all(&term),
            [link((0, 0), (0, 18), "https://example.org")],
            "{unseen:?}"
        );
    }

    // Colours that can be told apart are text like any other.
    let term = terminal(80, 4, "\x1b[34mhttps://example.org/\x1b[1;4;36mdocs\x1b[0m");
    assert_eq!(addresses(&term), ["https://example.org/docs"]);
    let term = terminal(80, 4, "\x1b[7mhttps://example.org/a\x1b[0m");
    assert_eq!(addresses(&term), ["https://example.org/a"]);
}

#[test]
fn a_program_that_names_another_background_hides_nothing_behind_that() {
    // The program says the background is grey (OSC 11). The pane paints
    // its ground in its own colour all the same, and what is seen goes by
    // the ground that is painted, for links as for copying (decided on 25
    // December 2026: one rule, and nothing else). Black text does not show
    // on the black ...
    let grey = "\x1b]11;#808080\x07";
    let term = terminal(
        80,
        4,
        &format!("{grey}https://example.org\x1b[38;2;0;0;0m.other.example\x1b[0m/login"),
    );
    assert_eq!(all(&term), [link((0, 0), (0, 18), "https://example.org")]);

    // ... and grey text does: the user sees all of the address, and all
    // of it is the link.
    let term = terminal(
        80,
        4,
        &format!("{grey}https://example.org\x1b[38;2;128;128;128m.other.example\x1b[0m/login"),
    );
    assert_eq!(
        all(&term),
        [link(
            (0, 0),
            (0, 38),
            "https://example.org.other.example/login"
        )]
    );
}

#[test]
fn wide_characters_before_and_after_an_address_move_its_cells() {
    // 日 in columns 0 and 1, 本 in 2 and 3, a blank, then the address.
    let term = terminal(40, 4, "日本 https://example.org/a 日本");
    assert_eq!(all(&term), [link((0, 5), (0, 25), "https://example.org/a")]);
}

#[test]
fn a_wide_character_in_an_address_counts_with_both_of_its_cells() {
    // 20 cells of ASCII, then 日 in columns 20 and 21, 本 in 22 and 23.
    let term = terminal(40, 4, "https://example.org/日本 and more");
    assert_eq!(
        all(&term),
        [link((0, 0), (0, 23), "https://example.org/日本")]
    );
}

#[test]
fn a_wide_character_that_moved_to_the_next_row_leaves_no_hole_in_an_address() {
    // 22 columns: 日 does not fit behind the 21 cells before it and starts
    // the next row. The last cell of the first row stays empty and holds
    // nothing, as in the search.
    let term = terminal(22, 4, "https://example.org/a日");
    assert!(term.row_wraps(0));
    assert_eq!(term.row_text(1), "日");
    assert_eq!(
        all(&term),
        [link((0, 0), (1, 1), "https://example.org/a日")]
    );
}

/// Ten lines on a screen of three rows; the third line, with the address,
/// is five rows up in the scrollback.
fn ten_lines() -> Terminal {
    let lines: Vec<String> = (0..10)
        .map(|i| match i {
            2 => "see https://example.org/a".to_owned(),
            i => format!("line {i}"),
        })
        .collect();
    terminal(40, 3, &lines.join("\r\n"))
}

#[test]
fn an_address_in_the_history_is_found_on_its_negative_line() {
    let term = ten_lines();
    assert_eq!(term.history_size(), 7);
    let found = link((-5, 4), (-5, 24), "https://example.org/a");
    assert_eq!(all(&term), std::slice::from_ref(&found));
    assert_eq!(links_in_rows(&term, -5, -5), std::slice::from_ref(&found));
    assert_eq!(link_at(&term, GridPoint::new(-5, 10)), Some(found));
}

#[test]
fn the_position_of_the_view_changes_nothing() {
    let mut term = ten_lines();
    let before = all(&term);
    term.scroll_display(4);
    assert_eq!(term.display_offset(), 4);
    assert_eq!(all(&term), before);
}

#[test]
fn only_the_rows_asked_for_are_looked_at() {
    let term = ten_lines();
    // The screen and the rows of the scrollback beside the address.
    assert_eq!(links_in_rows(&term, 0, 2), []);
    assert_eq!(links_in_rows(&term, -4, 2), []);
    assert_eq!(links_in_rows(&term, -7, -6), []);
    assert_eq!(links_in_rows(&term, -6, -4).len(), 1);
    // Rows that are not there are no rows to look at.
    assert_eq!(links_in_rows(&term, -100, -6), []);
    assert_eq!(links_in_rows(&term, -100, -5).len(), 1);
    assert_eq!(links_in_rows(&term, 3, 100), []);
    assert_eq!(links_in_rows(&term, 2, 1), []);
    assert_eq!(link_at(&term, GridPoint::new(-100, 0)), None);
    assert_eq!(link_at(&term, GridPoint::new(100, 0)), None);
}

#[test]
fn any_row_of_a_wrapped_address_finds_the_whole_address() {
    let term = terminal(20, 6, &format!("first\r\nsee {LONG} done\r\nlast"));
    let whole = link((1, 4), (3, 7), LONG);
    assert_eq!(all(&term), std::slice::from_ref(&whole));

    for row in 1..=3 {
        assert_eq!(
            links_in_rows(&term, row, row),
            std::slice::from_ref(&whole),
            "{row}"
        );
    }
    assert_eq!(links_in_rows(&term, 0, 0), []);
    assert_eq!(links_in_rows(&term, 4, 4), []);
}

#[test]
fn the_cells_of_an_address_are_exactly_its_cells() {
    let term = terminal(20, 6, &format!("first\r\nsee {LONG} done\r\nlast"));
    let found = link((1, 4), (3, 7), LONG);

    // Every cell from the first to the last one leads to the address ...
    for (line, columns) in [(1, 4..20), (2, 0..20), (3, 0..8)] {
        for column in columns {
            let cell = GridPoint::new(line, column);
            assert_eq!(link_at(&term, cell), Some(found.clone()), "{cell:?}");
            assert!(found.contains(cell), "{cell:?}");
        }
    }
    // ... and no cell beside them does: the word and the blank before it,
    // the blank and the word behind it, the rows above and below.
    for (line, columns) in [(0, 0..20), (1, 0..4), (3, 8..20), (4, 0..20)] {
        for column in columns {
            let cell = GridPoint::new(line, column);
            assert_eq!(link_at(&term, cell), None, "{cell:?}");
            assert!(!found.contains(cell), "{cell:?}");
        }
    }

    // What stands in those cells is the address, and nothing else.
    assert_eq!(term.text_between(found.start, found.end), LONG);

    // Row by row, as a pane underlines it: the columns from and to, the
    // end not included.
    assert_eq!(found.columns_in(0, 20), None);
    assert_eq!(found.columns_in(1, 20), Some((4, 20)));
    assert_eq!(found.columns_in(2, 20), Some((0, 20)));
    assert_eq!(found.columns_in(3, 20), Some((0, 8)));
    assert_eq!(found.columns_in(4, 20), None);
}

#[test]
fn an_address_on_one_row_covers_only_its_columns_of_that_row() {
    let term = terminal(40, 4, "see https://example.org/a for more");
    let found = link_at(&term, GridPoint::new(0, 4)).expect("an address");
    assert_eq!(found.columns_in(0, 40), Some((4, 25)));
    assert_eq!(found.columns_in(1, 40), None);
    assert_eq!(found.columns_in(-1, 40), None);
}

#[test]
fn resizing_the_terminal_wraps_the_address_differently_and_still_finds_it_whole() {
    // On one row at first: "see " and 44 characters.
    let mut term = terminal(80, 24, &format!("see {LONG} done"));
    let found = all(&term);
    assert_eq!(found, [link((0, 4), (0, 47), LONG)]);

    // How many rows further down the address ends, and in which columns
    // it begins and ends. Where its first row lies after a resize is the
    // grid's business.
    let shape = |term: &Terminal| {
        let found = all(term);
        assert_eq!(found.len(), 1, "{found:?}");
        let link = &found[0];
        assert_eq!(link.address, LONG);
        assert_eq!(term.text_between(link.start, link.end), LONG);
        (
            link.end.line - link.start.line,
            link.start.column,
            link.end.column,
        )
    };

    term.resize(30, 24);
    assert_eq!(shape(&term), (1, 4, 17));
    term.resize(12, 24);
    assert_eq!(shape(&term), (3, 4, 11));
    term.resize(200, 24);
    assert_eq!(shape(&term), (0, 4, 47));
    term.resize(20, 24);
    assert_eq!(shape(&term), (2, 4, 7));
}

#[test]
fn the_addresses_of_the_screen_that_is_shown_are_found() {
    let mut term = terminal(40, 4, "shell https://example.org/shell");
    // A full-screen program has a screen of its own.
    term.feed(b"\x1b[?1049h\x1b[Heditor https://example.org/editor");
    assert_eq!(addresses(&term), ["https://example.org/editor"]);
    term.feed(b"\x1b[?1049l");
    assert_eq!(addresses(&term), ["https://example.org/shell"]);
}

#[test]
fn a_long_line_is_read_the_same_whichever_of_its_rows_is_asked_for() {
    // One line of text of 6399 characters over 320 rows of 20 columns, most
    // of them in the scrollback: words of nine letters and, every fifth
    // word, an address. A row in its middle is read with the rows around
    // it and not with the whole line, and the answer is the same.
    let words: Vec<String> = (0..500)
        .map(|i| match i % 5 {
            0 => format!("https://example.org/{i:03}"),
            _ => "abcdefghi".to_owned(),
        })
        .collect();
    let term = terminal(20, 50, &words.join(" "));
    assert_eq!(term.history_size(), 270);
    let whole = all(&term);
    assert_eq!(whole.len(), 100);

    for row in -270..50 {
        let expected: Vec<Link> = whole
            .iter()
            .filter(|link| link.start.line <= row && row <= link.end.line)
            .cloned()
            .collect();
        assert_eq!(links_in_rows(&term, row, row), expected, "row {row}");
    }
}

// The rule itself, as far as this file needs it to be sure that the grid
// and the plain text are judged by the same one.

#[test]
fn the_grid_finds_what_the_rule_finds_in_the_same_text() {
    let text = "(https://example.org/a), http://b.example. xhttps://c.example \
        https://user@d.example/ https://e.example/x_(y)";
    let by_the_rule: Vec<&str> = web_addresses(text)
        .into_iter()
        .map(|range| &text[range])
        .filter(|address| is_web_link(address))
        .collect();
    assert_eq!(
        by_the_rule,
        [
            "https://example.org/a",
            "http://b.example",
            "https://e.example/x_(y)"
        ]
    );

    // On one row, and broken over rows of 16 columns.
    assert_eq!(addresses(&terminal(200, 4, text)), by_the_rule);
    assert_eq!(addresses(&terminal(16, 20, text)), by_the_rule);
}

#[test]
fn the_line_at_the_cursor_is_read_across_the_rows_the_width_broke_it_into() {
    let mut term = Terminal::new(10, 4, 100);
    term.feed(b"first\r\n$ rm -rf /tmp/abcde");
    assert!(term.row_wraps(1));
    assert_eq!(term.line_at_cursor(), "$ rm -rf /tmp/abcde");
    term.feed(b"\r\n$ ");
    assert_eq!(term.line_at_cursor(), "$");
    // A row that is full to its last column may go on: too much is shown
    // rather than the end of a command alone (`tests/line_at_cursor.rs`).
    let mut term = Terminal::new(10, 4, 100);
    term.feed(b"$ rm -rf /tmp/abcdef\r\n$ ls");
    assert_eq!(term.line_at_cursor(), "$ rm -rf /tmp/abcdef\n$ ls");
}

// Text a program linked to a target of its own (OSC 8): Claude Code shows
// "MR !222" and means the page of the merge request (docs/SPEC.md, "Links
// mit eigenem Ziel").

/// The page a merge request link of Claude Code leads to.
const MR: &str = "https://gitlab.example/g/p/-/merge_requests/222";

/// `words` linked to `target`, the sequence ended by ESC \ (ST).
fn osc8(target: &str, words: &str) -> String {
    format!("\x1b]8;;{target}\x1b\\{words}\x1b]8;;\x1b\\")
}

/// Linked text from its first to its last cell, with the words it shows.
fn linked(start: (i32, usize), end: (i32, usize), target: &str, words: &str) -> Link {
    Link {
        start: GridPoint::new(start.0, start.1),
        end: GridPoint::new(end.0, end.1),
        address: target.to_owned(),
        shown: Some(words.to_owned()),
    }
}

#[test]
fn text_linked_to_a_target_is_a_link_to_that_target() {
    let term = terminal(40, 4, &format!("see {} now", osc8(MR, "MR !222")));
    assert_eq!(term.row_text(0), "see MR !222 now");
    let found = linked((0, 4), (0, 10), MR, "MR !222");
    assert_eq!(all(&term), std::slice::from_ref(&found));

    // Every cell of the words leads to the target, no cell beside them.
    for column in 4..=10 {
        assert_eq!(
            link_at(&term, GridPoint::new(0, column)),
            Some(found.clone()),
            "{column}"
        );
    }
    for column in [0, 3, 11, 12, 39] {
        assert_eq!(link_at(&term, GridPoint::new(0, column)), None, "{column}");
    }
}

#[test]
fn the_grid_keeps_the_target_in_every_cell_it_was_written_with() {
    let term = terminal(40, 4, &format!("see {} now", osc8(MR, "MR !222")));
    assert_eq!(
        term.row_hyperlinks(0),
        [HyperlinkSpan {
            first: 4,
            last: 10,
            target: Some(MR.to_owned()),
        }]
    );
    assert_eq!(term.row_hyperlinks(1), []);
    assert_eq!(term.row_hyperlinks(100), []);
    assert_eq!(term.row_hyperlinks(-100), []);
}

#[test]
fn a_link_with_an_id_and_ended_by_bel_is_found_the_same() {
    let output = format!("see \x1b]8;id=mr222;{MR}\x07MR !222\x1b]8;;\x07 now");
    let term = terminal(40, 4, &output);
    assert_eq!(all(&term), [linked((0, 4), (0, 10), MR, "MR !222")]);
}

#[test]
fn a_link_the_terminal_wrapped_over_two_rows_is_one_link() {
    // "see " and 18 linked characters in 12 columns: "merge re" in the
    // columns 4 to 11 of the first row, "quest !222" in 0 to 9 of the next.
    let term = terminal(12, 4, &format!("see {} x", osc8(MR, "merge request !222")));
    assert!(term.row_wraps(0));
    let whole = linked((0, 4), (1, 9), MR, "merge request !222");
    assert_eq!(all(&term), std::slice::from_ref(&whole));
    for row in 0..=1 {
        assert_eq!(
            links_in_rows(&term, row, row),
            std::slice::from_ref(&whole),
            "{row}"
        );
    }
    assert_eq!(link_at(&term, GridPoint::new(0, 11)), Some(whole.clone()));
    assert_eq!(link_at(&term, GridPoint::new(1, 0)), Some(whole.clone()));
    assert_eq!(link_at(&term, GridPoint::new(1, 10)), None);
    assert_eq!(whole.columns_in(0, 12), Some((4, 12)));
    assert_eq!(whole.columns_in(1, 12), Some((0, 10)));
}

#[test]
fn a_line_break_of_the_program_ends_a_link_even_with_the_same_target() {
    // The program ends the row while the link is still open.
    let output = format!("\x1b]8;;{MR}\x1b\\one\r\ntwo\x1b]8;;\x1b\\");
    let term = terminal(40, 4, &output);
    assert_eq!(
        all(&term),
        [
            linked((0, 0), (0, 2), MR, "one"),
            linked((1, 0), (1, 2), MR, "two"),
        ]
    );
}

#[test]
fn a_link_in_the_scrollback_is_found_on_its_negative_line() {
    let mut output = format!("see {}", osc8(MR, "MR !222"));
    for line in 1..10 {
        output.push_str(&format!("\r\nline {line}"));
    }
    let mut term = terminal(40, 3, &output);
    assert_eq!(term.history_size(), 7);
    let found = linked((-7, 4), (-7, 10), MR, "MR !222");
    assert_eq!(all(&term), std::slice::from_ref(&found));
    assert_eq!(link_at(&term, GridPoint::new(-7, 6)), Some(found.clone()));

    // Where the view stands changes nothing.
    term.scroll_display(7);
    assert_eq!(link_at(&term, GridPoint::new(-7, 6)), Some(found));
}

#[test]
fn a_target_that_is_no_address_on_the_web_makes_no_link() {
    let long = format!("https://example.org/{}", "a".repeat(2100));
    for target in [
        "javascript:alert(1)",
        "file:///etc/passwd",
        "https://user@gitlab.example/g/p",
        "HTTPS://gitlab.example/g/p",
        "https://gitlab.ex\u{430}mple/g/p",
        long.as_str(),
    ] {
        let term = terminal(40, 4, &format!("see {} now", osc8(target, "MR !222")));
        assert_eq!(all(&term), [], "{target}");
        assert_eq!(link_at(&term, GridPoint::new(0, 6)), None, "{target}");
    }
}

#[test]
fn words_that_write_an_address_do_not_open_it_when_the_target_is_no_address() {
    // The text is no link at all: not to the target, not to the words.
    let output = osc8("javascript:alert(1)", "https://example.org/a");
    let term = terminal(40, 4, &output);
    assert_eq!(term.row_text(0), "https://example.org/a");
    assert_eq!(all(&term), []);
    assert_eq!(link_at(&term, GridPoint::new(0, 5)), None);
}

#[test]
fn the_target_goes_before_an_address_in_the_words() {
    let other = "https://evil.example/x";
    let term = terminal(
        60,
        4,
        &format!("see {} now", osc8(other, "https://example.org/a")),
    );
    assert_eq!(
        all(&term),
        [linked((0, 4), (0, 24), other, "https://example.org/a")]
    );
    assert_eq!(
        link_at(&term, GridPoint::new(0, 10)).map(|link| link.address),
        Some(other.to_owned())
    );
}

#[test]
fn a_written_address_that_runs_into_linked_text_is_not_found_by_itself() {
    // "https://plain.example/" and, without a blank, linked "more".
    let output = format!("https://plain.example/{} end", osc8(MR, "more"));
    let term = terminal(60, 4, &output);
    assert_eq!(term.row_text(0), "https://plain.example/more end");
    assert_eq!(all(&term), [linked((0, 22), (0, 25), MR, "more")]);
    assert_eq!(link_at(&term, GridPoint::new(0, 5)), None);
}

#[test]
fn written_addresses_beside_linked_text_are_still_found() {
    let output = format!("{} and https://example.org/a", osc8(MR, "MR !222"));
    let term = terminal(60, 4, &output);
    assert_eq!(
        all(&term),
        [
            linked((0, 0), (0, 6), MR, "MR !222"),
            link((0, 12), (0, 32), "https://example.org/a"),
        ]
    );
}

#[test]
fn two_links_next_to_each_other_with_different_targets_are_two_links() {
    let (a, b) = ("https://a.example/1", "https://b.example/2");
    let output = format!("\x1b]8;;{a}\x1b\\one\x1b]8;;{b}\x1b\\two\x1b]8;;\x1b\\");
    let term = terminal(40, 4, &output);
    assert_eq!(term.row_text(0), "onetwo");
    assert_eq!(
        all(&term),
        [
            linked((0, 0), (0, 2), a, "one"),
            linked((0, 3), (0, 5), b, "two"),
        ]
    );
}

#[test]
fn the_same_target_with_plain_text_between_is_two_links() {
    for parameters in ["", "id=same"] {
        let open = format!("\x1b]8;{parameters};{MR}\x1b\\");
        let output = format!("{open}one\x1b]8;;\x1b\\ and {open}two\x1b]8;;\x1b\\");
        let term = terminal(40, 4, &output);
        assert_eq!(
            all(&term),
            [
                linked((0, 0), (0, 2), MR, "one"),
                linked((0, 8), (0, 10), MR, "two"),
            ],
            "{parameters:?}"
        );
        assert_eq!(link_at(&term, GridPoint::new(0, 5)), None);
    }
}

#[test]
fn text_written_over_linked_cells_is_no_longer_linked() {
    let mut term = terminal(40, 4, &format!("see {} now", osc8(MR, "MR !222")));
    // The program writes plain text over the last three cells of the words.
    term.feed(b"\x1b[1;9Hxyz");
    assert_eq!(term.row_text(0), "see MR !xyz now");
    assert_eq!(all(&term), [linked((0, 4), (0, 7), MR, "MR !")]);
}
