//! What a pane held while it was isolated stays closed to clients after its
//! isolation is lifted (`docs/SPEC.md`, "Der Verlauf aus der Zeit einer
//! Isolation"; finding C4 of the council).

use mimir_term::{Mark, Terminal};

/// The lines a client may read, as the core cuts them.
fn open(term: &Terminal) -> Option<Vec<String>> {
    let first = term.open_to_clients()?;
    let top = -(term.history_size() as i32);
    Some(
        term.numbered_lines(top)
            .into_iter()
            .filter(|line| line.row >= first)
            .map(|line| line.text)
            .collect(),
    )
}

fn closed_after(text: &str) -> Terminal {
    let mut term = Terminal::new(20, 5, 100);
    term.feed(text.as_bytes());
    term.close_to_clients();
    term
}

#[test]
fn a_terminal_that_was_never_closed_is_open() {
    let mut term = Terminal::new(20, 5, 100);
    term.feed(b"one\r\ntwo");
    assert_eq!(open(&term).unwrap(), ["one", "two"]);
}

#[test]
fn only_what_comes_after_the_closing_is_open() {
    let mut term = closed_after("secret 1\r\nsecret 2\r\n$ sec");
    assert!(open(&term).unwrap().is_empty());
    // The rest of the line that was there is closed with it.
    term.feed(b"ret\r\nnew 1\r\n");
    assert_eq!(open(&term).unwrap(), ["new 1"]);
    // Also once all of it has scrolled.
    for line in 2..20 {
        term.feed(format!("new {line}\r\n").as_bytes());
    }
    let lines = open(&term).unwrap();
    assert_eq!(lines.first().map(String::as_str), Some("new 1"));
    assert_eq!(lines.len(), 19);
}

#[test]
fn a_new_width_and_a_cleared_scrollback_open_nothing() {
    let long = "s".repeat(50);
    let mut term = closed_after(&format!("{long}\r\nsecret\r\n$ sec"));
    // The closed line goes on into the next row before the width changes.
    term.feed(format!("{}\r\nnew\r\n", "t".repeat(30)).as_bytes());
    for columns in [10, 60, 7, 20] {
        term.resize(columns, 5);
        assert_eq!(open(&term).unwrap(), ["new"], "{columns}");
    }
    // `CSI 3 J` gives the rows on the screen new numbers.
    let mut term = closed_after("secret 1\r\nsecret 2\r\n");
    term.feed(b"\x1b[3J");
    assert!(open(&term).unwrap().is_empty());
    term.feed(b"new\r\n");
    assert_eq!(open(&term).unwrap(), ["new"]);
    // And so does a screen that is erased and written again.
    term.feed(b"\x1b[H\x1b[2J\x1b[3J$ later");
    assert_eq!(open(&term).unwrap(), ["$ later"]);
}

#[test]
fn an_alternate_screen_from_then_is_closed_until_the_program_leaves_it() {
    let mut term = closed_after("secret\r\n\x1b[?1049h\x1b[Hsecret file");
    assert_eq!(open(&term), None);
    term.feed(b"\x1b[Hstill the same program");
    assert_eq!(open(&term), None);
    term.feed(b"\x1b[?1049l");
    assert!(open(&term).unwrap().is_empty(), "the screen beneath it");
    term.feed(b"new\r\n");
    assert_eq!(open(&term).unwrap(), ["new"]);
    // One that is entered later is open, and closes nothing.
    term.feed(b"\x1b[?1049h\x1b[Hopen file");
    assert_eq!(open(&term).unwrap(), ["open file"]);
    term.feed(b"\x1b[?1049l");
    assert_eq!(open(&term).unwrap(), ["new"]);
}

#[test]
fn a_picture_rebuilt_from_the_history_of_tmux_is_closed_as_a_whole() {
    let picture = |term: &mut Terminal| {
        term.feed(b"\x1bc");
        term.mark(Mark::PictureBegins);
        term.feed(b"secret 1\r\nsecret 2\r\n$ ");
    };
    let mut term = closed_after("secret 1\r\nsecret 2\r\n$ ");
    picture(&mut term);
    assert_eq!(open(&term), None, "while it is being rebuilt");
    term.mark(Mark::PictureEnds);
    assert!(open(&term).unwrap().is_empty());
    term.feed(b"\r\nnew\r\n");
    assert_eq!(open(&term).unwrap(), ["new"]);
    // The marks show nothing, and for a terminal that was never closed they
    // mean nothing.
    let mut term = Terminal::new(20, 5, 100);
    picture(&mut term);
    term.mark(Mark::PictureEnds);
    assert_eq!(open(&term).unwrap(), ["secret 1", "secret 2", "$"]);
}

/// Finding TB-7 of the review of the terminal's limits (25 December
/// 2026): the marks were control strings in the output of the pane, and a
/// program on a host could send them. `picture;ends` in the middle of a
/// rebuild opened the rows replayed after it; `picture;begins` closed a
/// pane until its next rebuild. Nothing with Mimir's name means anything
/// in output any more.
///
/// Fails if the sieve acts on a control string of the output
/// (`Watch::osc_dispatch` in sieve.rs).
#[test]
fn a_program_cannot_send_the_marks() {
    let mut term = closed_after("secret 1\r\nsecret 2\r\n$ ");
    term.feed(b"\x1bc");
    term.mark(Mark::PictureBegins);
    term.feed(b"secret 1\r\n");
    // The host writes what used to be the mark, whole and in pieces.
    term.feed(b"\x1b]mimir;picture;ends\x07");
    term.feed(b"\x1b]mimir;pic");
    term.feed(b"ture;ends\x07");
    term.feed(b"secret 2\r\n$ ");
    assert_eq!(open(&term), None, "the picture is still being rebuilt");
    term.mark(Mark::PictureEnds);
    assert!(open(&term).unwrap().is_empty());

    // And it cannot close a pane either.
    let mut term = closed_after("old\r\n$ ");
    term.feed(b"\r\nnew\x1b]mimir;picture;begins\x07\r\n");
    assert_eq!(open(&term).unwrap(), ["new"]);
    // Nothing of such a string shows.
    assert_eq!(term.row_text(term.cursor().line - 1), "new");
}

#[test]
fn the_last_output_of_a_command_from_then_is_the_users_alone() {
    let mut term = Terminal::new(20, 5, 100);
    term.feed(b"$ cat it");
    term.mark_command_submitted();
    term.feed(b"\r\nsecret\r\n$ ");
    term.close_to_clients();
    assert_eq!(term.last_command_output().unwrap().text, "secret");
    assert_eq!(term.last_command_output_for_clients(), None);
    // The next command stands on the closed line of the prompt; the one
    // after it is a client's to read.
    for word in ["one", "two"] {
        term.feed(b"echo");
        term.mark_command_submitted();
        term.feed(format!("\r\n{word}\r\n$ ").as_bytes());
    }
    let output = term.last_command_output_for_clients().unwrap();
    assert_eq!(output.text, "two");
}
