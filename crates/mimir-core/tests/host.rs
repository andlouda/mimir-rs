//! The one interface through which the core starts programs and asks about
//! the machine they run on, and its implementation for this machine. tmux
//! is a real one on a socket of its own in a temporary directory; without
//! tmux installed the tests that need it say so and do nothing.

use std::io::{Seek, SeekFrom, Write};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use mimir_core::host::{
    Answer, Capabilities, FileInfo, HomePath, Host, HostError, LocalHost, Session, SessionSpec,
    MAX_FILE_END_BYTES, MAX_LISTING_BYTES,
};
use mimir_core::pty::{PtyEvent, PtySize};
use mimir_core::{Core, CoreOptions, TmuxServer, TmuxSocket};
use mimir_proto::{ErrorCode, GitAt, GitHead, Request, Response};
use tokio::time::timeout;

const PATIENCE: Duration = Duration::from_secs(20);
const SIZE: PtySize = PtySize {
    columns: 80,
    rows: 24,
};
/// Ends a script and everything it started after ten minutes, in case a
/// test run is interrupted and cannot end its tmux server.
const WATCHDOG: &str = "(sleep 600; kill -HUP 0) >/dev/null 2>&1 & ";

/// A directory with the socket of a tmux server for one test, ended with
/// the test.
struct Place {
    directory: tempfile::TempDir,
}

impl Place {
    fn new() -> Self {
        Self {
            directory: tempfile::tempdir().expect("a temporary directory"),
        }
    }

    fn socket(&self) -> PathBuf {
        self.directory.path().join("tmux.socket")
    }

    fn host(&self) -> LocalHost {
        LocalHost::new(
            "/bin/sh".into(),
            TmuxServer {
                socket: TmuxSocket::Path(self.socket()),
                ..TmuxServer::default()
            },
            Vec::new(),
        )
    }

    fn host_without_tmux(&self) -> LocalHost {
        LocalHost::new(
            "/bin/sh".into(),
            TmuxServer {
                program: "/nonexistent/mimir-test-tmux".into(),
                socket: TmuxSocket::Path(self.socket()),
            },
            Vec::new(),
        )
    }

    /// The home directory of a made-up user, below the directory of the
    /// test. Nothing of the real user's is ever looked at.
    fn home(&self) -> PathBuf {
        let home = self.directory.path().join("home");
        std::fs::create_dir_all(&home).expect("a home directory");
        home
    }

    /// This machine, told where that home directory is.
    fn host_with_home(&self) -> LocalHost {
        self.host().home(self.home())
    }

    /// The directory of a made-up project below the home, named the way a
    /// coding agent names it (the name starts with a dash), and the path
    /// to it as the host is asked for it.
    fn project(&self) -> (PathBuf, HomePath) {
        let directory = self.home().join(".claude/projects/-srv-work");
        std::fs::create_dir_all(&directory).expect("the directory of a project");
        let path = HomePath::new([".claude", "projects", "-srv-work"]).expect("plain names");
        (directory, path)
    }
}

/// The path of a file in the made-up project.
fn in_project(name: &str) -> HomePath {
    HomePath::new([".claude", "projects", "-srv-work", name]).expect("plain names")
}

/// Writes a file that was last changed `modified_s` seconds after the Unix
/// epoch.
fn write_at(file: &Path, content: &[u8], modified_s: u64) {
    std::fs::write(file, content).unwrap();
    let handle = std::fs::OpenOptions::new().write(true).open(file).unwrap();
    handle
        .set_modified(UNIX_EPOCH + Duration::from_secs(modified_s))
        .unwrap();
}

/// Makes a pipe nobody writes into: whoever opens it to read waits.
fn make_pipe(path: &Path) {
    let made = std::process::Command::new("mkfifo")
        .arg(path)
        .status()
        .expect("mkfifo runs");
    assert!(made.success());
}

/// A program of the test that does nothing for a while. It is ended with
/// the test, by the handle the test has of it and by nothing else.
struct Idle(std::process::Child);

impl Idle {
    fn start_in(directory: &Path) -> Self {
        let child = std::process::Command::new("sleep")
            .arg("600")
            .current_dir(directory)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("sleep starts");
        Self(child)
    }

    fn number(&self) -> u32 {
        self.0.id()
    }

    /// Ends the program and waits until the system has forgotten it.
    fn end(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Drop for Idle {
    fn drop(&mut self) {
        self.end();
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::process::Command::new("tmux")
            .arg("-S")
            .arg(self.socket())
            .args(["-f", "/dev/null", "kill-server"])
            .output();
    }
}

fn tmux_is_installed() -> bool {
    let installed = std::process::Command::new("tmux")
        .arg("-V")
        .output()
        .is_ok();
    if !installed {
        eprintln!("skipped: tmux is not installed");
    }
    installed
}

fn script(session: Option<&str>, script: &str) -> SessionSpec {
    SessionSpec {
        session: session.map(str::to_owned),
        command: Some(vec![
            "/bin/sh".into(),
            "-c".into(),
            format!("{WATCHDOG}{script}"),
        ]),
        directory: None,
        size: SIZE,
        scrollback: 1000,
        isolated: false,
    }
}

/// Reads output until it contains `needle`.
async fn output_until(events: &mut tokio::sync::mpsc::Receiver<PtyEvent>, needle: &str) -> String {
    let mut output = Vec::new();
    loop {
        match timeout(PATIENCE, mimir_core::pty::recv_plain(events)).await {
            Ok(Some(PtyEvent::Output(bytes))) => {
                output.extend_from_slice(&bytes);
                let text = String::from_utf8_lossy(&output).into_owned();
                if text.contains(needle) {
                    return text;
                }
            }
            other => panic!(
                "waiting for {needle:?}, got {other:?} after {:?}",
                String::from_utf8_lossy(&output)
            ),
        }
    }
}

#[tokio::test]
async fn this_machine_has_a_name_and_says_what_it_can_do() {
    let place = Place::new();

    let name = place.host().name();
    let without = place.host_without_tmux().capabilities().await;

    assert!(!name.trim().is_empty());
    assert!(!name.contains('\n'));
    // Without tmux nothing can be taken up again. What is not built yet is
    // not claimed either. Hooks are: a pane on this machine gets its mark
    // and the socket for hooks (whether the core serves one is the core's
    // to say, `Request::Host`).
    assert!(!without.resume);
    assert!(without.hooks);
    assert!(!without.read_files && !without.upload && !without.run);
    // What runs on this machine can always be asked. Files are read below
    // the home directory of the user and nowhere else: a host that was
    // not told where that is reads none.
    assert!(without.processes);
    let with_home = place.host_with_home().capabilities().await;
    assert!(with_home.read_files && with_home.processes);
    if tmux_is_installed() {
        assert!(place.host().capabilities().await.resume);
    }
}

#[test]
fn a_path_below_the_home_is_made_of_plain_names_and_of_nothing_else() {
    let path = HomePath::new([".claude", "projects", "-srv-work", "0b1c.jsonl"])
        .expect("plain names, one below the other");
    assert_eq!(
        path.names(),
        [".claude", "projects", "-srv-work", "0b1c.jsonl"]
    );

    // A name may start with a dot or a dash: the directories of a coding
    // agent do. Whoever hands a name to a program keeps it from being read
    // as an option; the name itself is not refused for it.
    for plain in [".hidden", "-dash", "a_b", "A.b-c_9", "...", "0"] {
        assert!(HomePath::new([plain]).is_some(), "{plain:?}");
    }

    // What could lead out of the home directory, or mean something to a
    // shell, is no name: nothing, the directory itself, the one above, a
    // slash, a blank, a dollar sign, a quote, a line break, a letter that
    // is not ASCII.
    for not_plain in [
        "", ".", "..", "a/b", "/a", "a/", "a b", " ", "$HOME", "a'b", "a\"b", "a\nb", "a\rb", "é",
        "a*", "~", "a\\b", "a\0b", "a;b", "`a`", "a\tb",
    ] {
        assert!(HomePath::new([not_plain]).is_none(), "{not_plain:?}");
        // One such name spoils the path, wherever it stands in it.
        assert!(
            HomePath::new(["above", not_plain, "below"]).is_none(),
            "{not_plain:?}"
        );
    }

    // No name at all is no path.
    assert!(HomePath::new(Vec::<String>::new()).is_none());
    // A name has a longest length, and a path a largest number of names.
    let longest = "x".repeat(HomePath::MAX_NAME_BYTES);
    assert!(HomePath::new([longest.clone()]).is_some());
    assert!(HomePath::new([format!("{longest}x")]).is_none());
    assert!(HomePath::new(vec!["n"; HomePath::MAX_NAMES]).is_some());
    assert!(HomePath::new(vec!["n"; HomePath::MAX_NAMES + 1]).is_none());
}

#[tokio::test]
async fn the_regular_files_of_a_directory_below_the_home_are_listed_with_size_and_time() {
    let place = Place::new();
    let host = place.host_with_home();
    let (directory, path) = place.project();
    write_at(&directory.join("one.jsonl"), b"12345", 1_700_000_000);
    write_at(&directory.join("two.jsonl"), b"", 1_700_000_060);
    // A name may start with a dot or a dash.
    write_at(&directory.join(".hidden"), b"x", 1_700_000_120);
    write_at(&directory.join("-dash"), b"xy", 1_700_000_180);
    // What is no regular file is not listed, whatever it is called: not a
    // directory, not a link to a file that is listed, not a pipe.
    std::fs::create_dir(directory.join("directory.jsonl")).unwrap();
    symlink(directory.join("one.jsonl"), directory.join("link.jsonl")).unwrap();
    make_pipe(&directory.join("pipe.jsonl"));
    // Nor is a file whose name is not plain: nobody could ask for it, and
    // a name is data that goes on to whoever shows it.
    for name in [
        "not plain.jsonl",
        "it's.jsonl",
        "line\nbreak.jsonl",
        "é.jsonl",
    ] {
        std::fs::write(directory.join(name), b"x").unwrap();
    }

    let mut files = timeout(PATIENCE, host.list_files(&path))
        .await
        .expect("a pipe keeps nobody waiting")
        .unwrap();
    files.sort_by(|one, other| one.name.cmp(&other.name));

    let file = |name: &str, modified_s: u64, size: u64| FileInfo {
        name: name.to_owned(),
        modified_ms: modified_s * 1000,
        size,
    };
    assert_eq!(
        files,
        [
            file("-dash", 1_700_000_180, 2),
            file(".hidden", 1_700_000_120, 1),
            file("one.jsonl", 1_700_000_000, 5),
            file("two.jsonl", 1_700_000_060, 0),
        ]
    );
}

#[tokio::test]
async fn a_directory_that_is_not_there_lists_nothing_and_a_link_leads_nowhere() {
    let place = Place::new();
    let host = place.host_with_home();
    let home = place.home();
    // A place outside the home, with a file that is nobody's to read
    // through Mimir, and a link below the home that leads there. For the
    // system the file is below the home now.
    let outside = place.directory.path().join("outside");
    std::fs::create_dir_all(outside.join("projects")).unwrap();
    std::fs::write(outside.join("projects/secret.jsonl"), b"not for a panel").unwrap();
    symlink(&outside, home.join("linked")).unwrap();
    assert!(home.join("linked/projects/secret.jsonl").is_file());
    std::fs::write(home.join("file"), b"x").unwrap();
    let at = |names: &[&str]| HomePath::new(names.iter().copied()).expect("plain names");

    let nowhere: [&[&str]; 6] = [
        &["no-such-directory"],
        &["no", "such", "directory"],
        // A link in the middle of the path, and a link at its end.
        &["linked", "projects"],
        &["linked"],
        // A file is no directory, and nothing is below it.
        &["file"],
        &["file", "below"],
    ];
    for names in nowhere {
        let listed = host.list_files(&at(names)).await.unwrap();
        assert!(listed.is_empty(), "{names:?}: {listed:?}");
    }
    // The file behind the link is not read either.
    let unread: [&[&str]; 2] = [&["linked", "projects", "secret.jsonl"], &["file", "below"]];
    for names in unread {
        let read = host.read_file_end(&at(names), 100).await.unwrap();
        assert_eq!(read, None, "{names:?}");
    }
}

#[tokio::test]
async fn the_end_of_a_file_below_the_home_is_read_and_all_of_a_short_file() {
    let place = Place::new();
    let host = place.host_with_home();
    let (directory, _) = place.project();
    // Not text: what is in a file is bytes to the host.
    let content: Vec<u8> = (0..10_000u32).map(|n| (n * 31 % 251) as u8).collect();
    std::fs::write(directory.join("session.jsonl"), &content).unwrap();
    let file = in_project("session.jsonl");

    let end = host.read_file_end(&file, 100).await.unwrap();
    let all = host.read_file_end(&file, 10_000).await.unwrap();
    let more = host.read_file_end(&file, 1 << 20).await.unwrap();
    let nothing = host.read_file_end(&file, 0).await.unwrap();

    assert_eq!(end.as_deref(), Some(&content[9_900..]));
    assert_eq!(all.as_deref(), Some(&content[..]));
    assert_eq!(more.as_deref(), Some(&content[..]));
    // Nothing of a file that is there is not the same as no file.
    assert_eq!(nothing.as_deref(), Some(&b""[..]));
}

#[tokio::test]
async fn only_a_regular_file_is_read_not_a_link_a_directory_a_pipe_or_nothing() {
    let place = Place::new();
    let host = place.host_with_home();
    let (directory, _) = place.project();
    std::fs::write(directory.join("session.jsonl"), b"what an agent said").unwrap();
    symlink(
        directory.join("session.jsonl"),
        directory.join("link.jsonl"),
    )
    .unwrap();
    std::fs::create_dir(directory.join("directory.jsonl")).unwrap();
    make_pipe(&directory.join("pipe.jsonl"));

    for name in [
        "link.jsonl",
        "directory.jsonl",
        "pipe.jsonl",
        "missing.jsonl",
    ] {
        // Opening a pipe would wait for someone to write into it: it is
        // looked at and not opened.
        let read = timeout(PATIENCE, host.read_file_end(&in_project(name), 100))
            .await
            .unwrap_or_else(|_| panic!("{name} kept the reader waiting"))
            .unwrap();
        assert_eq!(read, None, "{name}");
    }
    // The file the link leads to is read under its own name.
    let read = host
        .read_file_end(&in_project("session.jsonl"), 100)
        .await
        .unwrap();
    assert_eq!(read.as_deref(), Some(&b"what an agent said"[..]));
}

#[tokio::test]
async fn no_more_than_the_most_is_read_of_a_file_however_much_is_asked_for() {
    // Below the target directory and not below `/tmp`: the file is longer
    // than 16 MiB, and on the development machine `/tmp` is an SD card.
    let base = Path::new(env!("CARGO_TARGET_TMPDIR"));
    std::fs::create_dir_all(base).unwrap();
    let home = tempfile::tempdir_in(base).unwrap();
    let place = Place::new();
    let host = place.host().home(home.path().to_owned());
    // A little longer than the most, and not written out: all of it is a
    // hole in the file but its last bytes.
    let end = b"the end\n";
    let mut file = std::fs::File::create(home.path().join("long.jsonl")).unwrap();
    file.set_len(MAX_FILE_END_BYTES + 4096 - end.len() as u64)
        .unwrap();
    file.seek(SeekFrom::End(0)).unwrap();
    file.write_all(end).unwrap();
    drop(file);
    let long = HomePath::new(["long.jsonl"]).unwrap();

    let read = host
        .read_file_end(&long, u64::MAX)
        .await
        .unwrap()
        .expect("the file is there");

    assert_eq!(read.len() as u64, MAX_FILE_END_BYTES);
    assert!(read.ends_with(end));
}

#[tokio::test]
async fn without_a_home_directory_no_file_is_listed_or_read() {
    let place = Place::new();
    // The files are there; the host was not told where the home is.
    let (directory, path) = place.project();
    std::fs::write(directory.join("session.jsonl"), b"x").unwrap();
    let host = place.host();

    let listed = host.list_files(&path).await;
    let read = host.read_file_end(&in_project("session.jsonl"), 100).await;

    assert!(
        matches!(listed, Err(HostError::NotSupported(_))),
        "{listed:?}"
    );
    assert!(matches!(read, Err(HostError::NotSupported(_))), "{read:?}");
    assert!(!host.capabilities().await.read_files);
}

#[tokio::test]
async fn the_process_listing_holds_a_program_of_this_test_with_its_parent() {
    let place = Place::new();
    let host = place.host();
    let idle = Idle::start_in(place.directory.path());
    let number = idle.number().to_string();

    let listing = timeout(PATIENCE, host.processes())
        .await
        .expect("ps answers in time")
        .unwrap();

    // The listing is never printed here: it holds the command lines of
    // everything that runs on the machine of whoever runs the tests.
    assert!(listing.len() <= MAX_LISTING_BYTES);
    let line = listing
        .lines()
        .find(|line| line.split_whitespace().next() == Some(number.as_str()))
        .expect("the program of the test is in the listing");
    let words: Vec<&str> = line.split_whitespace().collect();
    // Number, parent, command line: the parent is this test.
    assert_eq!(words[1], std::process::id().to_string());
    assert_eq!(&words[2..], ["sleep", "600"]);
    // There is no head line: the first line is a process too.
    let first = listing.lines().next().unwrap_or_default();
    assert!(
        first
            .split_whitespace()
            .take(2)
            .all(|word| word.parse::<u32>().is_ok()),
        "the first line does not start with two numbers"
    );
}

#[tokio::test]
async fn where_a_process_works_is_told_while_it_runs_and_not_after() {
    let place = Place::new();
    let host = place.host();
    // The directory as the system names it: a temporary directory may be
    // reached through a link.
    let directory = place.directory.path().canonicalize().unwrap();
    let here = std::env::current_dir().unwrap();
    let mut idle = Idle::start_in(&directory);
    let number = idle.number();

    let own = host.working_directory(std::process::id()).await.unwrap();
    let of_the_program = host.working_directory(number).await.unwrap();
    idle.end();
    let gone = host.working_directory(number).await.unwrap();
    // A number no process has.
    let never = host.working_directory(u32::MAX).await.unwrap();

    assert_eq!(own.as_deref(), here.to_str());
    assert_eq!(of_the_program.as_deref(), directory.to_str());
    assert_eq!(gone, None);
    assert_eq!(never, None);
}

/// The number a script printed as `process <number> here`, whatever a
/// terminal wrote before it.
fn printed_process(output: &str) -> u32 {
    output
        .split("process ")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|number| number.parse().ok())
        .unwrap_or_else(|| panic!("no process number in {output:?}"))
}

#[tokio::test]
async fn the_first_process_of_a_session_is_the_program_in_its_pane() {
    if !tmux_is_installed() {
        return;
    }
    let place = Place::new();
    let host = place.host();
    // Before the server of the test runs there is no session to ask about.
    assert_eq!(host.first_process("pane-7").await.unwrap(), None);
    let mut session = host
        .open(script(
            Some("pane-7"),
            "printf 'process %s here' $$; sleep 600",
        ))
        .unwrap();
    let process = printed_process(&output_until(&mut session.events, " here").await);

    let first = host.first_process("pane-7").await.unwrap();
    let missing = host.first_process("pane-8").await.unwrap();
    // This session and no other whose name starts like it.
    let shorter = host.first_process("pane").await.unwrap();

    assert_eq!(first, Some(process));
    assert_eq!(missing, None);
    assert_eq!(shorter, None);
    // The program is tmux's, not the core's: the session itself has no
    // number to give, the host is asked.
    assert_eq!(session.process_id(), None);
    // The name goes into a tmux target: only a plain one may.
    for name in ["", "a b", "a:b", "a.b", "=x", "-x", "x\n", "$1"] {
        assert!(
            matches!(host.first_process(name).await, Err(HostError::Invalid(_))),
            "{name:?}"
        );
    }
    session.end();
}

#[tokio::test]
async fn a_host_without_tmux_has_no_first_process_of_any_session() {
    let place = Place::new();
    let host = place.host_without_tmux();

    // No tmux, no server, no session: nothing to find, and nothing failed.
    assert_eq!(host.first_process("pane-1").await.unwrap(), None);
}

#[tokio::test]
async fn a_program_in_a_terminal_of_its_own_has_the_number_the_system_gave_it() {
    let place = Place::new();
    let host = place.host_without_tmux();

    let mut session = host
        .open(script(None, "printf 'process %s here' $$; sleep 600"))
        .expect("a plain program needs no tmux");
    let process = printed_process(&output_until(&mut session.events, " here").await);

    assert_eq!(session.process_id(), Some(process));
    session.end();
}

#[tokio::test]
async fn a_program_without_a_session_runs_and_ends_with_its_pane() {
    let place = Place::new();
    let host = place.host_without_tmux();

    let mut session = host
        .open(script(None, "printf 'process %s here' $$; sleep 600"))
        .expect("a plain program needs no tmux");

    let output = output_until(&mut session.events, " here").await;
    let process: u32 = output
        .split_whitespace()
        .nth(1)
        .and_then(|number| number.parse().ok())
        .unwrap_or_else(|| panic!("no process number in {output:?}"));
    let running = std::path::PathBuf::from(format!("/proc/{process}"));
    assert!(running.exists());

    session.end();

    let gone = async {
        while running.exists() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    timeout(PATIENCE, gone)
        .await
        .expect("the program ends with its pane");
    assert_eq!(host.sessions().await, Vec::<String>::new());
}

#[tokio::test]
async fn a_session_outlives_its_pane_is_listed_and_can_be_ended_without_one() {
    if !tmux_is_installed() {
        return;
    }
    let place = Place::new();
    let host = place.host();
    let mut session = host
        .open(script(Some("pane-4"), "printf 'in a session'; sleep 600"))
        .unwrap();
    output_until(&mut session.events, "in a session").await;

    // The pane goes, the program stays.
    session.leave();
    let listed = async {
        loop {
            let sessions = host.sessions().await;
            if sessions == ["pane-4"] {
                return sessions;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    assert_eq!(timeout(PATIENCE, listed).await.unwrap(), ["pane-4"]);

    // A session nobody shows can still be ended, by its name.
    host.end_session("pane-4").await.unwrap();
    assert_eq!(host.sessions().await, Vec::<String>::new());
    // Ending what is not there is no failure: it is gone either way.
    host.end_session("pane-4").await.unwrap();
}

/// How often a pane is opened while the session of another is ended.
const GATE_ROUNDS: u64 = 80;

/// Reads output until it contains `needle`, or says what came instead.
async fn shows(
    events: &mut tokio::sync::mpsc::Receiver<PtyEvent>,
    needle: &str,
) -> Result<(), String> {
    let mut output = Vec::new();
    loop {
        match timeout(PATIENCE, mimir_core::pty::recv_plain(events)).await {
            Ok(Some(PtyEvent::Output(bytes))) => {
                output.extend_from_slice(&bytes);
                if String::from_utf8_lossy(&output).contains(needle) {
                    return Ok(());
                }
            }
            other => {
                let output = String::from_utf8_lossy(&output);
                return Err(format!("{other:?} after {output:?}"));
            }
        }
    }
}

/// Waits for the end of a session's events.
async fn ends(events: &mut tokio::sync::mpsc::Receiver<PtyEvent>) -> bool {
    loop {
        match timeout(PATIENCE, mimir_core::pty::recv_plain(events)).await {
            Ok(Some(PtyEvent::Output(_))) => {}
            Ok(Some(PtyEvent::Exited(_))) => return true,
            _ => return false,
        }
    }
}

/// tmux 3.3a crashes, and every session of its server ends with it, when
/// a session is ended while a control client is still signing on (measured
/// on 23 December 2026 with plain tmux: about one start in ten). Every pane
/// with tmux is such a client. So the session of one pane is ended through
/// the host here while another pane opens, over and over, with the end
/// sent at moments around the one the new client starts (after the
/// `SETTLE` of its turn); the session `keep` must outlive all of it.
/// Without the gate in `LocalHost::end_session` the server is expected to
/// be lost within these rounds.
#[tokio::test]
async fn ending_a_session_while_another_pane_opens_never_costs_the_server_its_sessions() {
    if !tmux_is_installed() {
        return;
    }
    let place = Place::new();
    let host = place.host();
    let mut keep = host
        .open(script(Some("keep"), "printf 'kept'; sleep 600"))
        .unwrap();
    output_until(&mut keep.events, "kept").await;
    let mut ending = host
        .open(script(Some("pane-0"), "printf 'up'; sleep 600"))
        .unwrap();
    output_until(&mut ending.events, "up").await;

    for round in 1..=GATE_ROUNDS {
        let name = format!("pane-{round}");
        let before = format!("pane-{}", round - 1);
        let mut opened = host
            .open(script(Some(&name), "printf 'up'; sleep 600"))
            .unwrap();
        tokio::time::sleep(Duration::from_millis(24 + 4 * (round % 10))).await;
        host.end_session(&before).await.unwrap();

        let ended = ends(&mut ending.events).await;
        assert!(ended, "round {round}: {before} did not end");
        let came_in = shows(&mut opened.events, "up").await;
        let sessions = host.sessions().await;
        assert!(
            sessions.iter().any(|session| session == "keep"),
            "round {round}: the tmux server lost its sessions; it has {sessions:?}, \
             and {name} got {came_in:?}"
        );
        assert_eq!(came_in, Ok(()), "round {round}: {name} did not come in");
        assert_eq!(sessions, ["keep", name.as_str()], "round {round}");
        ending = opened;
    }
    host.end_session(&format!("pane-{GATE_ROUNDS}"))
        .await
        .unwrap();
    assert_eq!(host.sessions().await, ["keep"]);
}

#[tokio::test]
async fn a_session_is_refused_where_none_can_be_kept() {
    let place = Place::new();
    let host = place.host_without_tmux();

    let refused = host.open(script(Some("pane-1"), "sleep 600"));

    assert!(
        matches!(refused, Err(HostError::Spawn(_))),
        "{:?}",
        refused.err()
    );
    assert_eq!(host.sessions().await, Vec::<String>::new());
}

#[tokio::test]
async fn names_that_tmux_would_read_as_something_else_are_refused() {
    let place = Place::new();
    let host = place.host();

    for name in ["", "a b", "a:b", "a.b", "=x", "-x", "x\n", "é", "a;", "$1"] {
        let refused = host.open(script(Some(name), "sleep 600"));
        assert!(
            matches!(refused, Err(HostError::Invalid(_))),
            "{name:?}: {:?}",
            refused.err()
        );
        assert!(
            matches!(host.end_session(name).await, Err(HostError::Invalid(_))),
            "{name:?}"
        );
    }
}

#[tokio::test]
async fn what_is_not_built_yet_is_refused_and_says_so() {
    let place = Place::new();
    let host = place.host();

    let upload = host
        .upload(std::path::Path::new("/tmp/a"), "b")
        .await
        .unwrap_err();
    let read = host.read_file("/etc/hostname").await.unwrap_err();
    let run = host.run(&["true".to_owned()]).await.unwrap_err();

    for refused in [upload, read, run] {
        assert!(matches!(refused, HostError::NotSupported(_)), "{refused:?}");
    }
}

/// A host that counts what is asked of it and lets this machine do it,
/// except for sessions, which it says it cannot keep.
struct Counting {
    machine: LocalHost,
    opened: AtomicUsize,
    listed: AtomicUsize,
    asked: AtomicUsize,
}

impl Host for Counting {
    fn name(&self) -> String {
        "counting".to_owned()
    }

    fn capabilities(&self) -> Answer<'_, Capabilities> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        Box::pin(async {
            Capabilities {
                read_files: true,
                ..Capabilities::default()
            }
        })
    }

    fn open(&self, spec: SessionSpec) -> Result<Session, HostError> {
        self.opened.fetch_add(1, Ordering::SeqCst);
        if spec.session.is_some() {
            return Err(HostError::NotSupported("keep sessions"));
        }
        self.machine.open(spec)
    }

    fn sessions(&self) -> Answer<'_, Vec<String>> {
        self.listed.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { vec!["from-the-host".to_owned()] })
    }

    fn end_session<'a>(&'a self, name: &'a str) -> Answer<'a, Result<(), HostError>> {
        self.machine.end_session(name)
    }
}

#[tokio::test]
async fn the_core_reaches_the_machine_only_through_its_host() {
    let place = Place::new();
    let host = Arc::new(Counting {
        machine: place.host_without_tmux(),
        opened: AtomicUsize::new(0),
        listed: AtomicUsize::new(0),
        asked: AtomicUsize::new(0),
    });
    let options = CoreOptions {
        shell: "/bin/sh".into(),
        ..CoreOptions::default()
    };
    let (core, mut events) = Core::start_on(options, host.clone());
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    let open = |session: Option<&str>| Request::OpenPane {
        command: Some(vec![
            "/bin/sh".into(),
            "-c".into(),
            format!("{WATCHDOG}sleep 600"),
        ]),
        directory: None,
        session: session.map(str::to_owned),
        columns: 80,
        rows: 24,
    };

    // A program is started by the host.
    let opened = core.request(open(None)).await;
    assert!(matches!(opened, Response::PaneOpened { .. }), "{opened:?}");
    assert_eq!(host.opened.load(Ordering::SeqCst), 1);

    // What the host cannot do is an answer, not a pane.
    match core.request(open(Some("pane-1"))).await {
        Response::Error { code, message } => {
            assert_eq!(code, ErrorCode::Invalid);
            assert_eq!(message, "this host cannot keep sessions");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(host.opened.load(Ordering::SeqCst), 2);

    // Sessions, the name and what the host can do come from the host.
    assert_eq!(
        core.request(Request::ListSessions {}).await,
        Response::Sessions {
            sessions: vec!["from-the-host".to_owned()]
        }
    );
    match core.request(Request::Host {}).await {
        Response::Host { name, capabilities } => {
            assert_eq!(name, "counting");
            assert!(capabilities.read_files && !capabilities.resume);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(host.listed.load(Ordering::SeqCst), 1);
    assert_eq!(host.asked.load(Ordering::SeqCst), 1);

    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

// The remote of a directory.

/// Whether `git` is installed. Without it the tests that need a repository
/// say so and do nothing; the one about a missing Git does not need it.
fn git_is_installed() -> bool {
    std::process::Command::new("git")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Runs `git` in `directory` for a test: no configuration of the user's or
/// of the system is read, and nothing leaves the machine.
fn git(directory: &Path, arguments: &[&str]) {
    let status = std::process::Command::new("git")
        .arg("-C")
        .arg(directory)
        .args(arguments)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("git starts");
    assert!(status.success(), "git {arguments:?}");
}

/// A throwaway repository in a directory called `name` below the
/// directory of the test, with the remote `origin` if `remote` says one.
fn repository(place: &Place, name: &str, remote: Option<&str>) -> PathBuf {
    let directory = place.directory.path().join(name);
    std::fs::create_dir_all(&directory).expect("a directory");
    git(&directory, &["init", "--quiet"]);
    if let Some(remote) = remote {
        git(&directory, &["remote", "add", "origin", remote]);
    }
    directory
}

#[tokio::test]
async fn the_remote_origin_of_a_repository_is_told_as_git_prints_it() {
    if !git_is_installed() {
        return;
    }
    let place = Place::new();
    let host = place.host();
    let directory = repository(
        &place,
        "project",
        Some("git@gitlab.example.org:group/project.git"),
    );

    let told = host
        .remote_origin(directory.to_str().unwrap())
        .await
        .expect("it is asked");

    assert_eq!(
        told.as_deref(),
        Some("git@gitlab.example.org:group/project.git")
    );
}

#[tokio::test]
async fn a_subdirectory_of_a_repository_tells_the_remote_of_the_repository() {
    if !git_is_installed() {
        return;
    }
    let place = Place::new();
    let host = place.host();
    let directory = repository(
        &place,
        "project",
        Some("https://gitlab.example.org/group/project.git"),
    );
    let inside = directory.join("src").join("deeper");
    std::fs::create_dir_all(&inside).unwrap();

    let told = host.remote_origin(inside.to_str().unwrap()).await.unwrap();

    assert_eq!(
        told.as_deref(),
        Some("https://gitlab.example.org/group/project.git")
    );
}

#[tokio::test]
async fn no_repository_and_no_remote_are_no_answer_and_no_failure() {
    if !git_is_installed() {
        return;
    }
    let place = Place::new();
    let host = place.host();
    // A repository that has no remote, a repository whose only remote has
    // another name, and a directory that is no repository at all.
    let without = repository(&place, "without", None);
    let other = repository(&place, "other", None);
    git(
        &other,
        &["remote", "add", "upstream", "https://x.example/a/b.git"],
    );
    let plain = place.directory.path().join("plain");
    std::fs::create_dir_all(&plain).unwrap();

    for directory in [&without, &other, &plain] {
        let told = host.remote_origin(directory.to_str().unwrap()).await;
        assert!(matches!(told, Ok(None)), "{directory:?}: {told:?}");
    }
    // A directory that is not there.
    let told = host
        .remote_origin(place.directory.path().join("gone").to_str().unwrap())
        .await;
    assert!(matches!(told, Ok(None)), "{told:?}");
}

#[tokio::test]
async fn a_directory_that_is_no_plain_absolute_path_is_asked_nothing_about() {
    let place = Place::new();
    let host = place.host();
    for directory in [
        "",
        "relative/directory",
        "-C",
        "/tmp/with\nline break",
        "/tmp/with\u{1b}[31mescape",
        &format!("/{}", "a".repeat(5000)),
    ] {
        let told = host.remote_origin(directory).await;
        assert!(matches!(told, Ok(None)), "{directory:?}: {told:?}");
    }
}

#[tokio::test]
async fn a_directory_name_with_blanks_and_quotes_is_one_argument_and_nothing_else() {
    if !git_is_installed() {
        return;
    }
    let place = Place::new();
    let host = place.host();
    // Every one of these would be something else to a shell. Here none is
    // read by one.
    for name in [
        "with blank",
        "it's",
        "say \"hi\"",
        "dollar$HOME and `id`",
        "semi;colon && more",
        "star*",
        "-dash",
    ] {
        let directory = repository(
            &place,
            name,
            Some("https://gitlab.example.org/group/project.git"),
        );
        let told = host.remote_origin(directory.to_str().unwrap()).await;
        assert_eq!(
            told.expect("it is asked").as_deref(),
            Some("https://gitlab.example.org/group/project.git"),
            "{name}"
        );
    }
}

#[tokio::test]
async fn a_remote_that_is_too_long_is_no_remote() {
    if !git_is_installed() {
        return;
    }
    let place = Place::new();
    let host = place.host();
    let long = format!(
        "https://gitlab.example.org/group/{}.git",
        "p".repeat(mimir_core::forge::MAX_REMOTE_BYTES)
    );
    let directory = repository(&place, "long", Some(&long));

    let told = host.remote_origin(directory.to_str().unwrap()).await;

    assert!(matches!(told, Ok(None)), "{told:?}");
}

#[tokio::test]
async fn a_host_that_cannot_say_where_a_directory_has_its_remote_says_so() {
    // The default of the interface: what is not built is refused, not
    // pretended.
    struct Silent;
    impl Host for Silent {
        fn name(&self) -> String {
            "silent".to_owned()
        }
        fn capabilities(&self) -> Answer<'_, Capabilities> {
            Box::pin(async { Capabilities::default() })
        }
        fn open(&self, _spec: SessionSpec) -> Result<Session, HostError> {
            Err(HostError::NotSupported("open sessions"))
        }
        fn sessions(&self) -> Answer<'_, Vec<String>> {
            Box::pin(async { Vec::new() })
        }
        fn end_session<'a>(&'a self, _name: &'a str) -> Answer<'a, Result<(), HostError>> {
            Box::pin(async { Ok(()) })
        }
    }

    let told = Silent.remote_origin("/tmp").await;

    assert!(matches!(told, Err(HostError::NotSupported(_))), "{told:?}");
    // Nor where in Git a directory is.
    let told = Silent.git_head("/tmp").await;
    assert!(matches!(told, Err(HostError::NotSupported(_))), "{told:?}");
    // Nor the top of its worktree.
    let told = Silent.git_top("/tmp").await;
    assert!(matches!(told, Err(HostError::NotSupported(_))), "{told:?}");
}

// Where in Git a directory is.

/// What `git` prints in `directory` for a test, without the line break.
fn git_output(directory: &Path, arguments: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(directory)
        .args(arguments)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .expect("git starts");
    assert!(output.status.success(), "git {arguments:?}");
    String::from_utf8(output.stdout)
        .expect("text")
        .trim_end()
        .to_owned()
}

/// A throwaway repository called `name` below the directory of the test,
/// with one commit on the branch `trunk`.
fn committed(place: &Place, name: &str) -> PathBuf {
    let directory = repository(place, name, None);
    git(&directory, &["symbolic-ref", "HEAD", "refs/heads/trunk"]);
    git(
        &directory,
        &[
            "-c",
            "user.name=Mimir",
            "-c",
            "user.email=mimir@example.invalid",
            "commit",
            "--quiet",
            "--allow-empty",
            "-m",
            "first",
        ],
    );
    directory
}

fn on_branch(name: &str) -> GitHead {
    GitHead {
        at: GitAt::Branch {
            name: name.to_owned(),
        },
        worktree: None,
    }
}

#[tokio::test]
async fn the_branch_of_a_repository_is_told_also_from_a_directory_inside_it() {
    if !git_is_installed() {
        return;
    }
    let place = Place::new();
    let host = place.host();
    let directory = committed(&place, "project");
    let inside = directory.join("src").join("deeper");
    std::fs::create_dir_all(&inside).unwrap();

    for asked in [&directory, &inside] {
        let told = host.git_head(asked.to_str().unwrap()).await;
        assert_eq!(told.expect("it is asked"), Some(on_branch("trunk")));
    }
    // A repository without a commit stands on the branch it will make.
    let fresh = repository(&place, "fresh", None);
    git(&fresh, &["symbolic-ref", "HEAD", "refs/heads/start"]);
    let told = host.git_head(fresh.to_str().unwrap()).await;
    assert_eq!(told.expect("it is asked"), Some(on_branch("start")));
}

#[tokio::test]
async fn a_linked_worktree_is_told_with_its_name_and_its_branch() {
    if !git_is_installed() {
        return;
    }
    let place = Place::new();
    let host = place.host();
    let directory = committed(&place, "project");
    let linked = place.directory.path().join("hotfix");
    git(
        &directory,
        &[
            "worktree",
            "add",
            "-b",
            "fix/login",
            linked.to_str().unwrap(),
        ],
    );

    let told = host.git_head(linked.to_str().unwrap()).await;
    assert_eq!(
        told.expect("it is asked"),
        Some(GitHead {
            at: GitAt::Branch {
                name: "fix/login".to_owned()
            },
            worktree: Some("hotfix".to_owned()),
        })
    );
    // The main worktree is no linked one.
    let told = host.git_head(directory.to_str().unwrap()).await;
    assert_eq!(told.expect("it is asked"), Some(on_branch("trunk")));
}

#[tokio::test]
async fn a_detached_head_is_told_as_such_by_the_short_id_of_its_commit() {
    if !git_is_installed() {
        return;
    }
    let place = Place::new();
    let host = place.host();
    let directory = committed(&place, "project");
    git(&directory, &["checkout", "--quiet", "--detach"]);
    let full = git_output(&directory, &["rev-parse", "HEAD"]);

    let told = host.git_head(directory.to_str().unwrap()).await;

    match told.expect("it is asked") {
        Some(GitHead {
            at: GitAt::Detached { commit },
            worktree: None,
        }) => {
            assert!(commit.len() >= 4 && commit.len() < full.len(), "{commit}");
            assert!(full.starts_with(&commit), "{commit} {full}");
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn the_top_of_a_worktree_is_told_from_inside_it_and_of_a_linked_one_its_own() {
    if !git_is_installed() {
        return;
    }
    let place = Place::new();
    let host = place.host();
    // In a directory whose name would be something else to a shell.
    let directory = committed(&place, "dollar$HOME and `id`; it's");
    let top = git_output(&directory, &["rev-parse", "--show-toplevel"]);
    let inside = directory.join("src").join("deeper");
    std::fs::create_dir_all(&inside).unwrap();

    for asked in [&directory, &inside] {
        let told = host.git_top(asked.to_str().unwrap()).await;
        assert_eq!(told.expect("it is asked").as_deref(), Some(top.as_str()));
    }

    // A linked worktree of the same repository has a top of its own.
    let linked = place.directory.path().join("hotfix");
    git(
        &directory,
        &[
            "worktree",
            "add",
            "-b",
            "fix/login",
            linked.to_str().unwrap(),
        ],
    );
    let linked_top = git_output(&linked, &["rev-parse", "--show-toplevel"]);
    assert_ne!(linked_top, top);
    let told = host.git_top(linked.to_str().unwrap()).await;
    assert_eq!(
        told.expect("it is asked").as_deref(),
        Some(linked_top.as_str())
    );

    // No repository, no such directory, nothing that is a path: no top,
    // and no failure.
    let plain = place.directory.path().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    for asked in [
        plain.to_str().unwrap().to_owned(),
        place
            .directory
            .path()
            .join("gone")
            .to_str()
            .unwrap()
            .to_owned(),
        String::new(),
        "relative".to_owned(),
        "-C".to_owned(),
        "/tmp/with\nline break".to_owned(),
    ] {
        let told = host.git_top(&asked).await;
        assert!(matches!(told, Ok(None)), "{asked:?}: {told:?}");
    }
}

#[tokio::test]
async fn a_directory_that_is_no_repository_is_nowhere_in_git_and_no_failure() {
    if !git_is_installed() {
        return;
    }
    let place = Place::new();
    let host = place.host();
    let plain = place.directory.path().join("plain");
    std::fs::create_dir_all(&plain).unwrap();

    for directory in [plain, place.directory.path().join("gone")] {
        let told = host.git_head(directory.to_str().unwrap()).await;
        assert!(matches!(told, Ok(None)), "{directory:?}: {told:?}");
    }
    // Not an absolute path of plain text: not even asked.
    for directory in ["", "relative", "-C", "/tmp/with\nline break"] {
        let told = host.git_head(directory).await;
        assert!(matches!(told, Ok(None)), "{directory:?}: {told:?}");
    }
}

#[tokio::test]
async fn a_branch_with_odd_characters_is_told_as_it_is_and_one_that_hides_something_not_at_all() {
    if !git_is_installed() {
        return;
    }
    let place = Place::new();
    let host = place.host();
    // In a directory whose name would be something else to a shell.
    let directory = committed(&place, "dollar$HOME and `id`; it's");
    for name in [
        "feature/ä-ü_1.2",
        "it's-$HOME-`id`;&\"x\"",
        "x--dash",
        &"b".repeat(mimir_proto::MAX_GIT_NAME_BYTES),
    ] {
        git(&directory, &["checkout", "--quiet", "-b", name]);
        let told = host.git_head(directory.to_str().unwrap()).await;
        assert_eq!(told.expect("it is asked"), Some(on_branch(name)), "{name}");
    }
    // A name that turns the direction of writing, and one that is longer
    // than a name is shown: no branch, and nothing of it changed.
    for name in [
        "safe\u{202e}txt.exe",
        "zero\u{200b}width",
        &"b".repeat(mimir_proto::MAX_GIT_NAME_BYTES + 1),
    ] {
        git(&directory, &["checkout", "--quiet", "-b", name]);
        let told = host.git_head(directory.to_str().unwrap()).await;
        assert!(matches!(told, Ok(None)), "{name:?}: {told:?}");
    }
}

#[tokio::test]
async fn whether_a_shell_waits_is_told_from_the_system_and_no_for_any_other_program() {
    let place = Place::new();
    let host = place.host();
    let directory = place.directory.path().canonicalize().unwrap();
    let mut idle = Idle::start_in(&directory);
    let number = idle.number();

    // A program that is no shell, and this test, which has no terminal of
    // its own in front.
    assert_eq!(host.shell_waits(number).await.unwrap(), Some(false));
    assert_eq!(
        host.shell_waits(std::process::id()).await.unwrap(),
        Some(false)
    );
    idle.end();
    assert_eq!(host.shell_waits(number).await.unwrap(), None);
    assert_eq!(host.shell_waits(u32::MAX).await.unwrap(), None);
}

#[tokio::test]
async fn this_machine_says_how_loaded_it_is_from_its_own_system() {
    let place = Place::new();

    let load = place
        .host()
        .load()
        .await
        .expect("this machine can say it")
        .expect("a Linux machine has all three files");

    // As many processors as the system uses, at least those this test may
    // run on; a load average that a machine can have.
    let cpu = load.cpu.expect("the load on the processors");
    let usable = std::thread::available_parallelism().map_or(1, |count| count.get() as u32);
    assert!(cpu.cpus >= usable, "{} < {usable}", cpu.cpus);
    assert!(cpu.cpus <= mimir_core::host_load::MAX_CPUS);
    assert!(cpu.hundredths < 100_000_000);
    // Memory is in use, and never more than there is.
    let memory = load.memory_percent.expect("the memory in use");
    assert!((1..=100).contains(&memory), "{memory}");
    // Asked again, it is asked again: nothing is kept between two answers.
    assert!(place.host().load().await.unwrap().is_some());
}
