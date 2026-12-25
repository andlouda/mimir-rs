//! What a client gets when it comes back.

use super::*;

/// A client that attaches later gets no old output. tmux's history has to be
/// fetched with capture-pane, and it only reaches back as far as
/// `history-limit` (2,000 rows unless Mimir raises it for its sessions).
#[test]
fn reattach_gets_no_history_until_it_is_captured() {
    let Some(server) = Server::start() else {
        return;
    };
    let source = numbered_lines(5000).join("\n") + "\n";
    let file = server.dir.join("lines.txt");
    std::fs::write(&file, &source).expect("write source file");
    let stop = server.dir.join("stop");

    let mut first = server.new_session(80, 24, Some(50_000));
    first.shell(&format!("cat {}", file.display()));
    // A program that keeps printing while Mimir is away and comes back.
    let ticker = format!(
        "i=0; while [ ! -e {} ]; do echo tick $i; i=$((i + 1)); sleep 0.01; done; echo last $i\r",
        stop.display()
    );
    first.type_bytes(ticker.as_bytes());
    first.pump_until("the first ticks", |c| find(&c.raw, b"tick 5\r\n").is_some());
    let before = first.term.all_text();
    // Mimir goes away without detaching (crash, lost connection).
    drop(first);

    std::thread::sleep(Duration::from_millis(300));
    let mut second = server.attach(80, 24);
    second.pump_until("output for the new client", |c| {
        find(&c.skipped, b"tick").is_some()
    });
    // Only new output arrives: nothing of the 5,000 lines, no earlier tick.
    assert!(find(&second.skipped, b"00000 |").is_none());
    assert!(find(&second.skipped, b"04999 |").is_none());
    assert!(find(&second.skipped, b"tick 5\r\n").is_none());
    assert_eq!(second.term.all_text(), "");

    second.seed_from_tmux();
    let seeded = second.term.all_text();
    assert!(
        seeded.starts_with(&before),
        "the history before the cut is not restored"
    );
    let ticks_at_seed = seeded
        .lines()
        .filter(|line| line.starts_with("tick "))
        .count();

    second.pump_until("ticks after the reattach", |c| {
        let ticks = format!("tick {}\r\n", ticks_at_seed + 20);
        find(&c.raw, ticks.as_bytes()).is_some()
    });
    std::fs::write(&stop, "").expect("write stop file");
    second.pump_until("the ticker to stop", |c| c.raw.ends_with(b"$ "));
    second.assert_screen_matches_tmux("after the reattach");

    // The whole transcript is there: the 5,000 lines byte-identical, every
    // tick exactly once across the seam between capture and live output.
    let all = second.term.all_text();
    assert_same_bytes(
        between_markers(&all, 1).as_bytes(),
        source.as_bytes(),
        "history restored from tmux",
    );
    let after_cat = &all[all.find("<<end-1>>").expect("end marker")..];
    let ticks: Vec<&str> = after_cat
        .lines()
        .filter(|line| line.starts_with("tick ") || line.starts_with("last "))
        .collect();
    let last = ticks.len() - 1;
    for (i, line) in ticks.iter().enumerate() {
        let word = if i == last { "last" } else { "tick" };
        assert_eq!(*line, format!("{word} {i}"));
    }
    assert!(ticks_at_seed > 5 && ticks_at_seed < last);
    eprintln!(
        "reattach: {} bytes arrived before the capture and were dropped, \
         {ticks_at_seed} ticks came from the capture, {} from live output",
        second.skipped.len(),
        last - ticks_at_seed
    );
}

/// With tmux's default `history-limit` a reattach cannot restore 5,000 lines.
#[test]
fn default_history_limit_truncates_what_a_reattach_can_restore() {
    let Some(server) = Server::start() else {
        return;
    };
    let source = numbered_lines(5000).join("\n") + "\n";
    let file = server.dir.join("lines.txt");
    std::fs::write(&file, &source).expect("write source file");

    let mut first = server.new_session(80, 24, None);
    first.shell(&format!("cat {}", file.display()));
    // The live grid has everything ...
    let all = first.term.all_text();
    assert_same_bytes(
        between_markers(&all, 1).as_bytes(),
        source.as_bytes(),
        "text of the live grid",
    );
    // tmux trims a tenth of the limit whenever the history is full.
    let state = numbers(&first.format("#{history_limit} #{history_size}"));
    assert_eq!(state[0], 2000);
    assert!(
        (1800..=2000).contains(&state[1]),
        "history size {}",
        state[1]
    );
    drop(first);

    // ... a grid seeded after a reattach only the last 2,000 rows plus screen.
    let mut second = server.attach(80, 24);
    second.seed_from_tmux();
    second.assert_screen_matches_tmux("after seeding");
    assert_eq!(second.term.history_size(), state[1]);
    let restored = second.term.all_text();
    assert!(!restored.contains("00000 |"));
    assert!(restored.contains("04999 |"));
}

/// Reattach while a full-screen program is running: the grid gets the
/// alternate screen, and the main screen is back once the program quits.
#[test]
fn reattach_while_the_alternate_screen_is_active() {
    let Some(server) = Server::start() else {
        return;
    };
    let text: String = (1..=300)
        .map(|i| format!("line {i:03}: {}\n", "lorem ipsum ".repeat(1 + i % 9)))
        .collect();
    let file = server.dir.join("text.txt");
    std::fs::write(&file, &text).expect("write text file");

    let mut first = server.new_session(80, 24, None);
    first.shell("seq 1 100");
    let main_screen = first.screen();
    first.type_bytes(format!("less {}\r", file.display()).as_bytes());
    first.pump_until("less to draw", |c| {
        c.screen()[0].starts_with("line 001:") && c.screen()[23].ends_with("text.txt")
    });
    first.type_bytes(b" ");
    first.pump_until("less to page down", |c| c.screen()[23] == ":");
    first.assert_screen_matches_tmux("less before the cut");
    let pager_screen = first.screen();
    drop(first);

    let mut second = server.attach(80, 24);
    second.seed_from_tmux();
    assert_eq!(second.screen(), pager_screen);
    second.assert_screen_matches_tmux("seeded alternate screen");

    second.type_bytes(b"G");
    second.pump_until("less to reach the end", |c| c.screen()[23] == "(END)");
    second.assert_screen_matches_tmux("less after the reattach");

    second.type_bytes(b"q");
    second.pump_until("less to quit", |c| c.raw.ends_with(b"$ "));
    second.assert_screen_matches_tmux("main screen after the reattach");
    // The main screen from before the pager is back (moved up by the command
    // line), and so is its history.
    let screen = second.screen();
    assert_eq!(screen[..22], main_screen[1..23]);
    assert_eq!(screen[22], format!("$ less {}", file.display()));
    assert_eq!(screen[23], "$");
    let expected: String = (1..=100).map(|i| format!("{i}\n")).collect();
    assert_eq!(between_markers(&second.term.all_text(), 1), expected);
}
