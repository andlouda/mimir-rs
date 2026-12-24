//! A helper of `ssh` that asks the socket of the core from a process of its
//! own, with as many processes between it and this one as a test wants: the
//! core tells the hops of a way apart by them (`mimir_core::askpass`,
//! `Hop::away`). The process is this test program once more, which then runs
//! nothing but [`the_helper_asks_if_told_to`].

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use mimir_core::askpass::{self, Reply};

const SOCKET: &str = "MIMIR_TEST_ASK_SOCKET";
const TOKEN: &str = "MIMIR_TEST_ASK_TOKEN";
const ASKED: &str = "MIMIR_TEST_ASK_QUESTION";
const ANSWER: &str = "MIMIR_TEST_ASK_ANSWER";
const PATIENCE: Duration = Duration::from_secs(20);

/// Does nothing in a run of the tests.
#[test]
fn the_helper_asks_if_told_to() {
    let told = [SOCKET, TOKEN, ASKED, ANSWER].map(|name| std::env::var(name).ok());
    let [Some(socket), Some(token), Some(asked), Some(answer)] = told else {
        return;
    };
    if let Reply::Secret(secret) = askpass::ask_core(Path::new(&socket), &token, &asked, PATIENCE) {
        std::fs::write(answer, &*secret).unwrap();
    }
}

/// Asks as the helper of the `ssh` that is `away` from the one of the login,
/// which this process stands in for: each shell between them is one `ssh`
/// that the one before it started. Blocking.
pub fn ask_from(socket: &Path, token: &str, asked: &str, away: usize) -> Option<Vec<u8>> {
    let place = tempfile::tempdir().unwrap();
    let answer = place.path().join("answer");
    let mut words: Vec<String> = Vec::new();
    for _ in 0..away {
        // Not the last command of the shell, so it stays as the parent.
        words.extend(["/bin/sh", "-c", "\"$@\"; exit $?", "sh"].map(str::to_owned));
    }
    words.push(std::env::current_exe().unwrap().to_str().unwrap().to_owned());
    words.extend(["--exact", "asker::the_helper_asks_if_told_to"].map(str::to_owned));
    let ran = Command::new(&words[0])
        .args(&words[1..])
        .env(SOCKET, socket)
        .env(TOKEN, token)
        .env(ASKED, asked)
        .env(ANSWER, &answer)
        .output()
        .unwrap();
    assert!(ran.status.success(), "{ran:?}");
    std::fs::read(answer).ok()
}
