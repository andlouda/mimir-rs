//! Output of a pane arrives as tmux has it.

use super::*;

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[test]
fn decoder_handles_octal_escapes() {
    assert_eq!(
        decode_output(br"a\134b\033[1mX\015\012"),
        b"a\\b\x1b[1mX\r\n"
    );
    assert_eq!(decode_output("ä✓".as_bytes()), "ä✓".as_bytes());
    assert_eq!(
        layout_size("%layout-change @0 a87d,100x30,0,0,0 a87d,100x30,0,0,0 *"),
        Some((100, 30))
    );
}

/// Acceptance test 2 through tmux: 5,000 lines arrive complete and
/// byte-identical, in the raw stream and in Mimir's grid.
#[test]
fn five_thousand_lines_arrive_complete_and_byte_identical() {
    let Some(server) = Server::start() else {
        return;
    };
    let source = numbered_lines(5000).join("\n") + "\n";
    let file = server.dir.join("lines.txt");
    std::fs::write(&file, &source).expect("write source file");

    let mut client = server.new_session(80, 24, None);
    let started = Instant::now();
    let output = client.shell(&format!("cat {}", file.display()));
    let elapsed = started.elapsed();

    // The terminal driver turns every line feed into CR LF; nothing else may
    // differ.
    assert_same_bytes(
        &output,
        source.replace('\n', "\r\n").as_bytes(),
        "raw output of cat",
    );

    // Soft-wrapped rows join again, so the grid gives back the source.
    let all = client.term.all_text();
    assert_same_bytes(
        between_markers(&all, 1).as_bytes(),
        source.as_bytes(),
        "text of the grid",
    );
    assert!(client.term.history_size() > 5000);

    // Without the pause-after flag tmux neither pauses nor drops.
    let flow: Vec<_> = client
        .notifications
        .iter()
        .filter(|line| line.starts_with("%pause") || line.starts_with("%exit"))
        .collect();
    assert!(flow.is_empty(), "flow control notifications: {flow:?}");

    eprintln!(
        "5000 lines: {} bytes in {} %output notifications ({} ended inside a character), {elapsed:?}",
        output.len(),
        client.output_notifications,
        client.split_characters
    );
}

/// Acceptance test 1 through tmux: a 300 character line in 80 columns stays
/// one line, typed at the prompt and printed by a program.
#[test]
fn soft_wrap_of_a_300_character_line_is_preserved() {
    let Some(server) = Server::start() else {
        return;
    };
    let mut client = server.new_session(80, 24, None);
    let payload = payload_of(300);
    let output = client.shell(&format!("echo {payload}"));
    assert_same_bytes(&output, format!("{payload}\r\n").as_bytes(), "raw output");

    let all = client.term.all_text();
    assert_eq!(between_markers(&all, 1), format!("{payload}\n"));

    // The typed command line is one logical line as well.
    let typed = format!("$ printf '<<%s-1>>\\n' begin; echo {payload}; printf '<<%s-1>>\\n' end");
    assert!(
        all.lines().any(|line| line == typed),
        "the typed command line is not one line in:\n{all}"
    );

    // The printed line occupies four rows; the first three are soft-wrapped.
    let rows = client.screen();
    let first = rows
        .iter()
        .position(|row| *row == payload[..80])
        .expect("first row of the printed line") as i32;
    assert!((first..first + 3).all(|row| client.term.row_wraps(row)));
    assert!(!client.term.row_wraps(first + 3));
    assert_eq!(client.term.row_text(first + 3), payload[240..]);

    // tmux knows the wrap too, which a reattach needs (capture-pane -J).
    let joined = lossy(&client.command(&format!("capture-pane -p -J -t {PANE}")));
    assert!(joined.iter().any(|line| line.trim_end() == payload));
    client.assert_screen_matches_tmux("after the wrapped line");
}

/// A full-screen program on the alternate screen (`less`, and `vim` when it
/// is installed): after every step Mimir's grid equals tmux's own emulation.
#[test]
fn alternate_screen_programs_render_like_in_tmux() {
    let Some(server) = Server::start() else {
        return;
    };
    let text: String = (1..=300)
        .map(|i| format!("line {i:03}: {}\n", "lorem ipsum ".repeat(1 + i % 9)))
        .collect();
    let file = server.dir.join("text.txt");
    std::fs::write(&file, &text).expect("write text file");

    let mut client = server.new_session(80, 24, None);
    client.shell("echo before the pager");
    let history = client.term.history_size();
    let main_screen = client.screen();

    let mark = client.raw.len();
    client.type_bytes(format!("less {}\r", file.display()).as_bytes());
    client.pump_until("less to draw", |c| {
        c.screen()[0].starts_with("line 001:") && !c.screen()[23].is_empty()
    });
    assert!(find(&client.raw[mark..], b"\x1b[?1049h").is_some());
    assert_eq!(client.format("#{alternate_on}"), "1");
    client.assert_screen_matches_tmux("less, first page");

    client.type_bytes(b" ");
    client.pump_until("less to page down", |c| {
        !c.screen()[0].starts_with("line 001:") && !c.screen()[23].is_empty()
    });
    client.assert_screen_matches_tmux("less, second page");

    client.type_bytes(b"G");
    client.pump_until("less to reach the end", |c| {
        c.screen().iter().any(|row| row.starts_with("line 300:")) && c.screen()[23] == "(END)"
    });
    client.assert_screen_matches_tmux("less, end of file");

    client.type_bytes(b"g/line 150\r");
    client.pump_until("less to find the pattern", |c| {
        c.screen()[0].starts_with("line 150:") && !c.screen()[23].is_empty()
    });
    client.assert_screen_matches_tmux("less, after a search");

    let mark = client.raw.len();
    client.type_bytes(b"q");
    client.pump_until("less to quit", |c| {
        find(&c.raw[mark..], b"\x1b[?1049l").is_some() && c.raw.ends_with(b"$ ")
    });
    client.assert_screen_matches_tmux("after less");
    // The pager left no trace: same history, and the old screen is back with
    // only the command line and the new prompt added.
    assert_eq!(client.term.history_size(), history);
    let screen = client.screen();
    let used = main_screen.iter().rposition(|row| !row.is_empty()).unwrap();
    assert_eq!(screen[..used], main_screen[..used]);
    assert_eq!(screen[used], format!("$ less {}", file.display()));
    assert_eq!(screen[used + 1], "$");

    // Said as a skip: without vim only less was checked.
    if mimir_testkit::programs::need("vim").is_none() {
        return;
    }
    let mark = client.raw.len();
    client.type_bytes(format!("vim -u NONE -i NONE -n {}\r", file.display()).as_bytes());
    client.pump_until("vim to draw", |c| {
        c.screen()[0].starts_with("line 001:") && c.screen()[23].contains("text.txt")
    });
    assert!(find(&client.raw[mark..], b"\x1b[?1049h").is_some());
    client.assert_screen_matches_tmux("vim, first page");

    client.type_bytes(b":set number\r");
    client.pump_until("vim to show line numbers", |c| {
        c.screen()[0].starts_with("      1 line 001:")
    });
    client.assert_screen_matches_tmux("vim, line numbers");

    client.type_bytes(b"Go\x1b:vsplit\r");
    client.pump_until("vim to split", |c| {
        c.screen()
            .iter()
            .any(|row| row.matches("line 300:").count() == 2)
    });
    client.assert_screen_matches_tmux("vim, end of file in two windows");

    client.type_bytes(b"ggOinserted by the probe\x1b");
    client.pump_until("vim to insert", |c| {
        c.screen()[0].contains("inserted by the probe")
    });
    client.assert_screen_matches_tmux("vim, after an insert");

    let mark = client.raw.len();
    client.type_bytes(b":qa!\r");
    client.pump_until("vim to quit", |c| {
        find(&c.raw[mark..], b"\x1b[?1049l").is_some() && c.raw.ends_with(b"$ ")
    });
    client.assert_screen_matches_tmux("after vim");
    assert_eq!(client.term.history_size(), history);
}
