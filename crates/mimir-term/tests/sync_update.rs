//! Synchronized output (`CSI ? 2026 h` ... `CSI ? 2026 l`): programs such as
//! Claude Code wrap a redraw in it so that the terminal never shows half a
//! frame. The parser holds the bytes back until the update ends.

use mimir_term::Terminal;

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
