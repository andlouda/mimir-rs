//! What output may cost (docs/SPEC.md, "Was Ausgabe kosten darf"): a host
//! and the programs on it are not trusted, and nothing they write may fill
//! the memory or stop the window. The inputs here are small on purpose (the
//! tests run under a memory limit on a small machine): a limit is shown by
//! what a few bytes leave behind, never by carrying out the attack.

use mimir_term::limits::{MAX_CONTROL_STRING, MAX_MARKS, MAX_TITLE, MAX_TITLE_STACK};
use mimir_term::{Terminal, TerminalEvent, TerminalOptions};

/// Finding T-3 of the audit of the terminal (24 December 2026): the parser
/// stays behind an escape while control characters come, so `ESC NUL ]`
/// begins a control string. The state machine Mimir kept beside the parser
/// did not know that and let such a string through without any limit.
///
/// Fails if the limit is taken by anything but the parser itself: with the
/// `Scan` of before, the whole write arrives (2.25 MiB).
#[test]
fn a_control_string_begun_behind_a_control_character_is_cut_too() {
    let options = TerminalOptions {
        clipboard_write: true,
        ..TerminalOptions::default()
    };
    for start in [&b"\x1b\x00]52;c;"[..], b"\x1b\x7f\x0a]52;c;"] {
        let mut term = Terminal::with_options(80, 24, options);
        let mut events = term.feed(start);
        // "QUFB" is "AAA"; 3 MiB of it.
        let chunk = b"QUFB".repeat(16 * 1024);
        for _ in 0..48 {
            events.extend(term.feed(&chunk));
        }

        events.extend(term.feed(b"\x07after"));

        assert!(
            term.all_text().ends_with("after"),
            "the string ends where it ends"
        );
        for event in &events {
            match event {
                TerminalEvent::ClipboardWrite { text, .. } => {
                    assert!(text.len() <= 1 << 20, "{} bytes got through", text.len())
                }
                other => panic!("unexpected {other:?}"),
            }
        }
    }
}

/// The same gap hid from Mimir that a program erased the screen and the
/// scrollback: `clear; cat file` then lost the output of the command
/// (tests/command_output.rs has the case without the control character).
///
/// Fails without `Sign::ScreenErased` and `Sign::ScrollbackErased` coming
/// from what the parser reports (`Watch::csi_dispatch` in sieve.rs).
#[test]
fn erasing_behind_a_control_character_is_noticed() {
    let mut term = Terminal::new(80, 24, 1000);
    term.feed(b"before\r\nbefore\r\nbefore\r\n$ clear; cat file");
    term.mark_command_submitted();

    term.feed(b"\r\n\x1b\x00[H\x1b\x00[2J\x1b\x00[3Jone\r\ntwo\r\n$ ");

    let output = term.last_command_output().expect("the output is found");
    assert_eq!(output.text, "one\ntwo");
    assert!(output.complete);
}

/// How many characters each column of a row holds: its letter and the
/// characters without width on it.
fn characters_by_column(term: &Terminal, line: i32) -> Vec<usize> {
    let mut counts = vec![0; term.columns()];
    for character in term.row_chars(line) {
        counts[character.column] += 1;
    }
    counts
}

/// The most characters any cell of the terminal holds, scrollback included.
fn most_in_a_cell(term: &Terminal) -> usize {
    let top = -(term.history_size() as i32);
    let bottom = term.screen_lines() as i32 - 1;
    (top..=bottom)
        .flat_map(|line| characters_by_column(term, line))
        .max()
        .unwrap_or(0)
}

/// Finding T-1: the grid library keeps the characters without width of a
/// cell in a list without an end.
///
/// Fails without the cut in `Guard::input` (guard.rs) and the bound of the
/// readers (`cells.rs`) together: 40 marks stay. The cut alone is held by
/// [`a_terminal_keeps_no_more_than_a_multiple_of_what_it_was_fed`].
#[test]
fn a_cell_keeps_a_few_characters_without_width_and_drops_the_rest() {
    let mut term = Terminal::new(20, 4, 10);

    term.feed(format!("a{}b", "\u{301}".repeat(40)).as_bytes());

    assert_eq!(characters_by_column(&term, 0)[..2], [1 + MAX_MARKS, 1]);
    // The letter is still there, with the first marks; the rest is gone.
    assert_eq!(
        term.row_text(0),
        format!("a{}b", "\u{301}".repeat(MAX_MARKS))
    );
    let runs = term.row_runs(0);
    assert_eq!(runs[0].text.chars().count(), 1 + MAX_MARKS);
    assert_eq!(runs[0].width, 1);
}

/// The same by repeating: `CSI n b` repeats the character before it, a
/// mark as well, 65535 times for nine bytes. This is the output that takes
/// gigabytes (the audit counts 262 KiB a sequence); three of them are
/// enough to see whether the limit holds.
///
/// Fails without the cut in `Guard::input` and the bound of the readers
/// together: the cell holds 196 606 marks.
#[test]
fn repeating_a_character_without_width_fills_no_cell_either() {
    let mut term = Terminal::new(20, 4, 10);

    term.feed("a\u{301}".as_bytes());
    for _ in 0..3 {
        term.feed(b"\x1b[65535b");
    }

    assert_eq!(most_in_a_cell(&term), 1 + MAX_MARKS);
    assert_eq!(
        term.row_text(0),
        format!("a{}", "\u{301}".repeat(MAX_MARKS))
    );
}

/// The library chooses the cell for such a character by where the cursor
/// is: the cell before it, its own cell while the row is full, the first
/// cell of a wide character. The limit holds in each of them, and a wide
/// character stays wide.
///
/// Fails if `Guard::cell_for_marks` looks at another cell than the library
/// writes to, or if the cut loses the sign of a wide character or the
/// character itself (finding TB-3 of the review of this branch: the
/// library's `clear_wide` blanks the cell, and the ninth mark took the
/// letter with it).
#[test]
fn the_limit_holds_wherever_the_cursor_is() {
    let marks = "\u{301}".repeat(30);

    // At the very beginning: there is no cell before the cursor.
    let mut term = Terminal::new(6, 3, 10);
    term.feed(marks.as_bytes());
    assert_eq!(most_in_a_cell(&term), 1 + MAX_MARKS);

    // On a wide character, which has two cells.
    let mut term = Terminal::new(6, 3, 10);
    term.feed(format!("日{marks}").as_bytes());
    assert_eq!(most_in_a_cell(&term), 1 + MAX_MARKS);
    let wide = term.row_chars(0)[0];
    assert_eq!((wide.character, wide.column, wide.width), ('日', 0, 2));

    // In the last column, where the row is full and the cursor waits.
    let mut term = Terminal::new(6, 3, 10);
    term.feed(format!("abcdef{marks}").as_bytes());
    assert_eq!(characters_by_column(&term, 0)[5], 1 + MAX_MARKS);
    assert_eq!(
        term.row_text(0),
        format!("abcdef{}", "\u{301}".repeat(MAX_MARKS))
    );
    assert_eq!(most_in_a_cell(&term), 1 + MAX_MARKS);

    // Coming back to a cell again and again.
    let mut term = Terminal::new(6, 3, 10);
    term.feed(b"a");
    for _ in 0..10 {
        term.feed("\u{301}\u{301}\u{301}\x1b[C\x1b[D".as_bytes());
    }
    assert_eq!(most_in_a_cell(&term), 1 + MAX_MARKS);
    assert_eq!(
        term.row_text(0),
        format!("a{}", "\u{301}".repeat(MAX_MARKS))
    );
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

/// Output of a program that means harm, `parts` pieces of it: marks,
/// repeats, titles put aside, links, strings that never end, between text
/// that moves the cursor every which way.
fn hostile(dice: &mut Dice, parts: usize) -> Vec<u8> {
    let pieces: [&[u8]; 24] = [
        b"a",
        b"bc d",
        "日本".as_bytes(),
        "\u{301}".as_bytes(),
        "\u{301}\u{200d}\u{fe0f}\u{202e}".as_bytes(),
        b"\x1b[65535b",
        b"\x1b[7b",
        b"\r\n",
        b"\r",
        b"\x08",
        b"\x1b[C",
        b"\x1b[D",
        b"\x1b[A",
        b"\x1b[4h",
        b"\x1b[4l",
        b"\x1b[2J\x1b[H",
        b"\x1b[?7l",
        b"\x1b[?7h",
        b"\x1b]0;a title that is put aside over and over\x07",
        b"\x1b[22t",
        b"\x1b[23t",
        b"\x1b]8;id=x;https://example.org/a/long/enough/target\x07",
        b"\x1b]8;;\x07",
        b"\x1b\x00]2;",
    ];
    let mut out = Vec::new();
    for _ in 0..parts {
        out.extend_from_slice(pieces[dice.below(pieces.len())]);
    }
    out
}

/// Whatever comes, and wherever the pieces of it end: no cell holds more
/// than the limit.
///
/// Fails without the cut in `Guard::input`.
#[test]
fn no_output_fills_a_cell() {
    let mut dice = Dice(0x853C_49E6_748F_EA9B);
    for round in 0..60 {
        let mut term = Terminal::new(2 + round % 7, 1 + round % 4, 6);
        let output = hostile(&mut dice, 300);
        for piece in output.chunks(1 + round % 61) {
            term.feed(piece);
        }
        let most = most_in_a_cell(&term);
        assert!(most <= 1 + MAX_MARKS, "round {round}: {most} in a cell");
    }
}

fn titles(events: &[TerminalEvent]) -> Vec<&TerminalEvent> {
    events
        .iter()
        .filter(|event| matches!(event, TerminalEvent::Title(_)))
        .collect()
}

/// Finding T-2: `CSI 22 t` puts a copy of the title aside, and the library
/// keeps up to 4096 of them: a title of 1 MiB once and 20 KiB of pushes
/// were 4 GiB.
///
/// Fails without the count in `Guard::push_title`: every one of the 200
/// titles put aside comes back.
#[test]
fn a_program_can_put_only_a_few_titles_aside() {
    let mut term = Terminal::new(20, 4, 10);
    term.feed(b"\x1b]0;a title\x07");
    for _ in 0..200 {
        term.feed(b"\x1b[22t");
    }

    let mut back = 0;
    for _ in 0..200 {
        back += titles(&term.feed(b"\x1b[23t")).len();
    }

    assert_eq!(back, MAX_TITLE_STACK);
}

/// Taking a title back reports it, and the pair of sequences is ten
/// bytes: one piece of output queued tens of thousands of titles, each a
/// text of its own, before anybody looked at them.
///
/// Fails without the place of the title in `Requests::send_event`
/// (requests.rs): 1000 events.
#[test]
fn of_many_titles_in_one_piece_of_output_only_the_last_is_told() {
    let mut term = Terminal::new(20, 4, 10);
    let mut output = b"\x1b]0;first\x07".to_vec();
    for _ in 0..1000 {
        output.extend_from_slice(b"\x1b[22t\x1b[23t\x07");
    }
    output.extend_from_slice(b"\x1b]0;last\x07");

    let events = term.feed(&output);

    assert_eq!(
        events,
        [
            TerminalEvent::Title(Some("last".to_owned())),
            TerminalEvent::Bell
        ]
    );
}

/// A title is cut before the library keeps it, so the copies put aside
/// are short as well: what comes back is as long as what was told.
#[test]
fn a_title_that_comes_back_is_as_short_as_the_one_that_was_set() {
    let mut term = Terminal::new(20, 4, 10);
    let long = "ä".repeat(3000);
    term.feed(format!("\x1b]0;{long}\x07\x1b[22t\x1b]0;other\x07").as_bytes());

    let events = term.feed(b"\x1b[23t");

    assert_eq!(
        events,
        [TerminalEvent::Title(Some("ä".repeat(MAX_TITLE / 2)))]
    );
}

/// Only a write to the clipboard, in a terminal that takes such writes,
/// may be long. A string that begins any other way has the small limit,
/// also behind bytes the parser passes over: at worst a write is lost
/// that no program sends so.
///
/// Fails if `Terminal::advance` gives every string the long limit: the
/// second write arrives whole.
#[test]
fn only_a_write_to_the_clipboard_may_be_long() {
    let options = TerminalOptions {
        clipboard_write: true,
        ..TerminalOptions::default()
    };
    // 6000 bytes of "A".
    let payload = "QUFB".repeat(2000);
    let written = |events: Vec<TerminalEvent>| {
        events
            .into_iter()
            .filter_map(|event| match event {
                TerminalEvent::ClipboardWrite { text, .. } => Some(text.len()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };

    let mut term = Terminal::with_options(80, 24, options);
    let events = term.feed(format!("\x1b]52;c;{payload}\x07").as_bytes());
    assert_eq!(written(events), [6000]);

    let mut term = Terminal::with_options(80, 24, options);
    let events = term.feed(format!("\x1b\x00]52;c;{payload}\x07after").as_bytes());
    for length in written(events) {
        assert!(length <= MAX_CONTROL_STRING, "{length} bytes got through");
    }
    assert_eq!(term.row_text(0), "after");

    // And none where the profile does not allow such writes at all. The
    // string passes the sieve there as well (every grid of a pane sieves
    // alike); the grid library does not take it.
    let mut term = Terminal::new(80, 24, 10);
    let events = term.feed(format!("\x1b]52;c;{payload}\x07after").as_bytes());
    assert_eq!(events, []);
    assert_eq!(term.row_text(0), "after");
}

/// The rule itself (docs/SPEC.md, "Was Ausgabe kosten darf"): beside its
/// grid a terminal keeps at most a fixed multiple of the bytes it was fed,
/// and a fixed amount for titles. For output that means harm, in grids of
/// every small size and wherever the pieces end.
///
/// Fails without any one of: the cut of marks (`Guard::input`), of the
/// title (`Guard::set_title`), of the titles put aside
/// (`Guard::push_title`), of the target of a link (`Guard::set_hyperlink`).
#[test]
fn a_terminal_keeps_no_more_than_a_multiple_of_what_it_was_fed() {
    let for_titles = (1 + MAX_TITLE_STACK) * MAX_TITLE;
    let kept_within = |term: &Terminal, fed: usize, what: &str| {
        let kept = term.kept_beside_the_grid();
        assert!(
            kept <= 8 * fed + for_titles,
            "{what}: {kept} bytes kept for {fed} bytes of output"
        );
        assert!(
            term.history_size() <= 6,
            "{what}: the scrollback has its limit"
        );
    };

    // The two inputs of the audits: a mark repeated, a long title put
    // aside again and again.
    let mut term = Terminal::new(20, 4, 6);
    let mut fed = term_fed(&mut term, "a\u{301}".as_bytes());
    // Often enough that the marks weigh more than what is granted for titles.
    for _ in 0..500 {
        fed += term_fed(&mut term, b"\x1b[65535b");
    }
    kept_within(&term, fed, "a mark repeated");

    let mut term = Terminal::new(20, 4, 6);
    let title = format!("\x1b]0;{}\x07", "t".repeat(20_000));
    let mut fed = term_fed(&mut term, title.as_bytes());
    // Few enough that eight times the output is less than what the titles would
    // be without the cut.
    for _ in 0..1000 {
        fed += term_fed(&mut term, b"\x1b[22t");
    }
    kept_within(&term, fed, "a title put aside");

    // Forty links, each with a name and a target that are far too long,
    // each on a cell of its own.
    let mut term = Terminal::new(20, 4, 6);
    let mut fed = 0;
    for index in 0..40 {
        let name = "i".repeat(2000);
        let target = "u".repeat(20_000);
        let link = format!("\x1b]8;id={index}{name};https://{index}/{target}\x07x");
        fed += term_fed(&mut term, link.as_bytes());
    }
    let kept = term.kept_beside_the_grid();
    assert!(
        kept <= 40 * (2052 + 256),
        "{kept} bytes kept for forty links"
    );
    kept_within(&term, fed, "long links");

    let mut dice = Dice(0xD1B5_4A32_D192_ED03);
    for round in 0..60 {
        let mut term = Terminal::new(2 + round % 7, 1 + round % 4, 6);
        let output = hostile(&mut dice, 300);
        let mut fed = 0;
        for piece in output.chunks(1 + round % 61) {
            fed += term_fed(&mut term, piece);
            kept_within(&term, fed, "hostile output");
        }
    }
}

/// Feeds `bytes` and says how many they were.
fn term_fed(term: &mut Terminal, bytes: &[u8]) -> usize {
    term.feed(bytes);
    bytes.len()
}

/// Finding T-4: a repeat writes its character once into every cell of the
/// screen at most. More could only push the same rows into the scrollback
/// again, 65535 characters for ten bytes.
///
/// Fails without the limit in `Terminal::advance`
/// (`repeat: repeat_limit(..)`): the repeat fills the scrollback.
#[test]
fn a_repeat_writes_one_screen_at_most() {
    let mut term = Terminal::new(10, 2, 1000);

    term.feed(b"x\x1b[65535b");

    assert_eq!(term.all_text(), "x".repeat(1 + 10 * 2));
    assert!(term.history_size() <= 2, "{} rows", term.history_size());

    // A thousand of them are a thousand screens, not 65 million
    // characters: the scrollback holds what a thousand screens push into
    // it and no more.
    let mut term = Terminal::new(10, 2, 5000);
    term.feed(b"x");
    for _ in 0..1000 {
        term.feed(b"\x1b[65535b");
    }
    assert!(
        term.history_size() <= 2 * 1000,
        "{} rows",
        term.history_size()
    );
}
