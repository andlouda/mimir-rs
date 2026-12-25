//! Programs drawn the way agents draw.

use super::*;

/// Stand-in for a full-screen agent UI: alternate screen, mouse reporting,
/// focus events, bracketed paste, synchronized output, scroll region, colours
/// and wide characters. It then reads the given number of bytes from the
/// terminal into a file, so the test can also check the way in.
const FULL_SCREEN_AGENT: &str = r#"
input_file=$1
count=$2
saved=$(stty -g)
stty raw -echo
rule() { i=0; while [ $i -lt 78 ]; do printf '─'; i=$((i + 1)); done; }
printf '\033[?1049h\033[?1000h\033[?1002h\033[?1006h\033[?1004h\033[?2004h\033[?25l'
printf '\033[?2026h\033[2J\033[H'
# A transcript that scrolls inside a scroll region.
printf '\033[4;20r\033[20;1H'
n=1
while [ $n -le 60 ]; do
  printf '\r\n\033[3G● tool call %03d \033[32m✓\033[0m 日本語 wide \033[48;5;236m padded \033[0m' $n
  n=$((n + 1))
done
# Insert and delete lines, erase in line, delete, insert and erase characters.
printf '\033[r\033[6;1H\033[2L\033[10;1H\033[3M\033[12;10H\033[K\033[14;10H\033[1K'
printf '\033[16;5H\033[5P\033[17;5H\033[5@\033[18;5H\033[4X'
# The frame, written into the last column and the last row.
printf '\033[1;1H\033[38;5;208m╭'; rule; printf '╮'
row=2
while [ $row -le 23 ]; do
  printf '\033[%d;1H│\033[%d;80H│' $row $row
  row=$((row + 1))
done
printf '\033[24;1H╰'; rule; printf '╯\033[0m'
printf '\033[2;3H\033[1;38;2;255;120;0m✻ Stand-in agent\033[0m \033[2m(alternate screen)\033[0m'
printf '\033[22;3H\033[7m > \033[0m prompt text \0337\033[23;3H\033[4munderlined\033[0m \033[9mstruck\033[0m\0338▌'
printf '\033[?2026l'
head -c "$count" > "$input_file"
printf '\033[?2004l\033[?1004l\033[?1006l\033[?1002l\033[?1000l\033[?25h\033[?1049l'
stty "$saved"
"#;

#[test]
fn full_screen_agent_stand_in_renders_and_receives_input() {
    let Some(server) = Server::start() else {
        return;
    };
    let script = server.dir.join("agent.sh");
    std::fs::write(&script, FULL_SCREEN_AGENT).expect("write script");
    let input_file = server.dir.join("input.bin");

    // What a terminal sends: a mouse click (SGR), focus in, and 40 lines as
    // one bracketed paste.
    let pasted: Vec<String> = (1..=40)
        .map(|i| format!("pasted line {i:02} äöü ✓ {}", "y".repeat(i)))
        .collect();
    let mut input = b"\x1b[<0;10;5M\x1b[<0;10;5m\x1b[I\x1b[200~".to_vec();
    input.extend_from_slice(pasted.join("\r").as_bytes());
    input.extend_from_slice(b"\x1b[201~");

    let mut client = server.new_session(80, 24, None);
    client.shell("echo before the agent");
    let history = client.term.history_size();
    let main_screen = client.screen();

    let mark = client.raw.len();
    let start = format!(
        "sh {} {} {}\r",
        script.display(),
        input_file.display(),
        input.len()
    );
    client.type_bytes(start.as_bytes());
    client.pump_until("the agent stand-in to draw", |c| {
        find(&c.raw[mark..], b"\x1b[?2026l").is_some()
    });

    // The mode switches reach Mimir unchanged; tmux tracks them as well.
    for mode in ["1049", "1000", "1002", "1006", "1004", "2004", "2026"] {
        let sequence = format!("\x1b[?{mode}h");
        assert!(
            find(&client.raw[mark..], sequence.as_bytes()).is_some(),
            "mode {mode} is missing in the output"
        );
    }
    assert_eq!(
        client.format("#{alternate_on} #{mouse_any_flag} #{mouse_sgr_flag}"),
        "1 1 1"
    );
    client.assert_screen_matches_tmux("agent stand-in");
    let screen = client.screen();
    assert_eq!(screen[0], format!("╭{}╮", "─".repeat(78)));
    assert_eq!(screen[23], format!("╰{}╯", "─".repeat(78)));
    assert!(screen[1].contains("✻ Stand-in agent"));
    assert!(screen[18].contains("● tool call 060 ✓ 日本語 wide  padded"));
    assert!(screen[21].contains(" >  prompt text ▌"));

    // The way in: bytes sent with send-keys -H arrive unchanged.
    client.type_bytes(&input);
    client.pump_until("the agent stand-in to quit", |c| {
        find(&c.raw[mark..], b"\x1b[?1049l").is_some() && c.raw.ends_with(b"$ ")
    });
    let received = std::fs::read(&input_file).expect("read what the stand-in received");
    assert_same_bytes(&received, &input, "input received by the program");

    client.assert_screen_matches_tmux("after the agent stand-in");
    assert_eq!(client.term.history_size(), history);
    let used = main_screen.iter().rposition(|row| !row.is_empty()).unwrap();
    assert_eq!(client.screen()[..used], main_screen[..used]);
}

/// Stand-in for an agent that renders inline, without the alternate screen:
/// a live region at the bottom is erased and redrawn with relative cursor
/// movement, finished lines are printed above it and scroll into the history.
const INLINE_AGENT: &str = r#"
live() {
  printf '\033[?2026h'
  printf '╭──────────────────────────────────────────────────────────╮\n'
  printf '│ > frame %03d %-44s │\n' "$1" "$2"
  printf '╰──────────────────────────────────────────────────────────╯\n'
  printf '  \033[2m? for shortcuts\033[0m   %s' "$3"
  printf '\033[?2026l'
}
erase() { printf '\033[2K\033[1A\033[2K\033[1A\033[2K\033[1A\033[2K\033[G'; }
printf '\033[?2004h\033[?25l'
frame=0
live $frame starting -
while [ $frame -lt 40 ]; do
  frame=$((frame + 1))
  sleep 0.01
  erase
  if [ $((frame % 4)) -eq 0 ]; then
    printf '● finished step %03d with a line that is longer than eighty columns, so that it wraps at the right margin once\n' $frame
  fi
  live $frame typing '|'
done
erase
printf 'all steps done\n\033[?25h\033[?2004l'
"#;

#[test]
fn inline_agent_stand_in_leaves_a_clean_history() {
    let Some(server) = Server::start() else {
        return;
    };
    let script = server.dir.join("inline.sh");
    std::fs::write(&script, INLINE_AGENT).expect("write script");

    let mut client = server.new_session(80, 24, None);
    let command = format!("seq 1 30; sh {}", script.display());
    let line = format!("printf '<<%s-1>>\\n' begin; {command}; printf '<<%s-1>>\\n' end\r");
    let mark = client.raw.len();
    client.type_bytes(line.as_bytes());

    // While the stand-in redraws, compare with tmux at arbitrary moments.
    let mut compared = 0;
    while find(&client.raw[mark..], b"<<end-1>>\r\n").is_none() {
        let seen = client.output_notifications;
        client.pump_until("more output of the inline stand-in", |c| {
            c.output_notifications > seen
        });
        if client.screen_matches_tmux("inline stand-in, while redrawing") {
            compared += 1;
        }
    }
    client.pump_until("the prompt", |c| c.raw.ends_with(b"$ "));
    client.assert_screen_matches_tmux("inline stand-in, finished");
    assert!(
        compared >= 10,
        "only {compared} comparisons while redrawing"
    );

    // The history holds the finished lines and nothing of the live region.
    let mut expected: Vec<String> = (1..=30).map(|i| i.to_string()).collect();
    expected.extend((1..=10).map(|i| {
        format!(
            "● finished step {:03} with a line that is longer than eighty columns, \
             so that it wraps at the right margin once",
            i * 4
        )
    }));
    expected.push("all steps done".to_owned());
    let all = client.term.all_text();
    assert_eq!(between_markers(&all, 1), expected.join("\n") + "\n");

    // tmux's history agrees, wraps included.
    let line = format!("capture-pane -p -J -t {PANE} -S - -E -");
    let captured: Vec<String> = lossy(&client.command(&line))
        .iter()
        .map(|row| row.trim_end_matches(' ').to_owned())
        .collect();
    assert_eq!(captured.join("\n").trim_end_matches('\n'), all);
}

/// `refresh-client -C` resizes the pane; the `%layout-change` notification
/// marks the point in the stream where the grid has to follow.
#[test]
fn resize_with_refresh_client_reaches_the_program() {
    let Some(server) = Server::start() else {
        return;
    };
    let text: String = (1..=300)
        .map(|i| format!("line {i:03}: {}\n", "lorem ipsum ".repeat(1 + i % 9)))
        .collect();
    let file = server.dir.join("text.txt");
    std::fs::write(&file, &text).expect("write text file");

    let mut client = server.new_session(80, 24, None);
    assert_eq!(client.shell("stty size"), b"24 80\r\n");

    for (columns, rows) in [(100, 30), (60, 20), (132, 43)] {
        client.command(&format!("refresh-client -C {columns}x{rows}"));
        client.pump_until("the layout change", |c| {
            (c.term.columns(), c.term.screen_lines()) == (columns, rows)
        });
        assert_eq!(
            client.format("#{pane_width} #{pane_height}"),
            format!("{columns} {rows}")
        );
        // The program sees the new size, but not at once: tmux resizes its
        // own grid first and the terminal of the pane a moment later.
        let started = Instant::now();
        let expected = format!("{rows} {columns}\r\n");
        let mut asked = 1;
        while client.shell("stty size") != expected.as_bytes() {
            assert!(
                started.elapsed() < TIMEOUT,
                "the pane never got {expected:?}"
            );
            asked += 1;
        }
        eprintln!(
            "resize to {columns}x{rows}: the program saw it after {:?} ({asked} x stty size)",
            started.elapsed()
        );
    }

    // A full-screen program repaints at every new size.
    client.type_bytes(format!("less {}\r", file.display()).as_bytes());
    client.pump_until("less to draw", |c| {
        c.screen()[0].starts_with("line 001:") && !c.screen()[42].is_empty()
    });
    client.assert_screen_matches_tmux("less at 132x43");
    for (columns, rows) in [(80, 24), (100, 30)] {
        let outputs = client.output_notifications;
        client.command(&format!("refresh-client -C {columns}x{rows}"));
        client.pump_until("less to repaint", |c| {
            c.term.screen_lines() == rows
                && c.output_notifications > outputs
                && c.screen()[0].starts_with("line 001:")
                && !c.screen()[rows - 1].is_empty()
        });
        client.assert_screen_matches_tmux(&format!("less at {columns}x{rows}"));
    }
    client.type_bytes(b"q");
    client.pump_until("less to quit", |c| c.raw.ends_with(b"$ "));
}

/// The real thing instead of a stand-in: the installed Claude Code. HOME is
/// the scratch directory of the test, so it shows its first-run screens and
/// never sees the user's login, settings or sessions. Run by hand
/// (docs/PROBE-RESULTS.md, probe 5):
///
/// ```sh
/// cargo test -p mimir-term --test tmux_control -- --ignored --nocapture
/// ```
#[test]
#[ignore = "starts the installed Claude Code with a throwaway HOME; run by hand"]
fn claude_code_first_run_screens_render_like_in_tmux() {
    let Some(server) = Server::start() else {
        return;
    };
    if Command::new("claude").arg("--version").output().is_err() {
        // No program of `ci/test-programs.txt`: this test is run by hand
        // and no package brings Claude Code.
        mimir_testkit::skip("claude is not installed");
        return;
    }
    let quiet = Duration::from_millis(1200);
    let at_most = Duration::from_secs(20);

    let mut client = server.new_session(100, 30, None);
    client.shell("seq 1 40");
    let mark = client.raw.len();
    client.type_bytes(b"DISABLE_AUTOUPDATER=1 claude\r");
    let mut compared = client.compare_until_quiet("Claude Code starting", quiet, at_most);
    client.assert_screen_matches_tmux("Claude Code, first screen");
    eprintln!("--- first screen\n{}", client.screen().join("\n"));

    let steps: [(&str, &[u8]); 4] = [
        ("down", b"\x1b[B"),
        ("down again", b"\x1b[B"),
        ("up", b"\x1b[A"),
        ("enter", b"\r"),
    ];
    for (name, keys) in steps {
        client.type_bytes(keys);
        let context = format!("Claude Code after {name}");
        compared += client.compare_until_quiet(&context, quiet, at_most);
        client.assert_screen_matches_tmux(&context);
    }
    eprintln!("--- screen after enter\n{}", client.screen().join("\n"));

    // Leave with Ctrl+C twice in a row; a single one only asks to confirm.
    for _ in 0..3 {
        if client.raw.ends_with(b"$ ") {
            break;
        }
        client.type_bytes(b"\x03");
        let pause = Duration::from_millis(200);
        compared += client.compare_until_quiet("Claude Code leaving", pause, at_most);
        client.type_bytes(b"\x03");
        compared += client.compare_until_quiet("Claude Code leaving", quiet, at_most);
    }
    client.pump_until("the prompt after Claude Code", |c| c.raw.ends_with(b"$ "));
    client.assert_screen_matches_tmux("after Claude Code");
    eprintln!("--- screen after leaving\n{}", client.screen().join("\n"));

    // The history agrees with tmux's, wraps included.
    let all = client.term.all_text();
    let line = format!("capture-pane -p -J -t {PANE} -S - -E -");
    let captured: Vec<String> = lossy(&client.command(&line))
        .iter()
        .map(|row| row.trim_end_matches(' ').to_owned())
        .collect();
    assert_eq!(captured.join("\n").trim_end_matches('\n'), all);

    // Which private modes the program switched on, for the probe record.
    let output = &client.raw[mark..];
    let mut modes: Vec<String> = Vec::new();
    let mut rest = output;
    while let Some(at) = find(rest, b"\x1b[?") {
        rest = &rest[at + 3..];
        let digits = rest.iter().take_while(|byte| byte.is_ascii_digit()).count();
        if digits > 0 && rest.get(digits) == Some(&b'h') {
            let mode = String::from_utf8_lossy(&rest[..digits]).into_owned();
            if !modes.contains(&mode) {
                modes.push(mode);
            }
        }
    }
    eprintln!(
        "--- {} bytes in {} %output notifications ({} ended inside a character), \
         {compared} comparisons with tmux, modes switched on: {modes:?}",
        output.len(),
        client.output_notifications,
        client.split_characters
    );
    assert!(compared >= 5, "only {compared} comparisons");
}
