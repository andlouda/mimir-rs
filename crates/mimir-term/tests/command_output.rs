//! "Ausgabe des letzten Befehls kopieren" (docs/SPEC.md): the terminal
//! remembers where the user pressed Enter and gives back what the program
//! wrote after that, however far it has scrolled since.

use mimir_term::{CommandOutput, Terminal};

fn complete(text: &str) -> Option<CommandOutput> {
    Some(CommandOutput {
        text: text.to_owned(),
        complete: true,
        blanked: 0,
    })
}

/// Types a command at a prompt, presses Enter and lets the program write.
fn run(term: &mut Terminal, command: &str, output: &str) {
    term.feed(format!("$ {command}").as_bytes());
    term.mark_command_submitted();
    term.feed(format!("\r\n{output}").as_bytes());
}

fn numbered(count: usize) -> Vec<String> {
    (0..count)
        .map(|index| format!("{index:05} | äöü ✓ {}", "x".repeat(5 + (index * 7) % 90)))
        .collect()
}

#[test]
fn without_a_command_there_is_no_output() {
    let mut term = Terminal::new(80, 24, 1000);
    assert_eq!(term.last_command_output(), None);

    term.feed(b"just some text\r\n$ ");
    assert_eq!(term.last_command_output(), None);
}

#[test]
fn the_output_is_what_came_between_enter_and_the_next_prompt() {
    let mut term = Terminal::new(80, 24, 1000);

    run(&mut term, "ls", "one\r\ntwo\r\n$ ");

    assert_eq!(term.last_command_output(), complete("one\ntwo"));
}

#[test]
fn a_command_line_that_wraps_is_not_part_of_its_output() {
    let mut term = Terminal::new(20, 10, 1000);
    let command = "c".repeat(50);

    run(&mut term, &command, "out\r\n$ ");

    assert_eq!(term.last_command_output(), complete("out"));
}

#[test]
fn enter_with_the_cursor_inside_a_wrapped_command_line_counts_the_same() {
    let mut term = Terminal::new(20, 10, 1000);
    term.feed(format!("$ {}", "c".repeat(50)).as_bytes());
    // The user moved the cursor to the start of the line before Enter.
    term.feed(b"\x1b[1;3H");
    term.mark_command_submitted();
    // The shell goes to the end of the line and starts the output.
    term.feed(b"\x1b[3;13H\r\nout\r\n$ ");

    assert_eq!(term.last_command_output(), complete("out"));
}

#[test]
fn output_far_longer_than_the_screen_is_complete() {
    let mut term = Terminal::new(80, 24, 10_000);
    let lines = numbered(5000);

    run(
        &mut term,
        "cat lines.txt",
        &format!("{}\r\n$ ", lines.join("\r\n")),
    );

    assert_eq!(term.last_command_output(), complete(&lines.join("\n")));
}

#[test]
fn the_place_of_enter_is_kept_while_old_rows_leave_a_full_scrollback() {
    let mut term = Terminal::new(80, 24, 200);
    // The scrollback is full before the command starts.
    term.feed(format!("{}\r\n", numbered(1000).join("\r\n")).as_bytes());
    assert_eq!(term.history_size(), 200);
    let lines = numbered(150);

    run(&mut term, "cat", &format!("{}\r\n$ ", lines.join("\r\n")));

    assert_eq!(term.history_size(), 200);
    assert_eq!(term.last_command_output(), complete(&lines.join("\n")));
}

#[test]
fn output_whose_start_left_the_scrollback_is_given_as_incomplete() {
    let mut term = Terminal::new(80, 24, 100);
    let lines = numbered(1000);

    run(&mut term, "cat", &format!("{}\r\n$ ", lines.join("\r\n")));

    let output = term.last_command_output().expect("the end is still there");
    assert!(!output.complete);
    assert!(
        output.text.ends_with(&lines[999]),
        "it ends with the last line"
    );
    // What is given is whole lines from somewhere in the middle on.
    let kept: Vec<&str> = output.text.split('\n').collect();
    assert_eq!(kept, lines[1000 - kept.len()..]);
    assert!(kept.len() > 50 && kept.len() < 1000, "{} lines", kept.len());
}

#[test]
fn enter_on_an_empty_prompt_does_not_hide_the_output_before_it() {
    let mut term = Terminal::new(80, 24, 1000);
    run(&mut term, "ls", "one\r\ntwo\r\n");

    // Two times Enter without a command: the shell only prints new prompts.
    run(&mut term, "", "");
    run(&mut term, "", "$ ");

    assert_eq!(term.last_command_output(), complete("one\ntwo"));
}

#[test]
fn the_newest_command_with_output_counts() {
    let mut term = Terminal::new(80, 24, 1000);
    run(&mut term, "first", "old\r\n");

    run(&mut term, "second", "new\r\n$ ");

    assert_eq!(term.last_command_output(), complete("new"));
}

#[test]
fn a_command_that_still_runs_gives_the_lines_it_finished() {
    let mut term = Terminal::new(80, 24, 1000);

    run(&mut term, "make", "step 1\r\nstep 2\r\nstep 3 is not do");

    // The line the cursor is on may still change; it is left out.
    assert_eq!(term.last_command_output(), complete("step 1\nstep 2"));
}

#[test]
fn a_new_width_keeps_the_output() {
    let mut term = Terminal::new(80, 24, 1000);
    let lines = numbered(300);
    run(&mut term, "cat", &format!("{}\r\n$ ", lines.join("\r\n")));

    for columns in [40, 23, 120, 80] {
        term.resize(columns, 24);
        assert_eq!(
            term.last_command_output(),
            complete(&lines.join("\n")),
            "at {columns} columns"
        );
    }
}

#[test]
fn a_new_height_keeps_the_output() {
    let mut term = Terminal::new(80, 24, 1000);
    let lines = numbered(100);
    run(&mut term, "cat", &format!("{}\r\n$ ", lines.join("\r\n")));

    for rows in [10, 50, 3, 24] {
        term.resize(80, rows);
        assert_eq!(
            term.last_command_output(),
            complete(&lines.join("\n")),
            "at {rows} rows"
        );
    }
}

#[test]
fn clearing_screen_and_scrollback_forgets_the_commands() {
    let mut term = Terminal::new(80, 24, 1000);
    run(&mut term, "ls", "one\r\ntwo\r\n$ ");

    // What `clear` sends: home, erase the screen, erase the scrollback.
    term.feed(b"\x1b[H\x1b[2J\x1b[3J$ ");

    assert_eq!(term.last_command_output(), None);
}

#[test]
fn a_program_on_the_alternate_screen_leaves_the_output_alone() {
    let mut term = Terminal::new(80, 24, 1000);
    run(&mut term, "ls", "one\r\ntwo\r\n$ ");

    // An editor: switches screens, draws, scrolls, comes back.
    term.feed(b"\x1b[?1049h\x1b[2J");
    for row in 0..100 {
        term.feed(format!("editor row {row}\r\n").as_bytes());
    }
    // Enter inside the editor is not the start of a command's output.
    term.mark_command_submitted();
    term.feed(b"\r\nmore editor\x1b[?1049l");

    assert_eq!(term.last_command_output(), complete("one\ntwo"));
}

#[test]
fn the_scrollback_never_holds_more_rows_than_asked_for() {
    let mut term = Terminal::new(80, 24, 100);
    run(&mut term, "x", "");

    // Scroll-up commands push whole screens of blank rows into the
    // scrollback, 24 rows for 5 bytes.
    let flood = "\x1b[24S".repeat(20_000);
    for chunk in flood.as_bytes().chunks(8192) {
        term.feed(chunk);
        assert!(term.history_size() <= 100, "{} rows", term.history_size());
    }
    term.feed(b"$ ");

    // Whether the place of Enter survived such a flood or not, nothing
    // wrong may come back.
    if let Some(output) = term.last_command_output() {
        assert!(output.text.trim().is_empty(), "{:?}", output.text);
    }
}

/// What `clear` sends: home, erase the screen, erase the scrollback.
const CLEAR: &str = "\x1b[H\x1b[2J\x1b[3J";

#[test]
fn a_command_that_clears_first_gives_what_it_wrote_after_the_clearing() {
    for rows_before in [0, 3, 500] {
        let mut term = Terminal::new(80, 24, 1000);
        term.feed(numbered(rows_before).join("\r\n").as_bytes());
        term.feed(b"\r\n");

        // `clear; cat file`: everything arrives in one piece.
        run(
            &mut term,
            "clear; cat file",
            &format!("{CLEAR}one\r\ntwo\r\n$ "),
        );

        assert_eq!(
            term.last_command_output(),
            complete("one\ntwo"),
            "with {rows_before} rows before the command"
        );
    }
}

#[test]
fn a_long_output_after_clearing_is_complete() {
    let mut term = Terminal::new(80, 24, 10_000);
    term.feed(format!("{}\r\n", numbered(40).join("\r\n")).as_bytes());
    let lines = numbered(5000);

    run(
        &mut term,
        "clear; cat lines.txt",
        &format!("{CLEAR}{}\r\n$ ", lines.join("\r\n")),
    );

    let output = term.last_command_output().expect("the output is there");
    assert!(output.complete);
    assert!(
        output.text == lines.join("\n"),
        "{} lines came back, the first is {:?}",
        output.text.lines().count(),
        output.text.lines().next()
    );
}

#[test]
fn clearing_does_not_confuse_the_commands_after_it() {
    let mut term = Terminal::new(80, 24, 1000);
    term.feed(format!("{}\r\n", numbered(60).join("\r\n")).as_bytes());
    run(&mut term, "clear", CLEAR);

    run(&mut term, "ls", "one\r\ntwo\r\n$ ");
    assert_eq!(term.last_command_output(), complete("one\ntwo"));

    // The commands are found again after the rows were rearranged.
    term.resize(40, 24);
    assert_eq!(term.last_command_output(), complete("one\ntwo"));
    run(&mut term, "pwd", "/home\r\n$ ");
    assert_eq!(term.last_command_output(), complete("/home"));
}

#[test]
fn the_clearing_is_seen_wherever_the_output_is_cut() {
    let output = format!("{CLEAR}one\r\ntwo\r\n$ ");
    for cut in 1..output.len() {
        let mut term = Terminal::new(80, 24, 1000);
        term.feed(format!("{}\r\n$ clear; cat", numbered(30).join("\r\n")).as_bytes());
        term.mark_command_submitted();
        term.feed(b"\r\n");

        term.feed(&output.as_bytes()[..cut]);
        term.feed(&output.as_bytes()[cut..]);

        assert_eq!(
            term.last_command_output(),
            complete("one\ntwo"),
            "cut after {cut} bytes"
        );
    }
}

#[test]
fn a_full_reset_forgets_the_commands() {
    let mut term = Terminal::new(80, 24, 1000);
    term.feed(format!("{}\r\n", numbered(60).join("\r\n")).as_bytes());
    run(&mut term, "ls", "one\r\ntwo\r\n$ ");

    term.feed(b"\x1bc$ ");

    assert_eq!(term.last_command_output(), None);
}
