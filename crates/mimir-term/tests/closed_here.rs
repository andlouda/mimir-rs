//! Nothing a program writes into its pane says "this is closed to
//! clients" (`docs/SPEC.md`, "Isolation: was über ein Terminal hinaus
//! gilt", finding IK2-3 of the second review): Mimir says that beside the
//! output, as an event of its own, and a control string of that meaning
//! in the output is passed over like any other a terminal does not know.
//!
//! Fails if the terminal obeys a mark in the bytes again
//! (`ESC ] mimir;closed;here BEL` handled in `Terminal::feed`): a host
//! could then close a pane of its own choosing at a byte of its choosing.

use mimir_term::Terminal;

#[test]
fn a_closing_mark_in_the_output_of_a_program_does_nothing() {
    let mut terminal = Terminal::new(80, 24, 100);
    let _ = terminal.feed(b"before\r\n\x1b]mimir;closed;here\x07after\r\n");
    let _ = terminal.feed(b"\x1b]mimir;closed\x07\x1b]mimir;closed;here\x1b\\");

    assert!(!terminal.was_closed_to_clients());
    assert_eq!(terminal.open_to_clients(), Some(0));
    // And nothing of it is shown.
    let mut plain = Terminal::new(80, 24, 100);
    let _ = plain.feed(b"before\r\nafter\r\n");
    assert_eq!(terminal.all_text(), plain.all_text());
}
