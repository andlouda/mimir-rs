//! A program in a tmux session: output, input, size, leaving and coming
//! back, and the end. tmux and the programs are real ones.
//!
//! Every test has a tmux server of its own, on a socket in a temporary
//! directory, and ends that server when it is over, also when it fails. The
//! user's tmux server and configuration are never touched. On a machine
//! without tmux the tests that need it say so and do nothing.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use mimir_core::pty::{Exit, PtyEvent, PtySize};
use mimir_core::tmux::{PasteError, ServerGate, Tmux, TmuxCommand, TmuxError};
use mimir_core::TmuxSocket;
use mimir_term::Terminal;
use tokio::sync::mpsc::Receiver;
use tokio::time::{sleep, timeout, timeout_at, Instant};

const PATIENCE: Duration = Duration::from_secs(20);
const SIZE: PtySize = PtySize {
    columns: 80,
    rows: 24,
};
/// Rows of history in the terminals the tests rebuild a session in.
const SCROLLBACK: usize = 10_000;
/// What makes a terminal empty: the mark of a pane that had to be rebuilt.
const RESET: &[u8] = b"\x1bc";
/// How long a flood may take to get as far as a test needs it. Many tests
/// run at the same time, each with a tmux server of its own.
const FLOOD_PATIENCE: Duration = Duration::from_secs(60);
/// The most lines a flood writes. It is finite, so that a test run that is
/// interrupted leaves nothing behind that writes for long.
const FLOOD_LIMIT: u64 = 3_000_000;
/// The zeros behind the number in every line of a flood. Number and zeros
/// stay below the 80 columns of the terminal, so a line is a row.
const FLOOD_ZEROS: usize = 60;
/// Put in front of every script: it ends the script and everything it
/// started after ten minutes, whatever happens. A test run that was
/// interrupted cannot end its tmux server, and no program of a test may
/// stay behind for good. The signal goes to the process group of the
/// script, not to a process number that may belong to someone else by then.
const WATCHDOG: &str = "(sleep 600; kill -HUP 0) >/dev/null 2>&1 & ";

/// A tmux server for one test. It is ended when the test ends, also when the
/// test fails.
struct Server {
    directory: tempfile::TempDir,
}

impl Server {
    /// Returns `None` (and says so) when tmux is not installed.
    fn start() -> Option<Self> {
        match std::process::Command::new("tmux").arg("-V").output() {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                eprintln!("skipped: tmux is not installed");
                return None;
            }
            Err(error) => panic!("cannot run tmux: {error}"),
        }
        let directory = tempfile::tempdir().expect("a temporary directory");
        Some(Self { directory })
    }

    fn socket(&self) -> PathBuf {
        self.path("tmux.socket")
    }

    /// A file of the test, next to the socket.
    fn path(&self, name: &str) -> PathBuf {
        self.directory.path().join(name)
    }

    /// A session of this server without a program yet.
    fn session(&self, name: &str) -> TmuxCommand {
        let gate = ServerGate::local(&TmuxSocket::Path(self.socket()));
        TmuxCommand::new(name, gate).socket_path(self.socket())
    }

    /// A session of this server that runs `script` in a shell.
    fn sh(&self, name: &str, script: &str) -> TmuxCommand {
        let script = format!("{WATCHDOG}{script}");
        self.session(name)
            .program(vec!["/bin/sh".to_owned(), "-c".to_owned(), script])
    }

    /// Runs a tmux command on this server and gives back what it printed.
    fn tmux(&self, arguments: &[&str]) -> String {
        let output = std::process::Command::new("tmux")
            .arg("-S")
            .arg(self.socket())
            .args(["-f", "/dev/null"])
            .args(arguments)
            .output()
            .expect("tmux runs");
        assert!(
            output.status.success(),
            "tmux {arguments:?} failed: {}",
            text(&output.stderr)
        );
        text(&output.stdout)
    }

    /// Makes tmux pause the pane of the session for the one client there
    /// is, the way it does by itself for a client that is behind.
    fn pause(&self, session: &str) {
        let client = self.tmux(&["list-clients", "-F", "#{client_name}"]);
        let client = client.trim();
        assert!(
            !client.is_empty() && !client.contains('\n'),
            "one client is expected, tmux has: {client:?}"
        );
        let target = format!("={session}");
        let pane = self.tmux(&["list-panes", "-t", &target, "-F", "#{pane_id}"]);
        let state = format!("{}:pause", pane.trim());
        self.tmux(&["refresh-client", "-t", client, "-A", &state]);
    }

    /// Asks tmux itself whether the session exists.
    fn has_session(&self, name: &str) -> bool {
        std::process::Command::new("tmux")
            .arg("-S")
            .arg(self.socket())
            .args(["-f", "/dev/null", "has-session", "-t"])
            .arg(format!("={name}"))
            .output()
            .is_ok_and(|output| output.status.success())
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::process::Command::new("tmux")
            .arg("-S")
            .arg(self.socket())
            .args(["-f", "/dev/null", "kill-server"])
            .output();
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// Collects output until it contains `needle`.
async fn output_until(events: &mut Receiver<PtyEvent>, needle: &str) -> Vec<u8> {
    let mut output = Vec::new();
    loop {
        if contains(&output, needle.as_bytes()) {
            return output;
        }
        match timeout(PATIENCE, mimir_core::pty::recv_plain(events)).await {
            Ok(Some(PtyEvent::Output(bytes))) => output.extend_from_slice(&bytes),
            other => panic!(
                "waiting for {needle:?}, got {other:?}, output so far: {:?}",
                text(&output)
            ),
        }
    }
}

/// Everything that arrives until the events end, and how they end.
async fn run_to_end(events: &mut Receiver<PtyEvent>) -> (String, Exit) {
    let mut output = Vec::new();
    loop {
        match timeout(PATIENCE, mimir_core::pty::recv_plain(events)).await {
            Ok(Some(PtyEvent::Output(bytes))) => output.extend_from_slice(&bytes),
            Ok(Some(PtyEvent::Exited(exit))) => {
                assert!(
                    events.recv().await.is_none(),
                    "nothing comes after the exit"
                );
                return (text(&output), exit);
            }
            // Only a pane on a host says whether it is kept in a session.
            Ok(Some(PtyEvent::Kept(kept))) => {
                panic!("a session said by itself that it is kept: {kept:?}")
            }
            // Only the core says that, for a pane on a host.
            Ok(Some(PtyEvent::Unreached(failure))) => {
                panic!("a session said by itself that its connection was not made: {failure:?}")
            }
            // And that, for a login on a host.
            Ok(Some(PtyEvent::LoggedIn(key))) => {
                panic!("a session said by itself which key logged in: {key:?}")
            }
            Ok(None) => panic!("the events ended without an exit"),
            Err(_) => panic!(
                "no exit within {PATIENCE:?}, output so far: {:?}",
                text(&output)
            ),
        }
    }
}

/// Feeds the output into `terminal` until `done` holds.
async fn show_until(
    events: &mut Receiver<PtyEvent>,
    terminal: &mut Terminal,
    what: &str,
    done: impl Fn(&Terminal) -> bool,
) {
    let deadline = Instant::now() + PATIENCE;
    while !done(terminal) {
        match timeout_at(deadline, mimir_core::pty::recv_plain(events)).await {
            Ok(Some(PtyEvent::Output(bytes))) => {
                terminal.feed(&bytes);
            }
            other => panic!(
                "waiting for {what}, got {other:?}; the terminal shows:\n{}",
                terminal.all_text()
            ),
        }
    }
}

async fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !done() {
        assert!(Instant::now() < deadline, "waiting for {what}");
        sleep(Duration::from_millis(20)).await;
    }
}

/// Presses Enter until a program that answers every line with `stty size`
/// reports `size`. Asking again is part of the way tmux works: it resizes
/// its own grid at once and the terminal of the program up to a quarter of a
/// second later (probe 5).
async fn enter_until_size(tmux: &Tmux, events: &mut Receiver<PtyEvent>, size: PtySize) {
    let expected = format!("{} {}\r\n", size.rows, size.columns);
    let deadline = Instant::now() + PATIENCE;
    loop {
        tmux.write(b"\n".to_vec()).await.unwrap();
        let answer = output_until(events, "\n").await;
        if answer == expected.as_bytes() {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the program never saw {expected:?}, its last answer was {:?}",
            text(&answer)
        );
        sleep(Duration::from_millis(20)).await;
    }
}

/// The number in `pid:<number>.`, which the scripts print first.
fn pid_in(output: &[u8]) -> u32 {
    let output = text(output);
    let from = output.find("pid:").expect("the pid of the program") + 4;
    let digits: String = output[from..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().expect("a pid")
}

fn process_exists(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

/// A script that writes numbered lines as fast as it can until the file
/// `stop` of the server exists. It leaves a byte in the file `progress` for
/// every thousand lines, and in the end it says how many lines there were
/// and stays.
fn flood(server: &Server) -> String {
    format!(
        "echo pid:$$.; zeros=$(printf '%0{FLOOD_ZEROS}d' 0); i=0; \
         while [ $i -lt {FLOOD_LIMIT} ]; do echo \"$i $zeros\"; i=$((i + 1)); \
         if [ $((i % 1000)) -eq 0 ]; then printf x >> '{progress}'; \
         [ -e '{stop}' ] && break; fi; done; \
         printf 'over %s> ' \"$i\"; exec sleep 600",
        progress = server.path("progress").display(),
        stop = server.path("stop").display(),
    )
}

/// How long a flood has to stand still to count as held back.
const STANDSTILL: Duration = Duration::from_secs(3);

/// Waits until a flood that nobody reads has written this many lines or
/// has come to a halt, and says how many lines it has written.
///
/// tmux 3.3a does one of two things with the output of a program whose
/// only client does not read, and which one depends on timing: it stops
/// reading from the program, which then stands still after a few thousand
/// lines, or it goes on reading. In the second case it gives up keeping the
/// output for the client after `pause-after`; without that setting it kept
/// all of it (measured: all 40 MB of a flood arrived afterwards).
async fn flood_without_a_reader(server: &Server, lines: u64) -> u64 {
    let progress = server.path("progress");
    let deadline = Instant::now() + FLOOD_PATIENCE;
    let mut last = 0;
    let mut since = Instant::now();
    loop {
        let written = 1000 * std::fs::metadata(&progress).map_or(0, |file| file.len());
        if written != last {
            last = written;
            since = Instant::now();
        }
        if written >= lines || (written > 0 && since.elapsed() >= STANDSTILL) {
            return written;
        }
        assert!(
            Instant::now() < deadline,
            "the flood neither got to {lines} lines nor came to a halt in {FLOOD_PATIENCE:?}: \
             {written} lines"
        );
        sleep(Duration::from_millis(50)).await;
    }
}

fn numbers(range: std::ops::RangeInclusive<u32>) -> String {
    range
        .map(|number| number.to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

/// What a terminal puts around pasted text for a program that asked for it.
const PASTE_START: &[u8] = b"\x1b[200~";
const PASTE_END: &[u8] = b"\x1b[201~";
/// How long a paste may take to arrive: a megabyte goes through tmux in
/// well over a thousand commands and into the file of the test byte by byte.
const PASTE_PATIENCE: Duration = Duration::from_secs(60);

/// A program that takes `count` bytes exactly as they come, puts every one
/// into `file` as it gets it, and says `end.` when it has them all. With
/// `marks` it first asks for pasted text to be marked.
fn reader(file: &Path, count: usize, marks: bool) -> String {
    let ask = if marks { r"printf '\033[?2004h'; " } else { "" };
    format!(
        "stty raw -echo; {ask}printf ready; dd bs=1 count={count} of='{}' 2>/dev/null; \
         printf 'end.'; exec sleep 600",
        file.display()
    )
}

/// Waits until a `reader` has all the bytes it waits for and gives back
/// what it got. If they do not come, what did come is in the message.
///
/// The word `end.` is looked for anywhere in what arrived, not at its end:
/// tmux pauses a pane whose consumer is a second behind (under load, any
/// pane), and the client then rebuilds the consumer's picture, which ends
/// with the cursor and the modes and not with the last word of the program.
/// The events are read all along, so that a paused pane is continued.
async fn read_by_program(events: &mut Receiver<PtyEvent>, file: &Path) -> Vec<u8> {
    let deadline = Instant::now() + PASTE_PATIENCE;
    let mut output = Vec::new();
    while !contains(&output, b"end.") {
        match timeout_at(deadline, mimir_core::pty::recv_plain(events)).await {
            Ok(Some(PtyEvent::Output(bytes))) => output.extend_from_slice(&bytes),
            other => panic!(
                "the program still waits for input ({other:?}); so far it got {:?}",
                text(&std::fs::read(file).unwrap_or_default())
            ),
        }
    }
    std::fs::read(file).expect("the file of the reader")
}

/// The paste buffers of the server, as tmux lists them.
fn buffers(server: &Server) -> String {
    server.tmux(&["list-buffers", "-F", "#{buffer_name}"])
}

#[tokio::test]
async fn output_of_a_new_session_arrives() {
    let Some(server) = Server::start() else {
        return;
    };
    let command = server.sh("output", "printf hello; exec sleep 600");
    let (_tmux, mut events) = Tmux::spawn(command, SIZE).unwrap();

    let output = output_until(&mut events, "hello").await;

    // Nothing but what the program wrote: a new session is not rebuilt.
    assert_eq!(text(&output), "hello");
}

#[tokio::test]
async fn input_reaches_the_program() {
    let Some(server) = Server::start() else {
        return;
    };
    let script = concat!(
        r#"stty -echo; printf ready; read line; "#,
        r#"printf 'got:%s|end' "$line"; exec sleep 600"#,
    );
    let (tmux, mut events) = Tmux::spawn(server.sh("input", script), SIZE).unwrap();
    output_until(&mut events, "ready").await;

    tmux.write(b"abc \xc3\xa4\xe2\x9c\x93\n".to_vec())
        .await
        .unwrap();

    let output = output_until(&mut events, "|end").await;
    assert_eq!(text(&output), "got:abc ä✓|end");
}

#[tokio::test]
async fn input_sent_before_the_session_is_there_is_not_lost() {
    let Some(server) = Server::start() else {
        return;
    };
    let script = r#"stty -echo; read line; printf 'got:%s|end' "$line"; exec sleep 600"#;
    let (tmux, mut events) = Tmux::spawn(server.sh("early", script), SIZE).unwrap();

    tmux.try_write(b"early\n".to_vec()).unwrap();

    let output = output_until(&mut events, "|end").await;
    // What the program answered, wherever it stands: a picture rebuilt
    // after a pause ends with the cursor, not with the answer.
    assert!(
        text(&output).contains("got:early|end"),
        "output: {:?}",
        text(&output)
    );
}

#[tokio::test]
async fn large_input_is_delivered_completely() {
    let Some(server) = Server::start() else {
        return;
    };
    // `-icanon` so that the line discipline does not cut lines at 4096 bytes.
    let script = "stty -echo -icanon; printf ready; head -c 100000 | wc -c; exec sleep 600";
    let (tmux, mut events) = Tmux::spawn(server.sh("paste", script), SIZE).unwrap();
    output_until(&mut events, "ready").await;

    tmux.write(vec![b'x'; 100_000]).await.unwrap();

    let output = output_until(&mut events, "\n").await;
    assert_eq!(text(&output).trim(), "100000");
}

#[tokio::test]
async fn the_program_sees_the_size_and_a_resize() {
    let Some(server) = Server::start() else {
        return;
    };
    let script = "stty -echo; printf ready; while read line; do stty size; done";
    let (tmux, mut events) = Tmux::spawn(server.sh("size", script), SIZE).unwrap();
    output_until(&mut events, "ready").await;
    enter_until_size(&tmux, &mut events, SIZE).await;

    let larger = PtySize {
        columns: 100,
        rows: 30,
    };
    tmux.resize(larger).unwrap();

    enter_until_size(&tmux, &mut events, larger).await;
}

#[tokio::test]
async fn of_several_sizes_in_a_row_the_last_one_counts() {
    let Some(server) = Server::start() else {
        return;
    };
    let script = "stty -echo; printf ready; while read line; do stty size; done";
    let (tmux, mut events) = Tmux::spawn(server.sh("sizes", script), SIZE).unwrap();
    output_until(&mut events, "ready").await;

    let mut last = SIZE;
    for step in 1..=20u16 {
        last = PtySize {
            columns: 80 + step,
            rows: 24 + step,
        };
        tmux.resize(last).unwrap();
    }

    enter_until_size(&tmux, &mut events, last).await;
}

#[tokio::test]
async fn large_output_is_complete_and_in_order() {
    let Some(server) = Server::start() else {
        return;
    };
    // The program stays, so that tmux has no reason to cut the end short.
    let command = server.sh("large", "seq 1 20000; printf 'done.'; exec sleep 600");
    let (_tmux, mut events) = Tmux::spawn(command, SIZE).unwrap();

    let output = output_until(&mut events, "done.").await;

    // The terminal driver turns every line feed into CR LF; nothing else
    // may differ.
    let mut expected: String = (1..=20_000).map(|n| format!("{n}\r\n")).collect();
    expected.push_str("done.");
    // A consumer that takes what comes gets it as the program wrote it,
    // never a terminal that was emptied and filled again.
    assert!(!contains(&output, RESET), "the terminal was reset");
    assert_eq!(output.len(), expected.len());
    assert!(
        output == expected.as_bytes(),
        "output differs from the sequence"
    );
}

#[tokio::test]
async fn output_that_is_not_ascii_arrives_byte_for_byte() {
    let Some(server) = Server::start() else {
        return;
    };
    // Lines of changing length, so that the pieces tmux hands over end at
    // every position of a character.
    let source: String = (0..2_000)
        .map(|i| {
            let tail = "x".repeat(10 + (i * 7) % 150);
            format!("{i:05} | äöü ✓ → │ 日本語 {tail}\n")
        })
        .collect();
    let file = server.path("lines.txt");
    std::fs::write(&file, &source).unwrap();
    let script = format!("cat '{}'; printf 'done.'; exec sleep 600", file.display());
    let (_tmux, mut events) = Tmux::spawn(server.sh("unicode", &script), SIZE).unwrap();

    let output = output_until(&mut events, "done.").await;

    let expected = source.replace('\n', "\r\n") + "done.";
    assert!(!contains(&output, RESET), "the terminal was reset");
    assert_eq!(output.len(), expected.len());
    assert!(
        output == expected.as_bytes(),
        "output differs from the file"
    );
}

#[tokio::test]
async fn directory_and_environment_are_the_given_ones() {
    let Some(server) = Server::start() else {
        return;
    };
    let directory = tempfile::tempdir().unwrap();
    let expected = directory.path().canonicalize().unwrap();
    // Cargo sets this one for every test program; it must not leak.
    assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
    let script = concat!(
        r#"printf '%s|%s|%s|end' "$(pwd -P)" "$MIMIR_TEST" "${CARGO_MANIFEST_DIR-unset}"; "#,
        "exec sleep 600",
    );
    let command = server
        .sh("places", script)
        .current_dir(&expected)
        .env("MIMIR_TEST", "no")
        .env("MIMIR_TEST", "yes; really")
        .env_remove("CARGO_MANIFEST_DIR");
    let (_tmux, mut events) = Tmux::spawn(command, SIZE).unwrap();

    let output = output_until(&mut events, "|end").await;

    assert_eq!(
        text(&output),
        format!("{}|yes; really|unset|end", expected.display())
    );
}

#[tokio::test]
async fn the_words_of_the_program_reach_it_unchanged() {
    let Some(server) = Server::start() else {
        return;
    };
    // tmux reads a semicolon at the end of a word as the end of a command,
    // and `#{...}` and `$NAME` in some places as something to fill in.
    let words = ["a;", ";", r"b\;", "c d", "", "#{pane_id}", "$HOME", "-x"];
    let mut program = vec![
        "/bin/sh".to_owned(),
        "-c".to_owned(),
        r#"printf '%s|' "$@"; printf end; exec sleep 600"#.to_owned(),
        "sh".to_owned(),
    ];
    program.extend(words.map(str::to_owned));
    let command = server.session("words").program(program);
    let (_tmux, mut events) = Tmux::spawn(command, SIZE).unwrap();

    let output = output_until(&mut events, "|end").await;

    assert_eq!(text(&output), format!("{}|end", words.join("|")));
}

#[tokio::test]
async fn a_program_given_as_a_single_word_is_not_read_by_a_shell() {
    let Some(server) = Server::start() else {
        return;
    };
    // A shell would take this name apart.
    let program = server.path("it's here; $HOME #{pane_id}.sh");
    let script = "#!/bin/sh\nprintf 'ran as %s|end' \"$0\"\nexec sleep 600\n";
    std::fs::write(&program, script).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let name = program.to_str().expect("a path in UTF-8").to_owned();
    let command = server.session("single").program(vec![name.clone()]);
    let (_tmux, mut events) = Tmux::spawn(command, SIZE).unwrap();

    let output = output_until(&mut events, "|end").await;

    assert_eq!(text(&output), format!("ran as {name}|end"));
}

#[tokio::test]
async fn two_sessions_on_one_server_do_not_mix() {
    let Some(server) = Server::start() else {
        return;
    };
    let script = |name: &str| {
        concat!(
            r#"stty -echo; printf 'NAME ready'; read line; "#,
            r#"printf 'NAME got %s|end' "$line"; exec sleep 600"#,
        )
        .replace("NAME", name)
    };
    let (one, mut one_events) = Tmux::spawn(server.sh("one", &script("one")), SIZE).unwrap();
    output_until(&mut one_events, "one ready").await;
    let (two, mut two_events) = Tmux::spawn(server.sh("two", &script("two")), SIZE).unwrap();
    output_until(&mut two_events, "two ready").await;

    two.try_write(b"x\n".to_vec()).unwrap();
    let from_two = output_until(&mut two_events, "|end").await;
    one.try_write(b"y\n".to_vec()).unwrap();
    let from_one = output_until(&mut one_events, "|end").await;

    assert_eq!(text(&from_two), "two got x|end");
    assert_eq!(text(&from_one), "one got y|end");
}

#[tokio::test]
async fn detaching_leaves_the_program_running_and_a_second_spawn_goes_on_where_it_was() {
    let Some(server) = Server::start() else {
        return;
    };
    // More lines than tmux keeps by default (2,000), so that this also shows
    // that the history limit is Mimir's.
    let script = concat!(
        r#"stty -echo; echo pid:$$.; seq 1 3000; printf 'first> '; "#,
        r#"while read line; do printf 'got %s> ' "$line"; done"#,
    );
    let command = server.sh("persist", script);
    let (tmux, mut events) = Tmux::spawn(command.clone(), SIZE).unwrap();
    let output = output_until(&mut events, "first> ").await;
    let pid = pid_in(&output);

    tmux.detach();

    let (_, exit) = run_to_end(&mut events).await;
    assert_eq!(exit, Exit::Unknown);
    assert!(process_exists(pid), "the program ended with the detach");
    assert!(server.has_session("persist"));

    // The earlier output comes back, and at the end of it the cursor stands
    // behind the prompt on the last row.
    let (tmux, mut events) = Tmux::spawn(command, SIZE).unwrap();
    let mut terminal = Terminal::new(80, 24, SCROLLBACK);
    show_until(&mut events, &mut terminal, "the earlier output", |shown| {
        let cursor = shown.cursor();
        shown.all_text().ends_with("first>") && (cursor.line, cursor.column) == (23, 7)
    })
    .await;

    // Every line is there once.
    let earlier = format!("pid:{pid}.\n{}\nfirst>", numbers(1..=3000));
    assert!(
        terminal.all_text() == earlier,
        "the earlier output is not back as it was:\n{}",
        terminal.all_text()
    );

    // And the session goes on: input arrives, new output is shown.
    tmux.write(b"again\n".to_vec()).await.unwrap();
    show_until(&mut events, &mut terminal, "new output", |shown| {
        shown.all_text().ends_with("got again>")
    })
    .await;
    assert!(
        terminal.all_text() == format!("{earlier} got again>"),
        "old and new output do not fit together:\n{}",
        terminal.all_text()
    );
    assert!(process_exists(pid), "it is no longer the same program");
}

#[tokio::test]
async fn dropping_the_handle_detaches() {
    let Some(server) = Server::start() else {
        return;
    };
    let command = server.sh("dropped", "echo pid:$$.; exec sleep 600");
    let (tmux, mut events) = Tmux::spawn(command, SIZE).unwrap();
    let pid = pid_in(&output_until(&mut events, ".").await);

    drop(tmux);

    let (_, exit) = run_to_end(&mut events).await;
    assert_eq!(exit, Exit::Unknown);
    assert!(process_exists(pid), "the program ended with the handle");
}

#[tokio::test]
async fn input_handed_over_before_a_detach_still_arrives() {
    let Some(server) = Server::start() else {
        return;
    };
    let file = server.path("received");
    let script = format!(
        "stty -echo -icanon; printf ready; head -c 50000 > '{}'; exec sleep 600",
        file.display()
    );
    let (tmux, mut events) = Tmux::spawn(server.sh("flush", &script), SIZE).unwrap();
    output_until(&mut events, "ready").await;

    tmux.write(vec![b'y'; 50_000]).await.unwrap();
    tmux.detach();

    run_to_end(&mut events).await;
    wait_until("the input to arrive", || {
        std::fs::metadata(&file).is_ok_and(|received| received.len() == 50_000)
    })
    .await;
}

#[tokio::test]
async fn the_history_limit_is_the_given_one() {
    let Some(server) = Server::start() else {
        return;
    };
    let command = server
        .sh("short", "seq 1 3000; printf ready; exec sleep 600")
        .history_limit(100);
    let (tmux, mut events) = Tmux::spawn(command.clone(), SIZE).unwrap();
    output_until(&mut events, "ready").await;
    tmux.detach();
    run_to_end(&mut events).await;

    let (_tmux, mut events) = Tmux::spawn(command, SIZE).unwrap();
    let mut terminal = Terminal::new(80, 24, SCROLLBACK);
    show_until(&mut events, &mut terminal, "the earlier output", |shown| {
        shown.all_text().ends_with("ready")
    })
    .await;

    let shown = terminal.all_text();
    assert!(shown.ends_with("2999\n3000\nready"), "shown:\n{shown}");
    assert!(
        terminal.history_size() <= 100,
        "{} rows of history came back",
        terminal.history_size()
    );
}

#[tokio::test]
async fn a_second_spawn_with_another_size_resizes_the_session() {
    let Some(server) = Server::start() else {
        return;
    };
    let script = "stty -echo; seq 1 100; printf ready; while read line; do stty size; done";
    let command = server.sh("resized", script);
    let (tmux, mut events) = Tmux::spawn(command.clone(), SIZE).unwrap();
    output_until(&mut events, "ready").await;
    tmux.detach();
    run_to_end(&mut events).await;

    let larger = PtySize {
        columns: 100,
        rows: 30,
    };
    let (tmux, mut events) = Tmux::spawn(command, larger).unwrap();
    let mut terminal = Terminal::new(100, 30, SCROLLBACK);
    show_until(&mut events, &mut terminal, "the earlier output", |shown| {
        shown.all_text().ends_with("ready")
    })
    .await;

    assert_eq!(terminal.all_text(), format!("{}\nready", numbers(1..=100)));
    enter_until_size(&tmux, &mut events, larger).await;
}

/// The line of the history after a width change that is longer than every
/// width of the test: the numbers 1 to 80 without a break, 151 characters.
fn long_line() -> String {
    (1..=80).map(|number| number.to_string()).collect()
}

/// Waits until tmux itself says that the pane of the session is this wide.
async fn pane_is_wide(server: &Server, session: &str, columns: u16) {
    let target = format!("={session}:");
    wait_until(&format!("the pane to be {columns} wide"), || {
        server
            .tmux(&["display-message", "-p", "-t", &target, "#{pane_width}"])
            .trim()
            == columns.to_string()
    })
    .await;
}

#[tokio::test]
async fn the_history_is_whole_and_wrapped_anew_after_the_width_changed() {
    let Some(server) = Server::start() else {
        return;
    };
    // A long line in the history and one on the screen, with more lines
    // than the screen has between them; the program then only waits, and
    // draws nothing when the width changes.
    let script = concat!(
        "stty -echo; echo pid:$$.; seq -s '' 1 80; seq 1 300; seq -s '' 1 80; ",
        "printf 'first> '; exec sleep 600",
    );
    let command = server.sh("narrowed", script);
    let (tmux, mut events) = Tmux::spawn(command.clone(), SIZE).unwrap();
    let pid = pid_in(&output_until(&mut events, "first> ").await);

    // Narrower, and wider again, as a pane is when the user moves a border.
    for columns in [40, 120] {
        tmux.resize(PtySize { columns, rows: 24 }).unwrap();
        pane_is_wide(&server, "narrowed", columns).await;
    }
    tmux.detach();
    run_to_end(&mut events).await;

    // Taken up again at yet another width.
    let wide = PtySize {
        columns: 100,
        rows: 30,
    };
    let (_tmux, mut events) = Tmux::spawn(command, wide).unwrap();
    let mut terminal = Terminal::new(100, 30, SCROLLBACK);
    show_until(&mut events, &mut terminal, "the earlier output", |shown| {
        shown.all_text().ends_with("first>")
    })
    .await;

    // Every line once and in its order; each long line is one line.
    let long = long_line();
    let earlier = format!("pid:{pid}.\n{long}\n{}\n{long}\nfirst>", numbers(1..=300));
    assert!(
        terminal.all_text() == earlier,
        "the history is not whole after the width changed:\n{}",
        terminal.all_text()
    );
    // And wrapped anew at the width of the pane: 100 characters and a
    // soft break, then the other 51.
    let top = -(terminal.history_size() as i32);
    let rows: Vec<i32> = (top..terminal.screen_lines() as i32)
        .filter(|row| terminal.row_text(*row).starts_with("123456789101112"))
        .collect();
    assert_eq!(rows.len(), 2, "both long lines start a row");
    for row in rows {
        assert_eq!(terminal.row_text(row), long[..100], "row {row}");
        assert!(terminal.row_wraps(row), "row {row} wraps softly");
        assert_eq!(terminal.row_text(row + 1), long[100..], "row {}", row + 1);
        assert!(
            !terminal.row_wraps(row + 1),
            "row {} ends the line",
            row + 1
        );
    }
}

#[tokio::test]
async fn coming_back_to_a_program_on_the_alternate_screen() {
    let Some(server) = Server::start() else {
        return;
    };
    let script = concat!(
        r"stty -echo; printf 'main line\n'; ",
        r"printf '\033[?1049h\033[2J\033[Halt row 1\r\nalt row 2'; read line; ",
        r"printf '\033[?1049lback'; exec sleep 600",
    );
    let command = server.sh("alternate", script);
    let (tmux, mut events) = Tmux::spawn(command.clone(), SIZE).unwrap();
    output_until(&mut events, "alt row 2").await;
    tmux.detach();
    run_to_end(&mut events).await;

    let (tmux, mut events) = Tmux::spawn(command, SIZE).unwrap();
    let mut terminal = Terminal::new(80, 24, SCROLLBACK);
    show_until(
        &mut events,
        &mut terminal,
        "the alternate screen",
        |shown| shown.row_text(1) == "alt row 2",
    )
    .await;
    assert_eq!(terminal.all_text(), "alt row 1\nalt row 2");

    // The screen underneath came back with it: the program leaves the
    // alternate screen and goes on writing where it was before.
    tmux.write(b"\n".to_vec()).await.unwrap();
    show_until(&mut events, &mut terminal, "the main screen", |shown| {
        shown.all_text().ends_with("back")
    })
    .await;
    assert_eq!(terminal.all_text(), "main line\nback");
}

#[tokio::test]
async fn coming_back_restores_the_hidden_cursor_and_the_cursor_key_mode() {
    let Some(server) = Server::start() else {
        return;
    };
    let script = r"stty -echo; printf '\033[?25l\033[?1hmodes set'; read line; exec sleep 600";
    let command = server.sh("modes", script);
    let (tmux, mut events) = Tmux::spawn(command.clone(), SIZE).unwrap();
    output_until(&mut events, "modes set").await;
    tmux.detach();
    run_to_end(&mut events).await;

    let (_tmux, mut events) = Tmux::spawn(command, SIZE).unwrap();
    let mut terminal = Terminal::new(80, 24, SCROLLBACK);
    assert!(terminal.cursor_visible() && !terminal.application_cursor());
    show_until(&mut events, &mut terminal, "the modes", |shown| {
        !shown.cursor_visible() && shown.application_cursor()
    })
    .await;

    assert_eq!(terminal.all_text(), "modes set");
}

#[tokio::test]
async fn killing_ends_the_program_and_the_session() {
    let Some(server) = Server::start() else {
        return;
    };
    let command = server.sh("killed", "echo pid:$$.; exec sleep 600");
    let (tmux, mut events) = Tmux::spawn(command.clone(), SIZE).unwrap();
    let pid = pid_in(&output_until(&mut events, ".").await);
    assert!(process_exists(pid));

    tmux.kill();

    let (_, exit) = run_to_end(&mut events).await;
    assert_eq!(exit, Exit::Unknown);
    assert!(!server.has_session("killed"));
    wait_until("the end of the program", || !process_exists(pid)).await;

    // The name is free again: the next spawn starts a new program instead
    // of showing the old one.
    let (_tmux, mut events) = Tmux::spawn(command, SIZE).unwrap();
    let next = pid_in(&output_until(&mut events, ".").await);
    assert_ne!(next, pid);
}

#[tokio::test]
async fn killing_right_after_the_spawn_leaves_no_session_behind() {
    let Some(server) = Server::start() else {
        return;
    };
    let command = server.sh("brief", "exec sleep 600");
    let (tmux, mut events) = Tmux::spawn(command, SIZE).unwrap();

    // The session is not there yet; the wish waits for it.
    tmux.kill();

    let (_, exit) = run_to_end(&mut events).await;
    assert_eq!(exit, Exit::Unknown);
    assert!(!server.has_session("brief"));
}

#[tokio::test]
async fn killing_a_session_that_existed_before_the_spawn_ends_it() {
    let Some(server) = Server::start() else {
        return;
    };
    let command = server.sh("old", "echo pid:$$.; exec sleep 600");
    let (tmux, mut events) = Tmux::spawn(command.clone(), SIZE).unwrap();
    let pid = pid_in(&output_until(&mut events, ".").await);
    tmux.detach();
    run_to_end(&mut events).await;
    assert!(server.has_session("old"));

    let (tmux, mut events) = Tmux::spawn(command, SIZE).unwrap();
    tmux.kill();

    let (_, exit) = run_to_end(&mut events).await;
    assert_eq!(exit, Exit::Unknown);
    assert!(!server.has_session("old"));
    wait_until("the end of the program", || !process_exists(pid)).await;
}

#[tokio::test]
async fn the_end_of_the_program_is_reported() {
    let Some(server) = Server::start() else {
        return;
    };
    let command = server.sh("ending", "stty -echo; printf ready; read line");
    let (tmux, mut events) = Tmux::spawn(command, SIZE).unwrap();
    output_until(&mut events, "ready").await;

    tmux.write(b"\n".to_vec()).await.unwrap();

    let (_, exit) = run_to_end(&mut events).await;
    // tmux does not pass on how the program ended.
    assert_eq!(exit, Exit::Unknown);
}

#[tokio::test]
async fn sessions_started_at_the_same_moment_on_a_server_that_does_not_run_yet_all_start() {
    // Several panes of one host come back at once after a restart, and the
    // first of them starts the tmux server. A client that meets a server
    // which is just starting may be turned away; its session has to start
    // all the same.
    for round in 0..6 {
        let Some(server) = Server::start() else {
            return;
        };
        let spawned: Vec<_> = (0..4)
            .map(|number| {
                let name = format!("at-once-{number}");
                let command = server.sh(&name, "stty -echo; printf ready; cat");
                Tmux::spawn(command, SIZE).unwrap()
            })
            .collect();
        for (number, (_tmux, mut events)) in spawned.into_iter().enumerate() {
            // Says what the session wrote instead, if it did not start.
            eprintln!("round {round}, session {number}");
            output_until(&mut events, "ready").await;
        }
    }
}

#[tokio::test]
async fn sessions_that_run_survive_new_ones_that_are_started_at_the_same_moment() {
    // tmux 3.3a crashes when several control clients make new sessions at
    // once, and takes every session of the server with it (probe 10). A
    // pane that is opened must never cost the programs of the others.
    let Some(server) = Server::start() else {
        return;
    };
    let command = server.sh("was-there", "stty -echo; printf ready; cat");
    let (running, mut running_events) = Tmux::spawn(command, SIZE).unwrap();
    output_until(&mut running_events, "ready").await;

    for round in 0..4 {
        let spawned: Vec<_> = (0..5)
            .map(|number| {
                let name = format!("new-{round}-{number}");
                let command = server.sh(&name, "stty -echo; printf ready; cat");
                Tmux::spawn(command, SIZE).unwrap()
            })
            .collect();
        for (number, (_tmux, mut events)) in spawned.into_iter().enumerate() {
            eprintln!("round {round}, session {number}");
            output_until(&mut events, "ready").await;
        }
    }

    // The session from before is the one it was: its program answers.
    assert!(server.has_session("was-there"));
    running.write(b"still here\n".to_vec()).await.unwrap();
    output_until(&mut running_events, "still here").await;
}

#[tokio::test]
async fn a_session_that_changes_its_size_all_the_time_costs_nobody_a_session() {
    // A pane next to one that is being opened gets a new size at that very
    // moment: that is what a split does. News about sizes is only told to
    // clients that are in a session, so it must not hurt a client that is
    // just signing on (probe 10). This holds tmux and Mimir to that.
    let Some(server) = Server::start() else {
        return;
    };
    let command = server.sh("resizing", "stty -echo; printf ready; cat");
    let (running, mut running_events) = Tmux::spawn(command, SIZE).unwrap();
    output_until(&mut running_events, "ready").await;
    let running = std::sync::Arc::new(running);
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let resizer = tokio::spawn({
        let (running, stop) = (running.clone(), stop.clone());
        async move {
            let mut wide = false;
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                wide = !wide;
                let size = PtySize {
                    columns: if wide { 100 } else { 80 },
                    rows: if wide { 30 } else { 24 },
                };
                let _ = running.resize(size);
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        }
    });

    for round in 0..4 {
        let spawned: Vec<_> = (0..5)
            .map(|number| {
                let name = format!("beside-{round}-{number}");
                let command = server.sh(&name, "stty -echo; printf ready; cat");
                Tmux::spawn(command, SIZE).unwrap()
            })
            .collect();
        for (number, (_tmux, mut events)) in spawned.into_iter().enumerate() {
            eprintln!("round {round}, session {number}");
            output_until(&mut events, "ready").await;
        }
    }

    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    resizer.await.unwrap();
    // The session that kept changing its size is the one it was.
    assert!(server.has_session("resizing"));
    running.write(b"still here\n".to_vec()).await.unwrap();
    output_until(&mut running_events, "still here").await;
}

#[tokio::test]
async fn a_session_that_cannot_start_says_why() {
    let Some(server) = Server::start() else {
        return;
    };
    let command = server
        .sh("nowhere", "exec sleep 600")
        .current_dir("/nonexistent/mimir-test-directory");
    let (_tmux, mut events) = Tmux::spawn(command, SIZE).unwrap();

    let (output, exit) = run_to_end(&mut events).await;

    assert!(
        output.contains("/nonexistent/mimir-test-directory is not a directory"),
        "output: {output:?}"
    );
    // Not the end of a program: nothing got into a session.
    assert_eq!(exit, Exit::Lost);
}

#[tokio::test]
async fn a_client_that_is_cut_off_ends_as_lost_and_its_session_runs_on() {
    let Some(server) = Server::start() else {
        return;
    };
    let command = server.sh("cut", "stty -echo; printf ready; cat");
    let (_tmux, mut events) = Tmux::spawn(command, SIZE).unwrap();
    output_until(&mut events, "ready").await;

    // The client of this test is ended from outside, the way a connection
    // that breaks ends it: tmux has no chance to say goodbye.
    let client = server.tmux(&["list-clients", "-F", "#{client_pid}"]);
    let client = client.trim();
    assert!(
        !client.is_empty() && client.bytes().all(|byte| byte.is_ascii_digit()),
        "one client is expected, tmux has: {client:?}"
    );
    let killed = std::process::Command::new("kill")
        .args(["-KILL", client])
        .status()
        .expect("kill runs");
    assert!(killed.success());

    let (output, exit) = run_to_end(&mut events).await;

    assert_eq!(exit, Exit::Lost);
    assert!(
        output.contains("lost the tmux session"),
        "output: {output:?}"
    );
    // The program was not ended, and nobody may think it was.
    assert!(server.has_session("cut"));
}

#[tokio::test]
async fn a_missing_tmux_is_an_error() {
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("socket");
    let gate = ServerGate::local(&TmuxSocket::Path(socket.clone()));
    let command = TmuxCommand::new("pane-1_A", gate)
        .tmux_program("/nonexistent/mimir-test-tmux")
        .socket_path(socket);

    let result = Tmux::spawn(command, SIZE);

    assert!(matches!(result, Err(TmuxError::NotFound { .. })));
}

#[tokio::test]
async fn session_names_that_tmux_would_read_as_something_else_are_refused() {
    let directory = tempfile::tempdir().unwrap();
    let names = [
        "",
        "a.b",
        "a:b",
        "a b",
        "a\tb",
        "a\nb",
        "a\u{1b}b",
        "a;",
        "#{pane_id}",
        "=a",
        "$1",
        "-a",
        "a*",
        "ä",
    ];
    for name in names {
        // Without a tmux nothing starts, whatever this test finds.
        let socket = directory.path().join("socket");
        let gate = ServerGate::local(&TmuxSocket::Path(socket.clone()));
        let command = TmuxCommand::new(name, gate)
            .tmux_program("/nonexistent/mimir-test-tmux")
            .socket_path(socket);

        let result = Tmux::spawn(command, SIZE);

        match result {
            Err(error @ TmuxError::InvalidSession { .. }) => {
                assert!(error.to_string().contains("session name"), "{error}");
            }
            Err(error) => panic!("{name:?} was not refused for its name: {error}"),
            Ok(_) => panic!("{name:?} was not refused"),
        }
    }
}

#[tokio::test]
async fn a_consumer_that_keeps_reading_is_never_reset() {
    let Some(server) = Server::start() else {
        return;
    };
    // Output for three seconds: far longer than tmux waits for a client
    // that is behind, and nothing a consumer that reads falls behind with.
    let script = "i=0; while [ $i -lt 60 ]; do seq $((i * 100 + 1)) $((i * 100 + 100)); \
                  i=$((i + 1)); sleep 0.05; done; printf 'done.'; exec sleep 600";
    let (_tmux, mut events) = Tmux::spawn(server.sh("steady", script), SIZE).unwrap();

    let output = output_until(&mut events, "done.").await;

    let mut expected: String = (1..=6_000).map(|n| format!("{n}\r\n")).collect();
    expected.push_str("done.");
    assert!(!contains(&output, RESET), "the terminal was reset");
    assert_eq!(output.len(), expected.len());
    assert!(
        output == expected.as_bytes(),
        "output differs from the sequence"
    );
}

#[tokio::test]
async fn a_pane_that_tmux_paused_is_continued_and_shown_again() {
    let Some(server) = Server::start() else {
        return;
    };
    let go = server.path("go");
    let script = format!(
        "echo first; while [ ! -e '{}' ]; do sleep 0.05; done; echo second; printf 'third.'; \
         exec sleep 600",
        go.display()
    );
    let (_tmux, mut events) = Tmux::spawn(server.sh("paused", &script), SIZE).unwrap();
    let mut output = output_until(&mut events, "first\r\n").await;
    assert!(!contains(&output, RESET));

    // From here on tmux sends this client nothing of the pane, and what it
    // had kept for it is gone. The consumer has taken everything, so the
    // pane is continued at once.
    server.pause("paused");
    std::fs::write(&go, "").unwrap();
    let after = output_until(&mut events, "third.").await;

    // The consumer's terminal was emptied and filled again from tmux's, so
    // that it shows what the pane shows whatever was lost in between.
    assert!(contains(&after, RESET), "the terminal was not reset");
    output.extend_from_slice(&after);
    let mut terminal = Terminal::new(80, 24, SCROLLBACK);
    terminal.feed(&output);
    assert_eq!(terminal.all_text().trim_end(), "first\nsecond\nthird.");
    let cursor = terminal.cursor();
    assert_eq!((cursor.line, cursor.column), (2, 6));
}

#[tokio::test]
async fn a_flood_that_nobody_reads_stays_bounded_and_ends_with_the_right_picture() {
    // Lines the flood may write while nobody reads: about 40 MB.
    const LINES: u64 = 600_000;
    // Every line has at least a digit, a space, the zeros and CR LF.
    const LINE: u64 = FLOOD_ZEROS as u64 + 4;
    // What may arrive of all that. The queue to the consumer holds 64
    // pieces of at most 64 KiB, with one more in hand that is 4.2 MB; the
    // history tmux keeps, 10,000 rows of 70 bytes, is 0.7 MB each time the
    // pane is rebuilt.
    const ARRIVES: u64 = 8 * 1024 * 1024;
    let Some(server) = Server::start() else {
        return;
    };
    let command = server.sh("flood", &flood(&server));
    let (_tmux, mut events) = Tmux::spawn(command, SIZE).unwrap();
    // The consumer's terminal gets everything the consumer takes, from the
    // first byte on: the start of the flood comes along with the first line.
    let mut terminal = Terminal::new(80, 24, SCROLLBACK);
    terminal.feed(&output_until(&mut events, "pid:").await);
    // From here on nobody reads.
    let stood_still = Instant::now();

    // tmux gives up on a client that is behind by the clock, so time has
    // to pass here: three seconds at least, and until the flood has written
    // far more than may arrive or tmux has brought it to a halt.
    flood_without_a_reader(&server, LINES).await;
    sleep(Duration::from_secs(3).saturating_sub(stood_still.elapsed())).await;
    std::fs::write(server.path("stop"), "").unwrap();

    // The consumer reads again. At the end its terminal shows the end of
    // the flood, with the cursor behind the last word.
    let mut arrived = 0;
    let mut resets = 0;
    let deadline = Instant::now() + FLOOD_PATIENCE;
    loop {
        let last = terminal.row_text(23);
        let cursor = terminal.cursor();
        if last.starts_with("over ") && (cursor.line, cursor.column) == (23, last.len() + 1) {
            break;
        }
        match timeout_at(deadline, mimir_core::pty::recv_plain(&mut events)).await {
            Ok(Some(PtyEvent::Output(bytes))) => {
                arrived += bytes.len() as u64;
                resets += usize::from(contains(&bytes, RESET));
                terminal.feed(&bytes);
            }
            other => {
                panic!("waiting for the end of the flood, got {other:?}; the last row is {last:?}")
            }
        }
    }

    let shown = terminal.all_text();
    let mut rows: Vec<&str> = shown.lines().collect();
    let last = rows.pop().expect("the last row");
    let total: u64 = last
        .trim_start_matches("over ")
        .trim_end_matches('>')
        .parse()
        .expect("the number of lines of the flood");
    // A flood that tmux brought to a halt early is still there from its
    // first line on, behind the line the script began with.
    if rows.first().is_some_and(|row| row.starts_with("pid:")) {
        rows.remove(0);
    }

    // Whatever tmux did with the flood, what waited for the consumer and
    // what arrived is bounded. If more was written than that, the rest was
    // dropped, and the terminal was emptied before it was filled again.
    assert!(
        arrived <= ARRIVES,
        "{arrived} bytes arrived of at least {} that were written",
        total * LINE
    );
    if total * LINE > ARRIVES {
        assert!(resets >= 1, "the terminal was never reset");
    }

    // What the terminal holds is the end of the flood, row by row, with
    // nothing left over from before and nothing missing in between: all of
    // a flood that fits into the scrollback, most of the scrollback else.
    assert!(
        rows.len() as u64 <= total,
        "{} rows are there of a flood of {total} lines ({resets} resets)",
        rows.len()
    );
    let first = total - rows.len() as u64;
    let zeros = "0".repeat(FLOOD_ZEROS);
    for (offset, row) in rows.iter().enumerate() {
        let number = first + offset as u64;
        assert!(
            *row == format!("{number} {zeros}"),
            "row {offset} of {} should be line {number} of the flood but is {row:?} \
             ({resets} resets)",
            rows.len()
        );
    }
    assert!(
        rows.len() as u64 >= total.min(8_000),
        "only {} rows are there of a flood of {total} lines ({resets} resets)",
        rows.len()
    );
}

#[tokio::test]
async fn a_session_whose_output_nobody_reads_can_still_be_killed() {
    let Some(server) = Server::start() else {
        return;
    };
    let command = server.sh("unread", &flood(&server));
    let (tmux, mut events) = Tmux::spawn(command, SIZE).unwrap();
    let pid = pid_in(&output_until(&mut events, ".").await);
    // From here on nobody reads. Three times what the queue to the consumer
    // holds is enough to be sure that it is full, unless tmux has brought
    // the flood to a halt before.
    flood_without_a_reader(&server, 200_000).await;

    tmux.kill();

    let mut held = 0;
    let exit = loop {
        match timeout(PATIENCE, mimir_core::pty::recv_plain(&mut events)).await {
            Ok(Some(PtyEvent::Output(bytes))) => held += bytes.len(),
            Ok(Some(PtyEvent::Exited(exit))) => break exit,
            other => panic!("waiting for the end of the session, got {other:?}"),
        }
    };
    assert_eq!(exit, Exit::Unknown);
    assert!(
        held <= 8 * 1024 * 1024,
        "{held} bytes were waiting for a consumer that did not read"
    );
    assert!(!server.has_session("unread"));
    wait_until("the end of the flooding program", || !process_exists(pid)).await;
}

#[tokio::test]
async fn a_paste_has_the_marks_for_a_program_that_asked_for_them() {
    let Some(server) = Server::start() else {
        return;
    };
    let pasted = "first line\rsecond line";
    let expected = [PASTE_START, pasted.as_bytes(), PASTE_END].concat();
    let file = server.path("received");
    let script = reader(&file, expected.len(), true);
    let (tmux, mut events) = Tmux::spawn(server.sh("marked", &script), SIZE).unwrap();
    output_until(&mut events, "ready").await;

    tmux.paste(pasted.as_bytes().to_vec()).unwrap();

    let received = read_by_program(&mut events, &file).await;
    assert_eq!(text(&received), text(&expected));
    wait_until("the buffer to be gone", || buffers(&server).is_empty()).await;
}

#[tokio::test]
async fn a_paste_has_no_marks_for_a_program_that_did_not_ask() {
    let Some(server) = Server::start() else {
        return;
    };
    let pasted = "first line\rsecond line";
    let file = server.path("received");
    let script = reader(&file, pasted.len(), false);
    let (tmux, mut events) = Tmux::spawn(server.sh("plain", &script), SIZE).unwrap();
    output_until(&mut events, "ready").await;

    tmux.paste(pasted.as_bytes().to_vec()).unwrap();

    let received = read_by_program(&mut events, &file).await;
    assert_eq!(text(&received), pasted);
    wait_until("the buffer to be gone", || buffers(&server).is_empty()).await;
}

#[tokio::test]
async fn a_paste_still_has_the_marks_after_coming_back_to_the_session() {
    let Some(server) = Server::start() else {
        return;
    };
    let pasted = "pasted after coming back";
    let expected = [PASTE_START, pasted.as_bytes(), PASTE_END].concat();
    let file = server.path("received");
    let command = server.sh("back", &reader(&file, expected.len(), true));
    let (tmux, mut events) = Tmux::spawn(command.clone(), SIZE).unwrap();
    output_until(&mut events, "ready").await;
    tmux.detach();
    run_to_end(&mut events).await;

    // This client never saw the program ask for the marks. tmux did.
    let (tmux, mut events) = Tmux::spawn(command, SIZE).unwrap();
    tmux.paste(pasted.as_bytes().to_vec()).unwrap();

    let received = read_by_program(&mut events, &file).await;
    assert_eq!(text(&received), text(&expected));
}

#[tokio::test]
async fn a_paste_still_has_the_marks_after_tmux_paused_the_pane() {
    let Some(server) = Server::start() else {
        return;
    };
    let pasted = "pasted after a pause";
    let expected = [PASTE_START, pasted.as_bytes(), PASTE_END].concat();
    let file = server.path("received");
    let script = reader(&file, expected.len(), true);
    let (tmux, mut events) = Tmux::spawn(server.sh("rebuilt", &script), SIZE).unwrap();
    output_until(&mut events, "ready").await;

    // The consumer's terminal is emptied and filled again, and with that
    // it forgets what the program asked for.
    server.pause("rebuilt");
    tmux.paste(pasted.as_bytes().to_vec()).unwrap();

    let received = read_by_program(&mut events, &file).await;
    assert_eq!(text(&received), text(&expected));
}

#[tokio::test]
async fn text_that_tmux_could_read_as_something_else_is_pasted_byte_for_byte() {
    let Some(server) = Server::start() else {
        return;
    };
    // Flags, quotes, the end of a command, a comment, a format, a variable,
    // a home directory, a condition, braces, an assignment, escapes.
    let texts = [
        "-a",
        "--",
        "-",
        "'",
        "''",
        "\\",
        "\\'",
        "'\\''",
        "a'b\\'c",
        ";",
        "a;",
        "; b",
        "#",
        "#{pane_id}",
        "$HOME",
        "~",
        "~root",
        "%if",
        "%0",
        "{",
        "}",
        "\"",
        "A=B",
        " leading and trailing ",
        "tab\there",
        "line one\rline two",
        "ünïcödé ✓ 日本語",
        "\\e\\r\\n\\t\\033",
    ];
    let expected = texts.concat();
    let file = server.path("received");
    let script = reader(&file, expected.len(), false);
    let (tmux, mut events) = Tmux::spawn(server.sh("hostile", &script), SIZE).unwrap();
    output_until(&mut events, "ready").await;

    for pasted in texts {
        tmux.paste(pasted.as_bytes().to_vec()).unwrap();
    }

    let received = read_by_program(&mut events, &file).await;
    assert_eq!(text(&received), expected);
    wait_until("the buffer to be gone", || buffers(&server).is_empty()).await;
}

#[tokio::test]
async fn a_paste_keeps_its_place_between_the_keys_before_and_after_it() {
    let Some(server) = Server::start() else {
        return;
    };
    let expected = [
        &b"<"[..],
        PASTE_START,
        &b"pasted"[..],
        PASTE_END,
        &b">\r"[..],
    ]
    .concat();
    let file = server.path("received");
    let script = reader(&file, expected.len(), true);
    let (tmux, mut events) = Tmux::spawn(server.sh("order", &script), SIZE).unwrap();
    output_until(&mut events, "ready").await;

    tmux.try_write(b"<".to_vec()).unwrap();
    tmux.paste(b"pasted".to_vec()).unwrap();
    tmux.try_write(b">\r".to_vec()).unwrap();

    let received = read_by_program(&mut events, &file).await;
    assert_eq!(text(&received), text(&expected));
}

#[tokio::test]
async fn a_large_paste_arrives_whole_and_as_one() {
    let Some(server) = Server::start() else {
        return;
    };
    // A megabyte, with what the quoting has to take care of in every line.
    let mut pasted = String::new();
    let mut line = 0;
    while pasted.len() < 1024 * 1024 {
        let tail = "x".repeat(line % 50);
        pasted.push_str(&format!(
            "{line:06} it's a \"paste\"; \\ # $ ~ ünï ✓ 日本語 {tail}\r"
        ));
        line += 1;
    }
    let expected = [PASTE_START, pasted.as_bytes(), PASTE_END].concat();
    let file = server.path("received");
    let script = reader(&file, expected.len(), true);
    let (tmux, mut events) = Tmux::spawn(server.sh("large", &script), SIZE).unwrap();
    output_until(&mut events, "ready").await;

    tmux.paste(pasted.into_bytes()).unwrap();

    let received = read_by_program(&mut events, &file).await;
    assert_eq!(received.len(), expected.len());
    assert!(
        received == expected,
        "the program got other text than was pasted"
    );
    wait_until("the buffer to be gone", || buffers(&server).is_empty()).await;
}

#[tokio::test]
async fn an_empty_paste_sends_nothing() {
    let Some(server) = Server::start() else {
        return;
    };
    let file = server.path("received");
    let script = reader(&file, 1, true);
    let (tmux, mut events) = Tmux::spawn(server.sh("empty", &script), SIZE).unwrap();
    output_until(&mut events, "ready").await;

    tmux.paste(Vec::new()).unwrap();
    tmux.try_write(b"x".to_vec()).unwrap();

    // The key is the first and only byte the program gets: no marks.
    let received = read_by_program(&mut events, &file).await;
    assert_eq!(text(&received), "x");
    assert!(buffers(&server).is_empty());
}

#[tokio::test]
async fn text_that_is_not_clean_is_refused_and_nothing_of_it_is_sent() {
    let Some(server) = Server::start() else {
        return;
    };
    let file = server.path("received");
    let script = reader(&file, 1, true);
    let (tmux, mut events) = Tmux::spawn(server.sh("unclean", &script), SIZE).unwrap();
    output_until(&mut events, "ready").await;

    // A line feed would end the command the text travels in, an escape
    // could close the marks from inside, a NUL ends a text for tmux.
    let unclean: [&[u8]; 4] = [b"one\ntwo", b"\x1b[201~out", b"nul\0", b"\xff"];
    for pasted in unclean {
        assert!(
            matches!(tmux.paste(pasted.to_vec()), Err(PasteError::Refused(_))),
            "{:?} was taken",
            text(pasted)
        );
    }
    tmux.try_write(b"x".to_vec()).unwrap();

    let received = read_by_program(&mut events, &file).await;
    assert_eq!(text(&received), "x");
    assert!(buffers(&server).is_empty());
}

#[tokio::test]
async fn what_another_paste_left_in_the_buffer_is_not_pasted_along() {
    let Some(server) = Server::start() else {
        return;
    };
    let file = server.path("received");
    let script = reader(&file, 3, false);
    let (tmux, mut events) = Tmux::spawn(server.sh("leftover", &script), SIZE).unwrap();
    output_until(&mut events, "ready").await;
    // What a client leaves behind that went away in the middle of a paste:
    // a buffer under the name the client of this session uses.
    server.tmux(&["set-buffer", "-b", "mimir-leftover", "left over"]);
    assert_eq!(buffers(&server).trim(), "mimir-leftover");

    tmux.paste(b"new".to_vec()).unwrap();

    let received = read_by_program(&mut events, &file).await;
    assert_eq!(text(&received), "new");
    wait_until("the buffer to be gone", || buffers(&server).is_empty()).await;
}
