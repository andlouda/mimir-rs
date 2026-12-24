//! A helper of `ssh` that asks the socket of the core from a process of its
//! own, with as many processes between it and this one as a test wants: the
//! core tells the hops of a way apart by them (`mimir_core::askpass`,
//! `Hop::away`). The process is this test program once more, which then runs
//! nothing but [`the_helper_asks_if_told_to`]. So is every process between:
//! the core takes only processes of the program of the login for the `ssh`
//! of a way, and the login is this program here.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use mimir_core::askpass::{self, Reply};

const SOCKET: &str = "MIMIR_TEST_ASK_SOCKET";
const TOKEN: &str = "MIMIR_TEST_ASK_TOKEN";
const ASKED: &str = "MIMIR_TEST_ASK_QUESTION";
const ANSWER: &str = "MIMIR_TEST_ASK_ANSWER";
/// How many more processes of this program stand before the one that asks.
const BETWEEN: &str = "MIMIR_TEST_ASK_BETWEEN";
const PATIENCE: Duration = Duration::from_secs(20);

/// Does nothing in a run of the tests.
#[test]
fn the_helper_asks_if_told_to() {
    let told = [SOCKET, TOKEN, ASKED, ANSWER].map(|name| std::env::var(name).ok());
    let [Some(socket), Some(token), Some(asked), Some(answer)] = told else {
        return;
    };
    // One `ssh` of the way: it starts the next one and stays above it.
    let between: usize = std::env::var(BETWEEN)
        .ok()
        .and_then(|number| number.parse().ok())
        .unwrap_or(0);
    if between > 0 {
        let ran = this_program()
            .env(BETWEEN, (between - 1).to_string())
            .status()
            .unwrap();
        assert!(ran.success(), "{ran:?}");
        return;
    }
    if let Reply::Secret(secret) = askpass::ask_core(Path::new(&socket), &token, &asked, PATIENCE) {
        std::fs::write(answer, &*secret).unwrap();
    }
}

/// This test program, told to run nothing but the helper.
fn this_program() -> Command {
    let mut program = Command::new(std::env::current_exe().unwrap());
    program.args(["--exact", "asker::the_helper_asks_if_told_to"]);
    program
}

/// Asks as the helper of the `ssh` that is `away` from the one of the login,
/// which this process stands in for: each process between them is one `ssh`
/// that the one before it started, and this program as the login is.
/// Blocking.
pub fn ask_from(socket: &Path, token: &str, asked: &str, away: usize) -> Option<Vec<u8>> {
    ask_with(this_program(), socket, token, asked, away)
}

/// The same, with a shell between the login and the first of them that is
/// not the last command it runs: what a `ProxyCommand` looks like in a shell
/// that does not become what it starts.
#[allow(dead_code)]
pub fn ask_from_behind_a_shell(
    socket: &Path,
    token: &str,
    asked: &str,
    away: usize,
) -> Option<Vec<u8>> {
    let mut shell = Command::new("/bin/sh");
    shell
        .args(["-c", "\"$@\"; exit $?", "sh"])
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", "asker::the_helper_asks_if_told_to"]);
    ask_with(shell, socket, token, asked, away)
}

fn ask_with(
    mut first: Command,
    socket: &Path,
    token: &str,
    asked: &str,
    between: usize,
) -> Option<Vec<u8>> {
    let place = tempfile::tempdir().unwrap();
    let answer = place.path().join("answer");
    let ran = first
        .env(SOCKET, socket)
        .env(TOKEN, token)
        .env(ASKED, asked)
        .env(ANSWER, &answer)
        .env(BETWEEN, between.to_string())
        .output()
        .unwrap();
    assert!(ran.status.success(), "{ran:?}");
    std::fs::read(answer).ok()
}
