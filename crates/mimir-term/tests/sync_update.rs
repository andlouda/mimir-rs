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
