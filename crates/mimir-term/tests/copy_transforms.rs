//! The two transformations of copied text (docs/SPEC.md, "Kopieren"):
//! "Als eine Zeile kopieren" for text that a program wrapped by itself, and
//! copying without the frame of an agent's box. Both take text as
//! `Terminal::text_between` returns it and know nothing of the grid.

use mimir_term::{as_one_line, without_box_frame, Terminal};

#[test]
fn one_line_of_nothing_is_nothing() {
    assert_eq!(as_one_line(""), "");
    assert_eq!(as_one_line("  \n\n\t\n   "), "");
}

#[test]
fn a_single_line_loses_only_the_blanks_around_it() {
    assert_eq!(as_one_line("  ls  -l \n"), "ls  -l");
}

#[test]
fn a_url_cut_inside_a_word_is_joined_without_a_space() {
    let wrapped = "https://example.org/a/path/that/the/prog\nram/cut/at/the?width=of&the=box";
    assert_eq!(
        as_one_line(wrapped),
        "https://example.org/a/path/that/the/program/cut/at/the?width=of&the=box"
    );
}

#[test]
fn the_indentation_of_the_lines_that_follow_goes() {
    let wrapped = "  /srv/work/mimir/crates/mimir-term/\n      src/terminal.rs\n";
    assert_eq!(
        as_one_line(wrapped),
        "/srv/work/mimir/crates/mimir-term/src/terminal.rs"
    );
}

#[test]
fn a_command_wrapped_between_words_is_joined_with_one_space() {
    let wrapped = "cargo test --workspace --jobs 3\n  --no-fail-fast";
    assert_eq!(
        as_one_line(wrapped),
        "cargo test --workspace --jobs 3 --no-fail-fast"
    );
}

#[test]
fn blanks_around_a_line_break_do_not_add_up() {
    let wrapped = "echo one   \n     two\t\n\tthree";
    assert_eq!(as_one_line(wrapped), "echo one two three");
}

#[test]
fn spaces_inside_a_line_are_kept() {
    let wrapped = "printf '%s  %s'\n    one two";
    assert_eq!(as_one_line(wrapped), "printf '%s  %s' one two");
}

#[test]
fn a_backslash_that_continues_a_command_becomes_the_space() {
    let command = "docker run --rm \\\n    --volume /srv:/srv \\\n    debian:12 true";
    assert_eq!(
        as_one_line(command),
        "docker run --rm --volume /srv:/srv debian:12 true"
    );
}

#[test]
fn words_continued_with_backslashes_are_a_command_and_not_a_url() {
    let command = "curl\\\n--silent\\\nhttps://example.org";
    assert_eq!(as_one_line(command), "curl --silent https://example.org");
}

#[test]
fn a_backslash_on_the_last_line_stays() {
    // No line follows that it could continue.
    assert_eq!(as_one_line("echo one \\\n  two \\"), "echo one two \\");
    assert_eq!(as_one_line("C:\\Users\\"), "C:\\Users\\");
}

#[test]
fn an_escaped_backslash_at_the_end_of_a_line_continues_nothing() {
    // Two backslashes are one that the shell takes as text.
    assert_eq!(as_one_line("echo a\\\\\nb"), "echo a\\\\ b");
    // Three are that one and a continuation.
    assert_eq!(as_one_line("echo a\\\\\\\nb"), "echo a\\\\ b");
}

#[test]
fn blank_lines_go_wherever_they_are() {
    let text = "\n\n  ls -l\n\n   \n  /tmp\n\n";
    assert_eq!(as_one_line(text), "ls -l /tmp");
}

#[test]
fn windows_line_breaks_are_line_breaks() {
    assert_eq!(as_one_line("ls -l\r\n  /tmp\r\n"), "ls -l /tmp");
}

#[test]
fn text_outside_ascii_is_joined_the_same_way() {
    let command = "grep 'Größe' \\\n    Übersicht.txt";
    assert_eq!(as_one_line(command), "grep 'Größe' Übersicht.txt");
    let url = "https://example.org/日本\n  語/ページ";
    assert_eq!(as_one_line(url), "https://example.org/日本語/ページ");
}

const PROMPT_BOX: &str = "\
╭──────────────────────────────╮
│ > fix the failing test       │
│   and run it again           │
╰──────────────────────────────╯";

#[test]
fn a_box_loses_its_borders_and_its_sides() {
    assert_eq!(
        without_box_frame(PROMPT_BOX),
        "> fix the failing test\n  and run it again"
    );
}

#[test]
fn a_box_on_the_screen_is_copied_without_its_frame() {
    let mut term = Terminal::new(40, 8, 100);
    term.feed(PROMPT_BOX.replace('\n', "\r\n").as_bytes());
    assert_eq!(term.all_text(), PROMPT_BOX);
    assert_eq!(
        without_box_frame(&term.all_text()),
        "> fix the failing test\n  and run it again"
    );
}

#[test]
fn indentation_and_blank_lines_inside_a_box_survive() {
    let boxed = "\
╭──────────────────────────╮
│ fn main() {              │
│     println!(\"hello\");   │
│                          │
│ }                        │
╰──────────────────────────╯";
    assert_eq!(
        without_box_frame(boxed),
        "fn main() {\n    println!(\"hello\");\n\n}"
    );
}

#[test]
fn heavy_double_and_dashed_frames_are_frames_too() {
    let boxes = [
        ("┏━━━━━┓\n┃ one ┃\n┗━━━━━┛", "one"),
        ("╔═════╗\n║ two ║\n╚═════╝", "two"),
        ("┌╌╌╌╌╌┐\n╎ six ╎\n└╌╌╌╌╌┘", "six"),
        ("┌┄┄┄┄┄┐\n┆ ten ┆\n└┄┄┄┄┄┘", "ten"),
    ];
    for (boxed, content) in boxes {
        assert_eq!(without_box_frame(boxed), content);
    }
}

#[test]
fn a_border_with_a_title_goes_with_its_title() {
    let boxed = "\
╭─── Claude Code ─────────────╮
│ Welcome back!               │
╰──────────── esc to close ───╯";
    assert_eq!(without_box_frame(boxed), "Welcome back!");

    // The title may begin right at the corner.
    let boxed = "┌Title─────┐\n│ text     │\n└──────────┘";
    assert_eq!(without_box_frame(boxed), "text");
}

#[test]
fn a_line_between_corners_without_any_border_is_no_border() {
    let text = "┌ note ┐\n┌┐";
    assert_eq!(without_box_frame(text), text);
}

#[test]
fn a_line_that_divides_a_box_goes_too() {
    let boxed = "\
┌──────────┐
│ question │
├──────────┤
│ answer   │
└──────────┘";
    assert_eq!(without_box_frame(boxed), "question\nanswer");
}

#[test]
fn text_around_a_box_stays_and_gets_no_blank_line() {
    let text = "before\n╭─────╮\n│ in  │\n╰─────╯\nafter\n";
    assert_eq!(without_box_frame(text), "before\nin\nafter\n");
}

#[test]
fn a_box_of_borders_only_leaves_nothing() {
    assert_eq!(without_box_frame("╭──────╮\n╰──────╯"), "");
    // A border alone is no box: it stays (byte-equal goes first).
    assert_eq!(without_box_frame("┌─┐"), "┌─┐");
}

#[test]
fn a_box_that_is_indented_keeps_the_indentation_for_its_content() {
    let boxed = "  ╭──────╮\n  │ text │\n  │      │\n  ╰──────╯";
    // An empty line of the box becomes an empty line, without blanks.
    assert_eq!(without_box_frame(boxed), "  text\n");
}

#[test]
fn blanks_behind_the_right_side_go_with_it() {
    let boxed = "╭──────╮\n│ text │  \n│ more │\t\n╰──────╯";
    assert_eq!(without_box_frame(boxed), "text\nmore");
}

#[test]
fn content_may_hold_the_other_characters_of_a_frame() {
    let boxed = "╭────────────╮\n│ ────────── │\n│ ├── src    │\n│ └── docs   │\n╰────────────╯";
    let content = "──────────\n├── src\n└── docs";
    assert_eq!(without_box_frame(boxed), content);
}

#[test]
fn text_outside_ascii_inside_a_box() {
    let boxed = "╭──────────────╮\n│ Größe: 日本語 │\n╰──────────────╯";
    assert_eq!(without_box_frame(boxed), "Größe: 日本語");
}

#[test]
fn text_without_frames_stays_as_it_is() {
    for text in ["", "one line", "two\nlines\n", "  in\n\n\nout  \n", "\n"] {
        assert_eq!(without_box_frame(text), text);
    }
}

#[test]
fn the_output_of_tree_stays_as_it_is() {
    let tree = "\
.
├── Cargo.toml
├── crates
│   ├── mimir-core
│   │   └── src
│   └── mimir-term
└── docs";
    assert_eq!(without_box_frame(tree), tree);
}

#[test]
fn a_table_with_bars_between_its_columns_stays_as_it_is() {
    let table = " id │ name\n────┼───────\n  1 │ Ada\n  2 │ Grace";
    assert_eq!(without_box_frame(table), table);
}

#[test]
fn a_table_with_a_frame_of_its_own_stays_as_it_is() {
    // Its rows have bars between the sides and its borders have joints:
    // that is a table and not the box of an agent.
    let table = "\
┌────┬───────┐
│ id │ name  │
├────┼───────┤
│  1 │ Ada   │
└────┴───────┘";
    assert_eq!(without_box_frame(table), table);
}

#[test]
fn boxes_side_by_side_in_a_drawing_stay_as_they_are() {
    let drawing = "\
┌────────┐     ┌────────┐
│ client │────▶│ server │
└────────┘     └────────┘";
    assert_eq!(without_box_frame(drawing), drawing);
}

#[test]
fn a_bar_on_one_side_only_is_no_box() {
    // Some agents mark a message with a bar on its left.
    let message = "┃\n┃  Run the tests again?\n┃";
    assert_eq!(without_box_frame(message), message);
    for line in ["│", "text │", "│ text", "  │"] {
        assert_eq!(without_box_frame(line), line);
    }
}

#[test]
fn a_rule_without_corners_stays() {
    let prompt = "────────────\n> fix it\n────────────";
    assert_eq!(without_box_frame(prompt), prompt);
}

#[test]
fn a_line_with_a_bar_between_the_sides_stays_as_it_is() {
    // It looks like the row of a table. The price: a box with such a line
    // in it is no whole box, and all of it keeps its frame.
    let boxed = "\
╭─────────────────╮
│ src             │
│ │   └── lib.rs  │
╰─────────────────╯";
    assert_eq!(without_box_frame(boxed), boxed);
}

#[test]
fn lines_selected_from_inside_a_box_stay_as_they_are() {
    // The selection began below the top border and ended above the bottom.
    // Without the borders nothing says that this is a box, and a copy
    // never changes a line that may be a line of the source.
    let selected = "│ first line   │\n│ second line  │";
    assert_eq!(without_box_frame(selected), selected);
}

#[test]
fn a_selection_from_the_middle_of_a_line_to_the_middle_of_another() {
    // The first line lost its left side to the selection and the last line
    // its right side. A line with one side cannot be told from other text
    // (the output of tree begins with a bar), so both keep what they have.
    let selected = "line one   │\n│ line two   │\n│ line th";
    assert_eq!(without_box_frame(selected), selected);
}

#[test]
fn a_border_that_is_selected_in_part_stays() {
    // Without both of its ends it cannot be told from a drawn line.
    let selected = "──────╮\n│ text │\n╰───";
    assert_eq!(without_box_frame(selected), selected);
}

#[test]
fn five_thousand_lines_with_a_bar_in_the_middle_stay_byte_identical() {
    // The lines of acceptance test 2 (tests/copy_rules.rs).
    let lines: Vec<String> = (0..5000)
        .map(|i| format!("{i:05} | äöü ✓ → │ {}", "x".repeat(10 + (i * 7) % 150)))
        .collect();
    let source = lines.join("\n");
    assert_eq!(without_box_frame(&source).as_bytes(), source.as_bytes());
}

#[test]
fn a_wrapped_command_in_a_box_becomes_one_line() {
    let boxed = "\
╭──────────────────────────────╮
│ cargo test --workspace       │
│   --no-fail-fast             │
╰──────────────────────────────╯";
    assert_eq!(
        as_one_line(&without_box_frame(boxed)),
        "cargo test --workspace --no-fail-fast"
    );
}

/// Decided on 25 December 2026: "byte-gleich" of acceptance test 2 goes
/// before the removal of frames. A copy never loses a line of its source:
/// a line of some output that looks like the border of a box, or stands
/// between two bars, is a line like any other unless the selection holds
/// a whole box.
///
/// Fails if `without_box_frame` judges every line by itself.
#[test]
fn lines_of_a_source_that_look_like_a_frame_are_never_lost() {
    let source = "\
values:
┌──────────┐
total: 3
│ a │
└──────────┘
│ b │
╰── end ───╯ of the list";
    assert_eq!(without_box_frame(source), source);

    // Five thousand lines of a file with such lines among them.
    let lines: Vec<String> = (0..5000)
        .map(|i| match i % 3 {
            0 => format!("┌{}┐", "─".repeat(3 + i % 40)),
            1 => format!("│ row {i} │"),
            _ => format!("row {i}"),
        })
        .collect();
    let source = lines.join("\n");
    assert_eq!(without_box_frame(&source).as_bytes(), source.as_bytes());
}

#[test]
fn two_boxes_one_below_the_other_both_lose_their_frames() {
    let boxes = "╭───╮\n│ a │\n╰───╯\n╭───╮\n│ b │\n╰───╯\nafter";
    assert_eq!(without_box_frame(boxes), "a\nb\nafter");
}
