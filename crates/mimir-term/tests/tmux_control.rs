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

#[path = "tmux_control/agent_screens.rs"]
mod agent_screens;
#[path = "tmux_control/output.rs"]
mod output;
#[path = "tmux_control/reattach.rs"]
mod reattach;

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
        mimir_testkit::programs::need("tmux")?;
        let socket = format!(
            "mimir-probe-{}-{}",
            std::process::id(),
            NEXT_SERVER.fetch_add(1, Ordering::Relaxed)
        );
        let dir = std::env::temp_dir().join(&socket);
        std::fs::create_dir_all(dir.join("tmux")).expect("create scratch directory");
        Some(Self { socket, dir })
    }

    /// The directory of the socket, which no other server has.
    fn sockets(&self) -> PathBuf {
        self.dir.join("tmux")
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
            .env("TMUX_TMPDIR", self.sockets())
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
        mimir_testkit::tmux::end_all_in(&self.sockets());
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
