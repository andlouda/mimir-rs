//! The sieve against the parser it follows (`vte::Parser`, the same type
//! the grid library uses): what the head of `sieve.rs` says it relies on,
//! and what it promises. Every input here is small; a limit is shown by
//! setting it low, never by filling memory.

use alacritty_terminal::vte::{Params, Parser, Perform};

use super::{Limits, Part, Sieve, Sign};

/// A control string may have this many bytes in these tests.
const STRING: usize = 64;

const LIMITS: Limits = Limits {
    repeat: usize::MAX,
    screen: 1000,
    row: 10,
    string: STRING,
    clipboard_string: STRING,
};

/// What a parser reports.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Seen {
    Print(char),
    Execute(u8),
    Hook(Vec<Vec<u16>>, Vec<u8>, bool, char),
    Put(u8),
    Unhook,
    /// The parameters joined with `;`, and whether a bell ended them.
    Osc(Vec<u8>, bool),
    Csi(Vec<Vec<u16>>, Vec<u8>, bool, char),
    Esc(Vec<u8>, bool, u8),
}

#[derive(Default)]
struct Record(Vec<Seen>);

fn listed(params: &Params) -> Vec<Vec<u16>> {
    params.iter().map(<[u16]>::to_vec).collect()
}

impl Perform for Record {
    fn print(&mut self, character: char) {
        self.0.push(Seen::Print(character));
    }

    fn execute(&mut self, byte: u8) {
        self.0.push(Seen::Execute(byte));
    }

    fn hook(&mut self, params: &Params, intermediates: &[u8], ignore: bool, action: char) {
        let seen = Seen::Hook(listed(params), intermediates.to_vec(), ignore, action);
        self.0.push(seen);
    }

    fn put(&mut self, byte: u8) {
        self.0.push(Seen::Put(byte));
    }

    fn unhook(&mut self) {
        self.0.push(Seen::Unhook);
    }

    fn osc_dispatch(&mut self, params: &[&[u8]], bell_terminated: bool) {
        self.0.push(Seen::Osc(params.join(&b';'), bell_terminated));
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], ignore: bool, action: char) {
        let seen = Seen::Csi(listed(params), intermediates.to_vec(), ignore, action);
        self.0.push(seen);
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], ignore: bool, byte: u8) {
        self.0.push(Seen::Esc(intermediates.to_vec(), ignore, byte));
    }
}

/// What a parser of its own reports for `bytes`.
fn seen(bytes: &[u8]) -> Vec<Seen> {
    let mut parser = Parser::new();
    let mut record = Record::default();
    parser.advance(&mut record, bytes);
    record.0
}

/// What the sieve hands on for output that comes in these pieces: the
/// bytes, and what it found behind how many of them.
fn sieved(pieces: &[&[u8]], limits: Limits) -> (Vec<u8>, Vec<(usize, Sign)>) {
    let mut sieve = Sieve::default();
    let mut bytes = Vec::new();
    let mut marks = Vec::new();
    for piece in pieces {
        sieve.feed(piece, limits, &mut |part| match part {
            Part::Bytes(part) => bytes.extend_from_slice(part),
            Part::Ends(sign, last) => {
                bytes.push(last);
                marks.push((bytes.len(), sign));
            }
            Part::Cost(_) => {}
        });
    }
    (bytes, marks)
}

/// What the output costs beyond its bytes, each cost with the number of
/// bytes that were handed on before it.
fn costs(pieces: &[&[u8]], limits: Limits) -> Vec<(usize, usize)> {
    let mut sieve = Sieve::default();
    let mut handed = 0;
    let mut costs = Vec::new();
    for piece in pieces {
        sieve.feed(piece, limits, &mut |part| match part {
            Part::Bytes(part) => handed += part.len(),
            Part::Ends(_, _) => handed += 1,
            Part::Cost(cells) => costs.push((handed, cells)),
        });
    }
    costs
}

/// Numbers that look random and are the same in every run.
struct Dice(u64);

impl Dice {
    fn roll(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, limit: usize) -> usize {
        (self.roll() % limit as u64) as usize
    }
}

/// Output as a program writes that means harm: text, sequences, and
/// strings of every kind, begun behind bytes the parser passes over, some
/// of them far longer than they may be and some never ended. It ends with
/// a cancel, so that nothing of it is still held back.
fn hostile(dice: &mut Dice, parts: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for _ in 0..parts {
        match dice.below(12) {
            0 | 1 => out.extend_from_slice("plain text ä✓🎉 ".as_bytes()),
            2 => out.extend_from_slice(b"\x1b[1;31m"),
            3 => out.extend_from_slice(b"\x1b[2J\x1b[3J\x1bc"),
            4 | 5 => {
                out.push(0x1B);
                for _ in 0..dice.below(4) {
                    out.push([0x00, 0x7F, 0x80, 0x9C, 0x0A][dice.below(5)]);
                }
                let kinds: [&[u8]; 6] = [b"]0;", b"]52;c;", b"]8;;", b"]", b"X", b"_"];
                out.extend_from_slice(kinds[dice.below(6)]);
                let length = [0_usize, 5, 40, 70, 400, 2000][dice.below(6)];
                let body = "abc;d\u{1}ä✓".as_bytes();
                let start = dice.below(body.len());
                out.extend((0..length).map(|index| body[(start + index) % body.len()]));
                let ends: [&[u8]; 5] = [b"\x07", b"\x1b\\", b"\x18", b"\x1a", b""];
                out.extend_from_slice(ends[dice.below(5)]);
            }
            6 => {
                out.extend_from_slice(b"\x1bP1$q");
                out.extend(std::iter::repeat_n(b'm', 300));
                out.extend_from_slice(b"\x1b\\");
            }
            7 => out.push(dice.roll() as u8),
            8 => out.extend_from_slice(b"\xff\xc3(\xe2\x82z"),
            9 => out.extend_from_slice(b"\r\n\t\x08"),
            10 => out.extend_from_slice(b"x\x1b[5b"),
            _ => out.push(0x1B),
        }
    }
    out.push(0x18);
    out
}

/// `bytes` cut into pieces at places the dice choose.
fn cut<'a>(dice: &mut Dice, bytes: &'a [u8]) -> Vec<&'a [u8]> {
    let mut pieces = Vec::new();
    let mut rest = bytes;
    while !rest.is_empty() {
        let length = (1 + dice.below(40)).min(rest.len());
        let (piece, behind) = rest.split_at(length);
        pieces.push(piece);
        rest = behind;
    }
    pieces
}

/// The audit's case (T-3): `ESC NUL ]` begins a control string for the
/// parser. The state machine Mimir kept beside it was back in plain text
/// after the NUL and counted nothing.
///
/// Fails if the sieve does not leave out what is beyond `limits.string`
/// (the branch `self.silent >= limit` in `Sieve::feed`).
#[test]
fn a_control_string_begun_behind_a_control_character_has_the_limit_too() {
    for start in [&b"\x1b]0;"[..], b"\x1b\x00]0;", b"\x1b\x7f\x00\x80]0;"] {
        let mut output = start.to_vec();
        output.extend(std::iter::repeat_n(b'a', 5000));
        output.extend_from_slice(b"\x07after");

        let (bytes, _) = sieved(&[&output], LIMITS);

        let strings: Vec<_> = seen(&bytes)
            .into_iter()
            .filter_map(|seen| match seen {
                Seen::Osc(string, _) => Some(string),
                _ => None,
            })
            .collect();
        assert_eq!(strings.len(), 1, "{:?}", start.escape_ascii());
        assert!(
            strings[0].len() <= STRING,
            "{} bytes kept",
            strings[0].len()
        );
        assert!(strings[0].starts_with(b"0;aaa"));
        assert!(
            bytes.ends_with(b"\x07after"),
            "the string ends where it ends"
        );
    }
}

/// The promise as a whole, for output that means harm: whatever comes,
/// the parser behind the sieve keeps no control string longer than the
/// limit (and the three bytes that may end a character), and reports
/// everything else exactly as a parser that gets the output unsieved.
#[test]
fn no_string_is_longer_than_the_limit_and_nothing_else_is_changed() {
    let mut dice = Dice(0x2545_F491_4F6C_DD1D);
    for round in 0..300 {
        let output = hostile(&mut dice, 1 + round % 40);
        let (bytes, _) = sieved(&cut(&mut dice, &output), LIMITS);

        let whole = seen(&output);
        let behind = seen(&bytes);
        assert_eq!(whole.len(), behind.len(), "round {round}");
        for (whole, behind) in whole.iter().zip(&behind) {
            match (whole, behind) {
                (Seen::Osc(whole, whole_bell), Seen::Osc(behind, behind_bell)) => {
                    assert_eq!(whole_bell, behind_bell, "round {round}");
                    assert!(
                        behind.len() <= STRING + 3,
                        "round {round}: {}",
                        behind.len()
                    );
                    assert!(whole.starts_with(behind), "round {round}");
                }
                _ => assert_eq!(whole, behind, "round {round}"),
            }
        }
    }
}

/// A string that is within the limit is not touched, to its last byte and
/// whatever ends it.
#[test]
fn a_string_within_the_limit_arrives_whole() {
    let body = "0;".to_owned() + &"ä✓".repeat(12);
    assert_eq!(body.len() + 1, STRING - 1);
    for end in [&b"\x07"[..], b"\x1b\\"] {
        let mut output = b"\x1b]".to_vec();
        output.extend_from_slice(body.as_bytes());
        output.extend_from_slice(end);
        output.extend_from_slice(b"x");

        let (bytes, _) = sieved(&[&output], LIMITS);

        assert_eq!(bytes, output);
    }
}

/// The grid must not depend on where a read of the PTY happened to end.
#[test]
fn the_pieces_the_output_comes_in_change_nothing() {
    let limits = Limits {
        repeat: 3,
        ..LIMITS
    };
    let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
    for round in 0..300 {
        let output = hostile(&mut dice, 1 + round % 40);
        let whole = sieved(&[&output], limits);
        let in_pieces = sieved(&cut(&mut dice, &output), limits);
        assert_eq!(whole, in_pieces, "round {round}");
        let single: Vec<&[u8]> = output.chunks(1).collect();
        assert_eq!(
            whole,
            sieved(&single, limits),
            "round {round}, byte by byte"
        );
        // Also what the output costs, and where.
        let cost = costs(&[&output], limits);
        assert_eq!(
            cost,
            costs(&cut(&mut dice, &output), limits),
            "round {round}"
        );
        assert_eq!(cost, costs(&single, limits), "round {round}, byte by byte");
    }
}

/// What the sieve relies on (2): a parser that reads text reports
/// something for every character, so it is never silent for more than the
/// three bytes of a character that is not whole yet.
#[test]
fn a_parser_that_reads_text_is_never_silent_for_more_than_a_character() {
    let mut dice = Dice(0x0123_4567_89AB_CDEF);
    let alphabet: [&[u8]; 8] = [
        b"a",
        b"\n",
        b"\x00",
        b"\x7f",
        "ä".as_bytes(),
        "✓🎉".as_bytes(),
        b"\xff\xc3",
        b"\xe2\x82\x9c\x80",
    ];
    let mut parser = Parser::new();
    let mut silent = 0;
    for _ in 0..20_000 {
        for byte in alphabet[dice.below(alphabet.len())] {
            let mut record = Record::default();
            parser.advance(&mut record, &[*byte]);
            silent = if record.0.is_empty() { silent + 1 } else { 0 };
            assert!(silent <= 3, "silent for {silent} bytes of text");
        }
    }
}

/// What the sieve relies on (3) and (4): a string grows only while the
/// parser is silent, and an escape, a cancel, a substitute or, for a
/// control string, a bell ends it wherever the parser is.
#[test]
fn a_string_grows_in_silence_and_these_bytes_end_it() {
    for start in [
        &b"\x1b]"[..],
        b"\x1bX",
        b"\x1b^",
        b"\x1b_",
        b"\x1b[1;2",
        b"\x1bP1$q",
    ] {
        for end in [&b"\x18"[..], b"\x1a", b"\x1b\\"] {
            let mut output = start.to_vec();
            output.extend_from_slice(b"body");
            output.extend_from_slice(end);
            output.extend_from_slice(b"x");
            assert_eq!(
                seen(&output).last(),
                Some(&Seen::Print('x')),
                "{:?} is over after {:?}",
                start.escape_ascii(),
                end.escape_ascii()
            );
        }
    }
    assert_eq!(
        seen(b"\x1b]body\x07x"),
        [Seen::Osc(b"body".to_vec(), true), Seen::Print('x')]
    );
    // Nothing is reported while the string grows.
    let mut parser = Parser::new();
    let mut record = Record::default();
    parser.advance(&mut record, b"\x1b]");
    parser.advance(&mut record, &[b'a'; 500]);
    assert_eq!(record.0, []);
}

/// Where the screen and the scrollback are erased, as the parser reads the
/// sequences: also behind bytes it passes over (`ESC NUL [ 3 J`, named in
/// T-3), and by the first parameter alone, as the library goes by it.
///
/// Fails without `Watch::csi_dispatch` and `Watch::esc_dispatch` setting
/// `found`.
#[test]
fn erasing_is_found_where_the_parser_finds_it() {
    let marks = |output: &[u8]| sieved(&[output], LIMITS).1;
    assert_eq!(marks(b"ab\x1b[2Jc"), [(6, Sign::ScreenErased)]);
    assert_eq!(marks(b"\x1b[3J"), [(4, Sign::ScrollbackErased)]);
    assert_eq!(marks(b"\x1bc"), [(2, Sign::ScrollbackErased)]);
    assert_eq!(marks(b"\x1b\x00[3J"), [(5, Sign::ScrollbackErased)]);
    assert_eq!(marks(b"\x1b\x00c"), [(3, Sign::ScrollbackErased)]);
    assert_eq!(marks(b"\x1b[2;5J"), [(6, Sign::ScreenErased)]);
    assert_eq!(marks(b"\x1b[\n2J"), [(5, Sign::ScreenErased)]);
    // Other sequences, and these with something between parameter and end.
    assert_eq!(
        marks(b"\x1b[J\x1b[0J\x1b[1J\x1b[?2J\x1b[2 J\x1b[2K\x1b(c"),
        []
    );
    // Where a synchronized update begins, as the library reads it.
    assert_eq!(marks(b"\x1b[?2026h"), [(8, Sign::UpdateBegins)]);
    assert_eq!(marks(b"\x1b[?25;2026h"), [(11, Sign::UpdateBegins)]);
    assert_eq!(marks(b"\x1b[?2026l\x1b[2026h\x1b[?2027h\x1b[?1:2026h"), []);
    // An escape ends a string; without one the bytes are its text.
    assert_eq!(marks(b"\x1b]0;\x1b[2J"), [(8, Sign::ScreenErased)]);
    assert_eq!(marks(b"\x1b]0;[2J\x07"), []);
}

/// Finding TB-7 of the review of this branch: Mimir's own name means
/// nothing in the output of a pane. What stands behind it is left out
/// before the grid library gets it, whatever the name, and nothing is
/// found in it.
///
/// Fails without `OWN_NAME` in `Sieve::limit`.
#[test]
fn nothing_behind_mimirs_name_reaches_the_grid() {
    for name in [
        "picture;begins",
        "picture;ends",
        "update;ends",
        "anything;later",
    ] {
        for end in [&b"\x07"[..], b"\x1b\\"] {
            let mut output = b"a\x1b]mimir;".to_vec();
            output.extend_from_slice(name.as_bytes());
            output.extend_from_slice(end);
            output.extend_from_slice(b"b");
            let mut expected = b"a\x1b]mimir;".to_vec();
            expected.extend_from_slice(end);
            expected.extend_from_slice(b"b");

            let whole = sieved(&[&output], LIMITS);
            let single: Vec<&[u8]> = output.chunks(1).collect();

            assert_eq!(whole, (expected, Vec::new()), "{name}");
            assert_eq!(sieved(&single, LIMITS), whole, "{name}, byte by byte");
        }
    }
}

/// A piece of a sequence that is held back comes out as it went in once
/// the sequence turns out to be no repeat, or ends.
#[test]
fn what_is_held_back_is_handed_on_unchanged() {
    for output in [
        &b"\x1b[1;31mred\x1b[0m"[..],
        b"a\x1b[5bc",
        b"\x1b\x1b\x1b[m",
        b"\x1b]0;a title\x07",
        b"\x1b[38;2;1;2;3;48;2;4;5;6;1;3;4;9mlong",
        b"\x1b(B\x1b)0\x1b=\x1b>",
    ] {
        let single: Vec<&[u8]> = output.chunks(1).collect();
        assert_eq!(sieved(&single, LIMITS).0, output);
        assert_eq!(sieved(&[output], LIMITS).0, output);
    }
}

/// Finding T-4: `CSI n b` writes the character before it up to 65535
/// times, for ten bytes. The count is made as small as the grid before
/// the library sees the sequence.
///
/// Fails without the branch `count > limits.repeat` in `Sieve::feed`.
#[test]
fn a_repeat_is_made_as_small_as_the_grid() {
    let limits = Limits {
        repeat: 20,
        ..LIMITS
    };
    let small = |output: &[u8]| {
        let whole = sieved(&[output], limits).0;
        let single: Vec<&[u8]> = output.chunks(1).collect();
        assert_eq!(sieved(&single, limits).0, whole, "byte by byte");
        whole
    };

    assert_eq!(small(b"x\x1b[9999b!"), b"x\x1b[20b!");
    assert_eq!(small(b"x\x1b[65535b"), b"x\x1b[20b");
    assert_eq!(small(b"x\x1b[21;7b"), b"x\x1b[20b");
    // Behind bytes the parser passes over, too.
    assert_eq!(small(b"x\x1b\x00[9999b"), b"x\x1b[20b");
    // What fits stays as it is, to the byte.
    assert_eq!(small(b"x\x1b[20b"), b"x\x1b[20b");
    assert_eq!(small(b"x\x1b[b\x1b[0b\x1b[7b"), b"x\x1b[b\x1b[0b\x1b[7b");
    // Other sequences that end in the same letter are none.
    assert_eq!(small(b"\x1b[9999 b\x1b[?9999b"), b"\x1b[9999 b\x1b[?9999b");
    assert_eq!(small(b"\x1b]0;\x1b[9999b\x07"), b"\x1b]0;\x1b[20b\x07");
    assert_eq!(small(b"\x1b]0;[9999b\x07"), b"\x1b]0;[9999b\x07");
}

/// A repeat that is written too long to be held back is not carried out
/// at all: a cancel takes the place of its last byte.
#[test]
fn a_padded_repeat_beyond_the_limit_is_cancelled() {
    let limits = Limits {
        repeat: 20,
        ..LIMITS
    };
    let mut output = b"x\x1b[".to_vec();
    output.extend(std::iter::repeat_n(b'0', 40));
    output.extend_from_slice(b"9999b!");

    for pieces in [
        vec![&output[..]],
        output.chunks(1).collect(),
        output.chunks(7).collect(),
    ] {
        let (bytes, _) = sieved(&pieces, limits);

        let mut expected = output.clone();
        let last = expected.len() - 2;
        expected[last] = 0x18;
        assert_eq!(bytes, expected);
        let reported = seen(&bytes);
        assert!(
            !reported.iter().any(|seen| matches!(seen, Seen::Csi(..))),
            "{reported:?}"
        );
        assert_eq!(reported.last(), Some(&Seen::Print('!')));
    }
}

/// The work of repeats is counted, for whoever feeds in slices.
#[test]
fn the_characters_of_repeats_are_counted() {
    let limits = Limits {
        repeat: 20,
        ..LIMITS
    };
    // Each right behind its sequence: nine bytes are handed on for the
    // second, whose count is made smaller.
    assert_eq!(
        costs(&[&b"x\x1b[5b\x1b[9999b\x1b[b"[..]], limits),
        [(5, 5), (10, 20), (13, 1)]
    );
}

/// Finding TB-4 of the review of this branch: work was counted for repeats
/// alone. Every sequence that makes the library work on the whole screen
/// counts as a screen now, one that works on a row as a row, and only
/// what is known to be cheap counts nothing.
///
/// Fails without `Watch::costs` in `csi_dispatch` and `esc_dispatch`.
#[test]
fn a_sequence_counts_as_the_work_it_is() {
    let work = |output: &[u8]| -> usize {
        let all = costs(&[output], LIMITS);
        all.iter().map(|(_, cells)| cells).sum()
    };
    // The review's list, each a screen (1000 cells here).
    for screen in [
        &b"\x1bc"[..],
        b"\x1b#8",
        b"\x1b[?1049h",
        b"\x1b[?1049l",
        b"\x1b[?25;1049h",
        b"\x1b[?3h",
        b"\x1b[?47l",
        b"\x1b[5S",
        b"\x1b[5T",
        b"\x1b[5L",
        b"\x1b[5M",
        b"\x1b[2J",
        b"\x1b[J",
        b"\x1b[?2J",
        // And what nobody knows.
        b"\x1b[5z",
        b"\x1b[5 z",
        b"\x1bn",
        b"\x1b#3",
    ] {
        assert_eq!(work(screen), 1000, "{:?}", screen.escape_ascii());
    }
    for row in [
        &b"\x1b[K"[..],
        b"\x1b[2K",
        b"\x1b[5X",
        b"\x1b[5@",
        b"\x1b[5P",
        b"\x1b[?K",
    ] {
        assert_eq!(work(row), 10, "{:?}", row.escape_ascii());
    }
    // What a program writes all the time costs its bytes.
    let cheap: &[u8] = b"text\r\n\x1b[1;31m\x1b[0m\x1b[5;5H\x1b[A\x1b[10G\x1b[?25l\x1b[?2004h\
        \x1b[?1000h\x1b[?2026h\x1b[?2026l\x1b[1;10r\x1b[s\x1b[u\x1b7\x1b8\x1b(B\x1b)0\x1b=\x1b>\
        \x1bM\x1bD\x1bE\x1bH\x1b[6n\x1b[c\x1b[>c\x1b[18t\x1b[22t\x1b[4h\x1b[4l\x1b[2 q\
        \x1b[?2026$p\x1b]0;title\x1b\\\x1b]8;;\x07\x1b[3g\x1b[2I\x1b[2Z\x1b[5d\x1b[5e\x1b[5;5f";
    assert_eq!(work(cheap), 0);
    // A sequence the library does not take whole does nothing.
    assert_eq!(work(b"\x1b[!!!2J"), 0);
    assert_eq!(work(b"\x1b[2J\x1b[K\x1b[2J"), 2010);
}
