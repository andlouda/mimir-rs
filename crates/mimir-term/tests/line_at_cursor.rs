//! What the question before Enter is about: the line at the cursor, whole
//! (finding G15 of the first review; measured on 24 December 2026,
//! `docs/PROBE-RESULTS.md`). The screens are as real shells left them.

use mimir_term::{Terminal, CUT_SHORT};

fn screen(columns: usize, bytes: &str) -> Terminal {
    let mut terminal = Terminal::new(columns, 8, 100);
    let _ = terminal.feed(bytes.as_bytes());
    terminal
}

/// dash in tmux whose pane was made narrower: tmux draws the rows itself,
/// and the first carries no mark. The question showed the end of the command
/// alone.
///
/// Each such row stands on a line of its own, as on the screen: whether it
/// goes on is not known, and the judge reads both.
///
/// Fails if `first_row_of` asks for the mark only, or if the rows are put
/// together without a break.
#[test]
fn a_full_row_without_the_mark_belongs_to_the_line() {
    let terminal = screen(10, "ls\r\n$ curl x.y\x1b[3;1H|sh;echo a\x1b[4;1H ok");
    assert_eq!(terminal.line_at_cursor(), "$ curl x.y\n|sh;echo a\n ok");
    // A row that ends before the last column is a line of its own.
    let terminal = screen(10, "$ curl x\r\n$ ls");
    assert_eq!(terminal.line_at_cursor(), "$ ls");
}

/// The rows the terminal broke itself keep the blank at the edge.
#[test]
fn a_blank_at_the_edge_of_a_wrapped_row_stays() {
    let terminal = screen(10, "$ rm -rf  build/x");
    assert_eq!(terminal.line_at_cursor(), "$ rm -rf  build/x");
}

/// Enter behind a continuation prompt runs the lines before it too.
///
/// Fails if the lines above `> ` are not shown, or if it goes on above the
/// line that began the command.
#[test]
fn behind_a_continuation_prompt_the_whole_command_is_shown() {
    let terminal = screen(30, "$ ls\r\n$ for i in 1; do\r\n> rm -rf x\r\n> done");
    assert_eq!(
        terminal.line_at_cursor(),
        "$ for i in 1; do\n> rm -rf x\n> done"
    );
}

/// The input box of a full-screen program is no broken line: its frame
/// stands in the last column of every row.
///
/// Fails if a frame, or anything on the alternate screen, counts as a row
/// that goes on.
#[test]
fn the_frame_of_a_box_and_the_alternate_screen_join_nothing() {
    let boxed = "┌────────┐\r\n│ text   │\r\n│ yes    │\x1b[3;7H";
    let terminal = screen(10, boxed);
    assert_eq!(terminal.line_at_cursor(), "│ yes    │");
    let terminal = screen(10, "\x1b[?1049h\x1b[H0123456789\r\nabc");
    assert_eq!(terminal.line_at_cursor(), "abc");
}

/// Finding M7 of the review of 25 December 2026: the prompt for a further line
/// is there and nothing was typed behind it. Enter runs what stands above.
///
/// Fails if the prompt is looked for in the text of the row, which has no
/// blank at its end.
#[test]
fn an_empty_continuation_prompt_shows_the_command_it_belongs_to() {
    let terminal = screen(30, "$ rm -rf x \\\r\n> ");
    assert_eq!(terminal.line_at_cursor(), "$ rm -rf x \\\n>");
    // Also in the middle, where the way up stopped at it.
    let terminal = screen(30, "$ rm -rf x \\\r\n> \r\n> y");
    assert_eq!(terminal.line_at_cursor(), "$ rm -rf x \\\n>\n> y");
    // A sign that is no prompt is none.
    let terminal = screen(30, "$ ls\r\n>x");
    assert_eq!(terminal.line_at_cursor(), ">x");
}

/// The second half of the finding: a pipe, or a character that also draws
/// boxes, in the last column of a row the terminal did not mark.
///
/// Fails if what stands in the last column alone makes a frame.
#[test]
fn a_pipe_at_the_edge_hides_no_part_of_the_command() {
    for edge in ['|', '│', '█'] {
        let terminal = screen(10, &format!("$ echo xy{edge}\x1b[2;1Hwc"));
        assert_eq!(terminal.line_at_cursor(), format!("$ echo xy{edge}\nwc"));
        // Nor where a row in the middle begins with one as well.
        let rows = format!("$ rm -rf x\x1b[2;1H{edge}cccccccc{edge}\x1b[3;1Hwc");
        let terminal = screen(10, &rows);
        assert_eq!(
            terminal.line_at_cursor(),
            format!("$ rm -rf x\n{edge}cccccccc{edge}\nwc")
        );
    }
}

/// Bounded, whatever a program draws: a host cannot have the whole history
/// put into the question.
#[test]
fn it_goes_back_no_further_than_it_says() {
    let mut text = String::new();
    for _ in 0..90 {
        text.push_str("0123456789\x1b[0m\r\n");
    }
    text.push('x');
    let terminal = screen(10, &text);
    let line = terminal.line_at_cursor();
    assert!(line.len() <= 51 * (10 + 1) + 1);
    assert!(line.starts_with(CUT_SHORT), "and it says that it stopped");
}

/// Finding M8 of the review of 25 December 2026: the bound held for one group
/// of rows, and a continuation prompt in between began the next one.
///
/// Fails if the rows are counted per line and not for all of them, or if what
/// was left out is not said.
#[test]
fn all_the_lines_together_have_one_bound() {
    let mut text = String::from("$ first\r\n");
    for _ in 0..40 {
        text.push_str("> 34567890");
        text.push_str(&"\r\n0123456789".repeat(20));
        text.push_str("\r\n");
    }
    text.push_str("> x");
    let mut terminal = Terminal::new(10, 8, 2_000);
    let _ = terminal.feed(text.as_bytes());
    let line = terminal.line_at_cursor();
    assert!(line.lines().count() <= 200, "{}", line.lines().count());
    assert!(line.starts_with(CUT_SHORT) && line.ends_with("> x"));

    // Rows the terminal marked itself count as well.
    let mut terminal = Terminal::new(10, 8, 2_000);
    let _ = terminal.feed("0123456789".repeat(1_000).as_bytes());
    let line = terminal.line_at_cursor();
    assert!(line.len() <= 200 * 10 + 1, "{}", line.len());
    assert!(line.starts_with(CUT_SHORT));

    // And bytes: few rows, each of them long.
    let mut terminal = Terminal::new(1_000, 8, 100);
    let row = "a".repeat(1_000) + "\r\n";
    let _ = terminal.feed(row.repeat(30).as_bytes());
    let _ = terminal.feed(b"x");
    let line = terminal.line_at_cursor();
    assert!(line.len() <= (16 << 10) + 1 && line.starts_with(CUT_SHORT));

    // A command that is there whole carries no mark.
    let terminal = screen(10, "$ echo\r\n> ab");
    assert_eq!(terminal.line_at_cursor(), "$ echo\n> ab");
}

/// Finding M7.1 of the review of the fixes of 25 December 2026: a row of a
/// command that begins and ends with a character of a box, over the end of the
/// command that only begins with one.
///
/// Fails if the row below need not end with one to make a frame.
#[test]
fn a_row_that_only_begins_like_a_box_closes_none() {
    let terminal = screen(10, "$ echo abc\x1b[2;1H│cccccccc│\x1b[3;1H│z");
    assert_eq!(terminal.line_at_cursor(), "$ echo abc\n│cccccccc│\n│z");
}

/// Findings M8.1 and M8.2: rows of one letter and blanks the terminal broke
/// itself, and one row whose cell holds any number of combining characters.
/// Both are beyond the bound, and both say so.
///
/// Fails if the bytes are counted from rows without their blanks, or if the row
/// of the cursor never counts as too long.
#[test]
fn blanks_and_combining_characters_count_as_bytes() {
    let mut terminal = Terminal::new(1_000, 8, 100);
    let row = format!("a{}", " ".repeat(999));
    let _ = terminal.feed(row.repeat(20).as_bytes());
    let _ = terminal.feed(b"x");
    let line = terminal.line_at_cursor();
    assert!(line.len() <= (16 << 10) + 1, "{}", line.len());
    assert!(line.starts_with(CUT_SHORT) && line.ends_with('x'));

    let mut terminal = Terminal::new(20, 8, 100);
    let _ = terminal.feed(b"$ first\r\n> a");
    let _ = terminal.feed("\u{301}".repeat(9_000).as_bytes());
    let _ = terminal.feed(b" id_rsa");
    let line = terminal.line_at_cursor();
    assert!(line.starts_with(CUT_SHORT), "it says that not all is there");
    assert!(line.ends_with(" id_rsa"), "and what is there stays");
    assert!(!line.contains("first"));
}

/// What a program conceals in the line stands in it all the same: Enter runs
/// it, and the core judges the command by this line. Also at the edge of a row
/// that carries no mark, and behind a continuation prompt.
///
/// Fails if `joined`, `row_bytes` or `drawn_at` in `src/terminal.rs` reads
/// what is to be seen (`text_between`) in the place of what is there
/// (`raw_text_between`).
#[test]
fn concealed_text_stands_in_the_line() {
    let terminal = screen(30, "$ ls \x1b[8mrm -rf x\x1b[0m");
    assert_eq!(terminal.line_at_cursor(), "$ ls rm -rf x");
    let terminal = screen(10, "$ echo ab\x1b[8mc\x1b[0m\x1b[2;1Hde");
    assert_eq!(terminal.line_at_cursor(), "$ echo abc\nde");
    let terminal = screen(30, "$ a; \x1b[8mrm x\x1b[0m\r\n> b");
    assert_eq!(terminal.line_at_cursor(), "$ a; rm x\n> b");
}

/// A frame of a box ends a line only where the user sees one.
///
/// Fails if `frame_begins` takes a concealed character for a frame, or passes
/// over a concealed one before it.
#[test]
fn a_concealed_frame_closes_no_box() {
    let seen = screen(10, "│cccccccc│\x1b[2;1H│bbbbbbbb│");
    assert_eq!(seen.line_at_cursor(), "│bbbbbbbb│");
    let concealed = "\x1b[8m│\x1b[0m";
    let terminal = screen(
        10,
        &format!("{concealed}cccccccc│\x1b[2;1H{concealed}bbbbbbbb│"),
    );
    assert_eq!(terminal.line_at_cursor(), "│cccccccc│\n│bbbbbbbb│");
    let before = "\x1b[8mx\x1b[0m│";
    let terminal = screen(
        10,
        &format!("{before}ccccccc│\x1b[2;1H{before}bbbbbbb│"),
    );
    assert_eq!(terminal.line_at_cursor(), "x│ccccccc│\nx│bbbbbbb│");
}

/// A cell keeps eight combining characters and drops the rest
/// (`mimir_term::limits::MAX_MARKS`): one that is full may stand for more than
/// it holds, and the line says that not all was read. One less is whole.
///
/// Fails if `LineRoom::takes` does not ask `may_lack_marks`.
#[test]
fn a_cell_full_of_combining_characters_says_that_more_may_have_been_there() {
    let most = mimir_term::limits::MAX_MARKS;
    let line = |marks: usize| {
        let text = format!("$ a{} b", "\u{301}".repeat(marks));
        screen(30, &text).line_at_cursor()
    };
    assert!(!line(most - 1).starts_with(CUT_SHORT));
    assert!(line(most).starts_with(CUT_SHORT));
    assert!(line(most + 1).starts_with(CUT_SHORT));
}
