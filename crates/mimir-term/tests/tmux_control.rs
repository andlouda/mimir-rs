//! Probe 5 (docs/PROBE-RESULTS.md): tmux control mode as the source of pane
//! output.
//!
//! Every test starts a private tmux server (`tmux -L mimir-probe-<pid>-<n>
//! -f /dev/null`) with a clean environment, attaches through pipes in control
//! mode (`-C`), decodes the `%output` notifications and feeds the bytes into
//! `mimir_term::Terminal`. Ground truth is the source data where it is known,
//! and tmux's own emulation of the same bytes (`capture-pane`) for full-screen
//! programs.
//!
//! The tests skip when tmux is not installed. They never talk to the user's
//! default tmux server and never read the user's configuration.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use mimir_term::Terminal;

/// The only pane of a fresh server.
const PANE: &str = "%0";
const OUTPUT_PREFIX: &[u8] = b"%output %0 ";
const TIMEOUT: Duration = Duration::from_secs(30);
const SCROLLBACK: usize = 100_000;

static NEXT_SERVER: AtomicUsize = AtomicUsize::new(0);

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

/// One private tmux server with its own socket and scratch directory. The
/// server is killed and the directory removed on drop.
struct Server {
    socket: String,
    dir: PathBuf,
}

impl Server {
    /// Returns `None` (and says so) when tmux is not installed.
    fn start() -> Option<Self> {
        match Command::new("tmux").arg("-V").output() {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                eprintln!("skipped: tmux is not installed");
                return None;
            }
            Err(error) => panic!("cannot run tmux: {error}"),
        }
        let socket = format!(
            "mimir-probe-{}-{}",
            std::process::id(),
            NEXT_SERVER.fetch_add(1, Ordering::Relaxed)
        );
        let dir = std::env::temp_dir().join(&socket);
        std::fs::create_dir_all(&dir).expect("create scratch directory");
        Some(Self { socket, dir })
    }

    /// A tmux command line for this server with a clean environment, so that
    /// neither the user's configuration nor an outer tmux leaks in.
    fn tmux(&self) -> Command {
        let path = std::env::var_os("PATH").unwrap_or_else(|| "/usr/bin:/bin".into());
        let mut command = Command::new("tmux");
        command
            .env_clear()
            .env("PATH", path)
            .env("HOME", &self.dir)
            .env("TMUX_TMPDIR", &self.dir)
            .env("LANG", "C.UTF-8")
            .env("TERM", "dumb")
            .env("SHELL", "/bin/sh")
            .args(["-L", &self.socket, "-f", "/dev/null", "-u"]);
        command
    }

    /// Starts the server with one session running an interactive shell and
    /// returns the control client attached to it.
    fn new_session(&self, columns: usize, rows: usize, history_limit: Option<usize>) -> Client {
        let shell = if Command::new("bash").arg("--version").output().is_ok() {
            "exec env PS1='$ ' HISTFILE=/dev/null bash --norc --noprofile"
        } else {
            "exec env PS1='$ ' ENV= sh"
        };
        let mut args: Vec<String> = Vec::new();
        if let Some(limit) = history_limit {
            // The limit only applies to panes created after it is set.
            args.extend(["set-option", "-g", "history-limit"].map(String::from));
            args.extend([limit.to_string(), ";".to_owned()]);
        }
        args.extend(["new-session", "-s", "probe", "-x"].map(String::from));
        args.extend([columns.to_string(), "-y".to_owned(), rows.to_string()]);
        args.push(shell.to_owned());
        let mut client = self.control(&args, Terminal::new(columns, rows, SCROLLBACK), true);
        client.pump_until("the first prompt", |c| c.raw.ends_with(b"$ "));
        client
    }

    /// Attaches a further control client to the running session. Its grid is
    /// empty and takes no output until `Client::seed_from_tmux` ran.
    fn attach(&self, columns: usize, rows: usize) -> Client {
        let args = ["attach-session", "-t", "probe"].map(String::from);
        self.control(&args, Terminal::new(columns, rows, SCROLLBACK), false)
    }

    fn control(&self, args: &[String], term: Terminal, feeding: bool) -> Client {
        let mut child = self
            .tmux()
            .arg("-C")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("start tmux in control mode");
        let stdin = child.stdin.take().expect("stdin of tmux");
        let stdout = child.stdout.take().expect("stdout of tmux");

        // Protocol lines are bytes, not UTF-8 text: tmux cuts `%output` at
        // arbitrary byte positions, also inside a multi-byte character.
        let (sender, lines) = mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut line = Vec::new();
                match reader.read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        if line.last() == Some(&b'\n') {
                            line.pop();
                        }
                        if sender.send(line).is_err() {
                            break;
                        }
                    }
                }
            }
        });

        let mut client = Client {
            child,
            stdin,
            lines,
            raw: Vec::new(),
            term,
            feeding,
            skipped: Vec::new(),
            output_notifications: 0,
            split_characters: 0,
            notifications: Vec::new(),
            next_marker: 0,
        };
        // The block of the start-up command (`new-session`, `attach-session`)
        // usually comes first, but about one attach in forty answers the
        // first typed command before it. `read_block` tells the two apart.
        let ready = client.command("display-message -p mimir-probe-ready");
        assert_eq!(ready, [b"mimir-probe-ready".to_vec()]);
        client
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.tmux().arg("kill-server").output();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A control mode client and the grid Mimir would keep for the pane.
struct Client {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<Vec<u8>>,
    /// Decoded pane output that went into the grid, in arrival order.
    raw: Vec<u8>,
    term: Terminal,
    /// False until the grid may take output (after a reattach: once seeded).
    feeding: bool,
    /// Decoded pane output that arrived while `feeding` was false.
    skipped: Vec<u8>,
    output_notifications: usize,
    /// `%output` notifications that ended inside a multi-byte character.
    split_characters: usize,
    /// All other notifications, e.g. `%layout-change` or `%pause`.
    notifications: Vec<String>,
    next_marker: usize,
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Client {
    fn send(&mut self, line: &str) {
        writeln!(self.stdin, "{line}").expect("write to tmux");
        self.stdin.flush().expect("flush to tmux");
    }

    fn next_line(&mut self, deadline: Instant, what: &str) -> Vec<u8> {
        let left = deadline.saturating_duration_since(Instant::now());
        match self.lines.recv_timeout(left) {
            Ok(line) => line,
            Err(error) => panic!(
                "no more data from tmux while waiting for {what} ({error}); \
                 notifications: {:?}\nscreen:\n{}",
                self.notifications,
                self.screen().join("\n")
            ),
        }
    }

    /// Reads up to the end of the next block that answers a command typed by
    /// this client and returns its lines. Notifications on the way are
    /// handled as they come; the block of the start-up command is dropped.
    fn read_block(&mut self, what: &str) -> Vec<Vec<u8>> {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let line = self.next_line(deadline, what);
            let Some(guard) = line.strip_prefix(b"%begin ") else {
                self.notification(&line);
                continue;
            };
            let body = self.rest_of_block(guard, deadline, what);
            if typed_by_this_client(guard) {
                return body;
            }
        }
    }

    /// Reads the lines of a block up to its `%end`.
    fn rest_of_block(&mut self, guard: &[u8], deadline: Instant, what: &str) -> Vec<Vec<u8>> {
        let mut body = Vec::new();
        loop {
            let line = self.next_line(deadline, what);
            if line.strip_prefix(b"%end ") == Some(guard) {
                return body;
            }
            if line.strip_prefix(b"%error ") == Some(guard) {
                panic!("tmux rejected {what}: {}", lossy(&body).join(" / "));
            }
            body.push(line);
        }
    }

    fn notification(&mut self, line: &[u8]) {
        let Some(escaped) = line.strip_prefix(OUTPUT_PREFIX) else {
            let text = String::from_utf8_lossy(line).into_owned();
            // tmux resizes its own grid at this point of the stream, so this
            // is where Mimir's grid has to follow.
            if let Some((columns, rows)) = layout_size(&text) {
                self.term.resize(columns, rows);
            }
            self.notifications.push(text);
            return;
        };
        let bytes = decode_output(escaped);
        self.output_notifications += 1;
        if std::str::from_utf8(&bytes).is_err_and(|e| e.error_len().is_none()) {
            self.split_characters += 1;
        }
        if self.feeding {
            self.raw.extend_from_slice(&bytes);
            self.term.feed(&bytes);
        } else {
            self.skipped.extend_from_slice(&bytes);
        }
    }

    /// Runs one tmux command and returns the lines of its answer.
    fn command(&mut self, line: &str) -> Vec<Vec<u8>> {
        self.send(line);
        self.read_block(line)
    }

    /// Runs several tmux commands given on one line (separated by ` ; `).
    /// tmux runs them without reading pane output in between; the assertion
    /// checks that, because seeding a grid after a reattach relies on it.
    fn commands(&mut self, line: &str, count: usize) -> Vec<Vec<Vec<u8>>> {
        self.send(line);
        let mut blocks = vec![self.read_block(line)];
        let outputs = self.output_notifications;
        while blocks.len() < count {
            blocks.push(self.read_block(line));
        }
        assert_eq!(
            self.output_notifications, outputs,
            "pane output arrived between the answers of one command line"
        );
        blocks
    }

    /// Handles notifications until `done` holds.
    fn pump_until(&mut self, what: &str, done: impl Fn(&Client) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        while !done(self) {
            let line = self.next_line(deadline, what);
            self.unsolicited(&line, deadline, what);
        }
    }

    /// Handles a line that arrives while no typed command is waiting for its
    /// answer: a notification, or the late block of the start-up command.
    fn unsolicited(&mut self, line: &[u8], deadline: Instant, what: &str) {
        if let Some(guard) = line.strip_prefix(b"%begin ") {
            assert!(
                !typed_by_this_client(guard),
                "unexpected command block while waiting for {what}"
            );
            self.rest_of_block(guard, deadline, what);
        } else {
            self.notification(line);
        }
    }

    /// Takes output until tmux has been silent for `quiet` (or `at_most` has
    /// passed) and compares with tmux after every `%output` on the way.
    /// Returns how many comparisons took place.
    fn compare_until_quiet(&mut self, context: &str, quiet: Duration, at_most: Duration) -> usize {
        let deadline = Instant::now() + at_most;
        let mut compared = 0;
        while Instant::now() < deadline {
            let seen = self.output_notifications;
            match self.lines.recv_timeout(quiet) {
                Ok(line) => self.unsolicited(&line, Instant::now() + TIMEOUT, context),
                Err(mpsc::RecvTimeoutError::Timeout) => break,
                Err(error) => panic!("tmux went away, {context}: {error}"),
            }
            if self.output_notifications > seen && self.screen_matches_tmux(context) {
                compared += 1;
            }
        }
        compared
    }

    /// Sends bytes to the program in the pane, exactly as given.
    fn type_bytes(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(256) {
            let hex: Vec<String> = chunk.iter().map(|byte| format!("{byte:02x}")).collect();
            self.command(&format!("send-keys -t {PANE} -H {}", hex.join(" ")));
        }
    }

    /// Runs a shell command in the pane, waits for the next prompt and
    /// returns the bytes the command wrote to the terminal.
    fn shell(&mut self, command: &str) -> Vec<u8> {
        self.next_marker += 1;
        let n = self.next_marker;
        // printf assembles the markers, so the echoed command line does not
        // contain them.
        let line = format!("printf '<<%s-{n}>>\\n' begin; {command}; printf '<<%s-{n}>>\\n' end\r");
        let begin = format!("<<begin-{n}>>\r\n");
        let end = format!("<<end-{n}>>\r\n");
        let mark = self.raw.len();
        self.type_bytes(line.as_bytes());
        self.pump_until(&format!("the end of `{command}`"), |c| {
            c.raw.ends_with(b"$ ") && find(&c.raw[mark..], end.as_bytes()).is_some()
        });
        let output = &self.raw[mark..];
        let from = find(output, begin.as_bytes()).expect("begin marker") + begin.len();
        let to = find(output, end.as_bytes()).expect("end marker");
        output[from..to].to_vec()
    }

    /// The visible rows of Mimir's grid.
    fn screen(&self) -> Vec<String> {
        (0..self.term.screen_lines())
            .map(|row| self.term.row_text(row as i32))
            .collect()
    }

    /// Value of a tmux format for the pane, e.g. `#{history_size}`.
    fn format(&mut self, format: &str) -> String {
        let answer = self.command(&format!("display-message -p -t {PANE} '{format}'"));
        lossy(&answer).join("\n")
    }

    /// Compares the visible grid and the cursor with tmux's own emulation.
    /// tmux has parsed exactly the bytes whose `%output` it queued before the
    /// answer, so both grids have seen the same bytes.
    fn assert_screen_matches_tmux(&mut self, context: &str) {
        assert!(
            self.screen_matches_tmux(context),
            "{context}: a synchronized update is still open"
        );
    }

    /// Like `assert_screen_matches_tmux`, for moments in the middle of a
    /// redraw. Returns false without comparing when the answer came inside a
    /// synchronized update (`CSI ? 2026 h`): tmux 3.3a applies those bytes at
    /// once, Mimir's parser holds them back until the update ends, so the
    /// grids differ on purpose.
    fn screen_matches_tmux(&mut self, context: &str) -> bool {
        let line = format!(
            "capture-pane -p -t {PANE} ; \
             display-message -p -t {PANE} '#{{cursor_x}} #{{cursor_y}}'"
        );
        let blocks = self.commands(&line, 2);
        if self.term.sync_update_pending() {
            return false;
        }
        let expected: Vec<String> = lossy(&blocks[0])
            .iter()
            .map(|row| row.trim_end_matches(' ').to_owned())
            .collect();
        let actual = self.screen();
        if expected != actual {
            let mut report = format!("{context}: Mimir's grid differs from tmux's\n");
            for row in 0..expected.len().max(actual.len()) {
                let theirs = expected.get(row).map_or("<missing>", String::as_str);
                let ours = actual.get(row).map_or("<missing>", String::as_str);
                if theirs != ours {
                    report.push_str(&format!("row {row:2} tmux : {theirs:?}\n"));
                    report.push_str(&format!("row {row:2} mimir: {ours:?}\n"));
                }
            }
            panic!("{report}");
        }

        let cursor = numbers(&lossy(&blocks[1])[0]);
        // tmux reports the column past the margin while a wrap is pending.
        let column = cursor[0].min(self.term.columns() - 1);
        let ours = self.term.cursor();
        assert_eq!(
            (ours.line, ours.column),
            (cursor[1] as i32, column),
            "{context}: cursor (line, column) differs from tmux's"
        );
        true
    }

    /// Fills an empty grid with what tmux holds for the pane: history, screen
    /// and cursor, and with the alternate screen active also the saved main
    /// screen. From then on the grid takes `%output`.
    ///
    /// All of it is asked on one command line. Output that arrived before the
    /// answer is part of the capture and is dropped; output after it is new.
    fn seed_from_tmux(&mut self) {
        assert!(!self.feeding, "the grid is already live");
        let line = format!(
            "display-message -p -t {PANE} '#{{alternate_on}} #{{history_size}} \
             #{{cursor_x}} #{{cursor_y}} #{{alternate_saved_x}} #{{alternate_saved_y}}' ; \
             capture-pane -p -e -J -t {PANE} -S - -E - ; \
             capture-pane -p -e -J -t {PANE} -S - -E -1 ; \
             capture-pane -p -e -J -q -a -t {PANE} ; \
             capture-pane -p -e -N -t {PANE}"
        );
        let blocks = self.commands(&line, 5);
        let state = numbers(&lossy(&blocks[0])[0]);
        let (alternate, history) = (state[0] == 1, state[1]);
        let cursor = format!("\x1b[{};{}H", state[3] + 1, state[2] + 1);

        if alternate {
            // Main grid: history, then the screen tmux saved when the program
            // switched to the alternate screen, then the saved cursor.
            if history > 0 {
                self.term.feed(&blocks[2].join(&b"\r\n"[..]));
                self.term.feed(b"\r\n");
            }
            self.term.feed(&blocks[3].join(&b"\r\n"[..]));
            let saved = format!("\x1b[0m\x1b[{};{}H", state[5] + 1, state[4] + 1);
            self.term.feed(saved.as_bytes());
            // Alternate screen: row by row, a full row must not scroll.
            self.term.feed(b"\x1b[?1049h");
            for (row, text) in blocks[4].iter().enumerate() {
                self.term.feed(format!("\x1b[{};1H", row + 1).as_bytes());
                self.term.feed(text);
            }
        } else {
            self.term.feed(&blocks[1].join(&b"\r\n"[..]));
        }
        self.term.feed(b"\x1b[0m");
        self.term.feed(cursor.as_bytes());
        self.feeding = true;
    }
}

/// Whether a block answers a command this client typed. The last field of
/// the guard line (`%begin <time> <number> <flags>`) is 1 for those and 0 for
/// the command the client was started with.
fn typed_by_this_client(guard: &[u8]) -> bool {
    guard.rsplit(|byte| *byte == b' ').next() == Some(&b"1"[..])
}

/// Decodes the data of `%output`: tmux writes bytes below 0x20 and the
/// backslash as a backslash with three octal digits, everything else as is.
fn decode_output(escaped: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(escaped.len());
    let mut rest = escaped;
    while let Some((&first, tail)) = rest.split_first() {
        if first != b'\\' {
            bytes.push(first);
            rest = tail;
            continue;
        }
        assert!(tail.len() >= 3, "truncated escape in %output");
        let (digits, tail) = tail.split_at(3);
        let value = digits.iter().fold(0u32, |value, digit| {
            assert!((b'0'..=b'7').contains(digit), "bad escape in %output");
            value * 8 + u32::from(digit - b'0')
        });
        bytes.push(u8::try_from(value).expect("escape in %output fits a byte"));
        rest = tail;
    }
    bytes
}

/// Size in `%layout-change @0 b25d,100x30,0,0,0 ...`.
fn layout_size(notification: &str) -> Option<(usize, usize)> {
    let layout = notification.strip_prefix("%layout-change ")?;
    let size = layout.split(' ').nth(1)?.split(',').nth(1)?;
    let (columns, rows) = size.split_once('x')?;
    Some((columns.parse().ok()?, rows.parse().ok()?))
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn lossy(lines: &[Vec<u8>]) -> Vec<String> {
    lines
        .iter()
        .map(|line| String::from_utf8_lossy(line).into_owned())
        .collect()
}

fn numbers(text: &str) -> Vec<usize> {
    text.split_whitespace()
        .map(|number| number.parse().expect("a number from tmux"))
        .collect()
}

/// Panics with the position of the first difference instead of dumping both.
fn assert_same_bytes(actual: &[u8], expected: &[u8], what: &str) {
    if actual == expected {
        return;
    }
    let at = actual
        .iter()
        .zip(expected)
        .position(|(a, b)| a != b)
        .unwrap_or(actual.len().min(expected.len()));
    let context = |bytes: &[u8]| {
        let from = at.saturating_sub(40);
        let to = (at + 40).min(bytes.len());
        String::from_utf8_lossy(&bytes[from.min(to)..to]).into_owned()
    };
    panic!(
        "{what}: {} bytes instead of {}, first difference at byte {at}\n got: {:?}\nwant: {:?}",
        actual.len(),
        expected.len(),
        context(actual),
        context(expected)
    );
}

/// The text between the lines `<<begin-n>>` and `<<end-n>>` of a transcript.
fn between_markers(text: &str, n: usize) -> &str {
    let begin = format!("<<begin-{n}>>\n");
    let end = format!("<<end-{n}>>");
    let from = text.find(&begin).expect("begin marker in the grid") + begin.len();
    let to = from + text[from..].find(&end).expect("end marker in the grid");
    &text[from..to]
}

fn numbered_lines(count: usize) -> Vec<String> {
    (0..count)
        .map(|i| format!("{i:05} | äöü ✓ → │ {}", "x".repeat(10 + (i * 7) % 150)))
        .collect()
}

fn payload_of(len: usize) -> String {
    (0..len)
        .map(|i| char::from(b'a' + (i % 26) as u8))
        .collect()
}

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

    if Command::new("vim").arg("--version").output().is_err() {
        eprintln!("vim is not installed; only less was checked");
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
        eprintln!("skipped: claude is not installed");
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
