//! Output reaches `Terminal::feed` in chunks that end anywhere, also inside a
//! multi-byte character: a PTY read stops where the buffer ends, and tmux
//! cuts `%output` without looking at characters. The grid must not depend on
//! where the cuts are.

use mimir_term::Terminal;

/// Found by probe 5 (docs/PROBE-RESULTS.md). vte 0.15.0, the parser behind
/// alacritty_terminal 0.26.0, drops a character in one case: a chunk ends
/// after the first byte of a two-byte character, and the next chunk goes on
/// with the second byte, one ASCII character and another multi-byte
/// character ("ü ✓" cut inside the "ü" loses the space). The cause is
/// `Parser::advance_partial_utf8`, which prints one character but reports
/// all valid bytes of its four-byte buffer as consumed.
///
/// `Terminal::feed` therefore holds back an incomplete character at the end
/// of a chunk. Without that this test fails at bytes 1 and 13.
#[test]
fn text_is_the_same_wherever_a_chunk_ends() {
    let text = "00936 | äöü ✓ → │ é à 日本語 🎉 end";
    let bytes = text.as_bytes();
    for first in 1..bytes.len() {
        for second in first..bytes.len() {
            let mut term = Terminal::new(80, 24, 100);
            term.feed(&bytes[..first]);
            term.feed(&bytes[first..second]);
            term.feed(&bytes[second..]);
            assert_eq!(
                term.all_text(),
                text,
                "chunks end at bytes {first} and {second}"
            );
        }
    }
}

/// `Terminal::feed` hands a long chunk to the parser in pieces. Wherever a
/// piece ends, no character may be lost: with the text shifted by one byte
/// at a time, every cut position inside a multi-byte character occurs.
#[test]
fn a_long_chunk_loses_nothing_wherever_it_is_cut_inside() {
    let line = "ä ö ü ✓ → │ é 日本 🎉 ";
    for shift in 0..8 {
        let text = format!("{}{}", "x".repeat(shift), line.repeat(700));
        assert!(text.len() > 20_000);
        let mut term = Terminal::new(120, 24, 2000);

        term.feed(text.as_bytes());

        let shown = term.all_text().replace('\n', "");
        assert!(
            shown == text.trim_end(),
            "with {shift} bytes in front, {} of {} characters arrived",
            shown.chars().count(),
            text.trim_end().chars().count()
        );
    }
}
