//! What nobody typed stands alone (finding C8 of the review of 24 December
//! 2026).

use super::*;

fn at(source: InputSource, start: Instant, ms: u64) -> Stamp {
    Stamp {
        source,
        at: start + Duration::from_millis(ms),
        first: None,
        agreed: false,
    }
}

const ALONE: [InputSource; 3] = [
    InputSource::OnBehalf,
    InputSource::Reply,
    InputSource::Pointer,
];

/// The path of an upload that finds no room is not the beginning of a line
/// of the user's. Fails if a refusal of such input sets the user's hold (it
/// was stamped as the user's before): clients got `busy` for the pane until
/// the user typed there, and the pane said nothing.
#[tokio::test(start_paused = true)]
async fn what_stands_alone_and_finds_no_room_holds_nobody_out() {
    let start = Instant::now();
    for source in ALONE {
        let mut latch = InputLatch::default();
        latch.refused(at(source, start, 0));
        assert!(latch.is_open(), "{source:?}");
        assert!(latch.lets_in(true, at(InputSource::Client, start, 1)));
        assert!(latch.lets_in(true, at(InputSource::User, start, 2)));
    }
}

/// While the user's input is held nothing else goes in behind the beginning
/// of their line, and nothing but the user's own typing ends the hold.
/// Fails if a report of the mouse counts as typed: a pointer moving over
/// the pane opened it to a client's Enter.
#[tokio::test(start_paused = true)]
async fn what_stands_alone_waits_for_the_users_line_and_never_ends_the_hold() {
    let start = Instant::now();
    for source in ALONE {
        let mut latch = InputLatch::default();
        latch.refused(at(InputSource::User, start, 0));
        // Long after, with the queue empty: the user would be let in.
        assert!(
            !latch.lets_in(true, at(source, start, 60_000)),
            "{source:?}"
        );
        assert!(!latch.lets_in(true, at(InputSource::Client, start, 61_000)));
        assert!(!latch.is_open());
        // The user types again: now everybody may.
        assert!(latch.lets_in(true, at(InputSource::User, start, 62_000)));
        assert!(latch.lets_in(true, at(source, start, 62_001)));
        assert!(latch.lets_in(true, at(InputSource::Client, start, 62_002)));
    }
}

/// The clients' own hold is no line of anybody's: what stands alone is not
/// kept out by it.
#[tokio::test(start_paused = true)]
async fn the_hold_of_the_clients_keeps_nothing_else_out() {
    let start = Instant::now();
    let mut latch = InputLatch::default();
    latch.refused(at(InputSource::Client, start, 0));
    for source in ALONE {
        assert!(latch.lets_in(true, at(source, start, 100)), "{source:?}");
    }
    assert!(!latch.lets_in(true, at(InputSource::Client, start, 200)));
}

/// The window sends keys and reports of the mouse the same way; the core
/// tells them apart by their form. Fails if `InputSource::of_window` takes
/// a report for typing, or a key for a report.
#[test]
fn a_report_of_the_mouse_is_told_from_what_was_typed() {
    let reports: [&[u8]; 5] = [
        b"\x1b[<0;10;5M",
        b"\x1b[<35;120;40m",
        b"\x1b[M !!",
        // A column beyond 95, in one byte and in UTF-8.
        b"\x1b[M \xe0!",
        "\x1b[M \u{e0}!".as_bytes(),
    ];
    for report in reports {
        assert_eq!(
            InputSource::of_window(report),
            InputSource::Pointer,
            "{report:?}"
        );
    }
    let typed: [&[u8]; 9] = [
        b"a",
        b"\r",
        b"\x1b",
        b"\x1b[A",
        b"\x1b[",
        b"\x1b[<",
        b"\x1b[<0;10M",
        b"\x1b[<0;10;5;7M",
        b"\x1b[<0;10;5Mx",
    ];
    for keys in typed {
        assert_eq!(InputSource::of_window(keys), InputSource::User, "{keys:?}");
    }
}
