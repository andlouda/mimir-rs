//! Synchronized output (`CSI ? 2026 h` ... `CSI ? 2026 l`): programs such as
//! Claude Code wrap a redraw in it so that the terminal never shows half a
//! frame. The parser holds the bytes back until the update ends.

use mimir_term::{Backlog, Terminal, UPDATE_ENDS};

#[test]
fn a_synchronized_update_reaches_the_grid_as_a_whole() {
    let mut term = Terminal::new(80, 24, 100);
    term.feed(b"before\r\n");
    term.feed(b"\x1b[?2026hhalf a ");
    assert_eq!(term.all_text(), "before");
    term.feed(b"frame");
    assert_eq!(term.all_text(), "before");
    term.feed(b"\x1b[?2026l");
    assert_eq!(term.all_text(), "before\nhalf a frame");
}

#[test]
fn a_synchronized_update_without_end_has_a_deadline() {
    let mut term = Terminal::new(80, 24, 100);
    assert_eq!(term.sync_deadline(), None);

    let before = std::time::Instant::now();
    term.feed(b"\x1b[?2026hstuck");
    let deadline = term.sync_deadline().expect("an open update has a deadline");

    assert!(deadline > before);
    assert!(deadline <= std::time::Instant::now() + std::time::Duration::from_millis(200));
    assert_eq!(term.all_text(), "");
}

#[test]
fn ending_a_synchronized_update_shows_what_was_held_back() {
    let mut term = Terminal::new(80, 24, 100);
    term.feed(b"\x1b[?2026hstuck\x1b[6n");

    let events = term.end_sync_update();

    assert_eq!(term.all_text(), "stuck");
    assert_eq!(term.sync_deadline(), None);
    assert_eq!(
        events,
        [mimir_term::TerminalEvent::Reply(b"\x1b[1;6R".to_vec())],
        "queries inside the update are answered once it is shown"
    );
}

/// Finding T-5 of the audit of the terminal (24 December 2026): every pane
/// has two grids that parse the same output, the core's and the window's
/// copy. Only the core ended an update the program had left open; the
/// window stayed on the old picture until 2 MiB of further output, while
/// the core and every client reading the pane saw the new text.
///
/// One grid decides now: the owner ends the update by its clock and puts
/// [`UPDATE_ENDS`] into the output at that place. The same bytes make the
/// same screen.
///
/// Fails without `Mark::UpdateEnds` in `Terminal::take_part`: the copy
/// still shows "before" alone.
#[test]
fn a_grid_that_is_told_where_the_owner_ended_an_update_shows_the_same_screen() {
    let output: &[u8] = b"before\r\n\x1b[?2026hstuck \x1b[31mred\x1b[0m\r\nmore";
    let mut owner = Terminal::new(80, 24, 100);
    owner.feed(output);
    assert_eq!(owner.all_text(), "before");
    owner.end_sync_update();

    let mut copy = Terminal::new(80, 24, 100);
    copy.feed(output);
    assert_eq!(copy.all_text(), "before", "held back like the owner's");
    copy.feed(UPDATE_ENDS);

    assert!(!copy.sync_update_pending(), "the copy is not left frozen");
    assert_eq!(copy.all_text(), "before\nstuck red\nmore");
    assert_eq!(copy.cursor(), owner.cursor());
    for line in 0..24 {
        assert_eq!(copy.row_runs(line), owner.row_runs(line), "row {line}");
    }

    // What comes after goes into both alike.
    owner.feed(b" and on\x1b[?2026hnext");
    copy.feed(b" and on\x1b[?2026hnext");
    assert_eq!(copy.all_text(), owner.all_text());
    assert_eq!(copy.sync_deadline().is_some(), owner.sync_deadline().is_some());
}

/// The mark arrives like any output: in pieces, and behind output that
/// still waits for a grid that is fed in slices.
#[test]
fn the_mark_ends_the_update_however_it_arrives() {
    let mut owner = Terminal::new(80, 24, 100);
    owner.feed(b"\x1b[?2026hstuck");
    owner.end_sync_update();

    let mut copy = Terminal::new(80, 24, 100);
    copy.feed(b"\x1b[?2026hstuck");
    for byte in UPDATE_ENDS {
        assert_eq!(copy.all_text(), "");
        copy.feed(&[*byte]);
    }
    assert_eq!(copy.all_text(), owner.all_text());

    let mut copy = Terminal::new(80, 24, 100);
    let mut backlog = Backlog::default();
    backlog.push(b"\x1b[?2026hstuck");
    backlog.push(UPDATE_ENDS);
    backlog.finish(&mut copy);
    assert_eq!(copy.all_text(), owner.all_text());
}

/// Without an open update the mark is nothing: it shows nothing, moves
/// nothing and answers nothing. A program can send it; all it can end with
/// it is its own update, which it may end anyway.
#[test]
fn the_mark_without_an_open_update_changes_nothing() {
    let mut term = Terminal::new(80, 24, 100);
    term.feed(b"a");

    let events = term.feed(UPDATE_ENDS);
    term.feed(b"b");

    assert_eq!(events, []);
    assert_eq!(term.all_text(), "ab");
}
