//! A test that checked nothing says so here, and nowhere else.
//!
//! A test that returns early because a program is missing passes, and a
//! test that passes prints nothing a check shows. Before this module 53
//! places said `eprintln!("skipped: …")` into that silence, and the one
//! x86-64 run of the tests would have been green with every SSH, checker
//! and D-Bus test skipped (findings TQ-1 and TQ-2).
//!
//! So a skip is
//! - written into the file `MIMIR_SKIPS` names, one line with the test and
//!   what is missing: `ci/check.sh` counts these lines, shows them, and
//!   calls a check with any of them `partial`;
//! - a failure of the test when `MIMIR_REQUIRE_ALL` is `1`: CI and the
//!   container set it, because there everything is installed and a skip
//!   means the run is not what it claims.
//!
//! The text of a skip is written by the test, never taken from a pane, a
//! host or a file: nothing else belongs into that log.

use std::io::Write;

/// The variable that names the file the skips are written to.
pub const SKIPS: &str = "MIMIR_SKIPS";

/// With `1` in this variable a skip fails its test.
pub const REQUIRE_ALL: &str = "MIMIR_REQUIRE_ALL";

/// Says that the test on this thread checked nothing, or not all of it,
/// because `missing` is so on this machine (`"tmux is not installed"`).
/// The caller returns (or goes on to its next case) afterwards.
///
/// # Panics
///
/// When `MIMIR_REQUIRE_ALL=1`: there a skip is a failure. And when the file
/// in `MIMIR_SKIPS` cannot be written: a skip nobody can count is one.
#[track_caller]
pub fn skip(missing: &str) {
    let place = std::panic::Location::caller();
    let thread = std::thread::current();
    let said = line(
        thread.name().unwrap_or("a thread without a name"),
        place.file(),
        place.line(),
        missing,
    );
    eprintln!("{said}");
    println!("{said}");
    if let Some(file) = std::env::var_os(SKIPS).filter(|file| !file.is_empty()) {
        // One write for the whole line: lines of tests that run side by
        // side do not mix in a file opened for appending.
        let noted = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&file)
            .and_then(|mut file| file.write_all(format!("{said}\n").as_bytes()));
        assert!(
            noted.is_ok(),
            "the skip could not be written down ({SKIPS}): {said}"
        );
    }
    assert!(!all_required(), "{said} ({REQUIRE_ALL}=1)");
}

/// Whether a skip fails its test here.
pub fn all_required() -> bool {
    std::env::var_os(REQUIRE_ALL).is_some_and(|must| must == "1")
}

/// The line of one skip: always one line, whatever the words hold.
fn line(test: &str, file: &str, number: u32, missing: &str) -> String {
    let plain = |text: &str| -> String {
        text.chars()
            .map(|letter| if letter.is_control() { ' ' } else { letter })
            .collect()
    };
    format!(
        "SKIPPED {} ({}:{number}): {}",
        plain(test),
        plain(file),
        plain(missing)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The line names the test, the place and what is missing, and stays
    /// one line: `ci/check.sh` counts lines.
    ///
    /// Fails if `line` lets a line break through.
    #[test]
    fn a_skip_is_one_line_that_names_the_test_and_what_is_missing() {
        assert_eq!(
            line("a_test", "tests/ssh.rs", 7, "sshd is not installed"),
            "SKIPPED a_test (tests/ssh.rs:7): sshd is not installed"
        );
        assert_eq!(line("a\ntest", "x.rs", 1, "one\r\ntwo").lines().count(), 1);
    }
}
