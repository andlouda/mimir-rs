//! Very small grids. alacritty_terminal 0.26.0 does not survive a grid that
//! is one column wide: a wide character fed into it panics, and resizing a
//! grid that holds wide characters down to one column allocates memory
//! without end (14 GB within three minutes on the development machine, until
//! the kernel killed the process). `Terminal` therefore never makes a grid
//! narrower than two columns.
//!
//! These tests must stay safe if that guard is ever lost: none of them
//! resizes a grid with wide characters before it has checked the width.

use mimir_term::Terminal;

#[test]
fn a_grid_is_at_least_two_columns_wide_and_one_row_high() {
    let term = Terminal::new(1, 5, 100);
    assert_eq!((term.columns(), term.screen_lines()), (2, 5));
    let term = Terminal::new(0, 0, 100);
    assert_eq!((term.columns(), term.screen_lines()), (2, 1));
}

#[test]
fn resizing_stops_at_two_columns() {
    let mut term = Terminal::new(10, 5, 100);
    term.feed(b"plain text");
    term.resize(1, 5);
    assert_eq!((term.columns(), term.screen_lines()), (2, 5));
    term.resize(0, 0);
    assert_eq!((term.columns(), term.screen_lines()), (2, 1));
    term.resize(10, 5);
    assert_eq!(term.all_text(), "plain text");
}

#[test]
fn wide_characters_survive_the_narrowest_grid() {
    let mut term = Terminal::new(1, 5, 100);
    // Checked first, so that a lost guard fails here and not in the feed.
    assert_eq!(term.columns(), 2);
    term.feed("a日本b".as_bytes());
    assert_eq!(term.all_text(), "a日本b");

    let mut term = Terminal::new(10, 5, 100);
    term.feed("a日本b".as_bytes());
    for columns in [3, 2, 1] {
        // A probe without wide characters tells whether the guard holds.
        let mut probe = Terminal::new(10, 5, 100);
        probe.resize(columns, 5);
        assert!(probe.columns() >= 2);
        term.resize(columns, 5);
        assert_eq!(term.all_text(), "a日本b", "at {columns} columns");
    }
    term.resize(10, 5);
    assert_eq!(term.all_text(), "a日本b");
}

#[test]
fn the_grid_has_an_upper_size_limit() {
    // Every cell takes memory, in the scrollback too. A size from a broken
    // or hostile client must not be able to take all of it.
    let mut term = Terminal::new(5_000, 5_000, 0);
    assert_eq!((term.columns(), term.screen_lines()), (1_000, 500));

    term.resize(80, 24);
    term.resize(usize::MAX, usize::MAX);
    assert_eq!((term.columns(), term.screen_lines()), (1_000, 500));
    assert_eq!(
        (mimir_term::MAX_COLUMNS, mimir_term::MAX_SCREEN_LINES),
        (1_000, 500)
    );
}
