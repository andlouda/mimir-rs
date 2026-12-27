//! Reading a pane in pieces (`docs/SPEC.md`, "Begrenztes Lesen mit
//! `read_pane`"): the cut on numbered lines, and private keys that stay
//! hidden however the piece is cut. Pure: the lines are made here.

use mimir_core::command::KEY_HIDDEN;
use mimir_core::reading::{cut, last_lines, marker_at, Rows};
use mimir_term::NumberedLine;

/// A fake key body: obviously no key at all.
const FAKE: &str = "AAAAFAKEBODY";

/// Lines of one row each, numbered from `first` on.
fn numbered(first: u64, texts: &[&str]) -> Vec<NumberedLine> {
    texts
        .iter()
        .zip(first..)
        .map(|(text, row)| NumberedLine {
            row,
            rows: 1,
            text: (*text).to_owned(),
            blanked: 0,
        })
        .collect()
}

/// The whole of `kept` as the part, with the marker at row `now`.
fn whole(kept: &[NumberedLine], now: u64) -> Rows<'_> {
    Rows {
        kept,
        part: kept,
        start: kept.first().map_or(0, |line| line.row),
        marker: Some(marker_at(0, now)),
    }
}

#[test]
fn the_last_lines_are_cut_and_said_to_be_cut() {
    let kept = numbered(0, &["one", "two", "three", "four"]);
    let rows = whole(&kept, 3);

    let piece = cut(&rows, Some(2), None);
    assert_eq!(piece.text, "three\nfour");
    assert!(!piece.complete);
    assert_eq!(piece.marker, Some(marker_at(0, 3)));

    // As many lines as there are, or more: nothing is cut.
    for lines in [4, 2000] {
        let piece = cut(&rows, Some(lines), None);
        assert_eq!(piece.text, "one\ntwo\nthree\nfour");
        assert!(piece.complete, "{lines}");
    }
    let piece = cut(&rows, None, None);
    assert_eq!(piece.text, "one\ntwo\nthree\nfour");
    assert!(piece.complete);
}

#[test]
fn a_marker_gives_what_comes_after_it() {
    let kept = numbered(10, &["a", "b", "c", "d", "e"]);
    let rows = whole(&kept, 14);

    let piece = cut(&rows, None, Some(marker_at(0, 12)));
    assert_eq!(piece.text, "c\nd\ne");
    assert!(piece.complete);
    // The marker of now: only the line it names.
    let piece = cut(&rows, None, Some(marker_at(0, 14)));
    assert_eq!(piece.text, "e");
    assert!(piece.complete);
    // Both: what came after, and of that the last line.
    let piece = cut(&rows, Some(1), Some(marker_at(0, 11)));
    assert_eq!(piece.text, "e");
    assert!(!piece.complete);
}

#[test]
fn a_marker_inside_a_wrapped_line_gives_that_line_whole() {
    let kept = vec![
        NumberedLine {
            row: 0,
            rows: 1,
            text: "before".into(),
            blanked: 0,
        },
        NumberedLine {
            row: 1,
            rows: 3,
            text: "a long line".into(),
            blanked: 0,
        },
        NumberedLine {
            row: 4,
            rows: 1,
            text: "after".into(),
            blanked: 0,
        },
    ];
    let rows = whole(&kept, 4);

    let piece = cut(&rows, None, Some(marker_at(0, 2)));

    assert_eq!(piece.text, "a long line\nafter");
}

#[test]
fn rows_that_left_before_the_marker_make_the_piece_incomplete() {
    // Rows 0 to 9 have left the scrollback; the oldest kept row is 10.
    let kept = numbered(10, &["k", "l", "m"]);
    let rows = whole(&kept, 12);

    let piece = cut(&rows, None, Some(marker_at(0, 4)));

    assert_eq!(piece.text, "k\nl\nm");
    assert!(!piece.complete);
}

#[test]
fn a_marker_this_pane_never_gave_yields_the_whole_part_as_incomplete() {
    let kept = numbered(0, &["x", "y"]);
    let rows = whole(&kept, 1);

    for foreign in [
        // From the future.
        marker_at(0, 500),
        // From before the rows got new numbers.
        marker_at(1, 0),
        u64::MAX,
    ] {
        let piece = cut(&rows, None, Some(foreign));
        assert_eq!(piece.text, "x\ny", "{foreign}");
        assert!(!piece.complete, "{foreign}");
        // Never an error, and the marker of now to go on from.
        assert_eq!(piece.marker, Some(marker_at(0, 1)));
    }
}

#[test]
fn without_lasting_numbers_a_marker_is_passed_over() {
    let kept = numbered(0, &["full", "screen"]);
    let rows = Rows {
        kept: &kept,
        part: &kept,
        start: 0,
        marker: None,
    };

    let piece = cut(&rows, None, Some(marker_at(0, 1)));

    assert_eq!(piece.text, "full\nscreen");
    assert_eq!(piece.marker, None);
}

/// A pane that showed a key: `before`, the begin line, ten lines of body,
/// the end line, `after`.
fn with_a_key() -> Vec<NumberedLine> {
    let mut texts = vec![
        "$ cat key".to_owned(),
        "-----BEGIN OPENSSH PRIVATE KEY-----".to_owned(),
    ];
    texts.extend((0..10).map(|index| format!("{FAKE}{index}")));
    texts.push("-----END OPENSSH PRIVATE KEY-----".to_owned());
    texts.push("after".to_owned());
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    numbered(0, &texts)
}

#[test]
fn no_cut_shows_a_line_of_a_private_key() {
    let kept = with_a_key();
    let now = kept.last().unwrap().row;
    let rows = whole(&kept, now);

    // Every window: from every row, of every length.
    for row in 0..=now {
        for lines in 1..=kept.len() as u32 {
            for since in [None, Some(marker_at(0, row))] {
                let piece = cut(&rows, Some(lines), since);
                assert!(
                    !piece.text.contains(FAKE),
                    "{lines} lines since {since:?}: {}",
                    piece.text
                );
                assert!(!piece.text.contains("PRIVATE KEY"), "{lines} {since:?}");
            }
        }
    }
    // A piece that starts inside the key starts with the hint.
    let piece = cut(&rows, Some(3), None);
    assert_eq!(piece.text, format!("{KEY_HIDDEN}\nafter"));
    let piece = cut(&rows, None, Some(marker_at(0, 5)));
    assert_eq!(piece.text, format!("{KEY_HIDDEN}\nafter"));
    // The whole: the key is one hint.
    let piece = cut(&rows, None, None);
    assert_eq!(piece.text, format!("$ cat key\n{KEY_HIDDEN}\nafter"));
}

#[test]
fn a_key_still_being_written_is_hidden_in_every_piece_of_it() {
    // The end line has not come yet.
    let kept: Vec<NumberedLine> = with_a_key().into_iter().take(9).collect();
    let now = kept.last().unwrap().row;
    let rows = whole(&kept, now);

    for lines in 1..=kept.len() as u32 {
        let piece = cut(&rows, Some(lines), None);
        assert!(!piece.text.contains(FAKE), "{lines}: {}", piece.text);
        assert!(piece.text.ends_with(KEY_HIDDEN), "{lines}: {}", piece.text);
    }
}

#[test]
fn a_screen_that_starts_inside_a_key_hides_its_part_of_the_key() {
    let kept = with_a_key();
    // The screen starts at the sixth line of the body; the line it starts
    // in is cut, as a screen cuts a line that wrapped over its top.
    let mut screen: Vec<NumberedLine> = kept[7..].to_vec();
    screen[0].text = "Y4".into();
    let rows = Rows {
        kept: &kept,
        part: &screen,
        start: 7,
        marker: Some(marker_at(0, 7)),
    };

    let piece = cut(&rows, None, None);

    assert_eq!(piece.text, format!("{KEY_HIDDEN}\nafter"));
}

#[test]
fn the_last_output_is_cut_after_its_keys_are_hidden() {
    let output = format!(
        "-----BEGIN RSA PRIVATE KEY-----\n{FAKE}1\n{FAKE}2\n-----END RSA PRIVATE KEY-----\ndone"
    );

    // Two lines from the end would start inside the key.
    let (text, whole) = last_lines(&output, Some(2));
    assert_eq!(text, format!("{KEY_HIDDEN}\ndone"));
    assert!(whole);
    let (text, whole) = last_lines(&output, Some(1));
    assert_eq!(text, "done");
    assert!(!whole);
    let (text, whole) = last_lines(&output, None);
    assert_eq!(text, format!("{KEY_HIDDEN}\ndone"));
    assert!(whole);
}

#[test]
fn the_debug_form_of_a_piece_holds_no_text_of_the_pane() {
    let kept = numbered(0, &["shown-in-the-pane"]);
    let piece = cut(&whole(&kept, 0), None, None);

    let printed = format!("{piece:?}");

    assert!(!printed.contains("shown-in-the-pane"), "{printed}");
    assert!(printed.contains("complete"), "{printed}");
}

/// Finding C4 of the council: once the isolation of a pane was lifted, a
/// client read what the pane had shown while it was isolated.
#[test]
fn a_read_gives_nothing_of_the_time_before_the_isolation_was_lifted() {
    use mimir_core::reading::read;
    use mimir_proto::ReadScope;
    let mut terminal = mimir_term::Terminal::new(40, 5, 100);
    terminal.feed(b"secret 1\r\nsecret 2\r\n$ ");
    let before = read(&terminal, ReadScope::All, None, None);
    assert!(before.text.contains("secret 1") && before.complete);
    terminal.close_to_clients();
    for scope in [ReadScope::All, ReadScope::Screen] {
        let piece = read(&terminal, scope, None, None);
        assert_eq!((piece.text.as_str(), piece.complete), ("", false));
        // Nor with a marker of an answer from before.
        let piece = read(&terminal, scope, None, Some(0));
        assert_eq!((piece.text.as_str(), piece.complete), ("", false));
    }
    let marker = read(&terminal, ReadScope::All, None, None).marker;
    terminal.feed(b"\r\nnew\r\n");
    for since in [None, marker] {
        let piece = read(&terminal, ReadScope::All, None, since);
        assert_eq!(piece.text, "new");
    }
    // The program shows another screen from the time of the isolation.
    terminal.feed(b"\x1b[?1049hsecret file");
    terminal.close_to_clients();
    let piece = read(&terminal, ReadScope::Screen, None, None);
    assert_eq!((piece.text.as_str(), piece.complete), ("", false));
}
