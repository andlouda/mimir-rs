//! Lines with lasting row numbers, for reading a pane in pieces
//! (`docs/SPEC.md`, "Begrenztes Lesen mit `read_pane`").

use mimir_term::Terminal;

fn texts(term: &Terminal, first: i32) -> Vec<String> {
    term.numbered_lines(first)
        .into_iter()
        .map(|line| line.text)
        .collect()
}

#[test]
fn the_lines_joined_are_the_text_of_the_whole_terminal() {
    let mut term = Terminal::new(20, 5, 100);
    let long = "w".repeat(45);
    term.feed(format!("one\r\n{long}\r\n\r\nthree  \r\nfour\r\nfive\r\n$ ").as_bytes());

    let top = -(term.history_size() as i32);
    let lines = term.numbered_lines(top);

    assert_eq!(texts(&term, top).join("\n"), term.all_text());
    assert_eq!(
        texts(&term, top),
        ["one", long.as_str(), "", "three", "four", "five", "$"]
    );
    // The long line takes three rows of 20 columns and one number.
    assert_eq!((lines[1].row, lines[1].rows), (1, 3));
    assert_eq!(lines[2].row, 4);
}

#[test]
fn a_row_keeps_its_number_while_it_scrolls_and_old_rows_leave() {
    let mut term = Terminal::new(20, 4, 10);
    term.feed(b"first\r\n");
    let numbered = |term: &Terminal, text: &str| {
        let top = -(term.history_size() as i32);
        term.numbered_lines(top)
            .into_iter()
            .find(|line| line.text == text)
            .map(|line| line.row)
    };
    assert_eq!(numbered(&term, "first"), Some(0));
    assert_eq!(term.oldest_row(), 0);

    for index in 0..8 {
        term.feed(format!("line {index}\r\n").as_bytes());
    }
    assert_eq!(numbered(&term, "first"), Some(0));
    assert_eq!(numbered(&term, "line 7"), Some(8));

    for index in 8..40 {
        term.feed(format!("line {index}\r\n").as_bytes());
    }
    // Only ten rows of history are kept: the first rows are gone, and the
    // ones still there have the numbers they had.
    assert_eq!(numbered(&term, "first"), None);
    assert!(term.oldest_row() > 0);
    assert_eq!(numbered(&term, "line 39"), Some(40));
    let top = -(term.history_size() as i32);
    assert_eq!(term.numbered_lines(top)[0].row, term.oldest_row());
}

#[test]
fn the_screen_starts_at_the_line_of_its_top_row() {
    let mut term = Terminal::new(10, 3, 100);
    term.feed(b"a\r\nb\r\nc\r\nd\r\n$ ");
    // Rows a and b are in the scrollback; c, d and the prompt on screen.
    assert_eq!(term.screen_line_start(), 2);
    assert_eq!(term.number_of(0), 2);
    assert_eq!(texts(&term, 0), ["c", "d", "$"]);

    // A line that wraps over the top of the screen starts above it.
    term.feed(format!("{}\r\n$ ", "x".repeat(25)).as_bytes());
    let start = term.screen_line_start();
    assert!(start < term.number_of(0), "{start}");
}

#[test]
fn the_rows_get_new_numbers_only_when_they_are_rearranged_or_cleared() {
    let mut term = Terminal::new(20, 5, 100);
    term.feed(b"one\r\ntwo\r\n");
    let at_start = term.numbering();

    term.feed(b"three\r\n");
    term.resize(20, 8);
    assert_eq!(term.numbering(), at_start, "a new height keeps the numbers");

    term.resize(30, 8);
    let after_width = term.numbering();
    assert_ne!(after_width, at_start, "a new width rearranges the rows");

    term.feed(b"\x1b[3J");
    assert_ne!(term.numbering(), after_width, "a cleared scrollback");
}
