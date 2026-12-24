//! What a program asks of the terminal: answers to its queries, the title,
//! the bell, the clipboard. The owner of the terminal gets these as events
//! and decides what happens.

use mimir_term::{Rgb, Terminal, TerminalEvent, TerminalOptions};

fn terminal() -> Terminal {
    Terminal::new(80, 24, 100)
}

fn reply(text: &str) -> TerminalEvent {
    TerminalEvent::Reply(text.as_bytes().to_vec())
}

#[test]
fn plain_output_asks_for_nothing() {
    assert_eq!(terminal().feed(b"hello\r\n"), []);
}

#[test]
fn a_cursor_position_query_is_answered() {
    assert_eq!(terminal().feed(b"abc\x1b[6n"), [reply("\x1b[1;4R")]);
}

#[test]
fn a_device_attributes_query_is_answered() {
    assert_eq!(terminal().feed(b"\x1b[c"), [reply("\x1b[?6c")]);
}

#[test]
fn the_size_in_cells_is_answered() {
    assert_eq!(terminal().feed(b"\x1b[18t"), [reply("\x1b[8;24;80t")]);
}

#[test]
fn the_size_in_pixels_is_answered_from_the_cell_size() {
    let mut term = terminal();
    term.set_cell_size(9, 18);

    assert_eq!(term.feed(b"\x1b[14t"), [reply("\x1b[4;432;720t")]);
}

#[test]
fn a_colour_query_is_answered_from_the_palette() {
    let background = mimir_term::default_color(mimir_term::palette::BACKGROUND);
    // Black: a window that was cleared has this colour already, so the
    // interface need not paint it where every painted area costs time.
    assert_eq!(background, Rgb::from_hex(0x000000));

    assert_eq!(
        terminal().feed(b"\x1b]11;?\x07"),
        [reply("\x1b]11;rgb:0000/0000/0000\x07")]
    );
}

#[test]
fn a_colour_set_by_the_program_is_the_one_reported() {
    let mut term = terminal();
    term.feed(b"\x1b]11;#102030\x07");

    assert_eq!(
        term.color(mimir_term::palette::BACKGROUND),
        Rgb::from_hex(0x102030)
    );
    assert_eq!(
        term.feed(b"\x1b]11;?\x1b\\"),
        [reply("\x1b]11;rgb:1010/2020/3030\x1b\\")]
    );
}

#[test]
fn the_256_colours_follow_the_xterm_table() {
    let hex = |index| mimir_term::default_color(index).to_hex();
    assert_eq!(hex(16), 0x000000);
    assert_eq!(hex(21), 0x0000ff);
    assert_eq!(hex(67), 0x5f87af);
    assert_eq!(hex(196), 0xff0000);
    assert_eq!(hex(231), 0xffffff);
    assert_eq!(hex(232), 0x080808);
    assert_eq!(hex(255), 0xeeeeee);
}

#[test]
fn the_title_is_reported() {
    assert_eq!(
        terminal().feed(b"\x1b]0;build \xc3\xa4\x07"),
        [TerminalEvent::Title(Some("build ä".to_owned()))]
    );
}

#[test]
fn the_bell_is_reported() {
    assert_eq!(terminal().feed(b"\x07"), [TerminalEvent::Bell]);
}

#[test]
fn several_requests_keep_their_order() {
    assert_eq!(
        terminal().feed(b"\x1b[6n\x07\x1b[c"),
        [reply("\x1b[1;1R"), TerminalEvent::Bell, reply("\x1b[?6c")]
    );
}

// "aGVsbG8=" is "hello".
const CLIPBOARD_WRITE: &[u8] = b"\x1b]52;c;aGVsbG8=\x07";
const PRIMARY_WRITE: &[u8] = b"\x1b]52;p;aGVsbG8=\x07";
const CLIPBOARD_READ: &[u8] = b"\x1b]52;c;?\x07";

#[test]
fn a_clipboard_write_is_ignored_by_default() {
    assert_eq!(terminal().feed(CLIPBOARD_WRITE), []);
}

#[test]
fn a_clipboard_write_arrives_when_the_owner_allows_it() {
    let options = TerminalOptions {
        clipboard_write: true,
        ..TerminalOptions::default()
    };
    let mut term = Terminal::with_options(80, 24, options);

    assert_eq!(
        term.feed(CLIPBOARD_WRITE),
        [TerminalEvent::ClipboardWrite {
            primary: false,
            text: "hello".to_owned()
        }]
    );
    assert_eq!(
        term.feed(PRIMARY_WRITE),
        [TerminalEvent::ClipboardWrite {
            primary: true,
            text: "hello".to_owned()
        }]
    );
}

#[test]
fn a_clipboard_read_is_never_answered() {
    let options = TerminalOptions {
        clipboard_write: true,
        ..TerminalOptions::default()
    };

    assert_eq!(terminal().feed(CLIPBOARD_READ), []);
    assert_eq!(
        Terminal::with_options(80, 24, options).feed(CLIPBOARD_READ),
        []
    );
}

#[test]
fn bracketed_paste_is_tracked() {
    let mut term = terminal();
    assert!(!term.bracketed_paste());

    term.feed(b"\x1b[?2004h");
    assert!(term.bracketed_paste());

    term.feed(b"\x1b[?2004l");
    assert!(!term.bracketed_paste());
}

#[test]
fn a_control_string_is_cut_at_the_limit() {
    // The parser keeps such a string in memory until its end. Without a
    // limit, a program that never ends it takes all memory there is.
    let options = TerminalOptions {
        clipboard_write: true,
        ..TerminalOptions::default()
    };
    let mut term = Terminal::with_options(80, 24, options);
    let mut events = term.feed(b"\x1b]52;c;");
    // "QUFB" is "AAA"; 3 MiB of it.
    let chunk = b"QUFB".repeat(16 * 1024);
    for _ in 0..48 {
        events.extend(term.feed(&chunk));
    }

    events.extend(term.feed(b"\x07after"));

    assert_eq!(term.row_text(0), "after", "the string ends where it ends");
    for event in &events {
        match event {
            TerminalEvent::ClipboardWrite { text, .. } => {
                assert!(text.len() <= 1 << 20, "{} bytes got through", text.len())
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}

#[test]
fn a_long_clipboard_write_below_the_limit_arrives_whole() {
    let options = TerminalOptions {
        clipboard_write: true,
        ..TerminalOptions::default()
    };
    let mut term = Terminal::with_options(80, 24, options);
    let payload = "QUFB".repeat(25_000);

    let events = term.feed(format!("\x1b]52;c;{payload}\x07").as_bytes());

    assert_eq!(
        events,
        [TerminalEvent::ClipboardWrite {
            primary: false,
            text: "AAA".repeat(25_000)
        }]
    );
}

#[test]
fn a_title_is_cut_to_a_length_that_can_be_shown() {
    let mut term = terminal();
    let title = "ä".repeat(5_000);

    let events = term.feed(format!("\x1b]0;{title}\x07").as_bytes());

    assert_eq!(events, [TerminalEvent::Title(Some("ä".repeat(512)))]);
}

/// What goes to the program as an answer is typed into it, so no answer
/// may carry text the program chose, or the end of a line. Other terminals
/// answer the queries below with the title, with settings, with the names
/// of keys or with their own name; this one answers none of them, and the
/// list of known answers (`is_known_answer` in requests.rs) keeps an
/// update of the grid library from adding one unnoticed (finding T-10 of
/// the audit of the terminal of 24 December 2026).
///
/// The cases here pass with the pinned library alone; the list itself has
/// its tests beside it (`what_carries_text_or_another_end_is_no_answer`).
#[test]
fn queries_that_would_bring_text_back_are_not_answered() {
    for query in [
        // The title, and the name of the icon (xterm: CSI 21 t, CSI 20 t).
        &b"\x1b]0;rm -rf ~\x07\x1b[21t"[..],
        b"\x1b]1;rm -rf ~\x07\x1b[20t",
        // A setting, as it was set (DECRQSS).
        b"\x1bP$qm\x1b\\",
        b"\x1bP$q q\x1b\\",
        // The name of a key or of a capability (XTGETTCAP).
        b"\x1bP+q544e\x1b\\",
        // The name and version of the terminal (XTVERSION).
        b"\x1b[>q",
        b"\x1b[>0q",
        // The answerback (ENQ).
        b"\x05",
        // The clipboard (OSC 52), also where writing is allowed.
        b"\x1b]52;c;?\x07",
        b"\x1b]52;p;?\x1b\\",
        // The position of the window and its size on the screen.
        b"\x1b[13t",
        b"\x1b[19t",
        // A checksum of a part of the screen (DECRQCRA).
        b"\x1b[1;1;1;1;1;1*y",
        // The state of the cursor and of the tab stops (DECRQPSR).
        b"\x1b[1$w",
        b"\x1b[2$w",
    ] {
        for clipboard_write in [false, true] {
            let options = TerminalOptions {
                clipboard_write,
                ..TerminalOptions::default()
            };
            let mut term = Terminal::with_options(80, 24, options);

            let replies: Vec<_> = term
                .feed(query)
                .into_iter()
                .filter(|event| matches!(event, TerminalEvent::Reply(_)))
                .collect();

            assert_eq!(replies, [], "{:?}", query.escape_ascii().to_string());
        }
    }
}

/// Every answer there is has numbers in it and nothing else of the
/// program's, whatever the program wrote before it asked.
#[test]
fn no_answer_carries_what_the_program_wrote() {
    let mut term = terminal();
    term.feed(b"\x1b]0;$(reboot)\x07\x1b]8;;https://example.org/$(reboot)\x07$(reboot)\r\n");

    let queries: &[u8] = b"\x1b[c\x1b[>c\x1b[5n\x1b[6n\x1b[?6n\x1b[14t\x1b[18t\
        \x1b[?2026$p\x1b[?1$p\x1b[4$p\x1b[20$p\
        \x1b]10;?\x07\x1b]11;?\x1b\\\x1b]12;?\x07\x1b]4;1;?\x07\x1bZ";
    let mut answers = 0;
    for event in term.feed(queries) {
        let TerminalEvent::Reply(answer) = event else {
            continue;
        };
        answers += 1;
        let text = String::from_utf8(answer).expect("an answer is text");
        assert!(text.starts_with('\x1b'), "{text:?}");
        assert!(!text.contains("reboot"), "{text:?}");
        assert!(!text.contains(['\r', '\n', ' ', '(']), "{text:?}");
        assert!(text.len() <= mimir_term::limits::MAX_ANSWER, "{text:?}");
    }
    assert!(answers >= 10, "{answers} answers");
}

/// Only valid text is written (docs/SPEC.md, "nur gültiger UTF-8-Text"):
/// the grid library drops a write that does not decode. Nothing in Mimir
/// would catch bytes that are no text behind it, so this pins it.
#[test]
fn a_clipboard_write_that_is_no_text_never_arrives() {
    let options = TerminalOptions {
        clipboard_write: true,
        ..TerminalOptions::default()
    };
    let mut term = Terminal::with_options(80, 24, options);

    // 0xFF 0xFE is no UTF-8.
    assert_eq!(term.feed(b"\x1b]52;c;//4=\x07"), []);
    // No base64 at all.
    assert_eq!(term.feed(b"\x1b]52;c;!!!!\x07"), []);
    // A place that is none of the three a host can name.
    assert_eq!(term.feed(b"\x1b]52;x;aGVsbG8=\x07"), []);
    // And a write that is fine still arrives after them.
    assert_eq!(
        term.feed(b"\x1b]52;s;aGVsbG8=\x07"),
        [TerminalEvent::ClipboardWrite {
            primary: true,
            text: "hello".to_owned()
        }]
    );
}
