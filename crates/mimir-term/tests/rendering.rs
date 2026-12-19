//! What the pane paints: every row as runs of text with one style.

use mimir_term::palette::{BACKGROUND, FOREGROUND};
use mimir_term::{default_color, Rgb, Run, Terminal};

fn runs(output: &str) -> Vec<Run> {
    let mut term = Terminal::new(20, 4, 10);
    term.feed(output.as_bytes());
    term.row_runs(0)
}

fn plain(column: usize, text: &str) -> Run {
    Run {
        column,
        width: text.chars().count(),
        text: text.to_owned(),
        foreground: default_color(FOREGROUND),
        background: None,
        bold: false,
        italic: false,
        underline: false,
        strikethrough: false,
    }
}

#[test]
fn an_empty_row_has_no_runs() {
    assert_eq!(runs(""), []);
}

#[test]
fn plain_text_is_one_run_without_the_blanks_around_it() {
    assert_eq!(runs("hello world"), [plain(0, "hello world")]);
}

#[test]
fn text_further_right_keeps_its_column() {
    assert_eq!(runs("\x1b[1;8Hx"), [plain(7, "x")]);
}

#[test]
fn a_colour_starts_a_new_run() {
    assert_eq!(
        runs("\x1b[31mred\x1b[0m plain"),
        [
            Run {
                foreground: default_color(1),
                ..plain(0, "red")
            },
            plain(4, "plain"),
        ]
    );
}

#[test]
fn the_256_colours_and_true_colour_are_resolved() {
    assert_eq!(
        runs("\x1b[38;5;196ma\x1b[38;2;1;2;3mb"),
        [
            Run {
                foreground: Rgb::from_hex(0xff0000),
                ..plain(0, "a")
            },
            Run {
                foreground: Rgb::from_hex(0x010203),
                ..plain(1, "b")
            },
        ]
    );
}

#[test]
fn a_background_keeps_its_blanks() {
    assert_eq!(
        runs("\x1b[44m  \x1b[0m"),
        [Run {
            background: Some(default_color(4)),
            ..plain(0, "  ")
        }]
    );
}

#[test]
fn inverse_swaps_the_colours() {
    assert_eq!(
        runs("\x1b[7mx"),
        [Run {
            foreground: default_color(BACKGROUND),
            background: Some(default_color(FOREGROUND)),
            ..plain(0, "x")
        }]
    );
}

#[test]
fn attributes_are_part_of_the_style() {
    assert_eq!(
        runs("\x1b[1mb\x1b[0;3mi\x1b[0;4mu\x1b[0;9ms"),
        [
            Run {
                bold: true,
                ..plain(0, "b")
            },
            Run {
                italic: true,
                ..plain(1, "i")
            },
            Run {
                underline: true,
                ..plain(2, "u")
            },
            Run {
                strikethrough: true,
                ..plain(3, "s")
            },
        ]
    );
}

#[test]
fn underlined_blanks_are_kept() {
    assert_eq!(
        runs("\x1b[4m  "),
        [Run {
            underline: true,
            ..plain(0, "  ")
        }]
    );
}

#[test]
fn dim_text_uses_the_dim_colour() {
    let red = default_color(1);
    let dim_red = default_color(260);
    assert_ne!(red, dim_red);

    assert_eq!(
        runs("\x1b[2;31mx"),
        [Run {
            foreground: dim_red,
            ..plain(0, "x")
        }]
    );
}

#[test]
fn hidden_text_is_painted_as_blanks_with_its_background() {
    assert_eq!(runs("\x1b[8msecret"), []);
    assert_eq!(
        runs("\x1b[8;44msecret"),
        [Run {
            background: Some(default_color(4)),
            ..plain(0, "      ")
        }]
    );
}

#[test]
fn a_wide_character_is_its_own_run_two_columns_wide() {
    assert_eq!(
        runs("a日b"),
        [
            plain(0, "a"),
            Run {
                width: 2,
                ..plain(1, "日")
            },
            plain(3, "b"),
        ]
    );
}

#[test]
fn every_other_character_outside_ascii_is_its_own_run() {
    // The font may take such a glyph from another font or join it with its
    // neighbours; on its own it cannot shift the cells after it.
    assert_eq!(
        runs("aäb│"),
        [plain(0, "a"), plain(1, "ä"), plain(2, "b"), plain(3, "│")]
    );
}

#[test]
fn a_combining_character_stays_with_its_base() {
    assert_eq!(
        runs("ae\u{301}b"),
        [
            plain(0, "a"),
            Run {
                width: 1,
                ..plain(1, "e\u{301}")
            },
            plain(2, "b"),
        ]
    );
}

#[test]
fn a_tab_is_painted_as_blanks() {
    assert_eq!(runs("a\tb"), [plain(0, "a       b")]);
}

#[test]
fn rows_of_the_scrollback_can_be_asked_for() {
    let mut term = Terminal::new(20, 2, 10);
    term.feed(b"\x1b[32mfirst\x1b[0m\r\nsecond\r\nthird");

    assert_eq!(
        term.row_runs(-1),
        [Run {
            foreground: default_color(2),
            ..plain(0, "first")
        }]
    );
    assert_eq!(term.row_runs(1), [plain(0, "third")]);
}

#[test]
fn the_cursor_can_be_hidden_by_the_program() {
    let mut term = Terminal::new(20, 2, 10);
    assert!(term.cursor_visible());

    term.feed(b"\x1b[?25l");
    assert!(!term.cursor_visible());

    term.feed(b"\x1b[?25h");
    assert!(term.cursor_visible());
}
