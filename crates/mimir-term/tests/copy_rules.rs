//! Copy rules from docs/SPEC.md, section "Terminal und Copy/Paste", checked on
//! the grid without a window. Tests are named after the acceptance tests.

use mimir_term::{GridPoint, Selection, Terminal};

fn command_of(len: usize) -> String {
    // Deterministic, space-free payload so any inserted character is visible.
    (0..len)
        .map(|i| char::from(b'a' + (i % 26) as u8))
        .collect()
}

fn numbered_lines(count: usize) -> Vec<String> {
    (0..count)
        .map(|i| format!("{i:05} | äöü ✓ → │ {}", "x".repeat(10 + (i * 7) % 150)))
        .collect()
}

#[test]
fn acceptance_1_wrapped_command_line_copies_as_one_line() {
    let mut term = Terminal::new(80, 24, 1000);
    let command = command_of(300);
    term.feed(b"$ ");
    term.feed(command.as_bytes());

    // 302 cells in 80 columns occupy four rows.
    assert_eq!(term.cursor().line, 3);
    let end = GridPoint::new(3, (2 + 300 - 1) % 80);
    let copied = term.text_between(GridPoint::new(0, 2), end);

    assert_eq!(copied, command);
    assert!(!copied.contains('\n'));
}

#[test]
fn acceptance_1_holds_after_the_line_scrolled_into_history() {
    let mut term = Terminal::new(80, 24, 1000);
    let command = command_of(300);
    term.feed(b"$ ");
    term.feed(command.as_bytes());
    term.feed(b"\r\n");
    for i in 0..100 {
        term.feed(format!("out {i}\r\n").as_bytes());
    }

    let all = term.all_text();
    let first = all.lines().next().unwrap();
    assert_eq!(first, format!("$ {command}"));
}

#[test]
fn acceptance_1_holds_after_resize() {
    let mut term = Terminal::new(80, 24, 1000);
    let command = command_of(300);
    term.feed(command.as_bytes());
    term.resize(57, 24);
    assert_eq!(term.all_text(), command);
    term.resize(132, 30);
    assert_eq!(term.all_text(), command);
}

#[test]
fn acceptance_2_five_thousand_lines_by_command_are_byte_identical() {
    let mut term = Terminal::new(80, 24, 10_000);
    let lines = numbered_lines(5000);
    for line in &lines {
        term.feed(line.as_bytes());
        term.feed(b"\r\n");
    }

    let source = lines.join("\n");
    assert_eq!(term.all_text().as_bytes(), source.as_bytes());
}

#[test]
fn acceptance_2_five_thousand_lines_by_dragging_into_history() {
    let mut term = Terminal::new(80, 24, 10_000);
    let lines = numbered_lines(5000);
    for (i, line) in lines.iter().enumerate() {
        term.feed(line.as_bytes());
        if i + 1 < lines.len() {
            term.feed(b"\r\n");
        }
    }

    // Press at the end of the output, then drag above the top edge. The view
    // layer scrolls one row per tick while the pointer stays above the pane
    // and moves the selection head to the first visible cell.
    let cursor = term.cursor();
    let mut selection = Selection::new(cursor);
    while term.display_offset() < term.history_size() {
        term.scroll_display(1);
        selection.set_head(term.viewport_to_grid(0, 0));
    }
    assert_eq!(selection.head().line, -(term.history_size() as i32));

    let (start, end) = selection.range();
    let copied = term.text_between(start, end);
    assert_eq!(copied.as_bytes(), lines.join("\n").as_bytes());
}

#[test]
fn trailing_spaces_are_removed_even_when_written_with_a_background() {
    let mut term = Terminal::new(40, 5, 100);
    // Spaces with a coloured background are real cells for the grid.
    term.feed(b"first\x1b[44m     \x1b[0m\r\nsecond   \r\nthird");
    assert_eq!(term.all_text(), "first\nsecond\nthird");
}

#[test]
fn spaces_at_a_soft_wrap_boundary_are_kept() {
    let mut term = Terminal::new(10, 5, 100);
    term.feed(b"echo 1234 abc");
    // Row 0 is "echo 1234 " and ends in a space that belongs to the text.
    assert_eq!(term.all_text(), "echo 1234 abc");
}

#[test]
fn program_line_breaks_are_kept() {
    let mut term = Terminal::new(20, 5, 100);
    term.feed(b"one\r\n\r\n  two\r\nthree");
    assert_eq!(term.all_text(), "one\n\n  two\nthree");
}

#[test]
fn partial_selection_inside_one_row() {
    let mut term = Terminal::new(20, 5, 100);
    term.feed(b"hello wide world");
    let text = term.text_between(GridPoint::new(0, 6), GridPoint::new(0, 9));
    assert_eq!(text, "wide");
}

#[test]
fn selection_range_is_ordered_regardless_of_drag_direction() {
    let mut selection = Selection::new(GridPoint::new(3, 5));
    selection.set_head(GridPoint::new(-2, 7));
    assert_eq!(
        selection.range(),
        (GridPoint::new(-2, 7), GridPoint::new(3, 5))
    );
    selection.set_head(GridPoint::new(3, 1));
    assert_eq!(
        selection.range(),
        (GridPoint::new(3, 1), GridPoint::new(3, 5))
    );
}

#[test]
fn wide_characters_survive_the_round_trip() {
    let mut term = Terminal::new(10, 5, 100);
    let text = "日本語のテキストです";
    term.feed(text.as_bytes());
    assert_eq!(term.all_text(), text);
}

#[test]
fn viewport_rows_map_into_history_when_scrolled() {
    let mut term = Terminal::new(20, 4, 100);
    for i in 0..10 {
        term.feed(format!("line {i}\r\n").as_bytes());
    }
    assert_eq!(term.viewport_to_grid(0, 3), GridPoint::new(0, 3));
    term.scroll_display(2);
    assert_eq!(term.display_offset(), 2);
    assert_eq!(term.viewport_to_grid(0, 3), GridPoint::new(-2, 3));
    assert_eq!(term.row_text(-2), "line 5");
}

#[test]
fn wide_character_pushed_to_the_next_row_is_copied_once() {
    // Nine columns: the fifth wide character does not fit and wraps early.
    let mut term = Terminal::new(9, 5, 100);
    let text = "日本語のテキストです";
    term.feed(text.as_bytes());
    assert_eq!(term.all_text(), text);
}

/// A wide character that does not fit into the last cell of a row goes to
/// the next row and leaves a padding cell behind. Copying must neither
/// stumble over that cell nor copy anything for it.
#[test]
fn a_wide_character_pushed_to_the_next_row_is_copied_once() {
    let mut term = Terminal::new(5, 4, 100);
    term.feed("abcd日本".as_bytes());

    assert_eq!(term.row_text(0), "abcd");
    assert_eq!(term.row_text(1), "日本");
    assert_eq!(term.all_text(), "abcd日本");
    assert_eq!(
        term.text_between(GridPoint::new(0, 2), GridPoint::new(1, 1)),
        "cd日"
    );
}

/// The same in the first row of the scrollback, where the row above the
/// padding cell does not exist.
#[test]
fn a_padding_cell_in_the_oldest_row_is_copied_as_nothing() {
    let mut term = Terminal::new(5, 2, 100);
    term.feed("abcd日本\r\nx\r\ny\r\nz".as_bytes());
    let top = -(term.history_size() as i32);
    assert!(top < 0);

    assert_eq!(term.row_text(top), "abcd");
    assert_eq!(term.all_text(), "abcd日本\nx\ny\nz");
}
