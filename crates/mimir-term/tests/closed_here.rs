//! The mark in the output of a pane that closes everything before it to
//! clients (`mimir_term::CLOSED_HERE`; `docs/SPEC.md`, "Isolation: was über
//! ein Terminal hinaus gilt", finding IK-11 of the review): every copy of
//! the terminal closes at the same byte.
//!
//! Fails if the terminal does not look for the mark (`Step::ClosedHere`
//! taken out of `Terminal::feed`), or loses it at the end of a piece.

use mimir_term::{Terminal, CLOSED_HERE};

#[test]
fn the_mark_closes_what_stands_before_it_also_split_over_two_pieces() {
    let mut terminal = Terminal::new(80, 24, 100);
    let _ = terminal.feed(b"before the mark\r\n");
    assert_eq!(terminal.open_to_clients(), Some(0));

    let (first, second) = CLOSED_HERE.split_at(7);
    let _ = terminal.feed(first);
    assert_eq!(terminal.open_to_clients(), Some(0), "half a mark closes");
    let _ = terminal.feed(second);

    // The row before the mark is closed; what comes after it is open.
    assert_eq!(terminal.open_to_clients(), Some(1));
    let _ = terminal.feed(b"after the mark\r\n");
    assert_eq!(terminal.open_to_clients(), Some(1));
    assert!(terminal.was_closed_to_clients());
}

/// Nothing of the mark is shown: it is a control string every terminal
/// passes over.
#[test]
fn the_mark_shows_nothing() {
    let mut marked = Terminal::new(80, 24, 100);
    let mut plain = Terminal::new(80, 24, 100);
    let mut bytes = b"one".to_vec();
    bytes.extend_from_slice(CLOSED_HERE);
    bytes.extend_from_slice(b"two");
    let _ = marked.feed(&bytes);
    let _ = plain.feed(b"onetwo");

    assert_eq!(marked.all_text(), plain.all_text());
}
