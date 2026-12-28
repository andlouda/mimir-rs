//! A program in a PTY: output, input, size, exit and closing.
//! The programs are real ones (`sh`, `stty`, `seq`, `wc`).

use std::time::Duration;

use mimir_core::pty::{Exit, Pty, PtyCommand, PtyEvent, PtySize};
use tokio::sync::mpsc::Receiver;
use tokio::time::timeout;

const PATIENCE: Duration = Duration::from_secs(20);
const SIZE: PtySize = PtySize {
    columns: 80,
    rows: 24,
};

fn sh(script: &str) -> PtyCommand {
    PtyCommand::new("/bin/sh").arg("-c").arg(script)
}

/// Everything the program wrote until it ended, and how it ended.
async fn run_to_end(events: &mut Receiver<PtyEvent>) -> (String, Exit) {
    let mut output = Vec::new();
    loop {
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(PtyEvent::Output(bytes))) => output.extend_from_slice(&bytes),
            Ok(Some(PtyEvent::Exited(exit))) => {
                return (String::from_utf8_lossy(&output).into_owned(), exit)
            }
            // Only a pane on a host says whether it is kept in a session.
            Ok(Some(PtyEvent::Kept(kept))) => {
                panic!("a terminal of its own said that it is kept in a session: {kept:?}")
            }
            // Only the core says that, for a pane on a host.
            Ok(Some(PtyEvent::Unreached(failure))) => {
                panic!("a terminal of its own said that its connection was not made: {failure:?}")
            }
            // Only tmux hands back a picture.
            Ok(Some(PtyEvent::Marked(mark))) => {
                panic!("a terminal of its own marked its output: {mark:?}")
            }
            // And that, for a login on a host.
            Ok(Some(PtyEvent::LoggedIn(key))) => {
                panic!("a terminal of its own said which key logged in: {key:?}")
            }
            Ok(None) => panic!("events ended without an exit, output so far: {output:?}"),
            Err(_) => panic!("no exit within {PATIENCE:?}, output so far: {output:?}"),
        }
    }
}

/// Reads output until it contains `needle`.
async fn read_until(events: &mut Receiver<PtyEvent>, needle: &str) -> String {
    let mut output = Vec::new();
    loop {
        if String::from_utf8_lossy(&output).contains(needle) {
            return String::from_utf8_lossy(&output).into_owned();
        }
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(PtyEvent::Output(bytes))) => output.extend_from_slice(&bytes),
            other => panic!(
                "waiting for {needle:?}, got {other:?}, output so far: {:?}",
                String::from_utf8_lossy(&output)
            ),
        }
    }
}

#[tokio::test]
async fn output_arrives_and_then_the_exit() {
    let (_pty, mut events) = Pty::spawn(sh("printf hello"), SIZE).unwrap();

    let (output, exit) = run_to_end(&mut events).await;

    assert_eq!(output, "hello");
    assert_eq!(exit, Exit::Code(0));
    assert!(
        events.recv().await.is_none(),
        "nothing comes after the exit"
    );
}

#[tokio::test]
async fn the_exit_code_is_reported() {
    let (_pty, mut events) = Pty::spawn(sh("exit 7"), SIZE).unwrap();

    let (_, exit) = run_to_end(&mut events).await;

    assert_eq!(exit, Exit::Code(7));
}

#[tokio::test]
async fn a_deadly_signal_is_reported() {
    let (_pty, mut events) = Pty::spawn(sh("kill -TERM $$"), SIZE).unwrap();

    let (_, exit) = run_to_end(&mut events).await;

    assert_eq!(exit, Exit::Signal(15));
}

#[tokio::test]
async fn input_reaches_the_program() {
    let script = r#"stty -echo; printf ready; read line; printf 'got:%s.' "$line""#;
    let (pty, mut events) = Pty::spawn(sh(script), SIZE).unwrap();
    read_until(&mut events, "ready").await;

    pty.write(b"abc\n".to_vec()).await.unwrap();

    let (output, exit) = run_to_end(&mut events).await;
    assert!(output.ends_with("got:abc."), "output: {output:?}");
    assert_eq!(exit, Exit::Code(0));
}

#[tokio::test]
async fn the_program_sees_the_size_and_every_resize() {
    let script = "stty -echo; stty size; read line; stty size";
    let (pty, mut events) = Pty::spawn(sh(script), SIZE).unwrap();
    read_until(&mut events, "24 80").await;

    pty.resize(PtySize {
        columns: 100,
        rows: 30,
    })
    .unwrap();
    pty.write(b"\n".to_vec()).await.unwrap();

    let (output, _) = run_to_end(&mut events).await;
    assert!(output.contains("30 100"), "output: {output:?}");
}

#[tokio::test]
async fn a_resize_takes_effect_before_input_that_follows_it() {
    let script = "stty -echo; printf ready; while read line; do stty size; done";
    let (pty, mut events) = Pty::spawn(sh(script), SIZE).unwrap();
    read_until(&mut events, "ready").await;

    for round in 0..40u16 {
        let size = PtySize {
            columns: 100 + round,
            rows: 30 + round,
        };
        pty.resize(size).unwrap();
        pty.write(b"\n".to_vec()).await.unwrap();

        let expected = format!("{} {}\r\n", size.rows, size.columns);
        let output = read_until(&mut events, "\n").await;
        assert_eq!(output, expected, "round {round}");
    }
}

#[tokio::test]
async fn directory_and_environment_are_the_given_ones() {
    let directory = tempfile::tempdir().unwrap();
    let expected = directory.path().canonicalize().unwrap();
    let command = sh(r#"printf '%s|%s|%s|%s.' "$(pwd -P)" "$TERM" "$MIMIR_TEST" "${LEAK-unset}""#)
        .current_dir(&expected)
        .env_clear()
        .env("TERM", "xterm-256color")
        .env("MIMIR_TEST", "yes");
    // Something from the environment of the test process must not leak.
    let (_pty, mut events) = Pty::spawn(command, SIZE).unwrap();

    let (output, _) = run_to_end(&mut events).await;

    assert_eq!(
        output,
        format!("{}|xterm-256color|yes|unset.", expected.display())
    );
}

#[tokio::test]
async fn the_terminal_erases_whole_utf8_characters() {
    // Without this mode a backspace in a program like `cat` removes one
    // byte of "ä" and leaves half a character behind.
    let (_pty, mut events) = Pty::spawn(sh("stty -a"), SIZE).unwrap();

    let (output, _) = run_to_end(&mut events).await;

    assert!(
        output.contains(" iutf8"),
        "`stty -a` reports no UTF-8 mode: {output}"
    );
}

#[tokio::test]
async fn large_output_is_complete_and_in_order() {
    let (_pty, mut events) = Pty::spawn(sh("seq 1 200000"), SIZE).unwrap();

    let (output, exit) = run_to_end(&mut events).await;

    let expected: String = (1..=200_000).map(|n| format!("{n}\r\n")).collect();
    assert_eq!(output.len(), expected.len());
    assert!(output == expected, "output differs from the sequence");
    assert_eq!(exit, Exit::Code(0));
}

#[tokio::test]
async fn large_input_is_delivered_completely() {
    // `-icanon` so that the line discipline does not cut lines at 4096 bytes.
    let script = "stty -echo -icanon; printf ready; head -c 1000000 | wc -c";
    let (pty, mut events) = Pty::spawn(sh(script), SIZE).unwrap();
    read_until(&mut events, "ready").await;

    pty.write(vec![b'x'; 1_000_000]).await.unwrap();

    let (output, exit) = run_to_end(&mut events).await;
    assert!(output.contains("1000000"), "output: {output:?}");
    assert_eq!(exit, Exit::Code(0));
}

#[tokio::test]
async fn a_background_process_holding_the_terminal_does_not_delay_the_exit() {
    let (_pty, mut events) = Pty::spawn(sh("sleep 600 & printf done"), SIZE).unwrap();

    let (output, exit) = timeout(Duration::from_secs(5), run_to_end(&mut events))
        .await
        .expect("the exit of the program is reported while `sleep` still holds the terminal");

    assert_eq!(output, "done");
    assert_eq!(exit, Exit::Code(0));
}

#[tokio::test]
async fn closing_ends_the_program() {
    let (pty, mut events) = Pty::spawn(sh("echo pid:$$.; exec sleep 600"), SIZE).unwrap();
    let output = read_until(&mut events, ".").await;
    let pid: u32 = output
        .trim()
        .trim_start_matches("pid:")
        .trim_end_matches('.')
        .parse()
        .unwrap();
    assert!(process_exists(pid));

    pty.close();

    let (_, exit) = run_to_end(&mut events).await;
    assert_eq!(exit, Exit::Signal(1), "the program gets a hangup");
    assert!(!process_exists(pid));
}

#[tokio::test]
async fn closing_ends_a_program_that_ignores_the_hangup() {
    let script = "trap '' HUP; echo pid:$$.; while :; do sleep 1; done";
    let (pty, mut events) = Pty::spawn(sh(script), SIZE).unwrap();
    let output = read_until(&mut events, ".").await;
    let pid: u32 = output
        .trim()
        .trim_start_matches("pid:")
        .trim_end_matches('.')
        .parse()
        .unwrap();

    pty.close();

    let (_, exit) = run_to_end(&mut events).await;
    assert_eq!(exit, Exit::Signal(9));
    assert!(!process_exists(pid));
}

#[tokio::test]
async fn the_number_of_the_program_is_known_while_it_runs_and_not_after() {
    let script = "stty -echo; echo pid:$$.; read line";
    let (pty, mut events) = Pty::spawn(sh(script), SIZE).unwrap();
    let output = read_until(&mut events, ".").await;
    let pid: u32 = output
        .trim()
        .trim_start_matches("pid:")
        .trim_end_matches('.')
        .parse()
        .unwrap();

    // The number the system gave the program is the one the program sees.
    assert_eq!(pty.process_id(), Some(pid));

    pty.write(b"\n".to_vec()).await.unwrap();
    let (_, exit) = run_to_end(&mut events).await;
    assert_eq!(exit, Exit::Code(0));
    // The program has ended: the system may give its number to another
    // process, and nobody is to take that one for the program of a pane.
    assert_eq!(pty.process_id(), None);
}

#[tokio::test]
async fn a_number_that_was_forgotten_is_not_told_and_the_program_runs_on() {
    let script = "stty -echo; printf ready; read line; printf 'got:%s.' \"$line\"";
    let (pty, mut events) = Pty::spawn(sh(script), SIZE).unwrap();
    assert!(pty.process_id().is_some());

    // For a program that only carries one on another machine: its own
    // number says nothing about what runs there.
    let pty = pty.without_process_id();

    assert_eq!(pty.process_id(), None);
    read_until(&mut events, "ready").await;
    pty.write(b"abc\n".to_vec()).await.unwrap();
    let (output, exit) = run_to_end(&mut events).await;
    assert!(output.ends_with("got:abc."), "output: {output:?}");
    assert_eq!(exit, Exit::Code(0));
}

#[tokio::test]
async fn a_missing_program_is_an_error() {
    let result = Pty::spawn(PtyCommand::new("/nonexistent/mimir-test-program"), SIZE);

    assert!(result.is_err());
}

fn process_exists(pid: u32) -> bool {
    // A zombie still has an entry; `Pty` reaps its child, so after the exit
    // event the entry is gone.
    std::path::Path::new(&format!("/proc/{pid}")).exists()
}

/// A program in one terminal never holds the owner's end of another one:
/// it could read and write there past every rule of Mimir's, and closing
/// that other terminal would not hang its program up. Panes are opened at
/// the same moment here, from several threads.
///
/// Seen failing on the old code (`Pty::spawn` without a turn): the crate
/// that opens the terminal marks its end "closed on exec" a moment after
/// opening it, and a program started in that moment took it along.
#[test]
fn programs_started_at_the_same_moment_do_not_hold_each_others_terminals() {
    let holds = |process: u32| -> Vec<String> {
        std::fs::read_dir(format!("/proc/{process}/fd"))
            .unwrap()
            .flatten()
            .filter_map(|entry| std::fs::read_link(entry.path()).ok())
            .map(|to| to.to_string_lossy().into_owned())
            .filter(|to| to.contains("ptmx"))
            .collect()
    };
    let threads: Vec<_> = (0..8)
        .map(|_| {
            std::thread::spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                runtime.block_on(async {
                    let mut held = Vec::new();
                    for _ in 0..40 {
                        let (pty, _events) =
                            Pty::spawn(PtyCommand::new("/bin/sleep").arg("600"), SIZE).unwrap();
                        // The program runs: its own descriptors are those
                        // it was started with.
                        held.extend(holds(pty.process_id().expect("it runs")));
                        pty.close();
                    }
                    held
                })
            })
        })
        .collect();
    let held: Vec<String> = threads
        .into_iter()
        .flat_map(|thread| thread.join().unwrap())
        .collect();
    assert!(held.is_empty(), "{} ends held by others", held.len());
}
