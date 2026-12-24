//! A terminal that is fed in slices (docs/SPEC.md, "Was Ausgabe kosten
//! darf"): the window's grid takes a slice of work at a time, so that no
//! output keeps the window from drawing, taking keys and closing a pane.

use mimir_term::limits::{MAX_BACKLOG, SLICE_PIECE, SLICE_WORK};
use mimir_term::{Backlog, Terminal};

/// Lines of text with a repeat now and then, about `bytes` long.
fn output(bytes: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes + 64);
    let mut line = 0;
    while out.len() < bytes {
        out.extend_from_slice(format!("line {line} äöü ✓\r\n").as_bytes());
        if line % 50 == 0 {
            out.extend_from_slice(b"x\x1b[30b\r\n");
        }
        line += 1;
    }
    out
}

#[test]
fn a_little_output_is_in_the_grid_at_once() {
    let mut term = Terminal::new(80, 24, 100);
    let mut backlog = Backlog::default();

    backlog.push(b"hello\x07");
    let events = backlog.work(&mut term);

    assert!(backlog.is_empty());
    assert_eq!(term.row_text(0), "hello");
    assert_eq!(events, [mimir_term::TerminalEvent::Bell]);
}

/// Fails without the end of the slice in `Backlog::feed` (`work < most`):
/// everything is fed in one go.
#[test]
fn one_go_takes_a_slice_of_the_work_and_no_more() {
    let mut term = Terminal::new(80, 24, 100);
    let mut backlog = Backlog::default();
    let output = "0123456789abcde\r\n".repeat(40 * 1024);
    backlog.push(output.as_bytes());

    backlog.work(&mut term);

    let fed = output.len() - backlog.len();
    assert!(
        (SLICE_WORK..SLICE_WORK + SLICE_PIECE).contains(&fed),
        "{fed} bytes in one slice"
    );
}

/// Ten bytes of a repeat are a screen full of work. A slice counts it.
///
/// Fails if `Backlog::feed` counts bytes alone (without
/// `Terminal::take_repeated`): all of this output is one slice.
#[test]
fn repeats_count_as_the_work_they_are() {
    let mut term = Terminal::new(80, 24, 100);
    let mut backlog = Backlog::default();
    let mut output = b"x".to_vec();
    for _ in 0..2000 {
        output.extend_from_slice(b"\x1b[65535b");
    }
    backlog.push(&output);

    backlog.work(&mut term);

    let fed = output.len() - backlog.len();
    assert!(fed <= 4 * SLICE_PIECE, "{fed} bytes of repeats in one slice");
    assert!(fed >= SLICE_PIECE, "a slice is at least a piece");
}

/// Fails if slices change what arrives: a piece that ends inside a
/// sequence or a character, an event that is lost.
#[test]
fn the_grid_is_the_same_as_fed_in_one_go() {
    let output = output(600 * 1024);
    let mut whole = Terminal::new(40, 10, 200);
    whole.feed(&output);

    let mut sliced = Terminal::new(40, 10, 200);
    let mut backlog = Backlog::default();
    let mut goes = 0;
    // More comes while some of it still waits.
    let (first, second) = output.split_at(400 * 1024);
    backlog.push(first);
    backlog.work(&mut sliced);
    backlog.push(second);
    while !backlog.is_empty() {
        backlog.work(&mut sliced);
        goes += 1;
    }

    assert!(goes >= 2, "the output was more than one slice");
    assert_eq!(sliced.all_text(), whole.all_text());
    assert_eq!(sliced.cursor(), whole.cursor());
    assert_eq!(sliced.oldest_row(), whole.oldest_row());
}

#[test]
fn everything_that_waits_is_fed_before_what_needs_the_grid_whole() {
    let mut term = Terminal::new(80, 24, 100);
    let mut backlog = Backlog::default();
    let mut output = output(600 * 1024);
    output.extend_from_slice(b"the end");
    backlog.push(&output);
    backlog.work(&mut term);
    assert!(!backlog.is_empty());

    backlog.finish(&mut term);

    assert!(backlog.is_empty());
    assert_eq!(term.line_at_cursor(), "the end");
}

/// Output that comes faster than it is fed for good must not pile up.
///
/// Fails without `self.len() > MAX_BACKLOG` in `Backlog::feed`.
#[test]
fn no_more_waits_than_the_limit() {
    let mut term = Terminal::new(80, 24, 100);
    let mut backlog = Backlog::default();
    let line = "0123456789abcde\r\n".repeat(1024);
    while backlog.len() < MAX_BACKLOG + 2 * SLICE_WORK {
        backlog.push(line.as_bytes());
    }

    backlog.work(&mut term);

    assert!(backlog.len() <= MAX_BACKLOG, "{} bytes wait", backlog.len());
}
