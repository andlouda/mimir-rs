//! A terminal that is fed in slices (docs/SPEC.md, "Was Ausgabe kosten
//! darf"): the window's grid takes a slice of work at a time, so that no
//! output keeps the window from drawing, taking keys and closing a pane.

use mimir_term::limits::{BACKLOG_RELEASE, MAX_BACKLOG, SLICE_PIECE, SLICE_WORK};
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
    backlog.work(&mut term);

    assert!(backlog.is_empty());
    assert_eq!(backlog.len(), 0);
    assert_eq!(term.row_text(0), "hello");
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
/// `Terminal::take_work`): all of this output is one slice.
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

/// Finding TB-4 of the review of this branch: the same holds for every
/// sequence that makes the grid work on the whole screen. `ESC # 8` fills
/// it with letters for three bytes, `ESC c` resets it for two; a slice of
/// 256 KiB of either was 87 000 screens in one go.
///
/// Fails if only repeats are counted (`cost_of_sequence` and
/// `cost_of_escape` in sieve.rs).
#[test]
fn every_sequence_that_costs_a_screen_counts_as_one() {
    for sequence in [&b"\x1b#8"[..], b"\x1bc", b"\x1b[2J", b"\x1b[?1049h\x1b[?1049l", b"\x1b[9S"] {
        let mut term = Terminal::new(80, 24, 100);
        let mut backlog = Backlog::default();
        let output = sequence.repeat(2000);
        backlog.push(&output);

        backlog.work(&mut term);

        let fed = output.len() - backlog.len();
        assert!(
            fed <= 4 * SLICE_PIECE,
            "{fed} bytes of {:?} in one slice",
            sequence.escape_ascii()
        );
    }

    // What a program writes all the time is counted by its bytes: colours
    // and the cursor leave a slice as long as it was.
    let mut term = Terminal::new(80, 24, 100);
    let mut backlog = Backlog::default();
    let output = b"\x1b[1;31mred\x1b[0m\x1b[5;5Hat a place\r\n".repeat(12 * 1024);
    backlog.push(&output);
    backlog.work(&mut term);
    let fed = output.len() - backlog.len();
    assert!((SLICE_WORK..SLICE_WORK + SLICE_PIECE).contains(&fed), "{fed}");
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

/// Finding TB-8 of the review of this branch: above its limit the backlog
/// was fed in one go again, which is the very thing slices are there to
/// prevent. It never is now: it says that it is over its limit, so that
/// its owner holds the output back at its source, and when that may flow
/// again.
///
/// Fails if `Backlog::feed` feeds more than a slice because much waits.
#[test]
fn a_backlog_over_its_limit_says_so_and_still_takes_one_slice_at_a_time() {
    let mut term = Terminal::new(80, 24, 100);
    let mut backlog = Backlog::default();
    let line = "0123456789abcde\r\n".repeat(1024);
    while backlog.len() <= MAX_BACKLOG + SLICE_WORK {
        backlog.push(line.as_bytes());
    }
    assert!(backlog.is_over_limit());
    assert!(!backlog.may_be_released());
    let before = backlog.len();

    backlog.work(&mut term);

    let fed = before - backlog.len();
    assert!((SLICE_WORK..SLICE_WORK + SLICE_PIECE).contains(&fed), "{fed}");
    assert!(backlog.is_over_limit(), "{} bytes wait", backlog.len());

    while backlog.len() > BACKLOG_RELEASE {
        assert!(!backlog.may_be_released());
        backlog.work(&mut term);
    }
    assert!(backlog.may_be_released());
    assert!(!backlog.is_over_limit());
}

/// A new size stands in line with the output: what came before it is laid
/// out for the old size, what comes behind it for the new one. Before,
/// everything that waited was fed in one go when the size changed.
///
/// Fails if a size is applied before the output that came before it.
#[test]
fn a_new_size_takes_its_turn_among_the_output() {
    let before = "x".repeat(60);
    // The owner of the pane: output, the new size, output.
    let mut owner = Terminal::new(80, 24, 100);
    owner.feed(before.as_bytes());
    owner.feed(b"\r\n\x1b[5;70Hfar right");
    owner.resize(40, 10);
    owner.feed(b"\r\nafter");

    let mut copy = Terminal::new(80, 24, 100);
    let mut backlog = Backlog::default();
    // Much waits before it, so the size cannot be applied at once.
    let flood = "0123456789abcde\r\n".repeat(20 * 1024);
    let mut with_flood = Terminal::new(80, 24, 100);
    with_flood.feed(flood.as_bytes());
    with_flood.feed(before.as_bytes());
    with_flood.feed(b"\r\n\x1b[5;70Hfar right");
    with_flood.resize(40, 10);
    with_flood.feed(b"\r\nafter");

    backlog.push(flood.as_bytes());
    backlog.push(before.as_bytes());
    backlog.push(b"\r\n\x1b[5;70Hfar right");
    backlog.push_size(40, 10);
    backlog.push(b"\r\nafter");
    backlog.work(&mut copy);
    assert_eq!(copy.columns(), 80, "the size waits behind the output");
    backlog.finish(&mut copy);

    assert_eq!(copy.columns(), 40);
    assert_eq!(copy.all_text(), with_flood.all_text());
    assert_eq!(copy.cursor(), with_flood.cursor());
    assert!(owner.all_text().ends_with("after"));
}
